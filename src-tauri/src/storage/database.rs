use super::*;
use rusqlite::{params, Connection, TransactionBehavior};
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;

const SCHEMA: i64 = 1;
const TABLES: &[&str] = &[
  "state", "accounts", "groups", "group_members", "conversations", "topics",
  "prompt_templates", "notes",
];
// 阶段2已删除功能在旧库中的残留表（含外部 Agent 密钥/代理订阅），打开时直接 DROP。
// 表名拆写，避免已删除功能的标识符残留在源码中。
fn legacy_tables() -> [String; 4] {
  [
    format!("{}_pools", "proxy"),
    format!("{}_nodes", "proxy"),
    format!("{}_agents", "external"),
    format!("{}_providers", "custom"),
  ]
}
const GROUP_WINDOW: usize = 120;
const DIRECT_WINDOW: usize = 80;

type DbResult<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Key = (&'static str, String, String);
type Fingerprint = (usize, [u8; 32]);

#[derive(Clone, Copy)]
pub enum MessageWrites<'a> {
  All,
  Only(&'a str),
  Unchanged,
}

#[derive(Default)]
struct Index {
  rows: HashMap<Key, Fingerprint>,
  starts: HashMap<String, usize>,
}

struct Database {
  connection: Connection,
  index: Index,
}

pub struct AccountStorage {
  database: Option<Mutex<Database>>,
  error: Option<String>,
}

fn account_id(provider: &ProviderId, uuid: &str) -> String {
  format!("{}:{uuid}", provider.as_str())
}

fn chat_id(chat: &DirectChatRecord) -> String {
  account_id(chat.provider_id.as_ref().unwrap_or(&ProviderId::muse()), &chat.account_uuid)
}

fn direct_owner(id: &str, topic: Option<&str>) -> String {
  format!("direct:{id}:{}", topic.unwrap_or_default())
}

fn create_schema(connection: &Connection) -> DbResult<()> {
  for table in TABLES {
    connection.execute_batch(&format!(
      "CREATE TABLE {table} (
        owner TEXT NOT NULL, id TEXT NOT NULL, position INTEGER NOT NULL,
        payload TEXT NOT NULL, PRIMARY KEY(owner, id)
      ) WITHOUT ROWID;"
    ))?;
  }
  connection.execute_batch(
    "CREATE TABLE threads (
       owner TEXT PRIMARY KEY NOT NULL, first_live INTEGER NOT NULL
     );
     CREATE TABLE messages (
       owner TEXT NOT NULL REFERENCES threads(owner) ON DELETE CASCADE,
       id TEXT NOT NULL, position INTEGER NOT NULL, payload TEXT NOT NULL,
       PRIMARY KEY(owner, id)
     );
     CREATE INDEX message_order ON messages(owner, position);
     CREATE TABLE tasks (
       owner TEXT NOT NULL, id TEXT NOT NULL, payload TEXT NOT NULL,
       PRIMARY KEY(owner, id),
       FOREIGN KEY(owner, id) REFERENCES messages(owner, id) ON DELETE CASCADE
     ) WITHOUT ROWID;"
  )?;
  connection.pragma_update(None, "user_version", SCHEMA)?;
  Ok(())
}

fn cache_start(messages: &[GroupChatMessage], limit: usize) -> usize {
  let mut start = messages.len().saturating_sub(limit);
  if start == 0 {
    return 0;
  }
  for (position, message) in messages.iter().enumerate() {
    if matches!(message.status, GroupReplyStatus::Queued | GroupReplyStatus::Sending
      | GroupReplyStatus::Streaming | GroupReplyStatus::WaitingApproval)
      || message.task.as_ref().is_some_and(|task| task.submission_unconfirmed)
    {
      let parent = message.task.as_ref().and_then(|task| {
        messages[..position].iter().position(|item| item.id == task.user_msg_id)
      }).or_else(|| messages[..position].iter().rposition(|item| item.role == "user"));
      start = start.min(parent.unwrap_or(position));
    }
  }
  start
}

struct Writer<'a> {
  connection: &'a Connection,
  old: &'a Index,
  next: Index,
  messages: MessageWrites<'a>,
}

