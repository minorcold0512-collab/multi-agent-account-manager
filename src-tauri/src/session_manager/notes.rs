use super::*;
impl SessionManager {
  pub async fn upsert_note(
    &self,
    app: &AppHandle,
    raw_id: Option<&str>,
    raw_title: &str,
    raw_content: &str,
    raw_tags: Vec<String>,
    pinned: bool,
    raw_source_label: Option<&str>,
  ) -> Result<ManagerSnapshot, String> {
    let trimmed_title: String = raw_title.trim().chars().take(120).collect();
    let content: String = raw_content.trim_end().chars().take(50_000).collect();
    if trimmed_title.is_empty() && content.trim().is_empty() {
      return Err("笔记标题和正文不能同时为空".to_string());
    }
    let title = if trimmed_title.is_empty() {
      content
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.trim_start_matches(['#', '-', '*', ' ']).chars().take(36).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "未命名笔记".to_string())
    } else {
      trimmed_title
    };

    let mut tags: Vec<String> = Vec::new();
    for raw_tag in raw_tags {
      let clean: String = raw_tag.trim().chars().take(24).collect();
      if !clean.is_empty() && !tags.iter().any(|t| t.eq_ignore_ascii_case(&clean)) {
        tags.push(clean);
        if tags.len() >= 10 {
          break;
        }
      }
    }
    let source_label = raw_source_label
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(|s| s.chars().take(80).collect::<String>());
    let clean_id = raw_id.map(str::trim).filter(|s| !s.is_empty());
    let now = now_ms();

    let snap = {
      let mut locked = self.inner.lock().await;
      if let Some(id_val) = clean_id {
        if let Some(existing) = locked.store.notes.iter_mut().find(|n| n.id == id_val) {
          existing.title = title.clone();
          existing.content = content;
          existing.tags = tags;
          existing.pinned = pinned;
          if source_label.is_some() {
            existing.source_label = source_label;
          }
          existing.updated_at_ms = now;
        } else {
          locked.store.notes.push(NoteRecord {
            id: id_val.to_string(),
            title: title.clone(),
            content,
            tags,
            pinned,
            source_label,
            created_at_ms: now,
            updated_at_ms: now,
          });
        }
      } else {
        locked.store.notes.push(NoteRecord {
          id: Uuid::new_v4().hyphenated().to_string(),
          title: title.clone(),
          content,
          tags,
          pinned,
          source_label,
          created_at_ms: now,
          updated_at_ms: now,
        });
      }
      locked.store.notes.sort_by(|a, b| {
        b.pinned
          .cmp(&a.pinned)
          .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
      });
      if locked.store.notes.len() > 500 {
        locked.store.notes.truncate(500);
      }
      locked.persist_metadata()?;
      let saved_note = locked
        .store
        .notes
        .iter()
        .find(|n| n.title == title && n.updated_at_ms == now)
        .cloned();
      if let Some(note) = saved_note {
        let note_id = note.id.clone();
      }
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }

  pub async fn delete_note(
    &self,
    app: &AppHandle,
    note_id: &str,
  ) -> Result<ManagerSnapshot, String> {
    let clean_id = note_id.trim();
    let snap = {
      let mut locked = self.inner.lock().await;
      let before = locked.store.notes.len();
      locked.store.notes.retain(|n| n.id != clean_id);
      if locked.store.notes.len() != before {
        locked.persist_metadata()?;
      }
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }

  pub async fn export_note_markdown(
    &self,
    app: &AppHandle,
    note_id: &str,
  ) -> Result<ExportChatMarkdownResponse, String> {
    let note = {
      let locked = self.inner.lock().await;
      locked
        .store
        .notes
        .iter()
        .find(|n| n.id == note_id.trim())
        .cloned()
        .ok_or_else(|| "未找到对应的笔记".to_string())?
    };
    let mut md = format!("# {}\n\n", note.title);
    if !note.tags.is_empty() {
      md.push_str(&format!("Tags: {}\n\n", note.tags.join(", ")));
    }
    if let Some(ref src) = note.source_label {
      md.push_str(&format!("Source: {src}\n\n"));
    }
    md.push_str(&note.content);
    let raw_name = if note.title.trim().is_empty() {
      "note.md".to_string()
    } else {
      format!("{}.md", note.title.trim())
    };
    self.export_chat_markdown(app, &raw_name, &md).await
  }

  pub(super) fn sort_notes_vec(notes: &mut Vec<NoteRecord>) {
    notes.sort_by(|a, b| {
      b.pinned
        .cmp(&a.pinned)
        .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
    });
    if notes.len() > 500 {
      notes.truncate(500);
    }
  }

  pub async fn set_ai_note_access(
    &self,
    app: &AppHandle,
    enabled: bool,
  ) -> Result<ManagerSnapshot, String> {
    let snap = {
      let mut locked = self.inner.lock().await;
      if locked.store.settings.ai_note_access_enabled != enabled {
        locked.store.settings.ai_note_access_enabled = enabled;
        locked.persist_metadata()?;
      }
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }

  pub(super) fn find_message_mut_locked<'a>(
    store: &'a mut AccountsStoreFile,
    scope: &str,
    target_id: &str,
    msg_id: &str,
  ) -> Option<&'a mut GroupChatMessage> {
    match scope.trim() {
      "group" => store
        .group_chats
        .iter_mut()
        .find(|g| g.id == target_id.trim())
        .and_then(|g| g.messages.iter_mut().find(|m| m.id == msg_id)),
      "direct" => {
        let (raw_pid, raw_uuid) = target_id.trim().split_once(':')?;
        let pid = ProviderId::parse(raw_pid)?;
        let uuid = normalize_uuid(raw_uuid)?;
        let chat = store.direct_chats.iter_mut().find(|c| {
          c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &pid && c.account_uuid == uuid
        })?;
        if let Some(pos) = chat.messages.iter().position(|m| m.id == msg_id) {
          return Some(&mut chat.messages[pos]);
        }
        for topic in &mut chat.archived_topics {
          if let Some(pos) = topic.messages.iter().position(|m| m.id == msg_id) {
            return Some(&mut topic.messages[pos]);
          }
        }
        None
      }
      _ => None,
    }
  }

