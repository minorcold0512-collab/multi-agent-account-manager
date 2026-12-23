use crate::providers::ProviderId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

mod database;
pub use database::{AccountStorage, MessageWrites};
pub const STORE_VERSION: u32 = 2;

fn default_true() -> bool {
  true
}

fn default_relay_hops() -> u8 {
  2
}

fn default_relay_max_revisits() -> u8 {
  3
}

pub const MAX_GROUP_RELAY_HOPS: u8 = 15;



fn default_silent_sync_interval_mins() -> u16 {
  15
}

pub fn default_global_shortcut() -> String {
  #[cfg(target_os = "macos")]
  {
    "CommandOrControl+Shift+M".to_string()
  }
  #[cfg(not(target_os = "macos"))]
  {
    "CommandOrControl+Shift+M".to_string()
  }
}



pub const VALID_REPLY_SOUND_PRESETS: &[&str] = &["crystal", "pop", "marimba", "piano"];

pub fn normalize_reply_sound_preset(raw: &str) -> String {
  let normalized = raw.trim().to_ascii_lowercase();
  if VALID_REPLY_SOUND_PRESETS.contains(&normalized.as_str()) {
    normalized
  } else {
    "crystal".to_string()
  }
}

fn default_reply_sound_preset() -> String {
  "crystal".to_string()
}

pub const MIN_UI_ZOOM_PERCENT: u16 = 70;
pub const MAX_UI_ZOOM_PERCENT: u16 = 150;
pub const MIN_WARM_DESKTOP_VIEWS: u8 = 2;
pub const MAX_WARM_DESKTOP_VIEWS_LIMIT: u8 = 24;
#[cfg(windows)]
pub const DEFAULT_WARM_DESKTOP_VIEWS: u8 = 4;
#[cfg(not(windows))]
pub const DEFAULT_WARM_DESKTOP_VIEWS: u8 = 10;
pub const DEFAULT_IDLE_RECLAIM_MINS: u16 = 30;
pub const MAX_IDLE_RECLAIM_MINS: u16 = 180;

pub fn normalize_max_warm_desktop_views(raw: u8) -> u8 {
  raw.clamp(MIN_WARM_DESKTOP_VIEWS, MAX_WARM_DESKTOP_VIEWS_LIMIT)
}

pub fn normalize_idle_reclaim_mins(raw: u16) -> u16 {
  raw.min(MAX_IDLE_RECLAIM_MINS)
}

fn default_max_warm_desktop_views() -> u8 {
  DEFAULT_WARM_DESKTOP_VIEWS
}

fn default_idle_reclaim_mins() -> u16 {
  DEFAULT_IDLE_RECLAIM_MINS
}

pub fn normalize_ui_zoom_percent(raw: u16) -> u16 {
  raw.clamp(MIN_UI_ZOOM_PERCENT, MAX_UI_ZOOM_PERCENT)
}

fn default_ui_zoom_percent() -> u16 {
  100
}

fn default_reply_sound_volume() -> u8 {
  85
}







