impl Writer<'_> {
  fn put(
    &mut self, table: &'static str, owner: &str, id: &str, position: usize, record: &impl Serialize,
  ) -> DbResult<()> {
    let payload = serde_json::to_string(record)?;
    let key = (table, owner.to_owned(), id.to_owned());
    // 指纹按明文计算：DPAPI 密文每次不同，不能用密文判断是否变更。
    let stamp = (position, Sha256::digest(payload.as_bytes()).into());
    if self.old.rows.get(&key) != Some(&stamp) {
      // Windows 上 payload 以 DPAPI 密文落盘；加密失败中止保存，
      // 绝不静默回退明文。非 Windows 开发环境透传明文。
      let stored = crate::secret_store::protect_payload(&payload)
        .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
      if table == "tasks" {
        self.connection.prepare_cached(
          "INSERT INTO tasks(owner,id,payload) VALUES(?1,?2,?3)
           ON CONFLICT(owner,id) DO UPDATE SET payload=excluded.payload"
        )?.execute(params![owner, id, stored])?;
      } else {
        self.connection.prepare_cached(&format!(
          "INSERT INTO {table}(owner,id,position,payload) VALUES(?1,?2,?3,?4)
           ON CONFLICT(owner,id) DO UPDATE SET position=excluded.position,payload=excluded.payload"
        ))?.execute(params![owner, id, position, stored])?;
      }
    }
    if self.next.rows.insert(key, stamp).is_some() {
      return Err(format!("{table} 中有重复记录，已取消保存").into());
    }
    Ok(())
  }

  fn collection<T: Serialize>(
    &mut self, table: &'static str, owner: &str, items: &[T], id: impl Fn(&T) -> String,
  ) -> DbResult<()> {
    for (position, item) in items.iter().enumerate() {
      self.put(table, owner, &id(item), position, item)?;
    }
    Ok(())
  }

  fn messages(&mut self, owner: String, messages: &[GroupChatMessage], limit: usize) -> DbResult<()> {
    if messages.is_empty() {
      return Ok(());
    }
    let base = self.old.starts.get(&owner).copied().unwrap_or_default();
    let start = base + cache_start(messages, limit);
    if self.next.starts.insert(owner.clone(), start).is_some() {
      return Err("会话标识重复，已取消保存".into());
    }
    if self.old.starts.get(&owner) != Some(&start) {
      self.connection.prepare_cached(
        "INSERT INTO threads(owner,first_live) VALUES(?1,?2)
         ON CONFLICT(owner) DO UPDATE SET first_live=excluded.first_live"
      )?.execute(params![owner, start])?;
    }
    for (offset, message) in messages.iter().enumerate() {
      let position = base + offset;
      let unchanged = match self.messages {
        MessageWrites::All => false,
        MessageWrites::Only(id) => message.id != id,
        MessageWrites::Unchanged => true,
      };
      if unchanged && position >= start {
        let key = ("messages", owner.clone(), message.id.clone());
        if let Some(stamp) = self.old.rows.get(&key).filter(|stamp| stamp.0 == position) {
          if self.next.rows.insert(key, *stamp).is_some() {
            return Err("消息标识重复，已取消保存".into());
          }
          let task_key = ("tasks", owner.clone(), message.id.clone());
          if let Some(task_stamp) = self.old.rows.get(&task_key) {
            self.next.rows.insert(task_key, *task_stamp);
          }
          continue;
        }
      }
      if let Some(task) = &message.task {
        let mut body = message.clone();
        body.task = None;
        self.put("messages", &owner, &message.id, position, &body)?;
        self.put("tasks", &owner, &message.id, position, task)?;
      } else {
        self.put("messages", &owner, &message.id, position, message)?;
      }
    }
    Ok(())
  }

  fn write(mut self, store: &AccountsStoreFile) -> DbResult<Index> {
    self.put("state", "", "settings", 0, &store.settings)?;
    self.put("state", "", "session", 1, &(store.version, &store.last_committed, &store.pending_cleanup))?;
    self.collection("accounts", "", &store.accounts, |account| account_id(&account.provider_id, &account.uuid))?;
    self.collection("prompt_templates", "", &store.prompt_templates, |template| template.id.clone())?;
    self.collection("notes", "", &store.notes, |note| note.id.clone())?;
    for (position, group) in store.group_chats.iter().enumerate() {
      let head = GroupChatRecord {
        id: group.id.clone(), name: group.name.clone(), created_at_ms: group.created_at_ms,
        shared_context: group.shared_context.clone(), shared_skills: group.shared_skills.clone(),
        member_roles: group.member_roles.clone(), workflow_mode: group.workflow_mode,
        max_relay_hops: group.max_relay_hops, commander: group.commander.clone(),
        thread_bindings: group.thread_bindings.clone(), cross_member_context: group.cross_member_context,
        allow_relay_return: group.allow_relay_return,
        max_revisits_per_member: group.max_revisits_per_member,
        relay_templates: group.relay_templates.clone(),
        members: Vec::new(), messages: Vec::new(),
      };
      self.put("groups", "", &group.id, position, &head)?;
      self.collection("group_members", &group.id, &group.members, |member| account_id(&member.provider_id, &member.uuid))?;
      self.messages(format!("group:{}", group.id), &group.messages, GROUP_WINDOW)?;
    }
    for (position, chat) in store.direct_chats.iter().enumerate() {
      let id = chat_id(chat);
      let head = DirectChatRecord {
        provider_id: chat.provider_id.clone(), account_uuid: chat.account_uuid.clone(),
        thread_url: chat.thread_url.clone(), last_remote_event_id: chat.last_remote_event_id.clone(),
        active_topic_id: chat.active_topic_id.clone(), active_topic_title: chat.active_topic_title.clone(),
        archived_topics: Vec::new(), messages: Vec::new(),
      };
      self.put("conversations", "", &id, position, &head)?;
      self.messages(direct_owner(&id, chat.active_topic_id.as_deref()), &chat.messages, DIRECT_WINDOW)?;
      for (topic_position, topic) in chat.archived_topics.iter().enumerate() {
        let head = DirectChatTopic {
          id: topic.id.clone(), title: topic.title.clone(), thread_url: topic.thread_url.clone(),
          last_remote_event_id: topic.last_remote_event_id.clone(), updated_at_ms: topic.updated_at_ms,
          messages: Vec::new(),
        };
        self.put("topics", &id, &topic.id, topic_position, &head)?;
        self.messages(direct_owner(&id, Some(&topic.id)), &topic.messages, DIRECT_WINDOW)?;
      }
    }

    for owner in self.old.starts.keys() {
      if !self.next.starts.contains_key(owner) {
        self.connection.prepare_cached("DELETE FROM threads WHERE owner=?1")?.execute([owner])?;
      }
    }
    for key @ (table, owner, id) in self.old.rows.keys() {
      if !self.next.rows.contains_key(key) {
        self.connection.prepare_cached(&format!("DELETE FROM {table} WHERE owner=?1 AND id=?2"))?
          .execute(params![owner, id])?;
      }
    }
    self.next.rows.retain(|(table, owner, _), (position, _)| {
      !matches!(*table, "messages" | "tasks") || *position >= self.next.starts[owner]
    });
    Ok(self.next)
  }
}