  pub(crate) fn apply_parsed_note_actions_locked(
    store: &mut AccountsStoreFile,
    parsed: Vec<note_agent::ParsedNoteAction>,
    source_label: &str,
    allow_read_followup: bool,
  ) -> (Vec<AiNoteActionRecord>, Vec<(String, String, String)>, bool) {
    let now = now_ms();
    let clean_source = source_label
      .trim()
      .chars()
      .take(80)
      .collect::<String>();
    let source_opt = if clean_source.is_empty() {
      None
    } else {
      Some(clean_source)
    };

    let mut records = Vec::new();
    let mut read_payloads = Vec::new();
    let mut store_mutated = false;

    for act in parsed {
      let action_id = Uuid::new_v4().hyphenated().to_string();
      match act.kind {
        AiNoteActionKind::Create => {
          let raw_content = act
            .content
            .unwrap_or_default()
            .trim_end()
            .chars()
            .take(50_000)
            .collect::<String>();
          let raw_title = act
            .title
            .unwrap_or_default()
            .trim()
            .chars()
            .take(120)
            .collect::<String>();
          if raw_title.is_empty() && raw_content.trim().is_empty() {
            records.push(AiNoteActionRecord {
              id: action_id,
              kind: AiNoteActionKind::Create,
              status: AiNoteActionStatus::Error,
              note_id: None,
              title: "新建笔记".to_string(),
              content: String::new(),
              tags: Vec::new(),
              pinned: act.pinned,
              previous_note: None,
              summary: None,
              error: Some("笔记标题与正文同时为空".to_string()),
            });
            continue;
          }
          let title = if raw_title.is_empty() {
            raw_content
              .lines()
              .map(str::trim)
              .find(|l| !l.is_empty())
              .map(|l| l.trim_start_matches(['#', '-', '*', ' ']).chars().take(36).collect::<String>())
              .filter(|s| !s.is_empty())
              .unwrap_or_else(|| "AI 新建笔记".to_string())
          } else {
            raw_title
          };
          let tags = act.tags.unwrap_or_default();
          let pinned = act.pinned.unwrap_or(false);
          let new_id = Uuid::new_v4().hyphenated().to_string();
          store.notes.push(NoteRecord {
            id: new_id.clone(),
            title: title.clone(),
            content: raw_content.clone(),
            tags: tags.clone(),
            pinned,
            source_label: source_opt.clone(),
            created_at_ms: now,
            updated_at_ms: now,
          });
          Self::sort_notes_vec(&mut store.notes);
          store_mutated = true;
          records.push(AiNoteActionRecord {
            id: action_id,
            kind: AiNoteActionKind::Create,
            status: AiNoteActionStatus::Executed,
            note_id: Some(new_id),
            title,
            content: raw_content,
            tags,
            pinned: Some(pinned),
            previous_note: None,
            summary: Some("已自动新建笔记".to_string()),
            error: None,
          });
        }
        AiNoteActionKind::Append => {
          let append_body = act
            .content
            .unwrap_or_default()
            .trim()
            .chars()
            .take(50_000)
            .collect::<String>();
          let target_id = note_agent::resolve_target_note(
            &store.notes,
            act.note_id.as_deref(),
            act.title.as_deref(),
          )
          .map(|n| n.id.clone());
          let Some(tid) = target_id else {
            records.push(AiNoteActionRecord {
              id: action_id,
              kind: AiNoteActionKind::Append,
              status: AiNoteActionStatus::Error,
              note_id: act.note_id,
              title: act.title.unwrap_or_else(|| "未知笔记".to_string()),
              content: append_body,
              tags: Vec::new(),
              pinned: None,
              previous_note: None,
              summary: None,
              error: Some("未找到可追加的目标笔记".to_string()),
            });
            continue;
          };
          if append_body.is_empty() {
            records.push(AiNoteActionRecord {
              id: action_id,
              kind: AiNoteActionKind::Append,
              status: AiNoteActionStatus::Error,
              note_id: Some(tid),
              title: act.title.unwrap_or_default(),
              content: String::new(),
              tags: Vec::new(),
              pinned: None,
              previous_note: None,
              summary: None,
              error: Some("追加内容不能为空".to_string()),
            });
            continue;
          }
          if let Some(existing) = store.notes.iter_mut().find(|n| n.id == tid) {
            let prev = existing.clone();
            if existing.content.trim().is_empty() {
              existing.content = append_body.clone();
            } else {
              let merged = format!("{}\n\n{}", existing.content.trim_end(), append_body);
              existing.content = merged.chars().take(50_000).collect();
            }
            existing.updated_at_ms = now;
            let note_title = existing.title.clone();
            Self::sort_notes_vec(&mut store.notes);
            store_mutated = true;
            records.push(AiNoteActionRecord {
              id: action_id,
              kind: AiNoteActionKind::Append,
              status: AiNoteActionStatus::Executed,
              note_id: Some(tid),
              title: note_title,
              content: append_body,
              tags: Vec::new(),
              pinned: None,
              previous_note: Some(prev),
              summary: Some("已自动追加内容".to_string()),
              error: None,
            });
          }
        }
        AiNoteActionKind::Replace => {
          let new_content = act
            .content
            .unwrap_or_default()
            .trim_end()
            .chars()
            .take(50_000)
            .collect::<String>();
          let target = note_agent::resolve_target_note(
            &store.notes,
            act.note_id.as_deref(),
            act.title.as_deref(),
          )
          .cloned();
          let Some(existing) = target else {
            records.push(AiNoteActionRecord {
              id: action_id,
              kind: AiNoteActionKind::Replace,
              status: AiNoteActionStatus::Error,
              note_id: act.note_id,
              title: act.title.unwrap_or_else(|| "未知笔记".to_string()),
              content: new_content,
              tags: act.tags.unwrap_or_default(),
              pinned: act.pinned,
              previous_note: None,
              summary: None,
              error: Some("未找到可改写的目标笔记".to_string()),
            });
            continue;
          };
          let new_title = act
            .title
            .map(|s| s.trim().chars().take(120).collect::<String>())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| existing.title.clone());
          let preview: String = new_content
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(70)
            .collect();
          records.push(AiNoteActionRecord {
            id: action_id,
            kind: AiNoteActionKind::Replace,
            status: AiNoteActionStatus::PendingApproval,
            note_id: Some(existing.id),
            title: new_title,
            content: new_content,
            tags: act.tags.unwrap_or_default(),
            pinned: act.pinned,
            previous_note: None,
            summary: Some(if preview.is_empty() {
              "请求改写整篇笔记内容（需确认）".to_string()
            } else {
              format!("请求改写：{preview}")
            }),
            error: None,
          });
        }
        AiNoteActionKind::Delete => {
          let target = note_agent::resolve_target_note(
            &store.notes,
            act.note_id.as_deref(),
            act.title.as_deref(),
          )
          .cloned();
          let Some(existing) = target else {
            records.push(AiNoteActionRecord {
              id: action_id,
              kind: AiNoteActionKind::Delete,
              status: AiNoteActionStatus::Error,
              note_id: act.note_id,
              title: act.title.unwrap_or_else(|| "未知笔记".to_string()),
              content: String::new(),
              tags: Vec::new(),
              pinned: None,
              previous_note: None,
              summary: None,
              error: Some("未找到待删除的目标笔记".to_string()),
            });
            continue;
          };
          records.push(AiNoteActionRecord {
            id: action_id,
            kind: AiNoteActionKind::Delete,
            status: AiNoteActionStatus::PendingApproval,
            note_id: Some(existing.id),
            title: existing.title,
            content: String::new(),
            tags: Vec::new(),
            pinned: None,
            previous_note: None,
            summary: Some("请求删除整篇笔记（需确认）".to_string()),
            error: None,
          });
        }
        AiNoteActionKind::Read => {
          let target = note_agent::resolve_target_note(
            &store.notes,
            act.note_id.as_deref(),
            act.title.as_deref(),
          )
          .cloned();
          let Some(existing) = target else {
            records.push(AiNoteActionRecord {
              id: action_id,
              kind: AiNoteActionKind::Read,
              status: AiNoteActionStatus::Error,
              note_id: act.note_id,
              title: act.title.unwrap_or_else(|| "未知笔记".to_string()),
              content: String::new(),
              tags: Vec::new(),
              pinned: None,
              previous_note: None,
              summary: None,
              error: Some("未找到可读取的目标笔记".to_string()),
            });
            continue;
          };
          if allow_read_followup
            && read_payloads.len() < 2
            && !read_payloads.iter().any(|(id, _, _)| id == &existing.id)
          {
            read_payloads.push((
              existing.id.clone(),
              existing.title.clone(),
              existing.content.chars().take(8000).collect(),
            ));
          }
          records.push(AiNoteActionRecord {
            id: action_id,
            kind: AiNoteActionKind::Read,
            status: AiNoteActionStatus::Executed,
            note_id: Some(existing.id),
            title: existing.title,
            content: String::new(),
            tags: Vec::new(),
            pinned: None,
            previous_note: None,
            summary: Some(if allow_read_followup {
              "已读取全文并自动回传给 AI 继续作答".to_string()
            } else {
              "已读取全文".to_string()
            }),
            error: None,
          });
        }
      }
    }