#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchAccountCookieItem {
  #[serde(default)]
  pub alias: Option<String>,
  pub raw_cookies: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportAccountItemResult {
  pub index: usize,
  pub alias: String,
  pub ok: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub uuid: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchImportAccountsResult {
  pub snapshot: crate::ManagerSnapshot,
  pub total: usize,
  pub succeeded: usize,
  pub failed: usize,
  pub results: Vec<BatchImportAccountItemResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
  #[serde(default = "default_true")]
  pub minimize_to_tray: bool,
  #[serde(default)]
  pub prevent_sleep: bool,
  #[serde(default = "default_global_shortcut")]
  pub global_shortcut: String,
  #[serde(default = "default_ui_zoom_percent")]
  pub ui_zoom_percent: u16,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub download_directory: Option<PathBuf>,
  #[serde(default)]
  pub auto_approve: bool,
  #[serde(default = "default_max_warm_desktop_views")]
  pub max_warm_desktop_views: u8,
  #[serde(default = "default_idle_reclaim_mins")]
  pub idle_reclaim_mins: u16,
  #[serde(default = "default_silent_sync_interval_mins")]
  pub silent_sync_interval_mins: u16,
  #[serde(default = "default_true")]
  pub enable_protocol_transport: bool,
  #[serde(default = "default_true")]
  pub reply_notification_enabled: bool,
  #[serde(default = "default_true")]
  pub reply_sound_enabled: bool,
  #[serde(default = "default_reply_sound_preset")]
  pub reply_sound_preset: String,
  #[serde(default = "default_reply_sound_volume")]
  pub reply_sound_volume: u8,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reply_sound_custom_name: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reply_sound_custom_data_url: Option<String>,
  #[serde(default)]
  pub notify_only_when_background: bool,
  #[serde(default)]
  pub ai_note_access_enabled: bool,
  #[serde(default)]
  pub local_device_id: String,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub provider_order: Vec<String>,
}

impl Default for AppSettings {
  fn default() -> Self {
    Self {
      minimize_to_tray: true,
      prevent_sleep: false,
      global_shortcut: default_global_shortcut(),
      ui_zoom_percent: default_ui_zoom_percent(),
      download_directory: None,
      auto_approve: false,
      max_warm_desktop_views: default_max_warm_desktop_views(),
      idle_reclaim_mins: default_idle_reclaim_mins(),
      silent_sync_interval_mins: default_silent_sync_interval_mins(),
      enable_protocol_transport: true,
      reply_notification_enabled: true,
      reply_sound_enabled: true,
      reply_sound_preset: default_reply_sound_preset(),
      reply_sound_volume: default_reply_sound_volume(),
      reply_sound_custom_name: None,
      reply_sound_custom_data_url: None,
      notify_only_when_background: false,
      ai_note_access_enabled: false,
      local_device_id: String::new(),
      provider_order: Vec::new(),
    }
  }
}

impl AppSettings {
  /// 本机设备标识：本地生成、本地保存，不上报。
  pub fn ensure_local_device_id(&mut self) -> String {
    let clean = self.local_device_id.trim();
    if clean.len() >= 8 {
      let id = clean.to_string();
      if self.local_device_id != id {
        self.local_device_id = id.clone();
      }
      return id;
    }
    let id = Uuid::new_v4().hyphenated().to_string();
    self.local_device_id = id.clone();
    id
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountKey {
  pub provider_id: ProviderId,
  pub uuid: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct QuotaDetail {
  #[serde(default)]
  pub plan_label: String,
  #[serde(default)]
  pub plan_value: String,
  #[serde(default)]
  pub plan_subtext: Option<String>,
  #[serde(default)]
  pub plan_used_percent: Option<u8>,
  #[serde(default)]
  pub extra_label: Option<String>,
  #[serde(default)]
  pub extra_value: Option<String>,
  #[serde(default)]
  pub extra_subtext: Option<String>,
  #[serde(default)]
  pub extra_used_percent: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthState {
  #[default]
  Unknown,
  Authenticated,
  LoggedOut,
}






pub fn normalize_account_email(raw: &str) -> Option<String> {
  let trimmed = raw.trim();
  if trimmed.is_empty() || trimmed.len() > 120 || trimmed.chars().any(char::is_whitespace) {
    return None;
  }
  let (local, domain) = trimmed.split_once('@')?;
  if local.is_empty()
    || domain.is_empty()
    || domain.contains('@')
    || !domain.contains('.')
    || domain.starts_with('.')
    || domain.ends_with('.')
  {
    return None;
  }
  Some(trimmed.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRecord {
  #[serde(default)]
  pub provider_id: ProviderId,
  #[serde(default)]
  pub uuid: String,
  #[serde(default)]
  pub alias: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub account_email: Option<String>,
  #[serde(default)]
  pub created_at_ms: u64,
  #[serde(default)]
  pub auto_alias: bool,
  #[serde(default)]
  pub timezone: Option<String>,
  #[serde(default)]
  pub avatar_url: Option<String>,
  #[serde(default)]
  pub quota_text: Option<String>,
  #[serde(default)]
  pub quota_percent: Option<u8>,
  #[serde(default)]
  pub quota_detail: Option<QuotaDetail>,
  #[serde(default)]
  pub auth_state: AuthState,
  #[serde(default)]
  pub auth_updated_at_ms: u64,
  #[serde(default)]
  pub cookie_expires_at_ms: Option<u64>,
  #[serde(default)]
  pub cookie_session_only: bool,
  #[serde(default)]
  pub lightweight_chat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictItem {
  pub uuid: String,
  pub providers: Vec<ProviderId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupReplyStatus {
  Queued,
  Sending,
  Streaming,
  WaitingApproval,
  #[default]
  Done,
  NeedsAuth,
  Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSharedSkill {
  pub id: String,
  pub name: String,
  #[serde(default)]
  pub description: String,
  #[serde(default)]
  pub content: String,
  #[serde(default = "default_true")]
  pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMemberRole {
  pub member: AccountKey,
  #[serde(default)]
  pub role: String,
  #[serde(default, skip_serializing_if = "String::is_empty")]
  pub work_note: String,
  #[serde(default, skip_serializing_if = "is_zero_u64")]
  pub work_note_updated_at_ms: u64,
}

fn is_zero_u64(v: &u64) -> bool {
  *v == 0
}




#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupRelayTemplateStep {
  pub member: AccountKey,
  #[serde(default)]
  pub stage_prompt: String,
  #[serde(default)]
  pub expected_deliverable: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupRelayTemplate {
  pub id: String,
  pub name: String,
  #[serde(default)]
  pub description: String,
  #[serde(default)]
  pub steps: Vec<GroupRelayTemplateStep>,
  #[serde(default)]
  pub created_at_ms: u64,
  #[serde(default)]
  pub updated_at_ms: u64,
}







#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupWorkflowMode {
  #[default]
  Parallel,
  Review,
  A2aRelay,
  Commander,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupThreadBinding {
  pub member: AccountKey,
  pub thread_url: String,
  #[serde(default)]
  pub updated_at_ms: u64,
}




#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupMediaAttachment {
  pub kind: String,
  pub url: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub mime_type: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub name: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub local_path: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub text_preview: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub size_bytes: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub sync_blob_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectApprovalOption {
  pub label: String,
  pub decision: String,
  #[serde(default)]
  pub destructive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectApprovalRequest {
  pub provider: String,
  pub approval_id: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub conversation_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub dispatch_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub display_hint: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub message_revision: Option<i64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub allow_always_scope: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub input_mode: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub input_placeholder: Option<String>,
  pub summary: String,
  #[serde(default)]
  pub options: Vec<DirectApprovalOption>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiNoteActionKind {
  Create,
  Append,
  Replace,
  Delete,
  Read,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiNoteActionStatus {
  Executed,
  PendingApproval,
  Rejected,
  Undone,
  Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiNoteActionRecord {
  pub id: String,
  pub kind: AiNoteActionKind,
  pub status: AiNoteActionStatus,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub note_id: Option<String>,
  #[serde(default)]
  pub title: String,
  #[serde(default, skip_serializing_if = "String::is_empty")]
  pub content: String,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub tags: Vec<String>,
  #[serde(default)]
  pub pinned: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub previous_note: Option<NoteRecord>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub summary: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupAttachment {
  pub filename: String,
  pub mime_type: String,
  pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupTaskKind {
  #[default]
  Reply,
  A2aRelay,
  CommanderPlan,
  CommanderWorker,
  CommanderSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupReplyTask {
  pub user_msg_id: String,
  pub prompt: String,
  #[serde(default)]
  pub kind: GroupTaskKind,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub instruction: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub fallback_instruction: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub attachment: Option<GroupAttachment>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub submitted_prompt: Option<String>,
  #[serde(default)]
  pub submission_unconfirmed: bool,
  #[serde(default)]
  pub await_dispatch: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub commander_round_limit: Option<u8>,
  #[serde(default)]
  pub has_dispatch: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub worker_label: Option<(String, String)>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub source_msg_id: Option<String>,
}

impl GroupReplyTask {
  pub fn new(user_msg_id: &str, prompt: &str, kind: GroupTaskKind) -> Self {
    Self {
      user_msg_id: user_msg_id.to_string(),
      prompt: prompt.to_string(),
      kind,
      instruction: None,
      fallback_instruction: None,
      attachment: None,
      submitted_prompt: None,
      submission_unconfirmed: false,
      await_dispatch: false,
      commander_round_limit: None,
      has_dispatch: false,
      worker_label: None,
      source_msg_id: None,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupChatMessage {
  pub id: String,
  pub role: String,
  #[serde(default)]
  pub sender: Option<AccountKey>,
  #[serde(default)]
  pub sender_name: String,
  #[serde(default)]
  pub content: String,
  #[serde(default)]
  pub created_at_ms: u64,
  #[serde(default)]
  pub status: GroupReplyStatus,
  #[serde(default)]
  pub targets: Vec<AccountKey>,
  #[serde(default)]
  pub error: Option<String>,
  #[serde(default)]
  pub stage_label: Option<String>,
  #[serde(default)]
  pub hop_depth: u8,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub auto_routed_channel: Option<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub media: Vec<GroupMediaAttachment>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub pending_approval: Option<DirectApprovalRequest>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub remote_id: Option<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub note_actions: Vec<AiNoteActionRecord>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub reply_to_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub task: Option<Box<GroupReplyTask>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupChatRecord {
  pub id: String,
  pub name: String,
  #[serde(default)]
  pub members: Vec<AccountKey>,
  #[serde(default)]
  pub created_at_ms: u64,
  #[serde(default)]
  pub messages: Vec<GroupChatMessage>,
  #[serde(default)]
  pub shared_context: String,
  #[serde(default)]
  pub shared_skills: Vec<GroupSharedSkill>,
  #[serde(default)]
  pub member_roles: Vec<GroupMemberRole>,
  #[serde(default)]
  pub workflow_mode: GroupWorkflowMode,
  #[serde(default = "default_relay_hops")]
  pub max_relay_hops: u8,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub commander: Option<AccountKey>,
  #[serde(default)]
  pub thread_bindings: Vec<GroupThreadBinding>,
  #[serde(default = "default_true")]
  pub cross_member_context: bool,
  #[serde(default = "default_true")]
  pub allow_relay_return: bool,
  #[serde(default = "default_relay_max_revisits")]
  pub max_revisits_per_member: u8,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub relay_templates: Vec<GroupRelayTemplate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteRecord {
  pub id: String,
  pub title: String,
  #[serde(default)]
  pub content: String,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub tags: Vec<String>,
  #[serde(default)]
  pub pinned: bool,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub source_label: Option<String>,
  #[serde(default)]
  pub created_at_ms: u64,
  #[serde(default)]
  pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectChatTopic {
  pub id: String,
  pub title: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thread_url: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_remote_event_id: Option<String>,
  #[serde(default)]
  pub updated_at_ms: u64,
  #[serde(default)]
  pub messages: Vec<GroupChatMessage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptTemplate {
  pub id: String,
  pub shortcut: String,
  pub title: String,
  pub content: String,
}

pub fn default_prompt_templates() -> Vec<PromptTemplate> {
  vec![
    PromptTemplate {
      id: "builtin-sum".to_string(),
      shortcut: "sum".to_string(),
      title: "总结核心要点".to_string(),
      content: "请用条理清晰的分点方式总结以上内容的核心结论、关键数据与待办事项：\n".to_string(),
    },
    PromptTemplate {
      id: "builtin-tr".to_string(),
      shortcut: "tr".to_string(),
      title: "中英专业翻译".to_string(),
      content: "请将以下内容自然准确地翻译为简体中文（如原文已是中文则译为地道英文），保留专业术语：\n".to_string(),
    },
    PromptTemplate {
      id: "builtin-code".to_string(),
      shortcut: "code".to_string(),
      title: "代码审查与优化".to_string(),
      content: "请审查以下代码或报错信息，指出潜在 bug、性能隐患并给出直接可运行的修改方案：\n".to_string(),
    },
    PromptTemplate {
      id: "builtin-polish".to_string(),
      shortcut: "polish".to_string(),
      title: "润色与精简表达".to_string(),
      content: "请在不改变原意的前提下润色以下文案，使表达更简洁、专业且重点突出：\n".to_string(),
    },
  ]
}


#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectChatRecord {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub provider_id: Option<ProviderId>,
  pub account_uuid: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub thread_url: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub last_remote_event_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub active_topic_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub active_topic_title: Option<String>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub archived_topics: Vec<DirectChatTopic>,
  #[serde(default)]
  pub messages: Vec<GroupChatMessage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountsStoreFile {
  #[serde(default)]
  pub version: u32,
  #[serde(default)]
  pub accounts: Vec<AccountRecord>,
  #[serde(default)]
  pub last_committed: Option<AccountKey>,
  #[serde(default)]
  pub pending_cleanup: Vec<AccountKey>,
  #[serde(default)]
  pub group_chats: Vec<GroupChatRecord>,
  #[serde(default, alias = "cueDirectChats")]
  pub direct_chats: Vec<DirectChatRecord>,
  #[serde(default = "default_prompt_templates")]
  pub prompt_templates: Vec<PromptTemplate>,
  #[serde(default)]
  pub notes: Vec<NoteRecord>,
  #[serde(default)]
  pub settings: AppSettings,
}

impl Default for AccountsStoreFile {
  fn default() -> Self {
    Self {
      version: STORE_VERSION,
      accounts: Vec::new(),
      last_committed: None,
      pending_cleanup: Vec::new(),
      group_chats: Vec::new(),
      direct_chats: Vec::new(),
      prompt_templates: default_prompt_templates(),
      notes: Vec::new(),
      settings: AppSettings::default(),
    }
  }
}

pub struct LoadedAccountsStore {
  pub storage: AccountStorage,
  pub store: AccountsStoreFile,
  pub conflicts: Vec<ConflictItem>,
  pub startup_notice: Option<String>,
}

pub fn now_ms() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map(|d| d.as_millis() as u64)
    .unwrap_or(0)
}

pub fn normalize_uuid(raw: &str) -> Option<String> {
  Uuid::parse_str(raw.trim()).ok().map(|u| u.hyphenated().to_string())
}



pub fn base_account_key(key: &AccountKey) -> AccountKey {
  key.clone()
}


pub fn detect_conflicts(accounts: &[AccountRecord]) -> Vec<ConflictItem> {
  let mut by_uuid: BTreeMap<String, Vec<ProviderId>> = BTreeMap::new();
  for acc in accounts {
    let entry = by_uuid.entry(acc.uuid.clone()).or_default();
    if !entry.contains(&acc.provider_id) {
      entry.push(acc.provider_id.clone());
    }
  }
  let mut count_by_uuid: BTreeMap<String, usize> = BTreeMap::new();
  for acc in accounts {
    *count_by_uuid.entry(acc.uuid.clone()).or_insert(0) += 1;
  }
  let mut conflicts = Vec::new();
  for (uuid, providers) in by_uuid {
    let total = count_by_uuid.get(&uuid).copied().unwrap_or(0);
    if providers.len() > 1 || total > 1 {
      conflicts.push(ConflictItem { uuid, providers });
    }
  }
  conflicts
}


/// 旧备份/旧配置导入：未知字段由 serde 默认忽略（computerUse、localMcp、
/// imChannels、browserBridge、proxyPools、externalAgents 等已删除字段不会
/// 导致导入失败）；非 Muse 账号及其群成员/单聊记录在此过滤掉。
fn camelize_keys(value: &mut Value) {
  match value {
    Value::Object(map) => {
      let keys: Vec<String> = map.keys().cloned().collect();
      for key in keys {
        if key.contains('_') {
          let mut camel = String::new();
          let mut upper = false;
          for ch in key.chars() {
            if ch == '_' {
              upper = true;
            } else if upper {
              camel.extend(ch.to_uppercase());
              upper = false;
            } else {
              camel.push(ch);
            }
          }
          if let Some(v) = map.remove(&key) {
            map.entry(camel).or_insert(v);
          }
        }
      }
      for v in map.values_mut() {
        camelize_keys(v);
      }
    }
    Value::Array(items) => {
      for v in items {
        camelize_keys(v);
      }
    }
    _ => {}
  }
}

fn recover_inflight(messages: &mut [GroupChatMessage]) {
  for msg in messages {
    match msg.status {
      GroupReplyStatus::Streaming if !msg.content.trim().is_empty() => {
        msg.status = GroupReplyStatus::Done;
      }
      GroupReplyStatus::Streaming | GroupReplyStatus::Sending | GroupReplyStatus::Queued => {
        msg.status = GroupReplyStatus::Error;
        if msg.error.is_none() {
          msg.error = Some("应用重启时该回复未完成".to_string());
        }
      }
      _ => {}
    }
  }
}

pub fn sanitize_store(mut store: AccountsStoreFile) -> (AccountsStoreFile, bool) {
  let mut dirty = store.version < STORE_VERSION;
  store.version = STORE_VERSION;
  let before = store.accounts.len();
  store.accounts.retain(|acc| acc.provider_id.is_muse() && normalize_uuid(&acc.uuid).is_some());
  for acc in &mut store.accounts {
    acc.uuid = normalize_uuid(&acc.uuid).unwrap_or_else(|| acc.uuid.clone());
    if acc.auth_state == AuthState::LoggedOut {
      acc.cookie_expires_at_ms = None;
      acc.cookie_session_only = false;
    }
    acc.account_email = acc.account_email.as_deref().and_then(normalize_account_email);
  }
  dirty |= store.accounts.len() != before;
  let valid: HashSet<String> = store.accounts.iter().map(|a| a.uuid.clone()).collect();
  let key_ok = |key: &AccountKey| key.provider_id.is_muse() && valid.contains(&key.uuid);
  if store.last_committed.as_ref().is_some_and(|k| !key_ok(k)) {
    store.last_committed = None;
    dirty = true;
  }
  store.pending_cleanup.retain(|k| key_ok(k));
  for group in &mut store.group_chats {
    let members_before = group.members.len();
    let mut seen = HashSet::new();
    group.members.retain(|k| key_ok(k) && seen.insert(k.uuid.clone()));
    group.member_roles.retain(|r| key_ok(&r.member));
    group.thread_bindings.retain(|b| key_ok(&b.member));
    for step in group.relay_templates.iter_mut().flat_map(|t| t.steps.iter_mut()) {
      let _ = step;
    }
    group.relay_templates.retain_mut(|t| {
      t.steps.retain(|s| key_ok(&s.member));
      !t.id.trim().is_empty()
    });
    if group.commander.as_ref().is_some_and(|k| !key_ok(k)) {
      group.commander = None;
    }
    group.shared_context = group.shared_context.trim().to_string();
    group.max_relay_hops = group.max_relay_hops.min(MAX_GROUP_RELAY_HOPS);
    for msg in &mut group.messages {
      if msg.sender.as_ref().is_some_and(|k| !k.provider_id.is_muse()) {
        msg.sender = None;
      }
      msg.targets.retain(|k| k.provider_id.is_muse());
    }
    recover_inflight(&mut group.messages);
    dirty |= group.members.len() != members_before;
  }
  let chats_before = store.direct_chats.len();
  store.direct_chats.retain(|chat| {
    chat.provider_id.as_ref().map_or(true, |p| p.is_muse()) && valid.contains(&chat.account_uuid)
  });
  for chat in &mut store.direct_chats {
    chat.provider_id = Some(ProviderId::muse());
    recover_inflight(&mut chat.messages);
    for topic in &mut chat.archived_topics {
      recover_inflight(&mut topic.messages);
    }
  }
  dirty |= store.direct_chats.len() != chats_before;
  let mut seen_notes = HashSet::new();
  store.notes.retain(|n| !n.id.trim().is_empty() && seen_notes.insert(n.id.clone()));
  store.notes.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms)));
  store.notes.truncate(500);
  if store.prompt_templates.is_empty() {
    store.prompt_templates = default_prompt_templates();
  }
  let settings = &mut store.settings;
  settings.ui_zoom_percent = normalize_ui_zoom_percent(settings.ui_zoom_percent);
  settings.max_warm_desktop_views = normalize_max_warm_desktop_views(settings.max_warm_desktop_views);
  settings.idle_reclaim_mins = normalize_idle_reclaim_mins(settings.idle_reclaim_mins);
  settings.reply_sound_preset = normalize_reply_sound_preset(&settings.reply_sound_preset);
  settings.provider_order.retain(|id| id == "muse");
  (store, dirty)
}

fn migrate_from_value(root: impl std::borrow::Borrow<Value>) -> Result<(AccountsStoreFile, bool), String> {
  let mut value = root.borrow().clone();
  if !value.is_object() {
    return Err("accounts.json 根节点不是对象".to_string());
  }
  camelize_keys(&mut value);
  // 旧版单聊字段名兼容
  if let Some(obj) = value.as_object_mut() {
    if !obj.contains_key("directChats") {
      if let Some(chats) = obj.remove("cueDirectChats") {
        obj.insert("directChats".to_string(), chats);
      }
    }
    if let Some(accounts) = obj.get_mut("accounts").and_then(|v| v.as_array_mut()) {
      for acc in accounts {
        if let Some(acc_obj) = acc.as_object_mut() {
          if !acc_obj.contains_key("uuid") {
            if let Some(id) = acc_obj.remove("id") {
              acc_obj.insert("uuid".to_string(), id);
            }
          }
          acc_obj.entry("providerId".to_string()).or_insert_with(|| Value::String("muse".to_string()));
        }
      }
    }
    if let Some(last) = obj.get("lastOpened").cloned() {
      obj.entry("lastCommitted".to_string()).or_insert(last);
    }
  }
  let store: AccountsStoreFile = serde_json::from_value(value)
    .map_err(|e| format!("账号配置解析失败: {e}"))?;
  Ok(sanitize_store(store))
}

/// 仅测试夹具：生产路径不再写明文 accounts.json（阶段3）。
#[cfg(test)]
pub fn save_store_atomic(path: &Path, store: &AccountsStoreFile) -> Result<(), String> {
  if let Some(parent) = path.parent() {
    fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
  }
  let bytes = serde_json::to_vec_pretty(store).map_err(|e| format!("序列化配置失败: {e}"))?;
  let tmp_name = format!(
    ".accounts.json.tmp.{}",
    Uuid::new_v4().simple()
  );
  let tmp_path = path.with_file_name(tmp_name);

  {
    let mut file = File::create(&tmp_path).map_err(|e| format!("创建临时配置文件失败: {e}"))?;
    file
      .write_all(&bytes)
      .map_err(|e| format!("写入临时配置文件失败: {e}"))?;
    file
      .sync_all()
      .map_err(|e| format!("同步临时配置文件失败: {e}"))?;
  }

  fs::rename(&tmp_path, path).map_err(|e| {
    let _ = fs::remove_file(&tmp_path);
    format!("原子替换 accounts.json 失败: {e}")
  })
}

fn read_legacy(path: &Path) -> Result<AccountsStoreFile, String> {
  let bytes = fs::read(path).map_err(|error| format!("读取旧账号文件失败：{error}"))?;
  let raw: Value = serde_json::from_slice(&bytes).map_err(|error| format!("旧账号文件格式错误：{error}"))?;
  let version = raw.get("version").map_or(Some(1), Value::as_u64)
    .ok_or_else(|| "旧账号文件版本无效".to_string())?;
  if version > u64::from(STORE_VERSION) || !raw.get("accounts").is_some_and(Value::is_array) {
    return Err("旧账号文件版本或账号列表无效".to_string());
  }
  let (store, _) = migrate_from_value(&raw)?;
  Ok(store)
}

pub fn load_or_migrate_store(path: &Path) -> LoadedAccountsStore {
  let (mut storage, mut store, mut startup_notice) = AccountStorage::open(path);
  let conflicts = detect_conflicts(&store.accounts);
  if !conflicts.is_empty() {
    store.last_committed = None;
    startup_notice = Some("检测到账号 UUID 归属冲突，已停留在管理页等待处理".to_string());
  }
  LoadedAccountsStore { storage, store, conflicts, startup_notice }
}

#[cfg(test)]
mod tests {
  use super::{migrate_from_value, GroupReplyStatus, STORE_VERSION};
  use serde_json::json;

  #[test]
  fn migrate_ignores_removed_fields_and_non_muse_accounts() {
    let raw = json!({
      "version": 2,
      "accounts": [
        { "providerId": "muse", "uuid": "00000000-0000-4000-8000-000000000001", "alias": "m1",
          "proxyUrl": "http://127.0.0.1:7890", "proxyPoolId": "p1" },
        { "providerId": "other", "uuid": "00000000-0000-4000-8000-000000000002", "alias": "h1" }
      ],
      "externalAgents": [{ "id": "x", "kind": "openai_api", "name": "a" }],
      "proxyPools": [{ "id": "p1", "name": "pool" }],
      "customProviders": [{ "id": "custom-abcd1234", "name": "s", "entryUrl": "https://example.com/" }],
      "settings": {
        "computerUse": { "enabled": true },
        "localMcp": { "enabled": true },
        "imChannels": [],
        "browserBridge": { "enabled": true },
        "uiZoomPercent": 40
      },
      "groupChats": [{
        "id": "g1", "name": "群",
        "members": [
          { "providerId": "muse", "uuid": "00000000-0000-4000-8000-000000000001" },
          { "providerId": "api", "uuid": "00000000-0000-4000-8000-000000000003" }
        ],
        "messages": [
          { "id": "m1", "role": "assistant", "content": "partial", "status": "streaming" },
          { "id": "m2", "role": "assistant", "content": "", "status": "sending" }
        ]
      }]
    });
    let (store, _) = migrate_from_value(raw).expect("旧备份应可导入");
    assert_eq!(store.accounts.len(), 1);
    assert_eq!(store.accounts[0].alias, "m1");
    assert!(!store.settings.ai_note_access_enabled);
    assert_eq!(store.settings.ui_zoom_percent, 70);
    assert_eq!(store.group_chats[0].members.len(), 1);
    assert_eq!(store.group_chats[0].messages[0].status, GroupReplyStatus::Done);
    assert_eq!(store.group_chats[0].messages[1].status, GroupReplyStatus::Error);
    assert_eq!(store.version, STORE_VERSION);
  }
}