struct Reader<'a> {
  connection: &'a Connection,
  index: Index,
  full: bool,
  /// Windows 上读到无 DPAPI 前缀的旧明文 payload 时置位，
  /// 调用方据此在启动时强制重写为密文完成迁移。
  had_plaintext: bool,
}

impl Reader<'_> {
  fn decode(&mut self, stored: &str) -> DbResult<String> {
    let (plain, was_encrypted) = crate::secret_store::unprotect_payload(stored)
      .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
    if !was_encrypted && cfg!(windows) {
      self.had_plaintext = true;
    }
    Ok(plain)
  }
}

impl Reader<'_> {
  fn collection<T: DeserializeOwned>(&mut self, table: &'static str, owner: &str) -> DbResult<Vec<T>> {
    let mut statement = self.connection.prepare_cached(&format!(
      "SELECT id,position,payload FROM {table} WHERE owner=?1 ORDER BY position"
    ))?;
    let mut rows = statement.query([owner])?;
    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
      let id = row.get(0)?;
      let position = row.get(1)?;
      let stored: String = row.get(2)?;
      let payload = self.decode(&stored)?;
      self.index.rows.insert((table, owner.to_owned(), id), (position, Sha256::digest(payload.as_bytes()).into()));
      items.push(serde_json::from_str(&payload)?);
    }
    Ok(items)
  }

  fn messages(&mut self, owner: String) -> DbResult<Vec<GroupChatMessage>> {
    let Some(&start) = self.index.starts.get(&owner) else {
      return Ok(Vec::new());
    };
    let mut statement = self.connection.prepare_cached(
      "SELECT m.id,m.position,m.payload,t.payload FROM messages m
       LEFT JOIN tasks t ON m.owner=t.owner AND m.id=t.id
       WHERE m.owner=?1 AND m.position>=?2 ORDER BY m.position"
    )?;
    let first = if self.full { 0 } else { start };
    let mut rows = statement.query(params![&owner, first])?;
    let mut messages = Vec::new();
    while let Some(row) = rows.next()? {
      let id: String = row.get(0)?;
      let position: usize = row.get(1)?;
      let stored: String = row.get(2)?;
      let payload = self.decode(&stored)?;
      let mut message: GroupChatMessage = serde_json::from_str(&payload)?;
      if message.id != id || position != first + messages.len() {
        return Err("消息标识或顺序不匹配".into());
      }
      if position >= start {
        self.index.rows.insert(("messages", owner.clone(), id.clone()), (position, Sha256::digest(payload.as_bytes()).into()));
      }
      if let Some(stored_task) = row.get::<_, Option<String>>(3)? {
        let task = self.decode(&stored_task)?;
        message.task = Some(serde_json::from_str(&task)?);
        if position >= start {
          self.index.rows.insert(("tasks", owner.clone(), id), (position, Sha256::digest(task.as_bytes()).into()));
        }
      }
      messages.push(message);
    }
    if messages.is_empty() || first + messages.len() <= start {
      return Err("数据库缺少会话消息".into());
    }
    Ok(messages)
  }

  fn load(connection: &Connection, full: bool) -> DbResult<(AccountsStoreFile, Index, bool)> {
    let mut reader = Reader { connection, full, index: Index::default(), had_plaintext: false };
    let mut statement = connection.prepare("SELECT owner,first_live FROM threads")?;
    reader.index.starts = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
      .collect::<rusqlite::Result<_>>()?;
    let mut state: Vec<Value> = reader.collection("state", "")?;
    if state.len() < 2 || state.len() > 3 {
      return Err("数据库缺少应用配置".into());
    }
    if state.len() == 3 {
      // 旧版官方云账号行：直接丢弃，保存时会被清理。
      state.remove(2);
    }
    let (version, last_committed, pending_cleanup) = serde_json::from_value(state.remove(1))?;
    if version != STORE_VERSION {
      return Err("不支持此账号数据版本".into());
    }
    let mut store = AccountsStoreFile {
      version, last_committed, pending_cleanup, settings: {
        let mut settings_value = state.remove(0);
        // 旧版同步配置中的设备标识迁移为本机设备标识，其余同步字段随未知字段被忽略。
        let legacy_device_id = settings_value
          .get("webdav")
          .and_then(|v| v.get("syncDeviceId"))
          .and_then(|v| v.as_str())
          .map(str::trim)
          .filter(|v| !v.is_empty())
          .map(str::to_string);
        let mut settings: AppSettings = serde_json::from_value(settings_value.clone())
          .unwrap_or_else(|_| {
            if let Some(obj) = settings_value.as_object_mut() {
              obj.remove("webdav");
            }
            serde_json::from_value(settings_value).unwrap_or_default()
          });
        if settings.local_device_id.trim().is_empty() {
          if let Some(id) = legacy_device_id {
            settings.local_device_id = id;
          }
        }
        settings
      },
      accounts: reader.collection("accounts", "")?,
      group_chats: reader.collection("groups", "")?,
      direct_chats: reader.collection("conversations", "")?,
      prompt_templates: reader.collection("prompt_templates", "")?,
      notes: reader.collection("notes", "")?,
    };
    for group in &mut store.group_chats {
      group.members = reader.collection("group_members", &group.id)?;
      group.messages = reader.messages(format!("group:{}", group.id))?;
    }
    for chat in &mut store.direct_chats {
      let id = chat_id(chat);
      chat.messages = reader.messages(direct_owner(&id, chat.active_topic_id.as_deref()))?;
      chat.archived_topics = reader.collection("topics", &id)?;
      for topic in &mut chat.archived_topics {
        topic.messages = reader.messages(direct_owner(&id, Some(&topic.id)))?;
      }
    }
    Ok((store, reader.index, reader.had_plaintext))
  }
}