    (records, read_payloads, store_mutated)
  }

  pub(super) async fn process_ai_note_actions_for_direct(
    &self,
    app: &AppHandle,
    key: &AccountKey,
    msg_id: &str,
    raw_reply: &str,
    orig_user_msg: &str,
    allow_read_followup: bool,
  ) -> Option<String> {
    let parsed = note_agent::parse_note_actions(raw_reply);
    if parsed.is_empty() {
      return None;
    }

    let target_id = format!("{}:{}", key.provider_id.as_str(), key.uuid);
    let (snap_opt, followup_opt) = {
      let mut locked = self.inner.lock().await;
      if !locked.store.settings.ai_note_access_enabled {
        return None;
      }
      let source_label = locked
        .store
        .accounts
        .iter()
        .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
        .map(|a| format!("AI 单聊 · {}", a.alias))
        .unwrap_or_else(|| "AI 单聊".to_string());
      let (records, read_payloads, store_mutated) =
        Self::apply_parsed_note_actions_locked(&mut locked.store, parsed, &source_label, allow_read_followup);
      if records.is_empty() {
        return None;
      }
      if let Some(msg) = Self::find_message_mut_locked(&mut locked.store, "direct", &target_id, msg_id) {
        msg.note_actions = records;
      }
      locked.persist_or_notify(MessageWrites::Only(msg_id));
      if store_mutated {
      }
      let followup = if read_payloads.is_empty() {
        None
      } else {
        Some(note_agent::build_read_followup_prompt(orig_user_msg, &read_payloads))
      };
      (Some(Self::snapshot_from_locked(&locked)), followup)
    };

    if let Some(snap) = snap_opt {
      self.emit_snapshot(app, &snap);
    }
    followup_opt
  }

  pub(super) async fn process_ai_note_actions_for_group(
    &self,
    app: &AppHandle,
    group_id: &str,
    msg_id: &str,
    raw_reply: &str,
    orig_user_msg: &str,
    allow_read_followup: bool,
  ) -> Option<String> {
    let parsed = note_agent::parse_note_actions(raw_reply);
    if parsed.is_empty() {
      return None;
    }

    let (snap_opt, followup_opt) = {
      let mut locked = self.inner.lock().await;
      if !locked.store.settings.ai_note_access_enabled {
        return None;
      }
      let source_label = locked
        .store
        .group_chats
        .iter()
        .find(|g| g.id == group_id)
        .map(|g| format!("群聊 · {}", g.name))
        .unwrap_or_else(|| "AI 群聊".to_string());
      let (records, read_payloads, store_mutated) =
        Self::apply_parsed_note_actions_locked(&mut locked.store, parsed, &source_label, allow_read_followup);
      if records.is_empty() {
        return None;
      }
      if let Some(msg) = Self::find_message_mut_locked(&mut locked.store, "group", group_id, msg_id) {
        msg.note_actions = records;
      }
      locked.persist_or_notify(MessageWrites::Only(msg_id));
      if store_mutated {
      }
      let followup = if read_payloads.is_empty() {
        None
      } else {
        Some(note_agent::build_read_followup_prompt(orig_user_msg, &read_payloads))
      };
      (Some(Self::snapshot_from_locked(&locked)), followup)
    };

    if let Some(snap) = snap_opt {
      self.emit_snapshot(app, &snap);
    }
    followup_opt
  }

  #[allow(clippy::too_many_arguments)]
  pub(super) async fn handle_direct_reply_note_actions(
    self: &Arc<Self>,
    app: &AppHandle,
    key: &AccountKey,
    timezone: &Option<String>,
    orig_content: &str,
    assistant_msg_id: &str,
    raw_reply: &str,
    allow_read_followup: bool,
  ) {
    let Some(followup_prompt) = self
      .process_ai_note_actions_for_direct(
        app,
        key,
        assistant_msg_id,
        raw_reply,
        orig_content,
        allow_read_followup,
      )
      .await
    else {
      return;
    };

    let prep = {
      let mut locked = self.inner.lock().await;
      let alias = locked
        .store
        .accounts
        .iter()
        .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
        .map(|a| a.alias.clone())
        .unwrap_or_else(|| "助手".to_string());
      let Some(chat) = locked.store.direct_chats.iter_mut().find(|c| {
        c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &key.provider_id
          && c.account_uuid == key.uuid
      }) else {
        return;
      };
      let followup_id = Uuid::new_v4().hyphenated().to_string();
      let new_msg = GroupChatMessage {
        id: followup_id.clone(),
        role: "assistant".to_string(),
        sender: Some(key.clone()),
        sender_name: alias,
        content: String::new(),
        created_at_ms: now_ms(),
        status: GroupReplyStatus::Sending,
        targets: Vec::new(),
        error: None,
        stage_label: Some("已读取笔记，继续回复…".to_string()),
        hop_depth: 0,
        auto_routed_channel: None,
        media: Vec::new(),
        pending_approval: None,
        remote_id: None,
        note_actions: Vec::new(),
        reply_to_id: None,
        task: None,
      };
      let (bound_thread_url, last_remote_event_id) = if chat.messages.iter().any(|m| m.id == assistant_msg_id) {
        chat.messages.push(new_msg);
        (chat.thread_url.clone(), chat.last_remote_event_id.clone())
      } else if let Some(topic) = chat
        .archived_topics
        .iter_mut()
        .find(|t| t.messages.iter().any(|m| m.id == assistant_msg_id))
      {
        topic.messages.push(new_msg);
        (topic.thread_url.clone(), topic.last_remote_event_id.clone())
      } else {
        chat.messages.push(new_msg);
        (chat.thread_url.clone(), chat.last_remote_event_id.clone())
      };
      if locked.persist().is_err() {
        return;
      }
      (followup_id, bound_thread_url, last_remote_event_id, Self::snapshot_from_locked(&locked))
    };

    self.emit_snapshot(app, &prep.3);
    self.dispatch_direct_turn(
      app,
      key.clone(),
      timezone.clone(),
      orig_content.to_string(),
      Vec::new(),
      prep.1,
      prep.2,
      Some(followup_prompt),
      None,
      prep.0,
      false,
    );
  }





      } else if let Some(c) = locked.store.direct_chats.iter_mut().find(|c| {
        c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == member_pid
          && c.account_uuid == member_uuid
      }) {
        if let Some(m) = c.messages.iter_mut().find(|m| m.id == msg_id) {
          m.media.extend(extra_media);
          updated = true;
        }
      }
      if !updated {        }
      }
      if !updated {
        return;
      }
      locked.persist_or_notify(MessageWrites::Only(msg_id));
      let snap = Self::snapshot_from_locked(&locked);
      snap
    };
    self.emit_snapshot(app, &push_info);
  }








  pub(super) async fn append_group_note_followup_message(
    &self,
    app: &AppHandle,
    group_id: &str,
    parent_msg_id: &str,
    member_key: &AccountKey,
    hop_depth: u8,
  ) -> Option<String> {
    let (fid, snap) = {
      let mut locked = self.inner.lock().await;
      let g_idx = locked.store.group_chats.iter().position(|g| g.id == group_id)?;
      let alias = Self::resolve_member_alias_locked(&locked, member_key)
        .unwrap_or_else(|| member_key.uuid.chars().take(6).collect());
      let messages = &mut locked.store.group_chats[g_idx].messages;
      if !messages.iter().any(|message| message.id == parent_msg_id) {
        return None;
      }
      let fid = Uuid::new_v4().hyphenated().to_string();
      messages.push(GroupChatMessage {
        id: fid.clone(),
        role: "assistant".to_string(),
        sender: Some(member_key.clone()),
        sender_name: alias,
        content: String::new(),
        created_at_ms: now_ms(),
        status: GroupReplyStatus::Queued,
        targets: Vec::new(),
        error: None,
        stage_label: Some("已读取笔记，继续回复…".to_string()),
        hop_depth,
        auto_routed_channel: None,
        media: Vec::new(),
        pending_approval: None,
        remote_id: None,
        note_actions: Vec::new(),
        reply_to_id: Some(parent_msg_id.to_string()),
        task: None,
      });
      if locked.persist().is_err() {
        locked.store.group_chats[g_idx].messages.pop();
        return None;
      }
      (fid, Self::snapshot_from_locked(&locked))
    };
    self.emit_snapshot(app, &snap);
    Some(fid)
  }

  pub(crate) fn resolve_single_note_action_locked(
    store: &mut AccountsStoreFile,
    action: &mut AiNoteActionRecord,
    approve: bool,
  ) -> Result<bool, String> {
    if action.status != AiNoteActionStatus::PendingApproval {
      return Err("该笔记操作已处理，无需重复确认".to_string());
    }
    let mut store_mutated = false;
    if !approve {
      action.status = AiNoteActionStatus::Rejected;
      action.summary = Some("已忽略此操作".to_string());
      return Ok(false);
    }

    match action.kind {
      AiNoteActionKind::Replace => {
        let found_idx = action
          .note_id
          .as_deref()
          .and_then(|id| store.notes.iter().position(|n| n.id == id));
        if let Some(idx) = found_idx {
          let existing = store.notes[idx].clone();
          action.previous_note = Some(existing);
          let target_mut = &mut store.notes[idx];
          if !action.title.trim().is_empty() {
            target_mut.title = action.title.trim().chars().take(120).collect();
          }
          target_mut.content = action.content.chars().take(50_000).collect();
          if !action.tags.is_empty() {
            target_mut.tags = action.tags.clone();
          }
          if let Some(p) = action.pinned {
            target_mut.pinned = p;
          }
          target_mut.updated_at_ms = now_ms();
          Self::sort_notes_vec(&mut store.notes);
          action.status = AiNoteActionStatus::Executed;
          action.summary = Some("已确认改写笔记".to_string());
          store_mutated = true;
        } else {
          action.status = AiNoteActionStatus::Error;
          action.error = Some("原笔记已不存在，无法改写".to_string());
        }
      }
      AiNoteActionKind::Delete => {
        let found_idx = action
          .note_id
          .as_deref()
          .and_then(|id| store.notes.iter().position(|n| n.id == id));
        if let Some(idx) = found_idx {
          let removed = store.notes.remove(idx);
          action.previous_note = Some(removed);
          action.status = AiNoteActionStatus::Executed;
          action.summary = Some("已确认删除笔记".to_string());
          store_mutated = true;
        } else {
          action.status = AiNoteActionStatus::Error;
          action.error = Some("目标笔记已不存在".to_string());
        }
      }
      _ => {
        return Err("仅改写或删除操作需要确认".to_string());
      }
    }
    Ok(store_mutated)
  }

  pub(crate) fn undo_single_note_action_locked(
    store: &mut AccountsStoreFile,
    action: &mut AiNoteActionRecord,
  ) -> Result<(), String> {
    if action.status != AiNoteActionStatus::Executed {
      return Err("当前状态不可撤销".to_string());
    }
    if action.kind == AiNoteActionKind::Read {
      return Err("读取操作不支持撤销".to_string());
    }
    match action.kind {
      AiNoteActionKind::Create => {
        if let Some(ref nid) = action.note_id {
          store.notes.retain(|n| &n.id != nid);
        }
        action.summary = Some("已撤销新建（笔记已移除）".to_string());
      }
      AiNoteActionKind::Append | AiNoteActionKind::Replace => {
        let prev = action
          .previous_note
          .clone()
          .ok_or_else(|| "缺少修改前快照，无法撤销".to_string())?;
        if let Some(slot) = store.notes.iter_mut().find(|n| n.id == prev.id) {
          *slot = prev;
        } else {
          store.notes.push(prev);
        }
        Self::sort_notes_vec(&mut store.notes);
        action.summary = Some("已恢复修改前内容".to_string());
      }
      AiNoteActionKind::Delete => {
        let prev = action
          .previous_note
          .clone()
          .ok_or_else(|| "缺少删除前快照，无法恢复".to_string())?;
        if !store.notes.iter().any(|n| n.id == prev.id) {
          store.notes.push(prev);
          Self::sort_notes_vec(&mut store.notes);
        }
        action.summary = Some("已恢复被删除笔记".to_string());
      }
      AiNoteActionKind::Read => unreachable!(),
    }
    action.status = AiNoteActionStatus::Undone;
    Ok(())
  }

  pub(crate) fn resolve_ai_note_action_locked(
    store: &mut AccountsStoreFile,
    scope: &str,
    target_id: &str,
    msg_id: &str,
    action_id: &str,
    approve: bool,
  ) -> Result<bool, String> {
    let mut next_action = {
      let msg = Self::find_message_mut_locked(store, scope, target_id, msg_id)
        .ok_or_else(|| "未找到对应的消息记录".to_string())?;
      msg
        .note_actions
        .iter()
        .find(|a| a.id == action_id)
        .cloned()
        .ok_or_else(|| "未找到对应的笔记操作记录".to_string())?
    };
    let store_mutated = Self::resolve_single_note_action_locked(store, &mut next_action, approve)?;
    if let Some(msg) = Self::find_message_mut_locked(store, scope, target_id, msg_id) {
      if let Some(slot) = msg.note_actions.iter_mut().find(|a| a.id == action_id) {
        *slot = next_action;
      }
    }
    Ok(store_mutated)
  }

  pub(crate) fn undo_ai_note_action_locked(
    store: &mut AccountsStoreFile,
    scope: &str,
    target_id: &str,
    msg_id: &str,
    action_id: &str,
  ) -> Result<(), String> {
    let mut next_action = {
      let msg = Self::find_message_mut_locked(store, scope, target_id, msg_id)
        .ok_or_else(|| "未找到对应的消息记录".to_string())?;
      msg
        .note_actions
        .iter()
        .find(|a| a.id == action_id)
        .cloned()
        .ok_or_else(|| "未找到对应的笔记操作记录".to_string())?
    };
    Self::undo_single_note_action_locked(store, &mut next_action)?;
    if let Some(msg) = Self::find_message_mut_locked(store, scope, target_id, msg_id) {
      if let Some(slot) = msg.note_actions.iter_mut().find(|a| a.id == action_id) {
        *slot = next_action;
      }
    }
    Ok(())
  }

  pub async fn resolve_ai_note_action(
    &self,
    app: &AppHandle,
    scope: &str,
    target_id: &str,
    msg_id: &str,
    action_id: &str,
    approve: bool,
  ) -> Result<ManagerSnapshot, String> {
    let snap = {
      let mut locked = self.inner.lock().await;
      let store_mutated = Self::resolve_ai_note_action_locked(
        &mut locked.store,
        scope,
        target_id,
        msg_id,
        action_id,
        approve,
      )?;
      locked.persist_message(msg_id)?;
      if store_mutated {
      }
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }

  pub async fn undo_ai_note_action(
    &self,
    app: &AppHandle,
    scope: &str,
    target_id: &str,
    msg_id: &str,
    action_id: &str,
  ) -> Result<ManagerSnapshot, String> {
    let snap = {
      let mut locked = self.inner.lock().await;
      Self::undo_ai_note_action_locked(&mut locked.store, scope, target_id, msg_id, action_id)?;
      locked.persist_message(msg_id)?;
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }



  pub async fn export_chat_markdown(
    &self,
    app: &AppHandle,
    raw_filename: &str,
    content: &str,
  ) -> Result<ExportChatMarkdownResponse, String> {
    let filename = {
      let mut cleaned = Self::sanitize_download_filename(raw_filename);
      if !cleaned.to_ascii_lowercase().ends_with(".md") {
        cleaned.push_str(".md");
      }
      cleaned
    };
    #[cfg(desktop)]
    let (saved_path, download_id) = {
      let base_dir = self
        .configured_download_directory()
        .or_else(|| app.path().download_dir().ok().filter(|p| p.is_dir()))
        .unwrap_or_else(|| app.path().app_data_dir().unwrap_or_else(|_| PathBuf::from(".")));
      let dest = Self::write_download_file(&base_dir, &filename, |output| {
        std::io::Write::write_all(output, content.as_bytes())
      })
      .map_err(|err| format!("保存文件失败: {err}"))?;
      let id = self.download_counter.fetch_add(1, Ordering::SeqCst);
      self.record_recent_download(id, dest.clone());
      (Some(dest.to_string_lossy().to_string()), Some(id))
    };
    #[cfg(not(desktop))]
    let (saved_path, download_id): (Option<String>, Option<u64>) = (None, None);

    Ok(ExportChatMarkdownResponse {
      filename,
      saved_path,
      download_id,
    })
  }

  pub async fn set_protocol_capture_enabled(
    self: &Arc<Self>,
    app: &AppHandle,
    enabled: bool,
  ) -> Result<ManagerSnapshot, String> {
    self.protocol_capture.store(enabled, Ordering::SeqCst);
    #[cfg(desktop)]
    let wv_labels: Vec<String> = {
      let mut locked = self.inner.lock().await;
      locked.protocol_capture_enabled = enabled;
      locked.notice = Some(if enabled {
        "已开启协议抓包诊断：请在账号页面触发一次授权点击或文件上传，再到设置中导出抓包".to_string()
      } else {
        "已关闭协议抓包诊断".to_string()
      });
      locked
        .warm_pool
        .values()
        .map(|e| e.webview_label.clone())
        .collect()
    };
    #[cfg(desktop)]
    {
      let flag = if enabled { "true" } else { "false" };
      let reset_part = if enabled {
        "if (typeof window.__maamInstallProtoCaptureHooks === 'function') window.__maamInstallProtoCaptureHooks(); if (typeof window.__maamProtoCaptureReset === 'function') window.__maamProtoCaptureReset();"
      } else {
        ""
      };
      let js = format!("(() => {{ try {{ window.__maamProtoCapture = {flag}; {reset_part} }} catch (_) {{}} }})()");
      for label in wv_labels {
        if let Some(wv) = app.get_webview(&label) {
          let _ = wv.eval(&js);
        }
      }
    }
    #[cfg(not(desktop))]
    {
      let _ = app;
      let mut locked = self.inner.lock().await;
      locked.protocol_capture_enabled = enabled;
    }
    let snap = self.get_snapshot().await;
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }

  pub async fn export_protocol_capture(
    &self,
    app: &AppHandle,
  ) -> Result<ExportProtocolCaptureResponse, String> {
    #[cfg(not(desktop))]
    {
      let _ = app;
      Err("协议抓包诊断导出仅支持桌面端".to_string())
    }
    #[cfg(desktop)]
    {
      let (app_data_dir, targets) = {
        let locked = self.inner.lock().await;
        let list = locked
          .warm_pool
          .values()
          .map(|e| {
            let alias = locked
              .store
              .accounts
              .iter()
              .find(|a| a.provider_id == e.account_key.provider_id && a.uuid == e.account_key.uuid)
              .map(|a| a.alias.clone())
              .unwrap_or_else(|| e.account_key.uuid.clone());
            (e.account_key.clone(), alias, e.webview_label.clone())
          })
          .collect::<Vec<_>>();
        (locked.app_data_dir.clone(), list)
      };

      for (_, _, label) in &targets {
        if let Some(wv) = app.get_webview(label) {
          let _ = wv.eval(
            "(() => { try { if (typeof window.__maamScanCaptureScripts === 'function') window.__maamScanCaptureScripts(); } catch (_) {} })()",
          );
        }
      }
      tokio::time::sleep(std::time::Duration::from_millis(1600)).await;

      let mut captured_views = Vec::new();
      let mut entry_count = 0usize;
      let mut script_hint_count = 0usize;
      for (key, alias, label) in targets {
        let Some(wv) = app.get_webview(&label) else {
          continue;
        };
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        let tx_cell = Arc::new(std::sync::Mutex::new(Some(tx)));
        let tx_inner = Arc::clone(&tx_cell);
        let eval_script = r#"(() => {
          try {
            return JSON.stringify({
              url: location.href,
              logs: Array.isArray(window.__maamProtoCaptureLogs) ? window.__maamProtoCaptureLogs : [],
              scriptHints: Array.isArray(window.__maamProtoScriptHints) ? window.__maamProtoScriptHints : [],
              scripts: Array.isArray(window.__maamProtoScripts) ? window.__maamProtoScripts : [],
              scanDone: window.__maamProtoScanDone === true
            });
          } catch (e) {
            return JSON.stringify({ url: location.href, error: String(e), logs: [], scriptHints: [], scripts: [], scanDone: false });
          }
        })()"#;
        if wv
          .eval_with_callback(eval_script, move |raw| {
            if let Some(sender) = tx_inner.lock().unwrap().take() {
              let _ = sender.send(raw);
            }
          })
          .is_err()
        {
          continue;
        }
        let Ok(Ok(raw)) = tokio::time::timeout(std::time::Duration::from_millis(1500), rx).await else {
          continue;
        };
        let parsed = serde_json::from_str::<String>(&raw)
          .ok()
          .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
          .or_else(|| serde_json::from_str::<serde_json::Value>(&raw).ok())
          .unwrap_or_else(|| serde_json::json!({ "raw": raw }));
        entry_count += parsed
          .get("logs")
          .and_then(|v| v.as_array())
          .map(|a| a.len())
          .unwrap_or(0);
        script_hint_count += parsed
          .get("scriptHints")
          .and_then(|v| v.as_array())
          .map(|a| a.len())
          .unwrap_or(0);
        captured_views.push(serde_json::json!({
          "providerId": key.provider_id,
          "uuid": key.uuid,
          "alias": alias,
          "capture": parsed,
        }));
      }

      let report = serde_json::json!({
        "exportedAtMs": now_ms(),
        "viewCount": captured_views.len(),
        "entryCount": entry_count,
        "scriptHintCount": script_hint_count,
        "views": captured_views,
      });
      let pretty = serde_json::to_string_pretty(&report)
        .map_err(|e| format!("序列化抓包日志失败: {e}"))?;

      let app_data_file = app_data_dir.join("protocol-capture.json");
      std::fs::write(&app_data_file, pretty.as_bytes())
        .map_err(|e| format!("写入抓包日志失败: {e}"))?;

      let filename = format!("maam-protocol-capture-{}.json", now_ms() / 1000);
      let base_dir = self
        .configured_download_directory()
        .or_else(|| app.path().download_dir().ok().filter(|p| p.is_dir()))
        .unwrap_or_else(|| app_data_dir.clone());
      let dl_dest = base_dir.join(&filename);
      let (saved_path, download_id) = if std::fs::write(&dl_dest, pretty.as_bytes()).is_ok() {
        let id = self.download_counter.fetch_add(1, Ordering::SeqCst);
        self.record_recent_download(id, dl_dest.clone());
        (Some(dl_dest.to_string_lossy().to_string()), Some(id))
      } else {
        (None, None)
      };

      let app_data_path = app_data_file.to_string_lossy().to_string();
      let mut locked = self.inner.lock().await;
      locked.notice = Some(format!(
        "已导出抓包诊断（{entry_count} 条请求/帧，{script_hint_count} 条脚本线索）：{app_data_path}"
      ));
      let snap = Self::snapshot_from_locked(&locked);
      drop(locked);
      self.emit_snapshot(app, &snap);

      Ok(ExportProtocolCaptureResponse {
        filename,
        saved_path,
        app_data_path,
        download_id,
        entry_count,
        script_hint_count,
      })
    }
  }

  pub async fn reload_account(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let key = AccountKey {
      provider_id: provider_id.clone(),
      uuid: uuid.clone(),
    };

    #[cfg(desktop)]
    {
      let next_seq = self.current_seq.fetch_add(1, Ordering::SeqCst) + 1;
      let action = {
        let mut locked = self.inner.lock().await;
        let Some(acc) = locked
          .store
          .accounts
          .iter()
          .find(|a| a.provider_id == provider_id && a.uuid == uuid)
          .cloned()
        else {
          return Err("未找到对应的账号记录".to_string());
        };
        let spec = resolve_provider(&provider_id)
          .ok_or_else(|| "未找到对应的服务配置".to_string())?;
        if !spec.info.enabled {
          return Err("该服务尚未开放应用内嵌".to_string());
        }
        if Self::uses_native_direct_stage(&acc) {
          drop(locked);
          return self.refresh_lightweight_account_status(app, key, true).await;
        }
        let was_active = locked
          .active_slot
          .as_ref()
          .is_some_and(|s| s.account_key == key);
        locked.account_page_errors.remove(&key);
        locked.prewarm_failed.remove(&key);
        if let Some(entry) = locked.warm_pool.remove(&key) {
          Self::close_warm_entry(app, entry);
        }
        if was_active {
          self.hide_foreground_slot(app, next_seq, &mut locked).await;
          let app_data_dir = locked.app_data_dir.clone();
          let vid = self.view_counter.fetch_add(1, Ordering::SeqCst);
          Some((acc, app_data_dir, vid))
        } else {
          Self::apply_desktop_layout_locked(app, &locked);
          None
        }
      };

      if let Some((account, app_data_dir, vid)) = action {
        return self
          .open_desktop_session(app, account, app_data_dir, next_seq, vid, false)
          .await;
      }
      return Ok(self.get_snapshot().await);
    }

    #[cfg(not(desktop))]
    {
      let locked = self.inner.lock().await;
      let Some(acc) = locked
        .store
        .accounts
        .iter()
        .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
        .cloned()
      else {
        return Err("未找到对应的账号记录".to_string());
      };
      if Self::uses_native_direct_stage(&acc) {
        drop(locked);
        return self.refresh_lightweight_account_status(app, key, true).await;
      }
      Ok(Self::snapshot_from_locked(&locked))
    }
  }

  pub async fn clear_account_data(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let key = AccountKey {
      provider_id: provider_id.clone(),
      uuid: uuid.clone(),
    };
    self.invalidate_cookie_spec_cache(&key);
    self.invalidate_windows_protocol_cookie_cache(&key);

    let (was_active, closed_desktop_view, profile_dir) = {
      let mut locked = self.inner.lock().await;
      if !locked.conflicts.is_empty() {
        return Err("存在 UUID 归属冲突，请先完成归属裁决".to_string());
      }
      let idx = locked
        .store
        .accounts
        .iter()
        .position(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
        .ok_or_else(|| "未找到对应的账号记录".to_string())?;

      let active_matches = locked
        .active_slot
        .as_ref()
        .is_some_and(|s| s.account_key == key);
      if active_matches {
        let next_seq = self.current_seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.hide_foreground_slot(app, next_seq, &mut locked).await;
      }

      locked.store.accounts[idx].auth_state = AuthState::LoggedOut;
      locked.store.accounts[idx].account_email = None;
      locked.store.accounts[idx].quota_detail = None;
      locked.store.accounts[idx].quota_text = None;
      locked.store.accounts[idx].quota_percent = None;
      locked.store.accounts[idx].avatar_url = None;
      locked.store.accounts[idx].cookie_expires_at_ms = None;
      locked.store.accounts[idx].cookie_session_only = false;
      locked.account_page_errors.remove(&key);
      locked.cookie_identity_hints.remove(&key);
      if !locked.store.pending_cleanup.contains(&key) {
        locked.store.pending_cleanup.push(key.clone());
      }
      locked.persist_metadata()?;

      #[cfg(desktop)]
      let closed = {
        locked.prewarm_failed.remove(&key);
        locked.cookie_checked_at.remove(&key);
        locked.group_context_synced.retain(|(_, k), _| k != &key);
        locked.group_member_context_ids.retain(|(_, k), _| k != &key);
        if let Some(entry) = locked.warm_pool.remove(&key) {
          Self::close_warm_entry(app, entry);
          Self::apply_desktop_layout_locked(app, &locked);
          true
        } else {
          false
        }
      };
      #[cfg(not(desktop))]
      let closed = false;

      let pdir = locked.app_data_dir.join("profiles").join(&uuid);
      (active_matches, closed, pdir)
    };

    Self::clear_deferred_windows_cookies(&profile_dir);

    if closed_desktop_view {
      tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }

    match self.delete_profile_for_key(app, &uuid).await {
      Ok(()) => {
        let snap = {
          let mut locked = self.inner.lock().await;
          locked.store.pending_cleanup.retain(|k| k != &key);
          locked.persist_metadata()?;
          Self::snapshot_from_locked(&locked)
        };
        if was_active {
          return self.switch_account_internal(app, key, false).await;
        }
        Ok(snap)
      }
      Err(err) => {
        let snap = self.get_snapshot().await;
        self.emit_snapshot(app, &snap);
        Err(err)
      }
    }
  }

  #[allow(clippy::too_many_arguments)]
  pub async fn update_app_settings(
    self: &Arc<Self>,
    app: &AppHandle,
    minimize_to_tray: bool,
    prevent_sleep: Option<bool>,
    raw_shortcut: &str,
    auto_approve: Option<bool>,
    max_warm_desktop_views: Option<u8>,
    idle_reclaim_mins: Option<u16>,
    silent_sync_interval_mins: Option<u16>,
    enable_protocol_transport: Option<bool>,
    ui_zoom_percent: Option<u16>,
    reply_notification_enabled: Option<bool>,
    reply_sound_enabled: Option<bool>,
    reply_sound_preset: Option<String>,
    reply_sound_volume: Option<u8>,
    reply_sound_custom_name: Option<String>,
    reply_sound_custom_data_url: Option<String>,
    clear_reply_sound_custom: Option<bool>,
    notify_only_when_background: Option<bool>,
    download_directory: Option<String>,
  ) -> Result<ManagerSnapshot, String> {
    let shortcut = raw_shortcut.trim().to_string();
    if shortcut.chars().count() > 80 {
      return Err("全局快捷键长度过长".to_string());
    }

    #[cfg(desktop)]
    let download_directory = download_directory
      .map(|raw| {
        if raw.is_empty() {
          return Ok(None);
        }
        let path = PathBuf::from(raw);
        if !path.is_absolute() || !path.is_dir() {
          return Err("下载目录不可用，请重新选择".to_string());
        }
        Ok(Some(path))
      })
      .transpose()?;
    #[cfg(not(desktop))]
    let _ = download_directory;

    let validated_custom_data = if let Some(raw_data) = reply_sound_custom_data_url {
      let trimmed = raw_data.trim().to_string();
      if trimmed.is_empty() {
        None
      } else if !trimmed.starts_with("data:audio/") {
        return Err("自定义通知音格式不支持，请选择常见音频文件".to_string());
      } else if trimmed.len() > 2_900_000 {
        return Err("自定义通知音文件过大，请选择 2MB 以内的音频".to_string());
      } else {
        Some(trimmed)
      }
    } else {
      None
    };

    let validated_custom_name = reply_sound_custom_name
      .map(|s| s.trim().chars().take(120).collect::<String>())
      .filter(|s| !s.is_empty());

    #[cfg(desktop)]
    let (global_shortcut_active, global_shortcut_error) = {
      let (old_shortcut, old_active) = {
        let locked = self.inner.lock().await;
        (
          locked.store.settings.global_shortcut.clone(),
          locked.global_shortcut_active,
        )
      };
      match Self::apply_global_shortcut_on(app, &shortcut).await {
        Ok(active) => (active, None),
        Err(err) => {
          if old_active && !old_shortcut.trim().is_empty() {
            let _ = Self::apply_global_shortcut_on(app, &old_shortcut).await;
          }
          return Err(err);
        }
      }
    };

    #[cfg(not(desktop))]
    let (global_shortcut_active, global_shortcut_error) = {
      let _ = app;
      (false, None)
    };

    let next_auto_approve = auto_approve.unwrap_or_else(|| self.auto_approve.load(Ordering::SeqCst));

    let (snap, warm_labels, suspended_labels, should_trigger_prewarm) = {
      let mut locked = self.inner.lock().await;
      let previous = locked.store.settings.clone();
      let next_prevent_sleep = prevent_sleep.unwrap_or(previous.prevent_sleep);
      let next_max_warm = max_warm_desktop_views
        .map(normalize_max_warm_desktop_views)
        .unwrap_or_else(|| normalize_max_warm_desktop_views(previous.max_warm_desktop_views));
      let next_idle_reclaim = idle_reclaim_mins
        .map(normalize_idle_reclaim_mins)
        .unwrap_or_else(|| normalize_idle_reclaim_mins(previous.idle_reclaim_mins));
      let next_interval = silent_sync_interval_mins
        .map(|v| v.min(120))
        .unwrap_or(previous.silent_sync_interval_mins);
      let next_protocol = enable_protocol_transport.unwrap_or(previous.enable_protocol_transport);
      let next_ui_zoom = ui_zoom_percent
        .map(normalize_ui_zoom_percent)
        .unwrap_or_else(|| normalize_ui_zoom_percent(previous.ui_zoom_percent));
      let next_reply_notif =
        reply_notification_enabled.unwrap_or(previous.reply_notification_enabled);
      let next_reply_sound = reply_sound_enabled.unwrap_or(previous.reply_sound_enabled);
      let next_reply_preset = reply_sound_preset
        .as_deref()
        .map(normalize_reply_sound_preset)
        .unwrap_or_else(|| normalize_reply_sound_preset(&previous.reply_sound_preset));
      let next_reply_volume = reply_sound_volume
        .map(|v| v.min(100))
        .unwrap_or(previous.reply_sound_volume);
      let (next_custom_name, next_custom_data) = if clear_reply_sound_custom.unwrap_or(false) {
        (None, None)
      } else if let Some(data_url) = validated_custom_data {
        let cname = validated_custom_name
          .or_else(|| previous.reply_sound_custom_name.clone())
          .or_else(|| Some("自定义通知音".to_string()));
        (cname, Some(data_url))
      } else {
        (
          previous.reply_sound_custom_name.clone(),
          previous.reply_sound_custom_data_url.clone(),
        )
      };
      let next_notify_bg_only =
        notify_only_when_background.unwrap_or(previous.notify_only_when_background);
      locked.store.settings.minimize_to_tray = minimize_to_tray;
      locked.store.settings.prevent_sleep = next_prevent_sleep;
      locked.store.settings.global_shortcut = shortcut;
      locked.store.settings.auto_approve = next_auto_approve;
      locked.store.settings.max_warm_desktop_views = next_max_warm;
      locked.store.settings.idle_reclaim_mins = next_idle_reclaim;
      locked.store.settings.silent_sync_interval_mins = next_interval;
      locked.store.settings.enable_protocol_transport = next_protocol;
      locked.store.settings.ui_zoom_percent = next_ui_zoom;
      locked.store.settings.reply_notification_enabled = next_reply_notif;
      locked.store.settings.reply_sound_enabled = next_reply_sound;
      locked.store.settings.reply_sound_preset = next_reply_preset;
      locked.store.settings.reply_sound_volume = next_reply_volume;
      locked.store.settings.reply_sound_custom_name = next_custom_name;
      locked.store.settings.reply_sound_custom_data_url = next_custom_data;
      locked.store.settings.notify_only_when_background = next_notify_bg_only;
      #[cfg(desktop)]
      if let Some(directory) = download_directory {
        locked.store.settings.download_directory = directory;
      }
      if let Err(err) = locked.persist_metadata() {
        locked.store.settings = previous;
        return Err(err);
      }
      #[cfg(desktop)]
      {
        *self.download_directory.write().unwrap() = locked.store.settings.download_directory.clone();
      }
      #[cfg(desktop)]
      if next_max_warm < previous.max_warm_desktop_views {
        Self::evict_warm_pool_if_needed(app, &mut locked, None, next_max_warm as usize);
      }
      self.minimize_to_tray.store(minimize_to_tray, Ordering::SeqCst);
      #[cfg(desktop)]
      crate::platform::set_prevent_sleep(next_prevent_sleep);
      self.auto_approve.store(next_auto_approve, Ordering::SeqCst);
      self.ui_zoom_percent.store(next_ui_zoom, Ordering::SeqCst);
      locked.global_shortcut_active = global_shortcut_active;
      locked.global_shortcut_error = global_shortcut_error;
      #[cfg(desktop)]
      let (labels, suspended_labels) = {
        let labels = locked
          .warm_pool
          .values()
          .map(|e| e.webview_label.clone())
          .collect::<Vec<_>>();
        let suspended = locked
          .warm_pool
          .values()
          .filter(|e| e.suspended.load(Ordering::SeqCst))
          .map(|e| e.webview_label.clone())
          .collect::<std::collections::HashSet<_>>();
        (labels, suspended)
      };
      #[cfg(not(desktop))]
      let (labels, suspended_labels): (Vec<String>, std::collections::HashSet<String>) =
        (Vec::new(), std::collections::HashSet::new());
      (
        Self::snapshot_from_locked(&locked),
        labels,
        suspended_labels,
        next_max_warm > previous.max_warm_desktop_views,
      )
    };

    #[cfg(desktop)]
    {
      let sync_js = format!(
        "(() => {{ try {{ window.__maamAutoApprove = {}; if (typeof window.__maamSyncAutoApproveWatcher === 'function') window.__maamSyncAutoApproveWatcher(); if (window.__maamAutoApprove && typeof window.__maamScanAutoApprove === 'function') window.__maamScanAutoApprove(); }} catch (_) {{}} }})()",
        if next_auto_approve { "true" } else { "false" }
      );
      for (label, wv) in app.webviews() {
        if label == "manager" || suspended_labels.contains(&label) {
          continue;
        }
        let _ = wv.eval(&sync_js);
      }
      Self::apply_ui_zoom_to_webviews(app, snap.settings.ui_zoom_percent, &warm_labels);
      if should_trigger_prewarm {
        let mgr_prewarm = Arc::clone(self);
        let app_prewarm = app.clone();
        tauri::async_runtime::spawn(async move {
          mgr_prewarm.prewarm_next_cold_account(&app_prewarm).await;
        });
      }
    }
    #[cfg(not(desktop))]
    {
      Self::apply_ui_zoom_to_webviews(app, snap.settings.ui_zoom_percent, &warm_labels);
      let _ = (warm_labels, suspended_labels, should_trigger_prewarm);
    }

    if snap.settings.reply_notification_enabled {
      let app_perm = app.clone();
      let _ = tokio::task::spawn_blocking(move || {
        use tauri_plugin_notification::{NotificationExt, PermissionState};
        let notif = app_perm.notification();
        if matches!(
          notif.permission_state(),
          Ok(PermissionState::Prompt | PermissionState::PromptWithRationale)
        ) {
          let _ = notif.request_permission();
        }
      });
    }

    Ok(snap)
  }

  pub async fn reveal_downloaded_file(&self, download_id: u64) -> Result<(), String> {
    #[cfg(desktop)]
    {
      let path = self
        .recent_downloads
        .lock()
        .unwrap()
        .get(&download_id)
        .cloned()
        .ok_or_else(|| "未找到对应的下载文件记录".to_string())?;
      platform::reveal_path_in_file_manager(&path)
    }
    #[cfg(not(desktop))]
    {
      let _ = download_id;
      Err("当前平台不支持打开本地文件夹".to_string())
    }
  }

}