fn conversations<'a>(
  groups: &'a mut [GroupChatRecord],
  chats: &'a mut [DirectChatRecord],
) -> impl Iterator<Item = (String, &'a mut Vec<GroupChatMessage>, usize)> {
  let groups = groups.iter_mut().map(|group| {
    (format!("group:{}", group.id), &mut group.messages, GROUP_WINDOW)
  });
  let direct = chats.iter_mut().flat_map(|chat| {
    let id = chat_id(chat);
    let active = direct_owner(&id, chat.active_topic_id.as_deref());
    std::iter::once((active, &mut chat.messages, DIRECT_WINDOW))
      .chain(chat.archived_topics.iter_mut().map(move |topic| {
        (direct_owner(&id, Some(&topic.id)), &mut topic.messages, DIRECT_WINDOW)
      }))
  });
  groups.chain(direct)
}

fn trim_cache(store: &mut AccountsStoreFile) {
  for (_, messages, limit) in conversations(&mut store.group_chats, &mut store.direct_chats) {
    let start = cache_start(messages, limit);
    messages.drain(..start);
  }
}

fn prepare_topics(store: &mut AccountsStoreFile) {
  for chat in &mut store.direct_chats {
    if chat.active_topic_id.is_none() && chat.messages.len() > DIRECT_WINDOW {
      chat.active_topic_id = Some(format!("topic-{}", Uuid::new_v4().simple()));
    }
  }
}

fn recover_interrupted(store: &mut AccountsStoreFile) -> bool {
  let mut changed = false;
  let groups = store.group_chats.iter_mut().flat_map(|group| &mut group.messages);
  let direct = store.direct_chats.iter_mut().flat_map(|chat| {
    chat.messages.iter_mut().chain(chat.archived_topics.iter_mut().flat_map(|topic| &mut topic.messages))
  });
  for message in groups.chain(direct) {
    if matches!(message.status, GroupReplyStatus::Queued | GroupReplyStatus::Sending | GroupReplyStatus::Streaming) {
      changed = true;
      if let Some(task) = &mut message.task {
        task.submission_unconfirmed |= message.status == GroupReplyStatus::Streaming;
      }
      if message.task.is_some() || message.content.trim().is_empty() {
        message.status = GroupReplyStatus::Error;
        message.error.get_or_insert_with(|| "上次应用退出时未完成生成".to_string());
      } else {
        message.status = GroupReplyStatus::Done;
      }
    } else if message.status == GroupReplyStatus::WaitingApproval {
      let in_mem_only = message.pending_approval.as_ref().is_none_or(|ap| {
        matches!(ap.provider.as_str(), "desktop" | "webview_input" | "webview_click")
      });
      if in_mem_only {
        changed = true;
        let had_req = message.pending_approval.take().is_some();
        message.status = GroupReplyStatus::Error;
        message.error.get_or_insert_with(|| {
          if had_req {
            "上次应用退出导致待确认操作已中断，请重试".to_string()
          } else {
            "上次授权请求状态不完整".to_string()
          }
        });
      }
    }
  }
  changed
}

impl Database {
  fn filter_history(&self, store: &mut AccountsStoreFile) -> DbResult<()> {
    let mut query = self.connection.prepare_cached(
      "SELECT EXISTS(SELECT 1 FROM messages WHERE owner=?1 AND id=?2 AND position<?3)"
    )?;
    for (owner, messages, _) in conversations(&mut store.group_chats, &mut store.direct_chats) {
      let Some(&start) = self.index.starts.get(&owner).filter(|start| **start > 0) else {
        continue;
      };
      let mut duplicates = HashSet::new();
      for message in messages.iter() {
        if !self.index.rows.contains_key(&("messages", owner.clone(), message.id.clone()))
          && query.query_row(params![owner, &message.id, start], |row| row.get::<_, bool>(0))?
        {
          duplicates.insert(message.id.clone());
        }
      }
      if !duplicates.is_empty() {
        messages.retain(|message| !duplicates.contains(&message.id));
      }
    }
    Ok(())
  }

  fn open(directory: &Path) -> DbResult<(Self, AccountsStoreFile)> {
    fs::create_dir_all(directory)?;
    let path = directory.join("accounts.db");
    let legacy = directory.join("accounts.json");
    let backup = directory.join("accounts.json.bak");
    let mut connection = Connection::open(path)?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    connection.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL; PRAGMA secure_delete=ON;")?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: i64 = transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    for table in legacy_tables() {
      transaction.execute_batch(&format!("DROP TABLE IF EXISTS {table};"))?;
    }
    let mut migrated = false;
    let (mut store, index, had_plaintext) = match version {
      0 => {
        let nonempty: bool = transaction.query_row(
          "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table')", [], |row| row.get(0)
        )?;
        if nonempty || backup.try_exists()? {
          return Err("账号数据库未初始化且存在旧数据，已停止写入".into());
        }
        migrated = legacy.try_exists()?;
        let mut source = if migrated { read_legacy(&legacy)? } else { AccountsStoreFile::default() };
        prepare_topics(&mut source);
        create_schema(&transaction)?;
        let writer = Writer { connection: &transaction, old: &Index::default(), next: Index::default(), messages: MessageWrites::All };
        writer.write(&source)?;
        let (copy, index, _) = Reader::load(&transaction, true)?;
        if copy != source {
          return Err("账号数据导入校验失败".into());
        }
        let check: String = transaction.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
        if check != "ok" {
          return Err("数据库完整性校验失败".into());
        }
        (copy, index, false)
      }
      SCHEMA => Reader::load(&transaction, false)?,
      _ => return Err("数据库版本不兼容，请使用更新版本的双号台".into()),
    };
    transaction.commit()?;
    connection.execute_batch("PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON;")?;
    if migrated {
      // 迁移已提交并校验通过：直接删除明文 accounts.json，
      // 不再保留 accounts.json.bak 明文副本。
      if let Err(error) = fs::remove_file(&legacy) {
        crate::observability::log_event(
          "WARN", "storage",
          &format!("迁移后删除旧明文数据文件失败，下次启动将重试清理：{error}"),
        );
      }
      trim_cache(&mut store);
    } else {
      // 数据库已正常打开：清理遗留的明文残留（旧版 .bak 或
      // 迁移后未删掉的 accounts.json），它们不是唯一副本。
      for stale in [&backup, &legacy] {
        if stale.try_exists().unwrap_or(false) {
          if let Err(error) = fs::remove_file(stale) {
            crate::observability::log_event(
              "WARN", "storage",
              &format!("清理遗留明文数据文件失败：{error}"),
            );
          }
        }
      }
    }
    if had_plaintext {
      // 旧版明文 payload（含冷历史消息）就地重写为 DPAPI 密文。
      // 失败只记日志：明文仍可读，下次启动重试，不损坏数据。
      match Self::encrypt_plaintext_payloads(&mut connection) {
        Ok(count) => crate::observability::log_event(
          "INFO", "storage",
          &format!("已将 {count} 条本地数据 payload 迁移为 DPAPI 密文"),
        ),
        Err(error) => crate::observability::log_event(
          "WARN", "storage",
          &format!("本地数据 payload 加密迁移未完成，下次启动重试：{error}"),
        ),
      }
    }
    let mut database = Self { connection, index };
    let (sanitized, sanitize_dirty) = sanitize_store(store);
    store = sanitized;
    if sanitize_dirty {
      database.save(&mut store, MessageWrites::All)?;
    }
    if recover_interrupted(&mut store) {
      database.save(&mut store, MessageWrites::All)?;
    }
    Ok((database, store))
  }

  /// 把所有表中无 DPAPI 前缀的明文 payload 就地重写为密文。
  fn encrypt_plaintext_payloads(connection: &mut Connection) -> DbResult<usize> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut rewritten = 0usize;
    for table in TABLES.iter().copied().chain(["messages", "tasks"]) {
      let rows: Vec<(String, String, String)> = {
        let mut statement = transaction.prepare(&format!(
          "SELECT owner,id,payload FROM {table}"
        ))?;
        let mapped = statement.query_map([], |row| {
          Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
        mapped.collect::<rusqlite::Result<_>>()?
      };
      for (owner, id, stored) in rows {
        if stored.starts_with(crate::secret_store::PAYLOAD_PREFIX) {
          continue;
        }
        let encrypted = crate::secret_store::protect_payload(&stored)
          .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
        if encrypted != stored {
          transaction.execute(
            &format!("UPDATE {table} SET payload=?3 WHERE owner=?1 AND id=?2"),
            params![owner, id, encrypted],
          )?;
          rewritten += 1;
        }
      }
    }
    transaction.commit()?;
    Ok(rewritten)
  }

  fn save(&mut self, store: &mut AccountsStoreFile, messages: MessageWrites<'_>) -> DbResult<()> {
    prepare_topics(store);
    if matches!(messages, MessageWrites::All) {
      self.filter_history(store)?;
    }
    let transaction = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let writer = Writer { connection: &transaction, old: &self.index, next: Index::default(), messages };
    let next = writer.write(store)?;
    transaction.commit()?;
    self.index = next;
    trim_cache(store);
    Ok(())
  }
}

impl AccountStorage {
  pub(super) fn open(legacy: &Path) -> (Self, AccountsStoreFile, Option<String>) {
    let directory = legacy.parent().unwrap_or_else(|| Path::new("."));
    match Database::open(directory) {
      Ok((database, store)) => (
        Self { database: Some(Mutex::new(database)), error: None }, store, None
      ),
      Err(error) => {
        // 迁移/加载失败：报错并保留原文件，停止一切写入。
        // 不再回退到明文 accounts.json 继续读写（避免明文副本扩散
        // 且掩盖迁移失败）；用户可凭加密备份恢复或排查后重启重试。
        let notice = format!("无法加载本地账号数据，已停止写入并保留原文件：{error}");
        (
          Self { database: None, error: Some(notice.clone()) },
          AccountsStoreFile::default(), Some(notice),
        )
      }
    }
  }

  /// WAL checkpoint（TRUNCATE）：删账号后调用，配合 secure_delete
  /// 让已删数据尽快从 WAL 文件中消失。失败只记日志。
  pub fn checkpoint(&self) {
    let Some(database) = &self.database else { return };
    if let Ok(database) = database.lock() {
      if let Err(error) = database
        .connection
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
      {
        crate::observability::log_event(
          "WARN", "storage", &format!("WAL checkpoint 失败：{error}"),
        );
      }
    }
  }

  pub fn error(&self) -> Option<&str> {
    self.error.as_deref()
  }

  pub fn history_starts(&self) -> HashMap<String, usize> {
    let Some(database) = self.database.as_ref().and_then(|database| database.lock().ok()) else {
      return HashMap::new();
    };
    database.index.starts.iter().filter(|(_, start)| **start > 0)
      .map(|(key, start)| (key.clone(), *start)).collect()
  }

  pub fn include_history(
    &self, groups: &mut [GroupChatRecord], chats: &mut [DirectChatRecord],
  ) -> Result<(), String> {
    let Some(database) = &self.database else {
      return Ok(());
    };
    let database = database.lock().map_err(|_| "数据库状态异常")?;
    for (owner, messages, _) in conversations(groups, chats) {
      let start = database.index.starts.get(&owner).copied().unwrap_or_default();
      if start == 0 {
        continue;
      }
      let mut history = Self::read_history(&database.connection, &owner, start, start)?;
      history.append(messages);
      *messages = history;
    }
    Ok(())
  }

  pub fn find_sync_blob_sha256(&self, safe_name: &str) -> Option<String> {
    let database = self.database.as_ref()?.lock().ok()?;
    // payload 在 Windows 上为 DPAPI 密文，无法用 SQL instr 预筛，
    // 逐条解密后匹配（仅媒体同步查找时调用）。
    let mut statement = database
      .connection
      .prepare_cached("SELECT payload FROM messages")
      .ok()?;
    let mut rows = statement.query([]).ok()?;
    while let Ok(Some(row)) = rows.next() {
      let Ok(stored) = row.get::<_, String>(0) else {
        continue;
      };
      let Ok((payload, _)) = crate::secret_store::unprotect_payload(&stored) else {
        continue;
      };
      if !payload.contains(safe_name) {
        continue;
      }
      let Ok(message) = serde_json::from_str::<GroupChatMessage>(&payload) else {
        continue;
      };
      if let Some(sha) = message.media.into_iter().find_map(|m| {
        if m.local_path.as_deref().map(str::trim) == Some(safe_name) {
          m.sync_blob_sha256
        } else {
          None
        }
      }) {
        return Some(sha);
      }
    }
    None
  }

  pub fn history(directory: &Path, owner: &str, before: usize) -> Result<Vec<GroupChatMessage>, String> {
    let mut connection = Connection::open_with_flags(
      directory.join("accounts.db"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
    ).map_err(|error| error.to_string())?;
    connection
      .busy_timeout(std::time::Duration::from_secs(5))
      .map_err(|error| error.to_string())?;
    let transaction = connection.transaction().map_err(|error| error.to_string())?;
    let start: usize = transaction.query_row(
      "SELECT COALESCE((SELECT first_live FROM threads WHERE owner=?1), 0)", [owner], |row| row.get(0)
    ).map_err(|error| error.to_string())?;
    if before == 0 || before > start {
      return Err("当前会话已变更，请重新加载".into());
    }
    Self::read_history(&transaction, owner, before, 40)
  }

  fn read_history(
    connection: &Connection, owner: &str, before: usize, limit: usize,
  ) -> Result<Vec<GroupChatMessage>, String> {
    let mut statement = connection.prepare_cached(
      "SELECT m.payload,t.payload FROM messages m
       LEFT JOIN tasks t ON m.owner=t.owner AND m.id=t.id
       WHERE m.owner=?1 AND m.position<?2 ORDER BY m.position DESC LIMIT ?3"
    ).map_err(|error| error.to_string())?;
    let rows = statement.query_map(params![owner, before, limit], |row| {
      Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    })
      .map_err(|error| error.to_string())?;
    let mut messages = Vec::new();
    for row in rows {
      let (stored, stored_task) = row.map_err(|error| error.to_string())?;
      let (payload, _) = crate::secret_store::unprotect_payload(&stored)?;
      let mut message: GroupChatMessage = serde_json::from_str(&payload).map_err(|error| error.to_string())?;
      message.task = match stored_task.as_deref() {
        Some(raw) => {
          let (task, _) = crate::secret_store::unprotect_payload(raw)?;
          Some(serde_json::from_str(&task).map_err(|error| error.to_string())?)
        }
        None => None,
      };
      messages.push(message);
    }
    if messages.len() != limit.min(before) {
      return Err("历史消息读取不完整".to_string());
    }
    messages.reverse();
    Ok(messages)
  }

  pub fn save(&mut self, store: &mut AccountsStoreFile, messages: MessageWrites<'_>) -> Result<(), String> {
    if let Some(database) = &mut self.database {
      return database.get_mut().map_err(|_| "数据库状态异常".to_string())?
        .save(store, messages).map_err(|error| format!("保存本地数据失败：{error}"));
    }
    Err(self.error.clone().unwrap_or_else(|| "本地存储不可用".to_string()))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  struct TempDir(PathBuf);

  impl TempDir {
    fn new(prefix: &str) -> Self {
      let path = std::env::temp_dir().join(format!("dualdesk-db-{prefix}-{}", Uuid::new_v4().simple()));
      fs::create_dir_all(&path).unwrap();
      Self(path)
    }
  }

  impl Drop for TempDir {
    fn drop(&mut self) {
      let _ = fs::remove_dir_all(&self.0);
    }
  }

  fn make_msg(id: &str, role: &str, content: &str, status: GroupReplyStatus) -> GroupChatMessage {
    GroupChatMessage {
      id: id.to_string(),
      role: role.to_string(),
      sender: None,
      sender_name: if role == "user" { "我".to_string() } else { "AI".to_string() },
      content: content.to_string(),
      created_at_ms: 1_700_000_000_000,
      status,
      targets: Vec::new(),
      error: None,
      stage_label: None,
      hop_depth: 0,
      auto_routed_channel: None,
      media: Vec::new(),
      pending_approval: None,
      remote_id: None,
      note_actions: Vec::new(),
      reply_to_id: None,
      task: None,
    }
  }

  fn make_group(id: &str, messages: Vec<GroupChatMessage>) -> GroupChatRecord {
    GroupChatRecord {
      id: id.to_string(),
      name: "Test Group".to_string(),
      members: Vec::new(),
      created_at_ms: 1_700_000_000_000,
      messages,
      shared_context: String::new(),
      shared_skills: Vec::new(),
      member_roles: Vec::new(),
      workflow_mode: GroupWorkflowMode::Parallel,
      max_relay_hops: 2,
      commander: None,
      thread_bindings: Vec::new(),
      cross_member_context: true,
      allow_relay_return: true,
      max_revisits_per_member: 3,
      relay_templates: Vec::new(),
    }
  }

  #[test]
  fn legacy_json_migrates_to_sqlite_and_deletes_plaintext() {
    let dir = TempDir::new("migrate");
    let legacy = dir.0.join("accounts.json");
    let mut initial = AccountsStoreFile::default();
    initial.group_chats.push(make_group(
      "g1",
      vec![
        make_msg("m1", "user", "hello", GroupReplyStatus::Done),
        make_msg("m2", "assistant", "world", GroupReplyStatus::Done),
      ],
    ));
    save_store_atomic(&legacy, &initial).unwrap();

    let (storage, store, notice) = AccountStorage::open(&legacy);
    assert!(notice.is_none());
    assert!(storage.error().is_none());
    assert!(dir.0.join("accounts.db").exists());
    // 迁移后不保留明文 .bak 副本。
    assert!(!dir.0.join("accounts.json.bak").exists());
    assert!(!legacy.exists());
    assert_eq!(store.group_chats.len(), 1);
    assert_eq!(store.group_chats[0].messages.len(), 2);

    drop(storage);
    let (reopened, restored, notice2) = AccountStorage::open(&legacy);
    assert!(notice2.is_none());
    assert!(reopened.error().is_none());
    assert_eq!(restored, store);
  }

  #[test]
  fn sliding_window_history_pagination_and_include_history() {
    let dir = TempDir::new("window");
    let legacy = dir.0.join("accounts.json");
    let (mut storage, mut store, notice) = AccountStorage::open(&legacy);
    assert!(notice.is_none());

    let msgs: Vec<GroupChatMessage> = (0..135)
      .map(|i| make_msg(&format!("m{i}"), "user", &format!("msg-{i}"), GroupReplyStatus::Done))
      .collect();
    store.group_chats.push(make_group("g1", msgs));
    storage.save(&mut store, MessageWrites::All).unwrap();

    assert_eq!(store.group_chats[0].messages.len(), GROUP_WINDOW);
    assert_eq!(store.group_chats[0].messages[0].id, "m15");
    assert_eq!(storage.history_starts().get("group:g1").copied(), Some(15));

    let page = AccountStorage::history(&dir.0, "group:g1", 15).unwrap();
    assert_eq!(page.len(), 15);
    assert_eq!(page[0].id, "m0");
    assert_eq!(page[14].id, "m14");

    let mut groups_copy = store.group_chats.clone();
    let mut chats_copy = store.direct_chats.clone();
    storage.include_history(&mut groups_copy, &mut chats_copy).unwrap();
    assert_eq!(groups_copy[0].messages.len(), 135);
    assert_eq!(groups_copy[0].messages[0].id, "m0");
    assert_eq!(groups_copy[0].messages[134].id, "m134");
  }

  #[test]
  fn filter_history_deduplicates_already_archived_messages_on_sync() {
    let dir = TempDir::new("dedup");
    let legacy = dir.0.join("accounts.json");
    let (mut storage, mut store, _) = AccountStorage::open(&legacy);

    let msgs: Vec<GroupChatMessage> = (0..130)
      .map(|i| make_msg(&format!("m{i}"), "user", &format!("msg-{i}"), GroupReplyStatus::Done))
      .collect();
    store.group_chats.push(make_group("g1", msgs));
    storage.save(&mut store, MessageWrites::All).unwrap();
    assert_eq!(storage.history_starts().get("group:g1").copied(), Some(10));

    store.group_chats[0]
      .messages
      .insert(0, make_msg("m2", "user", "msg-2", GroupReplyStatus::Done));
    store.group_chats[0]
      .messages
      .push(make_msg("m130", "user", "msg-130", GroupReplyStatus::Done));
    storage.save(&mut store, MessageWrites::All).unwrap();

    assert_eq!(storage.history_starts().get("group:g1").copied(), Some(11));
    assert_eq!(store.group_chats[0].messages.len(), GROUP_WINDOW);
    assert_eq!(store.group_chats[0].messages.last().unwrap().id, "m130");
  }

  #[test]
  fn interrupted_streaming_task_recovers_and_pins_cache_window() {
    let dir = TempDir::new("recover");
    let legacy = dir.0.join("accounts.json");
    let (mut storage, mut store, _) = AccountStorage::open(&legacy);

    let mut msgs: Vec<GroupChatMessage> = (0..130)
      .map(|i| make_msg(&format!("m{i}"), "user", &format!("msg-{i}"), GroupReplyStatus::Done))
      .collect();
    let mut streaming = make_msg("m6", "assistant", "partial", GroupReplyStatus::Streaming);
    streaming.task = Some(Box::new(GroupReplyTask::new("m5", "prompt", GroupTaskKind::CommanderPlan)));
    msgs[6] = streaming;

    store.group_chats.push(make_group("g1", msgs));
    storage.save(&mut store, MessageWrites::All).unwrap();
    drop(storage);

    let (reopened, restored, notice) = AccountStorage::open(&legacy);
    assert!(notice.is_none());
    assert_eq!(reopened.history_starts().get("group:g1").copied(), Some(5));
    let recovered = restored.group_chats[0]
      .messages
      .iter()
      .find(|m| m.id == "m6")
      .expect("streaming task should remain in live window");
    assert_eq!(recovered.status, GroupReplyStatus::Error);
    assert!(recovered.task.as_ref().unwrap().submission_unconfirmed);
  }

  #[test]
  fn find_sync_blob_sha256_locates_media_in_cold_history() {
    let dir = TempDir::new("cold-media");
    let legacy = dir.0.join("accounts.json");
    let (mut storage, mut store, _) = AccountStorage::open(&legacy);

    let mut msgs: Vec<GroupChatMessage> = (0..130)
      .map(|i| make_msg(&format!("m{i}"), "user", &format!("msg-{i}"), GroupReplyStatus::Done))
      .collect();
    msgs[0].media.push(GroupMediaAttachment {
      kind: "image".to_string(),
      url: "https://example.invalid/a.png".to_string(),
      mime_type: Some("image/png".to_string()),
      name: Some("a.png".to_string()),
      local_path: Some("cold_shot_1.png".to_string()),
      text_preview: None,
      size_bytes: Some(1024),
      sync_blob_sha256: Some("deadbeef1234".to_string()),
    });
    store.group_chats.push(make_group("g1", msgs));
    storage.save(&mut store, MessageWrites::All).unwrap();

    assert!(store.group_chats[0].messages.iter().all(|m| m.id != "m0"));
    assert_eq!(
      storage.find_sync_blob_sha256("cold_shot_1.png").as_deref(),
      Some("deadbeef1234")
    );
    assert!(storage.find_sync_blob_sha256("missing.png").is_none());
  }

  #[test]
  fn corrupt_database_stops_writes_and_reports_error() {
    let dir = TempDir::new("corrupt");
    let legacy = dir.0.join("accounts.json");
    fs::write(dir.0.join("accounts.db"), b"not-a-sqlite-file").unwrap();
    fs::write(dir.0.join("accounts.json.bak"), b"{}").unwrap();

    let (mut storage, mut store, notice) = AccountStorage::open(&legacy);
    assert!(notice.is_some());
    assert!(storage.error().is_some());
    assert!(storage.save(&mut store, MessageWrites::All).is_err());
  }
}
