use crate::note_agent;
use crate::platform::{self, current_platform_name};
use crate::providers::{
  all_provider_infos, classify_top_level_url, is_verified_callback_origin, resolve_provider,
  NavigationDecision, ProviderId, ProviderInfo, ProviderSpec,
};
#[cfg(desktop)]
use crate::site_adapters::SiteAdapterConfig;
use crate::site_adapters::{self};
use crate::storage::GroupChatMessage;
use crate::storage::GroupThreadBinding;
#[cfg(desktop)]
use crate::storage::DirectApprovalOption;
use crate::storage::{
  base_account_key, detect_conflicts, load_or_migrate_store, normalize_idle_reclaim_mins,
  normalize_max_warm_desktop_views, normalize_reply_sound_preset, normalize_ui_zoom_percent,
  normalize_uuid, now_ms, AccountKey, AccountRecord, AccountStorage, AccountsStoreFile,
  AiNoteActionKind, AiNoteActionRecord, AiNoteActionStatus, AppSettings, AuthState, ConflictItem,
  DirectApprovalRequest, DirectChatRecord, DirectChatTopic, GroupAttachment, GroupChatRecord,
  GroupMediaAttachment, GroupMemberRole, GroupRelayTemplate, GroupRelayTemplateStep,
  GroupReplyStatus, GroupReplyTask, GroupSharedSkill, GroupTaskKind, GroupWorkflowMode,
  MAX_GROUP_RELAY_HOPS, MessageWrites, NoteRecord, PromptTemplate, QuotaDetail,
};
#[cfg_attr(not(desktop), allow(unused_imports))]
use serde::{Deserialize, Serialize};
#[cfg(desktop)]
use std::collections::VecDeque;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Mutex;
use url::Url;
use uuid::Uuid;

pub const APP_TITLE: &str = "双号台";
const MAX_GROUP_MEMBERS: usize = 30;
const BROWSER_LOGIN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);
const REVIEW_INLINE_CHAR_LIMIT: usize = 1200;
const REVIEW_FALLBACK_CHAR_LIMIT: usize = 4500;
#[cfg_attr(not(desktop), allow(dead_code))]
const AUTO_ROUTE_STICKY_MAX_USED_PCT: u8 = 85;
#[cfg_attr(not(desktop), allow(dead_code))]
const AUTO_ROUTE_COOLDOWN_MS: u64 = 120_000;
const LEFT_PANE_WIDTH: f64 = 340.0;
#[cfg_attr(not(desktop), allow(dead_code))]
const DESKTOP_WEBVIEW_TOP_OFFSET: f64 = 130.0;
#[cfg(desktop)]
const DESKTOP_RIGHT_DRAWER_WIDTH: f64 = 258.0;
#[cfg(desktop)]
const GROUP_MAX_CONCURRENT_WORKERS: usize = 6;
#[cfg(desktop)]
const MAX_CONCURRENT_PREWARMS: usize = 3;


mod webview_scripts;
use webview_scripts::*;

mod accounts;
mod auth;
mod local_sync;
mod direct_chat;
mod group_chat;
mod group_execution;
mod media_cache;
mod notes;
mod webview_lifecycle;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountPageError {
  pub provider_id: ProviderId,
  pub uuid: String,
  pub message: String,
}

#[cfg(desktop)]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopWebviewRectSpec {
  pub provider_id: String,
  pub uuid: String,
  pub x: f64,
  pub y: f64,
  pub width: f64,
  pub height: f64,
  #[serde(default)]
  pub zoom_percent: Option<u16>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerSnapshot {
  #[serde(default)]
  pub state_version: u64,
  pub platform: &'static str,
  pub providers: Vec<ProviderInfo>,
  pub accounts: Vec<AccountRecord>,
  pub selected_provider_id: ProviderId,
  pub active_account: Option<AccountKey>,
  pub switching_account: Option<AccountKey>,
  pub warm_accounts: Vec<AccountKey>,
  pub last_committed: Option<AccountKey>,
  pub pending_cleanup: Vec<AccountKey>,
  pub conflicts: Vec<ConflictItem>,
  pub notice: Option<String>,
  pub modal_active: bool,
  pub settings: AppSettings,
  pub global_shortcut_active: bool,
  pub global_shortcut_error: Option<String>,
  pub group_chats: Vec<GroupChatRecord>,
  pub history_starts: HashMap<String, usize>,
  pub active_group_id: Option<String>,
  pub direct_chats: Vec<DirectChatRecord>,
  pub account_errors: Vec<AccountPageError>,
  #[serde(default)]
  pub protocol_capture_enabled: bool,
  #[serde(default)]
  pub prompt_templates: Vec<PromptTemplate>,
  #[serde(default)]
  pub notes: Vec<NoteRecord>,
  #[serde(default)]
  pub local_device_id: String,
  #[serde(default)]
  pub local_device_name: String,
}



#[cfg(desktop)]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadNoticeEvent {
  pub id: u64,
  pub filename: String,
  pub status: &'static str,
  pub error: Option<String>,
}

#[cfg(desktop)]
struct WarmDesktopEntry {
  account_key: AccountKey,
  view_instance_id: u64,
  webview_label: String,
  popup_label: Option<String>,
  paint_ready: bool,
  readiness: tokio::sync::watch::Sender<Result<bool, String>>,
  staged_painted: bool,
  navigation_reached: bool,
  load_gen: Arc<AtomicU64>,
  last_url: Option<Url>,
  captured_identity_hint: Option<String>,
  watcher_running: bool,
  probe_notify: Arc<tokio::sync::Notify>,
  last_used_ms: u64,
  alive_flag: Arc<AtomicBool>,
  suspended: Arc<AtomicBool>,
}

struct ActiveSessionSlot {
  account_key: AccountKey,
  view_instance_id: u64,
  #[cfg_attr(desktop, allow(dead_code))]
  switch_seq: u64,
  committed: bool,
}

#[cfg_attr(not(desktop), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AccountQuotaEval {
  depleted: bool,
  sticky_ok: bool,
  tier: u8,
  effective_used_pct: u8,
}

#[cfg_attr(not(desktop), allow(dead_code))]
fn is_quota_value_depleted(val: &str) -> bool {
  val.contains("用尽")
    || val.contains("耗尽")
    || val.contains("DEPLETED")
    || val.contains("剩余 0")
    || val.contains("剩余0")
}

#[cfg_attr(not(desktop), allow(dead_code))]
fn is_quota_value_low(val: &str) -> bool {
  val.contains("偏低") || val.contains("LOW")
}

#[cfg_attr(not(desktop), allow(dead_code))]
fn evaluate_account_quota(acc: &AccountRecord) -> AccountQuotaEval {
  if let Some(d) = &acc.quota_detail {
    let plan_used = d.plan_used_percent.map(|p| p.min(100));
    let plan_val = d.plan_value.as_str();
    let plan_depleted = plan_used.is_some_and(|p| p >= 100) || is_quota_value_depleted(plan_val);
    let plan_low = !plan_depleted
      && (plan_used.is_some_and(|p| p >= AUTO_ROUTE_STICKY_MAX_USED_PCT)
        || is_quota_value_low(plan_val));

    let has_extra = d.extra_label.is_some()
      || d.extra_value.is_some()
      || d.extra_used_percent.is_some();
    let extra_used = d.extra_used_percent.map(|p| p.min(100));
    let extra_val = d.extra_value.as_deref().unwrap_or("");
    let extra_depleted = has_extra
      && (extra_used.is_some_and(|p| p >= 100) || is_quota_value_depleted(extra_val));
    let extra_low = has_extra
      && !extra_depleted
      && (extra_used.is_some_and(|p| p >= AUTO_ROUTE_STICKY_MAX_USED_PCT)
        || is_quota_value_low(extra_val));
    let extra_is_cap = d.extra_label.as_deref().is_some_and(|lbl| {
      let lower = lbl.to_ascii_lowercase();
      lbl.contains('月')
        || lbl.contains('周')
        || lower.contains("monthly")
        || lower.contains("weekly")
    });

    if extra_is_cap {
      if plan_depleted || extra_depleted {
        return AccountQuotaEval {
          depleted: true,
          sticky_ok: false,
          tier: 4,
          effective_used_pct: 100,
        };
      }
      let effective_used_pct = plan_used.unwrap_or(0).max(extra_used.unwrap_or(0));
      let low = plan_low || extra_low;
      return AccountQuotaEval {
        depleted: false,
        sticky_ok: !low,
        tier: if low { 1 } else { 0 },
        effective_used_pct,
      };
    }

    if plan_depleted {
      if !has_extra || extra_depleted {
        return AccountQuotaEval {
          depleted: true,
          sticky_ok: false,
          tier: 4,
          effective_used_pct: 100,
        };
      }
      return AccountQuotaEval {
        depleted: false,
        sticky_ok: !extra_low,
        tier: if extra_low { 2 } else { 1 },
        effective_used_pct: extra_used.unwrap_or(if extra_low { 90 } else { 50 }),
      };
    }

    let sticky_ok = !plan_low;
    let effective_used_pct = plan_used.unwrap_or(if plan_low { 90 } else { 50 });
    return AccountQuotaEval {
      depleted: false,
      sticky_ok,
      tier: if plan_low { 1 } else { 0 },
      effective_used_pct,
    };
  }

  if let Some(rem) = acc.quota_percent {
    let used = 100u8.saturating_sub(rem.min(100));
    if used >= 100 || acc.quota_text.as_deref().is_some_and(is_quota_value_depleted) {
      return AccountQuotaEval {
        depleted: true,
        sticky_ok: false,
        tier: 4,
        effective_used_pct: 100,
      };
    }
    let low = used >= AUTO_ROUTE_STICKY_MAX_USED_PCT
      || acc.quota_text.as_deref().is_some_and(is_quota_value_low);
    return AccountQuotaEval {
      depleted: false,
      sticky_ok: !low,
      tier: if low { 1 } else { 0 },
      effective_used_pct: used,
    };
  }

  if let Some(txt) = acc.quota_text.as_deref() {
    if is_quota_value_depleted(txt) {
      return AccountQuotaEval {
        depleted: true,
        sticky_ok: false,
        tier: 4,
        effective_used_pct: 100,
      };
    }
    if is_quota_value_low(txt) {
      return AccountQuotaEval {
        depleted: false,
        sticky_ok: false,
        tier: 1,
        effective_used_pct: 90,
      };
    }
  }

  AccountQuotaEval {
    depleted: false,
    sticky_ok: true,
    tier: 3,
    effective_used_pct: 50,
  }
}

impl InnerState {
  #[cfg(desktop)]
  fn should_apply_webview_bounds(&self, label: &str, rect: (i32, i32, u32, u32)) -> bool {
    let mut cache = self.desktop_layout_cache.lock().unwrap_or_else(|e| e.into_inner());
    let next = Some(rect);
    if cache.get(label) == Some(&next) {
      false
    } else {
      cache.insert(label.to_string(), next);
      true
    }
  }

  #[cfg(desktop)]
  fn should_hide_webview(&self, label: &str) -> bool {
    let mut cache = self.desktop_layout_cache.lock().unwrap_or_else(|e| e.into_inner());
    if cache.get(label) == Some(&None) {
      false
    } else {
      cache.insert(label.to_string(), None);
      true
    }
  }

  #[cfg(desktop)]
  pub(crate) fn invalidate_webview_layout_cache(&self, label: &str) {
    let mut cache = self.desktop_layout_cache.lock().unwrap_or_else(|e| e.into_inner());
    cache.remove(label);
    let mut zcache = self.desktop_extra_zoom_cache.lock().unwrap_or_else(|e| e.into_inner());
    zcache.remove(label);
  }

  #[cfg(desktop)]
  fn should_apply_extra_zoom(&self, label: &str, target_zoom: f64, base_zoom: f64) -> bool {
    let mut cache = self.desktop_extra_zoom_cache.lock().unwrap_or_else(|e| e.into_inner());
    let prev = cache.get(label).copied().unwrap_or(base_zoom);
    if (prev - target_zoom).abs() <= 0.001 {
      false
    } else {
      if (target_zoom - base_zoom).abs() <= 0.001 {
        cache.remove(label);
      } else {
        cache.insert(label.to_string(), target_zoom);
      }
      true
    }
  }

  #[cfg(desktop)]
  fn take_reset_extra_zoom(&self, label: &str, base_zoom: f64) -> bool {
    let mut cache = self.desktop_extra_zoom_cache.lock().unwrap_or_else(|e| e.into_inner());
    cache
      .remove(label)
      .is_some_and(|prev| (prev - base_zoom).abs() > 0.001)
  }

  #[cfg(desktop)]
  pub(crate) fn record_extra_zoom_cache(&self, label: &str, applied_zoom: f64, base_zoom: f64) {
    let mut cache = self.desktop_extra_zoom_cache.lock().unwrap_or_else(|e| e.into_inner());
    if (applied_zoom - base_zoom).abs() <= 0.001 {
      cache.remove(label);
    } else {
      cache.insert(label.to_string(), applied_zoom);
    }
  }

  #[cfg(desktop)]
  pub(crate) fn clear_extra_zoom_cache(&self) {
    let mut cache = self.desktop_extra_zoom_cache.lock().unwrap_or_else(|e| e.into_inner());
    cache.clear();
  }

  pub(crate) fn persist(&mut self) -> Result<(), String> {
    self.storage.save(&mut self.store, MessageWrites::All)
  }

  pub(crate) fn persist_metadata(&mut self) -> Result<(), String> {
    self.storage.save(&mut self.store, MessageWrites::Unchanged)
  }

  fn persist_message(&mut self, id: &str) -> Result<(), String> {
    self.storage.save(&mut self.store, MessageWrites::Only(id))
  }

  fn persist_or_notify(&mut self, changes: MessageWrites<'_>) {
    if let Err(error) = self.storage.save(&mut self.store, changes) {
      self.notice = Some(error);
    }
  }
}

pub(crate) struct InnerState {
  storage: AccountStorage,
  pub(crate) app_data_dir: PathBuf,
  pub(crate) store: AccountsStoreFile,
  conflicts: Vec<ConflictItem>,
  selected_provider_id: ProviderId,
  active_slot: Option<ActiveSessionSlot>,
  last_active_per_provider: HashMap<ProviderId, AccountKey>,
  #[cfg(desktop)]
  warm_pool: HashMap<AccountKey, WarmDesktopEntry>,
  #[cfg(desktop)]
  prewarm_failed: HashSet<AccountKey>,
  #[cfg(desktop)]
  cookie_checked_at: HashMap<AccountKey, u64>,
  #[cfg(desktop)]
  in_flight_group_members: HashMap<AccountKey, usize>,
  recent_muse_activity_ms: HashMap<AccountKey, u64>,
  group_context_synced: HashMap<(String, AccountKey), (u64, u64)>,
  group_member_context_ids: HashMap<(String, AccountKey), HashSet<String>>,
  group_member_locks: HashMap<AccountKey, Arc<tokio::sync::Mutex<()>>>,
  group_commander_locks: HashMap<(String, String), std::sync::Weak<tokio::sync::Mutex<()>>>,
  #[cfg_attr(not(desktop), allow(dead_code))]
  group_channel_last_account: HashMap<(String, ProviderId), AccountKey>,
  #[cfg_attr(not(desktop), allow(dead_code))]
  account_last_assigned_ms: HashMap<AccountKey, u64>,
  #[cfg_attr(not(desktop), allow(dead_code))]
  account_cooldown_until_ms: HashMap<AccountKey, u64>,
  account_page_errors: HashMap<AccountKey, String>,
  cookie_identity_hints: HashMap<AccountKey, String>,
  recent_synced_cookie_keys: HashMap<AccountKey, u64>,
  pub(crate) notice: Option<String>,
  modal_active: bool,
  #[cfg_attr(not(desktop), allow(dead_code))]
  desktop_drawer_open: bool,
  #[cfg_attr(not(desktop), allow(dead_code))]
  desktop_left_pane_width: f64,
  #[cfg_attr(not(desktop), allow(dead_code))]
  desktop_top_offset: f64,
  #[cfg_attr(not(desktop), allow(dead_code))]
  desktop_right_inset: f64,
  #[cfg_attr(not(desktop), allow(dead_code))]
  desktop_bottom_inset: f64,
  #[cfg_attr(not(desktop), allow(dead_code))]
  desktop_css_zoom_x: f64,
  #[cfg_attr(not(desktop), allow(dead_code))]
  desktop_css_zoom_y: f64,
  #[cfg(desktop)]
  #[allow(dead_code)]
  desktop_extra_webviews: Vec<(AccountKey, f64, f64, f64, f64, Option<f64>)>,
  #[cfg(desktop)]
  #[allow(dead_code)]
  desktop_extra_blocked: bool,
  #[cfg(desktop)]
  desktop_layout_cache: std::sync::Mutex<HashMap<String, Option<(i32, i32, u32, u32)>>>,
  #[cfg(desktop)]
  desktop_extra_zoom_cache: std::sync::Mutex<HashMap<String, f64>>,
  global_shortcut_active: bool,
  global_shortcut_error: Option<String>,
  active_group_id: Option<String>,
  lan_sync_cancel: Option<tokio::sync::oneshot::Sender<()>>,
  pending_open_urls: HashMap<AccountKey, String>,
  protocol_capture_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedMediaPayload {
  pub filename: String,
  pub mime_type: String,
  pub size_bytes: u64,
  pub data_base64: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub text_content: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProtocolCaptureResponse {
  pub filename: String,
  pub saved_path: Option<String>,
  pub app_data_path: String,
  pub download_id: Option<u64>,
  pub entry_count: usize,
  pub script_hint_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSyncBundleResponse {
  pub snapshot: ManagerSnapshot,
  pub summary: crate::sync_bundle::SyncImportSummary,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportChatMarkdownResponse {
  pub filename: String,
  pub saved_path: Option<String>,
  pub download_id: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanQrResult {
  pub content: String,
  pub cancelled: bool,
}









const MAX_PROTOCOL_AUTO_APPROVALS: usize = 24;

fn merge_protocol_reply_text(base: &str, incoming: &str) -> String {
  if base.trim().is_empty() {
    incoming.to_string()
  } else if incoming.trim().is_empty() {
    base.to_string()
  } else if incoming.starts_with(base) {
    incoming.to_string()
  } else {
    format!("{}\n\n{}", base.trim_end(), incoming)
  }
}

fn contains_ascii_word_phrase(haystack_lower: &str, phrase: &str) -> bool {
  let bytes = haystack_lower.as_bytes();
  let mut offset = 0usize;
  while let Some(pos) = haystack_lower[offset..].find(phrase) {
    let start = offset + pos;
    let end = start + phrase.len();
    let before_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
    let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
    if before_ok && after_ok {
      return true;
    }
    offset = start + 1;
  }
  false
}

fn is_dangerous_protocol_approval(approval: &DirectApprovalRequest) -> bool {
  if approval
    .options
    .iter()
    .any(|o| o.decision.trim_start().starts_with('{') || o.decision.contains("secretId"))
  {
    return true;
  }
  let hint = approval.display_hint.as_deref().unwrap_or("");
  let combined = format!("{} {}", approval.summary, hint);
  let cjk_terms = [
    "删除",
    "移除",
    "注销",
    "清空",
    "退出登录",
    "退出账户",
    "确认退出",
    "支付",
    "付款",
    "购买",
    "订阅",
    "充值",
    "转账",
    "密码",
    "更改邮箱",
    "停用",
    "封禁",
    "银行卡",
    "信用卡",
  ];
  if cjk_terms.iter().any(|t| combined.contains(t)) {
    return true;
  }
  let lower = combined.to_ascii_lowercase();
  let ascii_terms = [
    "delete",
    "remove",
    "logout",
    "log out",
    "sign out",
    "payment",
    "purchase",
    "billing",
    "checkout",
    "subscribe",
    "charge",
    "transfer",
    "password",
    "deactivate",
    "reset account",
    "cardfill",
    "card_fill",
    "credit card",
    "credential",
    "credential_selection_required",
    "vault_preapproval",
    "stripe_link_checkout_approval",
    "payment_checkout",
    "fill_envelope",
    "oauth_revoke",
    "account_delete",
    "rm -rf",
    "format_disk",
  ];
  ascii_terms
    .iter()
    .any(|t| contains_ascii_word_phrase(&lower, t))
}

pub(super) fn is_negative_approval_decision(raw: &str) -> bool {
  let clean = raw.trim();
  if clean.is_empty() {
    return false;
  }
  let low = clean.to_ascii_lowercase();
  low.contains("deny")
    || low.contains("reject")
    || low.contains("cancel")
    || low.contains("decline")
    || low.contains("block")
    || low.contains("refuse")
    || clean.contains("拒绝")
    || clean.contains("取消")
    || clean.contains("不允许")
    || clean.contains("不批准")
}

fn pick_protocol_auto_approve_decision(
  provider_id: &ProviderId,
  approval: &DirectApprovalRequest,
) -> Option<String> {
  if is_dangerous_protocol_approval(approval) {
    return None;
  }
  if !provider_id.is_muse() {
    return None;
  }
  for target in [
    "allow_always",
    "allow_always_scoped",
    "always_allow",
    "approve_always",
    "always_approve",
    "allow_forever",
    "allow_permanent",
    "permit_always",
  ] {
    if let Some(opt) = approval
      .options
      .iter()
      .find(|o| !o.destructive && o.decision.trim().eq_ignore_ascii_case(target))
    {
      return Some(opt.decision.clone());
    }
  }
  let is_negative_text = |raw: &str| {
    let low = raw.to_ascii_lowercase();
    low.contains("deny")
      || low.contains("reject")
      || low.contains("block")
      || low.contains("decline")
      || low.contains("cancel")
      || low.contains("never")
      || raw.contains("拒绝")
      || raw.contains("不允许")
      || raw.contains("不批准")
      || raw.contains("禁止")
      || raw.contains("取消")
  };
  if let Some(opt) = approval.options.iter().find(|o| {
    if o.destructive || is_negative_text(&o.label) || is_negative_text(&o.decision) {
      return false;
    }
    let lbl = o.label.to_ascii_lowercase();
    o.label.contains("永久")
      || o.label.contains("始终")
      || o.label.contains("总是")
      || lbl.contains("always")
      || lbl.contains("forever")
      || lbl.contains("permanent")
  }) {
    return Some(opt.decision.clone());
  }
  for target in [
    "allow_session",
    "approve_session",
    "allow_conversation",
    "allow_once",
    "approve",
    "allow",
    "approve_once",
    "allow_this_time",
    "grant",
    "accept",
    "confirm",
  ] {
    if let Some(opt) = approval
      .options
      .iter()
      .find(|o| !o.destructive && o.decision.trim().eq_ignore_ascii_case(target))
    {
      return Some(opt.decision.clone());
    }
  }
  if let Some(opt) = approval.options.iter().find(|o| {
    if o.destructive || is_negative_text(&o.label) || is_negative_text(&o.decision) {
      return false;
    }
    let dec_low = o.decision.trim().to_ascii_lowercase();
    let lbl_low = o.label.trim().to_ascii_lowercase();
    dec_low.starts_with("allow")
      || dec_low.starts_with("approve")
      || matches!(dec_low.as_str(), "yes" | "ok" | "continue" | "confirm" | "accept")
      || o.label.contains("允许")
      || o.label.contains("同意")
      || o.label.contains("确认")
      || o.label.contains("继续")
      || o.label.contains("批准")
      || lbl_low == "yes"
      || lbl_low == "ok"
      || lbl_low == "continue"
  }) {
    return Some(opt.decision.clone());
  }
  if approval.options.is_empty() && provider_id.is_muse() {
    return Some("allow_once".to_string());
  }
  None
}

fn pick_muse_auto_approve_decision(approval: &DirectApprovalRequest) -> Option<String> {
  pick_protocol_auto_approve_decision(&ProviderId::muse(), approval)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn auto_resolve_protocol_approvals(
  provider_id: &ProviderId,
  cookie_header: &str,
  bound_thread_url: Option<&str>,
  auto_approve_flag: &AtomicBool,
  allow_auto_approve: bool,
  initial_outcome: crate::protocol_client::ProtocolOutcome<crate::protocol_client::ProtocolReply>,
  progress_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
) -> crate::protocol_client::ProtocolOutcome<crate::protocol_client::ProtocolReply> {
  if !allow_auto_approve || !provider_id.is_muse() {
    return initial_outcome;
  }
  let mut base_text = String::new();
  let mut last_thread_url = bound_thread_url.map(ToString::to_string);
  let mut seen_ids = HashSet::new();
  let mut rounds = 0usize;
  let mut outcome = initial_outcome;

  while let crate::protocol_client::ProtocolOutcome::NeedsApproval {
    partial_text,
    thread_url,
    approval,
  } = outcome
  {
    base_text = merge_protocol_reply_text(&base_text, &partial_text);
    if let Some(u) = thread_url {
      last_thread_url = Some(u);
    }
    if !auto_approve_flag.load(Ordering::SeqCst)
      || rounds >= MAX_PROTOCOL_AUTO_APPROVALS
      || approval.approval_id.trim().is_empty()
      || !seen_ids.insert(approval.approval_id.clone())
    {
      return crate::protocol_client::ProtocolOutcome::NeedsApproval {
        partial_text: base_text,
        thread_url: last_thread_url,
        approval,
      };
    }
    let Some(decision) = pick_protocol_auto_approve_decision(provider_id, &approval) else {
      return crate::protocol_client::ProtocolOutcome::NeedsApproval {
        partial_text: base_text,
        thread_url: last_thread_url,
        approval,
      };
    };
    rounds += 1;
    crate::log_sanitized!(
      "[protocol-auto-approve] {:?} round={} aid={} decision={}",
      provider_id, rounds, approval.approval_id, decision
    );

    let (step_tx, step_handle) = if let Some(ref outer_tx) = progress_tx {
      let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
      let outer = outer_tx.clone();
      let base_snapshot = base_text.clone();
      let handle = tauri::async_runtime::spawn(async move {
        while let Some(chunk) = rx.recv().await {
          let _ = outer.send(merge_protocol_reply_text(&base_snapshot, &chunk));
        }
      });
      (Some(tx), Some(handle))
    } else {
      (None, None)
    };

    let next_outcome = {
      let muse_sid = last_thread_url
        .as_deref()
        .and_then(crate::protocol_muse::parse_muse_session_id_from_thread_url)
        .or_else(|| {
          approval
            .conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
        });
      let pick_fn = |req: &DirectApprovalRequest| {
        pick_protocol_auto_approve_decision(&ProviderId::muse(), req)
      };
      let inline_aa = crate::protocol_muse::MuseInlineAutoApprove {
        enabled: auto_approve_flag,
        max_rounds: MAX_PROTOCOL_AUTO_APPROVALS,
        pick_decision: &pick_fn,
      };
      Box::pin(crate::protocol_muse::resolve_approval_and_resume_in_session_with_auto_approve(
        cookie_header,
        muse_sid.as_deref(),
        &approval.approval_id,
        &decision,
        approval.message_revision,
        approval.allow_always_scope.as_deref(),
        Some(&seen_ids),
        step_tx,
        Some(&inline_aa),
      ))
      .await
    };

    if let Some(handle) = step_handle {
      let _ = handle.await;
    }
    outcome = next_outcome;
  }

  match outcome {
    crate::protocol_client::ProtocolOutcome::Ok(mut reply) => {
      reply.text = merge_protocol_reply_text(&base_text, &reply.text);
      if reply.thread_url.is_none() {
        reply.thread_url = last_thread_url;
      }
      crate::protocol_client::ProtocolOutcome::Ok(reply)
    }
    other => other,
  }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationClickTarget {
  pub kind: String,
  pub provider_id: Option<String>,
  pub account_uuid: Option<String>,
  pub group_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiReplyNotificationPayload {
  pub kind: String,
  pub title: String,
  pub body: String,
  pub provider_id: Option<String>,
  pub account_uuid: Option<String>,
  pub group_id: Option<String>,
  pub play_sound: bool,
  pub show_popup: bool,
  pub only_when_background: bool,
  pub window_focused: bool,
}

pub struct SessionManager {
  current_seq: Arc<AtomicU64>,
  active_view_id: Arc<AtomicU64>,
  #[cfg(desktop)]
  visible_extra_view_ids: Arc<std::sync::Mutex<HashSet<u64>>>,
  view_counter: AtomicU64,
  last_sync_timestamp: AtomicU64,
  quota_refresh_running: AtomicBool,
  /// 额度同步失败退避：key -> (连续失败次数, 下次允许重试时间 ms)
  quota_retry_state: std::sync::Mutex<HashMap<AccountKey, (u32, u64)>>,
  minimize_to_tray: AtomicBool,
  pub(crate) auto_approve: AtomicBool,
  ui_zoom_percent: AtomicU16,
  protocol_capture: AtomicBool,
  main_window_focused: AtomicBool,
  ui_english: AtomicBool,
  notification_seq: std::sync::atomic::AtomicI32,
  notification_targets: std::sync::Mutex<HashMap<i32, NotificationClickTarget>>,
  alerted_account_states: std::sync::Mutex<HashSet<(AccountKey, String)>>,
  cookie_spec_cache: std::sync::Mutex<HashMap<String, Vec<crate::platform::ImportedCookieSpec>>>,
  #[cfg(desktop)]
  download_counter: AtomicU64,
  #[cfg(desktop)]
  recent_downloads: std::sync::Mutex<HashMap<u64, PathBuf>>,
  #[cfg(desktop)]
  download_directory: std::sync::RwLock<Option<PathBuf>>,
  #[cfg(desktop)]
  group_worker_semaphore: Arc<tokio::sync::Semaphore>,
  #[cfg(windows)]
  windows_cookie_read_semaphore: Arc<tokio::sync::Semaphore>,
  protocol_cookie_read_lock: tokio::sync::Mutex<()>,
  windows_protocol_cookie_cache: std::sync::Mutex<HashMap<AccountKey, (String, u64)>>,
  direct_inflight_cancels:
    std::sync::Mutex<HashMap<(ProviderId, String, String), tokio::sync::oneshot::Sender<()>>>,
  group_muse_watchers: std::sync::Mutex<HashMap<(String, String), tokio::sync::watch::Sender<bool>>>,
  group_webview_interactions:
    std::sync::Mutex<HashMap<String, tokio::sync::oneshot::Sender<(String, Option<String>)>>>,
  group_stop_versions: std::sync::Mutex<HashMap<String, u64>>,
  in_flight_protocol_muse: std::sync::Mutex<HashMap<AccountKey, usize>>,
  pub(crate) inner: Mutex<InnerState>,
}

struct MuseInFlightGuard<'a> {
  map: &'a std::sync::Mutex<HashMap<AccountKey, usize>>,
  key: AccountKey,
}

impl<'a> MuseInFlightGuard<'a> {
  fn enter(map: &'a std::sync::Mutex<HashMap<AccountKey, usize>>, key: AccountKey) -> Self {
    if let Ok(mut guard) = map.lock() {
      *guard.entry(key.clone()).or_insert(0) += 1;
    }
    Self { map, key }
  }
}

impl Drop for MuseInFlightGuard<'_> {
  fn drop(&mut self) {
    if let Ok(mut guard) = self.map.lock() {
      if let Some(cnt) = guard.get_mut(&self.key) {
        *cnt = cnt.saturating_sub(1);
        if *cnt == 0 {
          guard.remove(&self.key);
        }
      }
    }
  }
}

impl SessionManager {
  pub fn new(app_data_dir: PathBuf) -> Self {
    crate::observability::init(app_data_dir.clone());
    // Windows 首次启动收紧数据目录 ACL（后台执行，失败不阻断）。
    crate::secret_store::ensure_app_data_acl(&app_data_dir);
    let mut loaded = load_or_migrate_store(&app_data_dir.join("accounts.json"));
    crate::observability::log_event(
      "INFO",
      "app",
      &format!(
        "startup version={} platform={} arch={}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
      ),
    );
    let mut startup_store_dirty = false;
    let prev_device_id = loaded.store.settings.local_device_id.clone();
    let _local_device_id = loaded.store.settings.ensure_local_device_id();
    if loaded.store.settings.local_device_id != prev_device_id {
      startup_store_dirty = true;
    }
    if startup_store_dirty && loaded.storage.error().is_none() {
      if let Err(error) = loaded.storage.save(&mut loaded.store, MessageWrites::Unchanged) {
        loaded.startup_notice = Some(error);
      }
    }
    let initial_minimize = loaded.store.settings.minimize_to_tray;
    #[cfg(desktop)]
    crate::platform::set_prevent_sleep(loaded.store.settings.prevent_sleep);
    let initial_auto_approve = loaded.store.settings.auto_approve;
    let initial_ui_zoom = normalize_ui_zoom_percent(loaded.store.settings.ui_zoom_percent);
    let initial_provider = loaded
      .store
      .last_committed
      .as_ref()
      .map(|k| k.provider_id.clone())
      .filter(|pid| {
        resolve_provider(pid).is_some_and(|spec| spec.info.enabled)
      })
      .unwrap_or_else(ProviderId::muse);
    Self {
      current_seq: Arc::new(AtomicU64::new(1)),
      active_view_id: Arc::new(AtomicU64::new(0)),
      #[cfg(desktop)]
      visible_extra_view_ids: Arc::new(std::sync::Mutex::new(HashSet::new())),
      view_counter: AtomicU64::new(1),
      last_sync_timestamp: AtomicU64::new(0),
      quota_refresh_running: AtomicBool::new(false),
      quota_retry_state: std::sync::Mutex::new(HashMap::new()),
      minimize_to_tray: AtomicBool::new(initial_minimize),
      auto_approve: AtomicBool::new(initial_auto_approve),
      ui_zoom_percent: AtomicU16::new(initial_ui_zoom),
      protocol_capture: AtomicBool::new(false),
      main_window_focused: AtomicBool::new(true),
      ui_english: AtomicBool::new(false),
      notification_seq: std::sync::atomic::AtomicI32::new(100),
      notification_targets: std::sync::Mutex::new(HashMap::new()),
      alerted_account_states: std::sync::Mutex::new(HashSet::new()),
      cookie_spec_cache: std::sync::Mutex::new(HashMap::new()),
      #[cfg(desktop)]
      download_counter: AtomicU64::new(1),
      #[cfg(desktop)]
      recent_downloads: std::sync::Mutex::new(HashMap::new()),
      #[cfg(desktop)]
      download_directory: std::sync::RwLock::new(loaded.store.settings.download_directory.clone()),
      #[cfg(desktop)]
      group_worker_semaphore: Arc::new(tokio::sync::Semaphore::new(GROUP_MAX_CONCURRENT_WORKERS)),
      #[cfg(windows)]
      windows_cookie_read_semaphore: Arc::new(tokio::sync::Semaphore::new(2)),
      protocol_cookie_read_lock: tokio::sync::Mutex::new(()),
      windows_protocol_cookie_cache: std::sync::Mutex::new(HashMap::new()),
      direct_inflight_cancels: std::sync::Mutex::new(HashMap::new()),
      group_muse_watchers: std::sync::Mutex::new(HashMap::new()),
      group_webview_interactions: std::sync::Mutex::new(HashMap::new()),
      group_stop_versions: std::sync::Mutex::new(HashMap::new()),
      in_flight_protocol_muse: std::sync::Mutex::new(HashMap::new()),
      inner: Mutex::new(InnerState {
        storage: loaded.storage,
        app_data_dir,
        store: loaded.store,
        conflicts: loaded.conflicts,
        selected_provider_id: initial_provider,
        active_slot: None,
        last_active_per_provider: HashMap::new(),
        #[cfg(desktop)]
        warm_pool: HashMap::new(),
        #[cfg(desktop)]
        prewarm_failed: HashSet::new(),
        #[cfg(desktop)]
        cookie_checked_at: HashMap::new(),
        #[cfg(desktop)]
        in_flight_group_members: HashMap::new(),
        recent_muse_activity_ms: HashMap::new(),
        group_context_synced: HashMap::new(),
        group_member_context_ids: HashMap::new(),
        group_member_locks: HashMap::new(),
        group_commander_locks: HashMap::new(),
        group_channel_last_account: HashMap::new(),
        account_last_assigned_ms: HashMap::new(),
        account_cooldown_until_ms: HashMap::new(),
        account_page_errors: HashMap::new(),
        cookie_identity_hints: HashMap::new(),
        recent_synced_cookie_keys: HashMap::new(),
        notice: loaded.startup_notice,
        modal_active: false,
        desktop_drawer_open: false,
        desktop_left_pane_width: LEFT_PANE_WIDTH,
        desktop_top_offset: DESKTOP_WEBVIEW_TOP_OFFSET,
        desktop_right_inset: 0.0,
        desktop_bottom_inset: 0.0,
        desktop_css_zoom_x: (initial_ui_zoom as f64) / 100.0,
        desktop_css_zoom_y: (initial_ui_zoom as f64) / 100.0,
        #[cfg(desktop)]
        desktop_extra_webviews: Vec::new(),
        #[cfg(desktop)]
        desktop_extra_blocked: false,
        #[cfg(desktop)]
        desktop_layout_cache: std::sync::Mutex::new(HashMap::new()),
        #[cfg(desktop)]
        desktop_extra_zoom_cache: std::sync::Mutex::new(HashMap::new()),
        global_shortcut_active: false,
        global_shortcut_error: None,
        active_group_id: None,
        lan_sync_cancel: None,
        pending_open_urls: HashMap::new(),
        protocol_capture_enabled: false,
      }),
    }
  }

  pub(super) fn group_stop_version(&self, group_id: &str) -> u64 {
    self
      .group_stop_versions
      .lock()
      .unwrap_or_else(|e| e.into_inner())
      .get(group_id)
      .copied()
      .unwrap_or(0)
  }

  pub(super) fn bump_group_stop_version(&self, group_id: &str) -> u64 {
    let mut map = self
      .group_stop_versions
      .lock()
      .unwrap_or_else(|e| e.into_inner());
    let next = map.get(group_id).copied().unwrap_or(0).saturating_add(1);
    map.insert(group_id.to_string(), next);
    next
  }

  pub(crate) async fn acquire_account_protocol_channel(
    &self,
    key: &AccountKey,
  ) -> Option<tokio::sync::OwnedMutexGuard<()>> {
    let lock = {
      let mut locked = self.inner.lock().await;
      Arc::clone(locked.group_member_locks.entry(base_account_key(key)).or_default())
    };
    Some(lock.lock_owned().await)
  }

  #[allow(dead_code)]
  pub(crate) async fn lock_muse_turn(
    &self,
    key: &AccountKey,
  ) -> Option<tokio::sync::OwnedMutexGuard<()>> {
    self.acquire_account_protocol_channel(key).await
  }

  async fn send_muse_protocol_with_tracking(
    &self,
    key: &AccountKey,
    cookie_header: &str,
    prompt: &str,
    attachments: &[crate::protocol_client::DirectUploadAttachment],
    progress_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    checkpoint: Option<crate::protocol_client::SubmissionCheckpoint<'_, bool>>,
  ) -> crate::protocol_client::ProtocolOutcome<crate::protocol_client::ProtocolReply> {
    let base_key = base_account_key(key);
    let _in_flight_guard = MuseInFlightGuard::enter(&self.in_flight_protocol_muse, base_key.clone());
    {
      let mut locked = self.inner.lock().await;
      locked.recent_muse_activity_ms.insert(base_key.clone(), now_ms());
    }
    let muse_auto = crate::protocol_muse::MuseInlineAutoApprove {
      enabled: &self.auto_approve,
      max_rounds: MAX_PROTOCOL_AUTO_APPROVALS,
      pick_decision: &pick_muse_auto_approve_decision,
    };
    let res = Box::pin(crate::protocol_muse::send_and_stream_reply_with_auto_approve(
      cookie_header,
      prompt,
      attachments,
      progress_tx,
      Some(&muse_auto),
      checkpoint,
    ))
    .await;
    drop(_in_flight_guard);
    let mut locked = self.inner.lock().await;
    let now = now_ms();
    locked.recent_muse_activity_ms.insert(base_key, now);
    locked
      .recent_muse_activity_ms
      .retain(|_, ts| now.saturating_sub(*ts) <= 300_000);
    res
  }

  #[allow(clippy::too_many_arguments)]
  pub(crate) async fn send_muse_side_chat_with_tracking(
    &self,
    key: &AccountKey,
    title: &str,
    cookie_header: &str,
    prompt: &str,
    attachments: &[crate::protocol_client::DirectUploadAttachment],
    progress_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    checkpoint: Option<crate::protocol_client::SubmissionCheckpoint<'_, bool>>,
  ) -> crate::protocol_client::ProtocolOutcome<crate::protocol_client::ProtocolReply> {
    let base_key = base_account_key(key);
    let _in_flight_guard = MuseInFlightGuard::enter(&self.in_flight_protocol_muse, base_key.clone());
    {
      let mut locked = self.inner.lock().await;
      locked.recent_muse_activity_ms.insert(base_key.clone(), now_ms());
    }
    let muse_auto = crate::protocol_muse::MuseInlineAutoApprove {
      enabled: &self.auto_approve,
      max_rounds: MAX_PROTOCOL_AUTO_APPROVALS,
      pick_decision: &pick_muse_auto_approve_decision,
    };
    let res = Box::pin(crate::protocol_muse::send_side_chat_stream_reply(
      &key.uuid,
      title,
      cookie_header,
      prompt,
      attachments,
      progress_tx,
      Some(&muse_auto),
      checkpoint,
    ))
    .await;
    drop(_in_flight_guard);
    let mut locked = self.inner.lock().await;
    let now = now_ms();
    locked.recent_muse_activity_ms.insert(base_key, now);
    locked
      .recent_muse_activity_ms
      .retain(|_, ts| now.saturating_sub(*ts) <= 300_000);
    res
  }

  #[allow(clippy::too_many_arguments)]
  pub(crate) async fn send_muse_group_protocol_with_tracking(
    &self,
    key: &AccountKey,
    group_title: &str,
    bound_thread_url: Option<&str>,
    cookie_header: &str,
    prompt: &str,
    attachments: &[crate::protocol_client::DirectUploadAttachment],
    progress_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    checkpoint: Option<crate::protocol_client::SubmissionCheckpoint<'_, bool>>,
  ) -> crate::protocol_client::ProtocolOutcome<crate::protocol_client::ProtocolReply> {
    let base_key = base_account_key(key);
    let _in_flight_guard = MuseInFlightGuard::enter(&self.in_flight_protocol_muse, base_key.clone());
    {
      let mut locked = self.inner.lock().await;
      locked.recent_muse_activity_ms.insert(base_key.clone(), now_ms());
    }
    let muse_auto = crate::protocol_muse::MuseInlineAutoApprove {
      enabled: &self.auto_approve,
      max_rounds: MAX_PROTOCOL_AUTO_APPROVALS,
      pick_decision: &pick_muse_auto_approve_decision,
    };
    let res = Box::pin(crate::protocol_muse::send_group_session_stream_reply(
      &key.uuid,
      group_title,
      bound_thread_url,
      cookie_header,
      prompt,
      attachments,
      progress_tx,
      Some(&muse_auto),
      checkpoint,
    ))
    .await;
    drop(_in_flight_guard);
    let mut locked = self.inner.lock().await;
    let now = now_ms();
    locked.recent_muse_activity_ms.insert(base_key, now);
    locked
      .recent_muse_activity_ms
      .retain(|_, ts| now.saturating_sub(*ts) <= 300_000);
    res
  }

  #[allow(clippy::too_many_arguments)]
  pub(crate) async fn resolve_muse_approval_with_tracking(
    &self,
    key: &AccountKey,
    cookie_header: &str,
    session_id: Option<&str>,
    approval_id: &str,
    decision: &str,
    expected_message_revision: Option<i64>,
    allow_always_scope: Option<&str>,
    progress_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    allow_inline_auto: bool,
  ) -> crate::protocol_client::ProtocolOutcome<crate::protocol_client::ProtocolReply> {
    let base_key = base_account_key(key);
    let _in_flight_guard = MuseInFlightGuard::enter(&self.in_flight_protocol_muse, base_key.clone());
    {
      let mut locked = self.inner.lock().await;
      locked.recent_muse_activity_ms.insert(base_key.clone(), now_ms());
    }
    let muse_auto = crate::protocol_muse::MuseInlineAutoApprove {
      enabled: &self.auto_approve,
      max_rounds: MAX_PROTOCOL_AUTO_APPROVALS,
      pick_decision: &pick_muse_auto_approve_decision,
    };
    let res = Box::pin(crate::protocol_muse::resolve_approval_and_resume_in_session_with_auto_approve(
      cookie_header,
      session_id,
      approval_id,
      decision,
      expected_message_revision,
      allow_always_scope,
      None,
      progress_tx,
      allow_inline_auto.then_some(&muse_auto),
    ))
    .await;
    drop(_in_flight_guard);
    let mut locked = self.inner.lock().await;
    let now = now_ms();
    locked.recent_muse_activity_ms.insert(base_key, now);
    locked
      .recent_muse_activity_ms
      .retain(|_, ts| now.saturating_sub(*ts) <= 300_000);
    res
  }

  fn start_webview_auto_approve_watcher(self: &Arc<Self>, app: AppHandle) {
    let mgr = Arc::clone(self);
    tauri::async_runtime::spawn(async move {
      let triggered_waiting: Arc<std::sync::Mutex<HashMap<(String, String), std::time::Instant>>> =
        Arc::new(std::sync::Mutex::new(HashMap::new()));
      let msg_auto_counts: Arc<std::sync::Mutex<HashMap<String, usize>>> =
        Arc::new(std::sync::Mutex::new(HashMap::new()));
      let mut idle_empty_polls: u32 = 0;
      let mut last_target_sig: Vec<AccountKey> = Vec::new();
      let mut last_cold_muse_sweep: Option<std::time::Instant> = None;
      let mut cold_backoff: HashMap<AccountKey, (u32, std::time::Instant)> = HashMap::new();
      let mut cold_cursor: usize = 0;
      loop {
        if !mgr.auto_approve.load(Ordering::SeqCst) {
          if let Ok(mut g) = triggered_waiting.lock() {
            g.clear();
          }
          if let Ok(mut c) = msg_auto_counts.lock() {
            c.clear();
          }
          idle_empty_polls = 0;
          last_target_sig.clear();
          last_cold_muse_sweep = None;
          cold_backoff.clear();
          cold_cursor = 0;
          tokio::time::sleep(std::time::Duration::from_secs(2)).await;
          continue;
        }
        if let Ok(mut g) = triggered_waiting.lock() {
          g.retain(|_, ts| ts.elapsed() < std::time::Duration::from_secs(120));
          if g.len() > 256 {
            g.clear();
          }
        }
        if let Ok(mut c) = msg_auto_counts.lock() {
          if c.len() > 256 {
            c.clear();
          }
        }
        let now = now_ms();
        let (
          targets,
          cold_targets_set,
          pending_group_approvals,
          pending_direct_approvals,
          resolving_muse_accounts,
          target_sig,
          has_hot_muse_activity,
        ) = {
          let locked = mgr.inner.lock().await;
          let mut seen = HashSet::new();
          let mut out: Vec<AccountKey> = Vec::new();
          let mut group_ap: Vec<(String, String, String, String)> = Vec::new();
          let mut direct_ap: Vec<(ProviderId, String, String, String, String)> = Vec::new();
          let mut resolving_muse: HashSet<AccountKey> = mgr
            .in_flight_protocol_muse
            .lock()
            .map(|g| g.keys().cloned().collect())
            .unwrap_or_default();

          let mut push_muse_target = |key: &AccountKey, require_webview: bool| {
            let base = base_account_key(key);
            if !base.provider_id.is_muse() || !seen.insert(base.clone()) {
              return;
            }
            #[cfg(desktop)]
            if require_webview && !locked.warm_pool.contains_key(&base) {
              return;
            }
            if let Some(acc) = locked.store.accounts.iter().find(|a| {
              a.provider_id == base.provider_id
                && a.uuid == base.uuid
                && a.auth_state == AuthState::Authenticated
            }) {
              if require_webview && acc.lightweight_chat {
                return;
              }
              let _ = acc;
              out.push(base);
            }
          };

          if let Some(ref slot) = locked.active_slot {
            let webview_open = true;
            if webview_open {
              push_muse_target(&slot.account_key, false);
            }
          }
          #[cfg(desktop)]
          for (extra_key, _, _, _, _, _) in &locked.desktop_extra_webviews {
            push_muse_target(extra_key, false);
          }
          #[cfg(desktop)]
          for (k, entry) in &locked.warm_pool {
            if entry.alive_flag.load(Ordering::SeqCst)
              && !entry.suspended.load(Ordering::SeqCst)
            {
              push_muse_target(k, false);
            }
          }
          #[cfg(desktop)]
          for k in locked.in_flight_group_members.keys() {
            push_muse_target(k, true);
          }
          for (k, ts) in &locked.recent_muse_activity_ms {
            if now.saturating_sub(*ts) <= 300_000 {
              push_muse_target(k, false);
            }
          }
          let can_trigger_msg = |mid: &str, aid: &str| -> bool {
            let mut trig = triggered_waiting.lock().unwrap_or_else(|e| e.into_inner());
            let mut cnts = msg_auto_counts.lock().unwrap_or_else(|e| e.into_inner());
            let used = cnts.get(mid).copied().unwrap_or(0);
            if used >= MAX_PROTOCOL_AUTO_APPROVALS {
              return false;
            }
            let key = (mid.to_string(), aid.to_string());
            if trig
              .get(&key)
              .is_some_and(|ts| ts.elapsed() < std::time::Duration::from_secs(25))
            {
              return false;
            }
            trig.insert(key, std::time::Instant::now());
            cnts.insert(mid.to_string(), used + 1);
            true
          };
          for g in &locked.store.group_chats {
            for m in &g.messages {
              if m.status != GroupReplyStatus::WaitingApproval {
                continue;
              }
              let (Some(sender_key), Some(ap)) = (m.sender.as_ref(), m.pending_approval.as_ref()) else {
                continue;
              };
              let ap_prov = ap.provider.trim();
              if ap_prov != "muse" {
                continue;
              }
              if sender_key.provider_id.is_muse() {
                resolving_muse.insert(base_account_key(sender_key));
              }
              if sender_key.provider_id.is_muse() {
                if let Some(decision) = pick_protocol_auto_approve_decision(&sender_key.provider_id, ap) {
                  if can_trigger_msg(&m.id, &ap.approval_id) {
                    group_ap.push((g.id.clone(), m.id.clone(), ap.approval_id.clone(), decision));
                  }
                }
              }
            }
          }
          for c in &locked.store.direct_chats {
            let pid = c.provider_id.clone().unwrap_or_else(ProviderId::muse);
            for m in &c.messages {
              if m.status != GroupReplyStatus::WaitingApproval {
                continue;
              }
              let Some(ap) = m.pending_approval.as_ref() else {
                continue;
              };
              let ap_prov = ap.provider.trim();
              if ap_prov != "muse" {
                continue;
              }
              let k = AccountKey {
                provider_id: pid.clone(),
                uuid: c.account_uuid.clone(),
              };
              if pid.is_muse() {
                resolving_muse.insert(base_account_key(&k));
              }
              if pid.is_muse() {
                if let Some(decision) = pick_protocol_auto_approve_decision(&pid, ap) {
                  if can_trigger_msg(&m.id, &ap.approval_id) {
                    direct_ap.push((pid.clone(), c.account_uuid.clone(), m.id.clone(), ap.approval_id.clone(), decision));
                  }
                }
              }
            }
          }
          drop(push_muse_target);
          let mut target_sig: Vec<AccountKey> = out.clone();
          target_sig.sort_by(|a, b| {
            a.provider_id
              .as_str()
              .cmp(b.provider_id.as_str())
              .then_with(|| a.uuid.cmp(&b.uuid))
          });
          let mut cold_targets_set: HashSet<AccountKey> = HashSet::new();
          let cold_interval = if cfg!(desktop) && !mgr.main_window_focused.load(Ordering::SeqCst) {
            std::time::Duration::from_secs(180)
          } else {
            std::time::Duration::from_secs(60)
          };
          let cold_due = last_cold_muse_sweep
            .map(|ts| ts.elapsed() >= cold_interval)
            .unwrap_or(true);
          if cold_due {
            last_cold_muse_sweep = Some(std::time::Instant::now());
            let now_inst = std::time::Instant::now();
            let mut eligible_cold: Vec<AccountKey> = Vec::new();
            for acc in &locked.store.accounts {
              if acc.provider_id.is_muse() && acc.auth_state == AuthState::Authenticated {
                let k = AccountKey {
                  provider_id: acc.provider_id.clone(),
                  uuid: acc.uuid.clone(),
                };
                if seen.contains(&k) {
                  continue;
                }
                if cold_backoff
                  .get(&k)
                  .is_some_and(|(_, retry_at)| *retry_at > now_inst)
                {
                  continue;
                }
                eligible_cold.push(k);
              }
            }
            const MAX_COLD_SWEEP_BATCH: usize = 6;
            let total_cold = eligible_cold.len();
            if total_cold > 0 {
              let start = cold_cursor % total_cold;
              let take_n = total_cold.min(MAX_COLD_SWEEP_BATCH);
              for i in 0..take_n {
                let k = eligible_cold[(start + i) % total_cold].clone();
                if seen.insert(k.clone()) {
                  cold_targets_set.insert(k.clone());
                  out.push(k);
                }
              }
              cold_cursor = (start + take_n) % total_cold;
            }
          }
          #[cfg(desktop)]
          let has_in_flight_group_muse = locked
            .in_flight_group_members
            .keys()
            .any(|k| k.provider_id.is_muse());
          #[cfg(not(desktop))]
          let has_in_flight_group_muse = false;
          let has_hot_muse_activity = !group_ap.is_empty()
            || !direct_ap.is_empty()
            || locked
              .recent_muse_activity_ms
              .values()
              .any(|ts| now.saturating_sub(*ts) <= 120_000)
            || has_in_flight_group_muse;
          (
            out,
            cold_targets_set,
            group_ap,
            direct_ap,
            resolving_muse,
            target_sig,
            has_hot_muse_activity,
          )
        };
        if target_sig != last_target_sig {
          idle_empty_polls = 0;
          last_target_sig = target_sig;
        }

        for (gid, mid, aid, decision) in pending_group_approvals {
          let mgr_g = Arc::clone(&mgr);
          let app_g = app.clone();
          let trig_g = Arc::clone(&triggered_waiting);
          tauri::async_runtime::spawn(async move {
            if mgr_g
              .resolve_group_approval(&app_g, gid, mid.clone(), decision, None)
              .await
              .is_err()
            {
              if let Ok(mut trig) = trig_g.lock() {
                trig.remove(&(mid, aid));
              }
            }
          });
        }
        for (pid, uuid, mid, aid, decision) in pending_direct_approvals {
          let mgr_d = Arc::clone(&mgr);
          let app_d = app.clone();
          let trig_d = Arc::clone(&triggered_waiting);
          tauri::async_runtime::spawn(async move {
            if mgr_d
              .resolve_direct_approval(&app_d, pid.as_str(), &uuid, &mid, &decision)
              .await
              .is_err()
            {
              if let Ok(mut trig) = trig_d.lock() {
                trig.remove(&(mid, aid));
              }
            }
          });
        }

        let targets: Vec<AccountKey> = targets
          .into_iter()
          .filter(|k| !resolving_muse_accounts.contains(k))
          .collect();
        if targets.is_empty() {
          tokio::time::sleep(std::time::Duration::from_secs(3)).await;
          continue;
        }
        let mut any_resolved = false;
        let mut any_has_more = false;
        let mut active_approval_keys: Vec<AccountKey> = Vec::new();
        let sem = Arc::new(tokio::sync::Semaphore::new(4));
        let mut handles = Vec::with_capacity(targets.len());
        for key in targets {
          let Ok(permit) = sem.clone().acquire_owned().await else {
            break;
          };
          let is_cold = cold_targets_set.contains(&key);
          let timeout_secs = if is_cold { 15 } else { 38 };
          let mgr_item = Arc::clone(&mgr);
          let app_item = app.clone();
          handles.push(tauri::async_runtime::spawn(async move {
            let _permit = permit;
            let cookie_header = mgr_item
              .read_protocol_cookie_header_no_spawn(&app_item, &key)
              .await
              .unwrap_or_default();
            if cookie_header.trim().is_empty() {
              return (key, is_cold, 0usize, false, true);
            }
            match tokio::time::timeout(
              std::time::Duration::from_secs(timeout_secs),
              crate::protocol_muse::poll_and_decide_pending_approvals(
                &cookie_header,
                pick_muse_auto_approve_decision,
              ),
            )
            .await
            {
              Ok(Ok((count, has_more))) => (key, is_cold, count, has_more, false),
              Ok(Err(_)) => {
                mgr_item.invalidate_windows_protocol_cookie_cache(&base_account_key(&key));
                (key, is_cold, 0usize, false, true)
              }
              Err(_) => (key, is_cold, 0usize, false, true),
            }
          }));
        }
        for handle in handles {
          if let Ok((key, is_cold, count, has_more, failed)) = handle.await {
            let base_k = base_account_key(&key);
            if failed {
              if is_cold {
                let next_fails = cold_backoff
                  .get(&base_k)
                  .map(|(f, _)| f.saturating_add(1))
                  .unwrap_or(1);
                let backoff_secs = match next_fails {
                  1 => 60,
                  2 => 180,
                  3 => 600,
                  _ => 1800,
                };
                cold_backoff.insert(
                  base_k,
                  (
                    next_fails,
                    std::time::Instant::now() + std::time::Duration::from_secs(backoff_secs),
                  ),
                );
              }
            } else {
              cold_backoff.remove(&base_k);
              if count > 0 || has_more {
                if count > 0 {
                  any_resolved = true;
                }
                if has_more {
                  any_has_more = true;
                }
                active_approval_keys.push(base_k);
              }
            }
          }
        }
        if !active_approval_keys.is_empty() {
          let ts = now_ms();
          let mut locked = mgr.inner.lock().await;
          for k in active_approval_keys {
            locked.recent_muse_activity_ms.insert(k, ts);
          }
          locked
            .recent_muse_activity_ms
            .retain(|_, t| ts.saturating_sub(*t) <= 300_000);
        }
        if any_has_more {
          idle_empty_polls = 0;
          tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        } else if any_resolved || has_hot_muse_activity {
          idle_empty_polls = 0;
          tokio::time::sleep(std::time::Duration::from_millis(3000)).await;
        } else {
          idle_empty_polls = idle_empty_polls.saturating_add(1);
          if cfg!(desktop) && !mgr.main_window_focused.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
          } else {
            let delay_ms = match idle_empty_polls {
              1 => 5_000,
              2 => 10_000,
              _ => 15_000,
            };
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
          }
        }
      }
    });
  }

  #[cfg(desktop)]
  fn start_webview_reply_notify_watcher(self: &Arc<Self>, app: AppHandle) {
    let mgr = Arc::clone(self);
    let pop_js = r#"(() => {
  try {
    if (typeof window.__maamPopWebReply !== 'function') return 'null';
    return JSON.stringify(window.__maamPopWebReply());
  } catch (_) {
    return 'null';
  }
})()"#;
    tauri::async_runtime::spawn(async move {
      let mut tick_idx: u64 = 0;
      loop {
        let (notify_enabled, only_when_background) = {
          let locked = mgr.inner.lock().await;
          let s = &locked.store.settings;
          (
            s.reply_notification_enabled || s.reply_sound_enabled,
            s.notify_only_when_background,
          )
        };
        if !notify_enabled {
          tokio::time::sleep(std::time::Duration::from_secs(3)).await;
          continue;
        }

        let win_focused = mgr.main_window_focused.load(Ordering::SeqCst);
        let targets: Vec<(AccountKey, String, String, String)> = {
          let now = now_ms();
          let slow_tick = tick_idx % 4 == 0;
          let locked = mgr.inner.lock().await;
          let has_extra =
            !locked.desktop_extra_blocked && !locked.desktop_extra_webviews.is_empty();
          let mut out = Vec::new();
          for (key, entry) in &locked.warm_pool {
            if !entry.paint_ready || entry.suspended.load(Ordering::SeqCst) {
              continue;
            }
            if locked.in_flight_group_members.keys().any(|k| base_account_key(k) == *key) {
              continue;
            }
            let is_same_active_chat = locked.active_group_id.is_none()
              && !has_extra
              && locked
                .active_slot
                .as_ref()
                .is_some_and(|s| &s.account_key == key);
            if only_when_background && win_focused && is_same_active_chat && !slow_tick {
              continue;
            }
            let is_visible = locked
              .active_slot
              .as_ref()
              .is_some_and(|s| &s.account_key == key)
              || (!locked.desktop_extra_blocked
                && locked.desktop_extra_webviews.iter().any(|(ek, ..)| ek == key));
            if !is_visible && now.saturating_sub(entry.last_used_ms) > 2 * 60_000 && !slow_tick {
              continue;
            }
            let Some(acc) = locked
              .store
              .accounts
              .iter()
              .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
            else {
              continue;
            };
            if acc.lightweight_chat {
              continue;
            }
            let short_name = resolve_provider(&key.provider_id)
              .map(|spec| spec.info.short_name)
              .unwrap_or_else(|| key.provider_id.as_str().to_string());
            out.push((
              key.clone(),
              entry.webview_label.clone(),
              short_name,
              acc.alias.clone(),
            ));
          }
          out
        };

        let had_targets = !targets.is_empty();
        if had_targets {
          for (key, label, short_name, alias) in targets {
            let Some(wv) = app.get_webview(&label) else {
              continue;
            };
            let Some(val) = Self::eval_json_callback(&wv, pop_js).await else {
              continue;
            };
            let seq = val.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
            if seq == 0 {
              continue;
            }
            let snippet = val
              .get("snippet")
              .and_then(|v| v.as_str())
              .map(str::trim)
              .filter(|s| !s.is_empty())
              .unwrap_or_else(|| mgr.notification_text("网页会话收到新回复", "New reply in the web session"))
              .to_string();
            mgr
              .notify_ai_reply(
                &app,
                "direct",
                format!("{short_name} · {alias}"),
                snippet,
                Some(key.provider_id.as_str().to_string()),
                Some(key.uuid.clone()),
                None,
              )
              .await;
          }
        }

        tick_idx = tick_idx.wrapping_add(1);
        tokio::time::sleep(std::time::Duration::from_millis(if had_targets { 3500 } else { 5000 })).await;
      }
    });
  }

  #[cfg_attr(not(desktop), allow(dead_code))]
  pub fn minimize_to_tray_enabled(&self) -> bool {
    self.minimize_to_tray.load(Ordering::SeqCst)
  }

  #[cfg_attr(not(desktop), allow(dead_code))]
  pub fn set_main_window_focused(&self, focused: bool) {
    self.main_window_focused.store(focused, Ordering::SeqCst);
  }

  pub fn set_ui_language(&self, english: bool) {
    self.ui_english.store(english, Ordering::Relaxed);
  }

  fn notification_text<'a>(&self, chinese: &'a str, english: &'a str) -> &'a str {
    if self.ui_english.load(Ordering::Relaxed) { english } else { chinese }
  }

  #[cfg_attr(not(has_local_extensions), allow(dead_code))]
  pub(crate) fn format_notification_preview(content: &str, has_media: bool, english: bool) -> String {
    let collapsed = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
      return match (has_media, english) {
        (true, true) => "[Image or attachment received]",
        (false, true) => "New reply received",
        (true, false) => "[收到图片/附件回复]",
        (false, false) => "收到新回复",
      }.to_string();
    }
    let mut chars = trimmed.chars();
    let head: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() {
      format!("{head}…")
    } else {
      head
    }
  }

  pub fn take_notification_target(&self, id: i32) -> Option<NotificationClickTarget> {
    self
      .notification_targets
      .lock()
      .ok()
      .and_then(|mut map| map.remove(&id))
  }


  pub(super) fn invalidate_cookie_spec_cache(&self, key: &AccountKey) {
    let key_str = format!("{}:{}", key.provider_id.as_str(), key.uuid);
    let mut cache = self
      .cookie_spec_cache
      .lock()
      .unwrap_or_else(|e| e.into_inner());
    cache.remove(&key_str);
  }

  fn send_system_notification(app: &AppHandle, notif_id: i32, title: &str, body: &str) {
    use tauri_plugin_notification::{NotificationExt, PermissionState};
    let notif = app.notification();
    let mut perm = notif.permission_state().unwrap_or(PermissionState::Denied);
    if matches!(perm, PermissionState::Prompt | PermissionState::PromptWithRationale) {
      perm = notif.request_permission().unwrap_or(PermissionState::Denied);
    }
    if perm == PermissionState::Granted {
      let _ = notif.builder().id(notif_id).title(title).body(body).show();
    }
  }

  #[allow(clippy::too_many_arguments)]
  pub(crate) async fn notify_ai_reply(
    &self,
    app: &AppHandle,
    kind: &str,
    title: String,
    body: String,
    provider_id: Option<String>,
    account_uuid: Option<String>,
    group_id: Option<String>,
  ) {
    let (show_popup, play_sound, only_when_background, is_same_chat) = {
      let locked = self.inner.lock().await;
      let settings = &locked.store.settings;
      let same_chat = match kind {
        "direct" => {
          locked.active_group_id.is_none()
            && locked.active_slot.as_ref().is_some_and(|slot| {
              Some(slot.account_key.provider_id.as_str()) == provider_id.as_deref()
                && Some(slot.account_key.uuid.as_str()) == account_uuid.as_deref()
            })
        }
        "group" => {
          locked.active_group_id.is_some()
            && locked.active_group_id.as_deref() == group_id.as_deref()
        }
        _ => false,
      };
      (
        settings.reply_notification_enabled,
        settings.reply_sound_enabled,
        settings.notify_only_when_background,
        same_chat,
      )
    };

    if !show_popup && !play_sound {
      return;
    }
    if only_when_background
      && cfg!(desktop)
      && self.main_window_focused.load(Ordering::SeqCst)
      && is_same_chat
    {
      return;
    }

    #[cfg(desktop)]
    let window_focused = self.main_window_focused.load(Ordering::SeqCst);
    #[cfg(not(desktop))]
    let window_focused = false;

    let payload = AiReplyNotificationPayload {
      kind: kind.to_string(),
      title: title.clone(),
      body: body.clone(),
      provider_id: provider_id.clone(),
      account_uuid: account_uuid.clone(),
      group_id: group_id.clone(),
      play_sound,
      show_popup,
      only_when_background,
      window_focused,
    };
    let _ = app.emit("ai-reply-notify", &payload);

    if show_popup {
      let notif_id = self.notification_seq.fetch_add(1, Ordering::SeqCst);
      if let Ok(mut map) = self.notification_targets.lock() {
        if map.len() > 100 {
          if let Some(oldest_key) = map.keys().min().copied() {
            map.remove(&oldest_key);
          }
        }
        map.insert(
          notif_id,
          NotificationClickTarget {
            kind: kind.to_string(),
            provider_id,
            account_uuid,
            group_id,
          },
        );
      }
      let app_h = app.clone();
      let title_owned = title;
      let body_owned = body;
      let _ = tokio::task::spawn_blocking(move || {
        Self::send_system_notification(&app_h, notif_id, &title_owned, &body_owned);
      });
    }
  }

  fn clear_account_health_alert(&self, key: &AccountKey, alert_kind: &str) {
    if let Ok(mut set) = self.alerted_account_states.lock() {
      set.remove(&(key.clone(), alert_kind.to_string()));
    }
  }

  async fn maybe_emit_account_health_alert(
    &self,
    app: &AppHandle,
    key: &AccountKey,
    alias: &str,
    provider_label: &str,
    alert_kind: &str,
    message: &str,
  ) {
    let inserted = self
      .alerted_account_states
      .lock()
      .map(|mut set| set.insert((key.clone(), alert_kind.to_string())))
      .unwrap_or(false);
    if !inserted {
      return;
    }
    self
      .notify_ai_reply(
        app,
        "alert",
        format!("{provider_label} · {alias}"),
        message.to_string(),
        Some(key.provider_id.as_str().to_string()),
        Some(key.uuid.clone()),
        None,
      )
      .await;
  }

  async fn check_and_alert_account_health(&self, app: &AppHandle, key: &AccountKey) {
    let acc_opt = {
      let locked = self.inner.lock().await;
      locked
        .store
        .accounts
        .iter()
        .find(|a| &a.provider_id == &key.provider_id && a.uuid == key.uuid)
        .cloned()
    };
    let Some(acc) = acc_opt else {
      return;
    };
    let provider_label = resolve_provider(&acc.provider_id)
      .map(|s| s.info.short_name)
      .unwrap_or_else(|| acc.provider_id.as_str().to_string());

    if acc.auth_state == AuthState::LoggedOut {
      self
        .maybe_emit_account_health_alert(
          app,
          key,
          &acc.alias,
          &provider_label,
          "logged_out",
          self.notification_text(
            "登录态已失效，请在看板中重新登录或切换其他可用账号",
            "Your session has expired. Sign in again or switch to another account.",
          ),
        )
        .await;
      return;
    }
    self.clear_account_health_alert(key, "logged_out");

    let eval = evaluate_account_quota(&acc);
    if eval.depleted {
      self
        .maybe_emit_account_health_alert(
          app,
          key,
          &acc.alias,
          &provider_label,
          "quota_depleted",
          self.notification_text(
            "当前账号额度已耗尽，建议在看板中一键切换到其他可用账号",
            "This account has reached its usage limit. Switch to another account.",
          ),
        )
        .await;
    } else {
      self.clear_account_health_alert(key, "quota_depleted");
    }

    let now = now_ms();
    if let Some(exp) = acc.cookie_expires_at_ms {
      if exp <= now || exp.saturating_sub(now) <= 24 * 3600 * 1000 {
        let msg = if exp <= now {
          self.notification_text(
            "Cookie 已过期，请及时刷新或重新登录",
            "Your cookies have expired. Refresh or sign in again.",
          )
        } else {
          self.notification_text(
            "Cookie 将在 24 小时内过期，建议提前续签",
            "Your cookies expire within 24 hours.",
          )
        };
        self
          .maybe_emit_account_health_alert(
            app,
            key,
            &acc.alias,
            &provider_label,
            "cookie_expiring",
            msg,
          )
          .await;
      } else {
        self.clear_account_health_alert(key, "cookie_expiring");
      }
    }
  }

  pub async fn test_reply_notification(
    &self,
    app: &AppHandle,
    enable_popup: bool,
    enable_sound: bool,
  ) -> Result<(), String> {
    if !enable_popup && !enable_sound {
      return Err(self.notification_text(
        "请至少开启「系统弹窗通知」或「提示音」中的一项",
        "Enable system notifications or a notification sound.",
      ).to_string());
    }
    let title = self.notification_text("双号台 · 通知测试", "双号台 · Test notification");
    let body = self.notification_text("AI 回复通知已启用", "AI reply notifications are enabled.");
    let permission_error = self.notification_text(
      "系统通知权限未授予，请在系统设置中允许「双号台」发送通知",
      "Allow notifications for 双号台 in your system settings.",
    );
    let send_error = self.notification_text("发送测试通知失败", "Failed to send test notification");
    let task_error = self.notification_text("通知任务异常", "Notification task failed");
    let payload = AiReplyNotificationPayload {
      kind: "test".to_string(),
      title: title.to_string(),
      body: body.to_string(),
      provider_id: None,
      account_uuid: None,
      group_id: None,
      play_sound: enable_sound,
      show_popup: enable_popup,
      only_when_background: false,
      window_focused: true,
    };
    let _ = app.emit("ai-reply-notify", &payload);

    if enable_popup {
      let app_h = app.clone();
      tokio::task::spawn_blocking(move || -> Result<(), String> {
        use tauri_plugin_notification::{NotificationExt, PermissionState};
        let notif = app_h.notification();
        let mut perm = notif.permission_state().unwrap_or(PermissionState::Denied);
        if matches!(perm, PermissionState::Prompt | PermissionState::PromptWithRationale) {
          perm = notif.request_permission().unwrap_or(PermissionState::Denied);
        }
        if perm != PermissionState::Granted {
          return Err(permission_error.to_string());
        }
        notif
          .builder()
          .title(title)
          .body(body)
          .show()
          .map_err(|e| format!("{send_error}: {e}"))
      })
      .await
      .map_err(|e| format!("{task_error}: {e}"))??;
    }
    Ok(())
  }

  #[cfg(desktop)]
  pub fn toggle_main_window(app: &AppHandle) {
    let Some(win) = app.get_window("main") else {
      return;
    };
    let visible = win.is_visible().unwrap_or(false);
    let focused = win.is_focused().unwrap_or(false);
    if visible && focused {
      let _ = win.hide();
    } else {
      let _ = win.unminimize();
      let _ = win.show();
      let _ = win.set_focus();
    }
  }


  #[cfg(desktop)]
  async fn apply_global_shortcut_on(app: &AppHandle, shortcut: &str) -> Result<bool, String> {
    let trimmed = shortcut.trim().to_string();
    let app_handle = app.clone();
    tokio::task::spawn_blocking(move || {
      use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

      let gs = app_handle.global_shortcut();
      let _ = gs.unregister_all();
      if trimmed.is_empty() {
        return Ok(false);
      }
      gs.on_shortcut(trimmed.as_str(), move |app_cb, _hotkey, event| {
        if event.state == ShortcutState::Pressed {
          Self::toggle_main_window(app_cb);
        }
      })
      .map_err(|e| format!("快捷键格式无效或已被其他应用占用: {e}"))?;
      Ok(true)
    })
    .await
    .map_err(|e| format!("应用全局快捷键中断: {e}"))?
  }

  pub(crate) fn snapshot_from_locked(locked: &InnerState) -> ManagerSnapshot {
    let (active_account, switching_account) = match &locked.active_slot {
      Some(slot) if slot.committed => (Some(slot.account_key.clone()), None),
      Some(slot) => (None, Some(slot.account_key.clone())),
      None => (None, None),
    };

    #[cfg(desktop)]
    let warm_accounts = locked
      .warm_pool
      .values()
      .filter(|e| e.paint_ready)
      .map(|e| e.account_key.clone())
      .collect::<Vec<_>>();

    #[cfg(not(desktop))]
    let warm_accounts = Vec::new();

    let mut providers = all_provider_infos();
    if !locked.store.settings.provider_order.is_empty() {
      let rank: HashMap<&str, usize> = locked
        .store
        .settings
        .provider_order
        .iter()
        .enumerate()
        .map(|(idx, id)| (id.as_str(), idx))
        .collect();
      providers.sort_by_key(|p| rank.get(p.id.as_str()).copied().unwrap_or(usize::MAX));
    }
    let account_errors = locked
      .account_page_errors
      .iter()
      .map(|(k, msg)| AccountPageError {
        provider_id: k.provider_id.clone(),
        uuid: k.uuid.clone(),
        message: msg.clone(),
      })
      .collect::<Vec<_>>();

    static SNAPSHOT_STATE_VERSION: std::sync::atomic::AtomicU64 =
      std::sync::atomic::AtomicU64::new(1);

    ManagerSnapshot {
      state_version: SNAPSHOT_STATE_VERSION.fetch_add(1, std::sync::atomic::Ordering::SeqCst),
      platform: current_platform_name(),
      providers,
      accounts: locked.store.accounts.clone(),
      selected_provider_id: locked.selected_provider_id.clone(),
      active_account,
      switching_account,
      warm_accounts,
      last_committed: locked.store.last_committed.clone(),
      pending_cleanup: locked.store.pending_cleanup.clone(),
      conflicts: locked.conflicts.clone(),
      notice: locked.notice.clone(),
      modal_active: locked.modal_active,
      settings: locked.store.settings.clone(),
      global_shortcut_active: locked.global_shortcut_active,
      global_shortcut_error: locked.global_shortcut_error.clone(),
      group_chats: locked.store.group_chats.clone(),
      history_starts: locked.storage.history_starts(),
      active_group_id: locked.active_group_id.clone(),
      direct_chats: locked.store.direct_chats.clone(),
      account_errors,
      protocol_capture_enabled: locked.protocol_capture_enabled,
      prompt_templates: locked.store.prompt_templates.clone(),
      notes: locked.store.notes.clone(),
      local_device_id: locked.store.settings.local_device_id.clone(),
      local_device_name: crate::platform::default_device_name(),
    }
  }

  pub async fn app_data_dir(&self) -> PathBuf {
    self.inner.lock().await.app_data_dir.clone()
  }

  #[cfg(desktop)]
  #[allow(dead_code)]
  fn emit_stream_text(app: &AppHandle, key: &str, id: &str, content: &str) -> bool {
    app.emit_to("manager", "manager-stream-text", (key, id, content)).is_ok()
  }

  pub(crate) fn emit_snapshot(&self, app: &AppHandle, snap: &ManagerSnapshot) {
    let _ = app.emit("manager-state-changed", snap);
  }

  pub async fn get_snapshot(&self) -> ManagerSnapshot {
    let locked = self.inner.lock().await;
    Self::snapshot_from_locked(&locked)
  }

  pub(crate) async fn emit_current_snapshot(&self, app: &AppHandle) {
    let snap = self.get_snapshot().await;
    self.emit_snapshot(app, &snap);
  }

  pub async fn storage_error(&self) -> Option<String> {
    self.inner.lock().await.storage.error().map(str::to_owned)
  }

  pub async fn load_chat_history(&self, owner: String, before: usize) -> Result<Vec<GroupChatMessage>, String> {
    let directory = self.app_data_dir().await;
    tokio::task::spawn_blocking(move || AccountStorage::history(&directory, &owner, before))
      .await.map_err(|error| format!("读取历史消息失败：{error}"))?
  }

  pub async fn run_startup_tasks(self: &Arc<Self>, app: &AppHandle) {
    if self.storage_error().await.is_some() {
      return;
    }
    #[cfg(desktop)]
    {
      let initial_shortcut = {
        let locked = self.inner.lock().await;
        locked.store.settings.global_shortcut.clone()
      };
      let shortcut_res = Self::apply_global_shortcut_on(app, &initial_shortcut).await;
      let mut locked = self.inner.lock().await;
      match shortcut_res {
        Ok(active) => {
          locked.global_shortcut_active = active;
          locked.global_shortcut_error = None;
        }
        Err(err) => {
          locked.global_shortcut_active = false;
          locked.global_shortcut_error = Some(err);
        }
      }
      drop(locked);
      self.start_webview_reply_notify_watcher(app.clone());
    }

    self.start_webview_auto_approve_watcher(app.clone());
    self.retry_pending_cleanups(app).await;
    self.emit_current_snapshot(app).await;

    let mgr_periodic = Arc::clone(self);
    let app_periodic = app.clone();
    tauri::async_runtime::spawn(async move {
      tokio::time::sleep(tokio::time::Duration::from_secs(2)).await;
      let lw_keys: Vec<AccountKey> = {
        let locked = mgr_periodic.inner.lock().await;
        locked
          .store
          .accounts
          .iter()
          .filter(|a| {
            a.auth_state == AuthState::Authenticated
              && a.provider_id.is_muse()
              && a.lightweight_chat
          })
          .map(|a| AccountKey {
            provider_id: a.provider_id.clone(),
            uuid: a.uuid.clone(),
          })
          .collect()
      };
      for key in lw_keys {
        let _ = mgr_periodic
          .refresh_lightweight_account_status(&app_periodic, key, false)
          .await;
      }
      mgr_periodic
        .refresh_web_accounts_quota_via_api(&app_periodic, false)
        .await;

      let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(60));
      interval.tick().await;
      loop {
        interval.tick().await;
        // 额度自动重试：失败账号由退避状态门控，不会高频刷新。
        mgr_periodic
          .refresh_web_accounts_quota_via_api(&app_periodic, false)
          .await;
        let interval_mins = {
          let locked = mgr_periodic.inner.lock().await;
          locked.store.settings.silent_sync_interval_mins
        };
        if interval_mins > 0 {
          mgr_periodic.trigger_silent_sync(&app_periodic, false).await;
        }
      }
    });

    #[cfg(desktop)]
    {
      let mgr_cache = Arc::clone(self);
      tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(45)).await;
        let app_data_dir = {
          let locked = mgr_cache.inner.lock().await;
          locked.app_data_dir.clone()
        };
        let (orphan_candidates, cold_candidates) = {
          let dir_scan = app_data_dir.clone();
          let locked_snapshot = {
            let locked = mgr_cache.inner.lock().await;
            let mut valid: HashSet<String> = locked
              .store
              .accounts
              .iter()
              .map(|a| a.uuid.to_ascii_lowercase())
              .collect();
            for k in &locked.store.pending_cleanup {
              valid.insert(k.uuid.to_ascii_lowercase());
            }
            let mut active: HashSet<String> = locked
              .warm_pool
              .keys()
              .map(|k| k.uuid.to_ascii_lowercase())
              .collect();
            if let Some(ref slot) = locked.active_slot {
              active.insert(slot.account_key.uuid.to_ascii_lowercase());
            }
            for (ek, ..) in &locked.desktop_extra_webviews {
              active.insert(ek.uuid.to_ascii_lowercase());
            }
            (valid, active)
          };
          tokio::task::spawn_blocking(move || {
            SessionManager::scan_desktop_profile_cache_candidates(
              &dir_scan,
              &locked_snapshot.0,
              &locked_snapshot.1,
            )
          })
          .await
          .unwrap_or_default()
        };
        if orphan_candidates.is_empty() && cold_candidates.is_empty() {
          return;
        }
        let (safe_orphans, safe_cold_subdirs) = {
          let locked = mgr_cache.inner.lock().await;
          let mut valid: HashSet<String> = locked
            .store
            .accounts
            .iter()
            .map(|a| a.uuid.to_ascii_lowercase())
            .collect();
          for k in &locked.store.pending_cleanup {
            valid.insert(k.uuid.to_ascii_lowercase());
          }
          let mut active: HashSet<String> = locked
            .warm_pool
            .keys()
            .map(|k| k.uuid.to_ascii_lowercase())
            .collect();
          if let Some(ref slot) = locked.active_slot {
            active.insert(slot.account_key.uuid.to_ascii_lowercase());
          }
          for (ek, ..) in &locked.desktop_extra_webviews {
            active.insert(ek.uuid.to_ascii_lowercase());
          }
          let orphans: Vec<PathBuf> = orphan_candidates
            .into_iter()
            .filter(|(uuid, _)| !valid.contains(uuid) && !active.contains(uuid))
            .map(|(_, path)| path)
            .collect();
          let cold: Vec<PathBuf> = cold_candidates
            .into_iter()
            .filter(|(uuid, _)| !active.contains(uuid))
            .map(|(_, path)| path)
            .collect();
          (orphans, cold)
        };
        if !safe_orphans.is_empty() || !safe_cold_subdirs.is_empty() {
          let _ = tokio::task::spawn_blocking(move || {
            for p in safe_orphans {
              let _ = std::fs::remove_dir_all(&p);
            }
            for sub in safe_cold_subdirs {
              let _ = std::fs::remove_dir_all(&sub);
            }
          })
          .await;
        }
      });
    }

    #[cfg(desktop)]
    {
      let mgr_reclaim = Arc::clone(self);
      let app_reclaim = app.clone();
      tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(tokio::time::Duration::from_secs(30));
        interval.tick().await;
        loop {
          interval.tick().await;
          mgr_reclaim.reclaim_idle_desktop_webviews(&app_reclaim).await;
        }
      });
    }

    let candidate = {
      let mut locked = self.inner.lock().await;
      if !locked.conflicts.is_empty() || locked.notice.is_some() {
        None
      } else if let Some(key) = locked.store.last_committed.clone() {
        let in_cleanup = locked.store.pending_cleanup.contains(&key);
        let exists = locked
          .store
          .accounts
          .iter()
          .any(|a| a.provider_id == key.provider_id && a.uuid == key.uuid);
        let enabled = resolve_provider(&key.provider_id)
          .is_some_and(|spec| spec.info.enabled);
        if in_cleanup || !exists {
          locked.store.last_committed = None;
          locked.persist_or_notify(MessageWrites::Unchanged);
          locked.notice = Some("上次记录的账号键不存在或已清理，已回到管理页".to_string());
          None
        } else if !enabled {
          None
        } else {
          locked.selected_provider_id = key.provider_id.clone();
          Some(key)
        }
      } else {
        None
      }
    };

    #[cfg(mobile)]
    let candidate: Option<AccountKey> = {
      let _ = candidate;
      None
    };

    let had_startup_candidate = candidate.is_some();
    if let Some(key) = candidate {
      let _ = self.switch_account_internal(app, key, true).await;
    } else {
      let snap = self.get_snapshot().await;
      self.emit_snapshot(app, &snap);
    }

    let mgr_prewarm = Arc::clone(self);
    let app_prewarm = app.clone();
    tauri::async_runtime::spawn(async move {
      tokio::time::sleep(std::time::Duration::from_millis(600)).await;
      mgr_prewarm.prewarm_next_cold_account(&app_prewarm).await;
      if !had_startup_candidate {
        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
        mgr_prewarm.prewarm_next_cold_account(&app_prewarm).await;
      }
    });
  }

  async fn retry_pending_cleanups(&self, app: &AppHandle) {
    let keys = {
      let locked = self.inner.lock().await;
      locked.store.pending_cleanup.clone()
    };
    if keys.is_empty() {
      return;
    }

    for key in keys {
      let deleted = self.delete_profile_for_key(app, &key.uuid).await;
      if deleted.is_ok() {
        let mut locked = self.inner.lock().await;
        locked.store.pending_cleanup.retain(|k| k != &key);
        locked.persist_or_notify(MessageWrites::Unchanged);
      }
    }
  }

  async fn delete_profile_for_key(&self, app: &AppHandle, uuid_str: &str) -> Result<(), String> {
    #[cfg(desktop)]
    {
      let app_data_dir = {
        let locked = self.inner.lock().await;
        locked.app_data_dir.clone()
      };
      platform::delete_desktop_profile(app, &app_data_dir, uuid_str).await
    }
    #[cfg(not(desktop))]
    {
      let _ = (app, uuid_str);
      Ok(())
    }
  }

  #[cfg(desktop)]
  fn close_warm_entry(app: &AppHandle, entry: WarmDesktopEntry) {
    entry.alive_flag.store(false, Ordering::SeqCst);
    if entry.readiness.borrow().is_ok() {
      let _ = entry.readiness.send_replace(Err("该账号页面已关闭".to_string()));
    }
    entry.probe_notify.notify_one();
    if let Some(popup_label) = entry.popup_label {
      if let Some(popup_win) = app.get_webview_window(&popup_label) {
        #[cfg(target_os = "macos")]
        platform::detach_macos_popup_navigation_delegate(&popup_win);
        let _ = popup_win.close();
      }
    }
    if let Some(wv) = app.get_webview(&entry.webview_label) {
      let _ = wv.hide();
      #[cfg(target_os = "macos")]
      platform::detach_macos_navigation_delegate(&wv);
      let _ = wv.close();
    }
    #[cfg(target_os = "macos")]
    if !platform::macos_supports_persistent_data_stores() {
      if let Ok(parsed_uuid) = Uuid::parse_str(&entry.account_key.uuid) {
        platform::unregister_macos13_webview_store(parsed_uuid);
      }
    }
  }

  #[cfg(desktop)]
  fn group_needs_auth_members(locked: &InnerState) -> HashSet<AccountKey> {
    locked
      .active_group_id
      .as_ref()
      .and_then(|gid| locked.store.group_chats.iter().find(|g| &g.id == gid))
      .map(|g| {
        g.messages
          .iter()
          .filter(|m| m.status == GroupReplyStatus::NeedsAuth)
          .filter_map(|m| m.sender.clone())
          .collect()
      })
      .unwrap_or_default()
  }

  // 双号台不做账号级代理：每个账号的网络组即其自身，
  // 保温池之间不存在同代理冲突。
  #[cfg(desktop)]
  fn normalized_proxy_group(_store: &AccountsStoreFile, account: &AccountRecord) -> (ProviderId, String) {
    (account.provider_id.clone(), account.uuid.clone())
  }

  #[cfg(desktop)]
  fn proxy_group_for_key(_locked: &InnerState, key: &AccountKey) -> (ProviderId, String) {
    (key.provider_id.clone(), key.uuid.clone())
  }

  #[cfg(desktop)]
  fn has_warm_proxy_conflict(_locked: &InnerState, _key: &AccountKey) -> bool {
    false
  }

  #[cfg(desktop)]
  fn evict_same_proxy_group_warm_entries(
    _app: &AppHandle,
    _locked: &mut InnerState,
    _keep_key: &AccountKey,
  ) {
  }

  #[cfg(desktop)]
  fn evict_warm_pool_if_needed(
    app: &AppHandle,
    locked: &mut InnerState,
    protect: Option<&AccountKey>,
    max_len: usize,
  ) {
    let needs_auth_members = Self::group_needs_auth_members(locked);

    while locked.warm_pool.len() > max_len {
      let victim_key = locked
        .warm_pool
        .iter()
        .filter(|(k, _)| {
          Some(*k) != protect
            && locked.active_slot.as_ref().map(|s| &s.account_key) != Some(*k)
            && !locked.desktop_extra_webviews.iter().any(|(ek, ..)| ek == *k)
            && locked.in_flight_group_members.get(*k).copied().unwrap_or(0) == 0
            && !needs_auth_members.contains(*k)
        })
        .min_by_key(|(_, entry)| (entry.last_used_ms, entry.view_instance_id))
        .map(|(k, _)| k.clone());
      let Some(victim) = victim_key else {
        break;
      };
      if let Some(entry) = locked.warm_pool.remove(&victim) {
        Self::close_warm_entry(app, entry);
      }
    }
  }

  #[cfg_attr(not(desktop), allow(dead_code))]
  fn effective_max_warm_views(settings: &AppSettings) -> usize {
    normalize_max_warm_desktop_views(settings.max_warm_desktop_views) as usize
  }

  #[cfg(desktop)]
  fn dir_total_bytes(path: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(path) else {
      return 0;
    };
    let mut total: u64 = 0;
    for entry in rd.flatten() {
      let Ok(ft) = entry.file_type() else {
        continue;
      };
      if ft.is_symlink() {
        continue;
      }
      if ft.is_file() {
        if let Ok(meta) = entry.metadata() {
          total = total.saturating_add(meta.len());
        }
      } else if ft.is_dir() {
        total = total.saturating_add(Self::dir_total_bytes(&entry.path()));
      }
    }
    total
  }

  #[cfg(desktop)]
  fn scan_desktop_profile_cache_candidates(
    app_data_dir: &Path,
    valid_uuids: &HashSet<String>,
    active_uuids: &HashSet<String>,
  ) -> (Vec<(String, PathBuf)>, Vec<(String, PathBuf)>) {
    const PER_ACCOUNT_CACHE_LIMIT_BYTES: u64 = 48 * 1024 * 1024;
    const TOTAL_COLD_CACHE_LIMIT_BYTES: u64 = 256 * 1024 * 1024;
    const CACHE_SUBDIRS: &[&str] = &[
      "EBWebView/Default/Cache",
      "EBWebView/Default/Code Cache",
      "EBWebView/Default/GPUCache",
      "EBWebView/Default/GrShaderCache",
      "EBWebView/Default/DawnGraphiteCache",
      "EBWebView/Default/DawnWebGPUCache",
      "EBWebView/Default/Service Worker/CacheStorage",
      "EBWebView/Default/Service Worker/ScriptCache",
    ];
    let profiles_dir = app_data_dir.join("profiles");
    let Ok(rd) = std::fs::read_dir(&profiles_dir) else {
      return (Vec::new(), Vec::new());
    };
    let now_sys = std::time::SystemTime::now();
    let mut orphan_paths: Vec<(String, PathBuf)> = Vec::new();
    let mut cold_subdirs: Vec<(String, PathBuf)> = Vec::new();
    let mut cold_profiles: Vec<(String, PathBuf, u64)> = Vec::new();
    let mut total_cold_bytes: u64 = 0;
    for entry in rd.flatten() {
      let Ok(ft) = entry.file_type() else {
        continue;
      };
      if !ft.is_dir() || ft.is_symlink() {
        continue;
      }
      let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
      if Uuid::parse_str(&name).is_err() {
        continue;
      }
      let path = entry.path();
      let age = entry
        .metadata()
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| now_sys.duration_since(t).ok())
        .unwrap_or_default();
      if !valid_uuids.contains(&name) && !active_uuids.contains(&name) {
        if age >= std::time::Duration::from_secs(600) {
          orphan_paths.push((name, path));
        }
        continue;
      }
      if active_uuids.contains(&name) || age < std::time::Duration::from_secs(120) {
        continue;
      }
      let mut cache_bytes: u64 = 0;
      for rel in CACHE_SUBDIRS {
        let sub = path.join(rel);
        if sub.is_dir() {
          cache_bytes = cache_bytes.saturating_add(Self::dir_total_bytes(&sub));
        }
      }
      if cache_bytes > PER_ACCOUNT_CACHE_LIMIT_BYTES {
        for rel in CACHE_SUBDIRS {
          let sub = path.join(rel);
          if sub.is_dir() {
            cold_subdirs.push((name.clone(), sub));
          }
        }
      } else if cache_bytes > 0 {
        total_cold_bytes = total_cold_bytes.saturating_add(cache_bytes);
        cold_profiles.push((name, path, cache_bytes));
      }
    }
    if total_cold_bytes > TOTAL_COLD_CACHE_LIMIT_BYTES {
      cold_profiles.sort_by(|a, b| b.2.cmp(&a.2));
      for (name, path, bytes) in cold_profiles {
        if total_cold_bytes <= TOTAL_COLD_CACHE_LIMIT_BYTES {
          break;
        }
        for rel in CACHE_SUBDIRS {
          let sub = path.join(rel);
          if sub.is_dir() {
            cold_subdirs.push((name.clone(), sub));
          }
        }
        total_cold_bytes = total_cold_bytes.saturating_sub(bytes);
      }
    }
    (orphan_paths, cold_subdirs)
  }

  #[cfg(desktop)]
  async fn reclaim_idle_desktop_webviews(&self, app: &AppHandle) {
    let now = now_ms();
    let snap_opt = {
      let mut locked = self.inner.lock().await;
      let needs_auth_members = Self::group_needs_auth_members(&locked);
      let idle_reclaim_mins = locked.store.settings.idle_reclaim_mins;
      let mut closed_any = false;
      let max_warm = Self::effective_max_warm_views(&locked.store.settings);
      if idle_reclaim_mins > 0 {
        let idle_ms = (idle_reclaim_mins as u64) * 60_000;
        let mut candidates: Vec<(AccountKey, u64)> = locked
          .warm_pool
          .iter()
          .filter(|(k, entry)| {
            entry.paint_ready
              && entry.last_used_ms > 0
              && now.saturating_sub(entry.last_used_ms) >= idle_ms
              && locked.active_slot.as_ref().map(|s| &s.account_key) != Some(*k)
              && !locked.desktop_extra_webviews.iter().any(|(ek, ..)| ek == *k)
              && locked.in_flight_group_members.get(*k).copied().unwrap_or(0) == 0
              && !needs_auth_members.contains(*k)
          })
          .map(|(k, entry)| (k.clone(), entry.last_used_ms))
          .collect();
        candidates.sort_by_key(|(_, last_used)| *last_used);
        let keep_recent = (max_warm / 2).clamp(2, 6).min(locked.warm_pool.len());
        for (victim, _) in candidates {
          if locked.warm_pool.len() <= keep_recent {
            break;
          }
          if let Some(entry) = locked.warm_pool.remove(&victim) {
            Self::close_warm_entry(app, entry);
            closed_any = true;
          }
        }
      }

      if closed_any {
        Some(Self::snapshot_from_locked(&locked))
      } else {
        None
      }
    };

    if let Some(snap) = snap_opt {
      self.emit_snapshot(app, &snap);
    }

    #[cfg(windows)]
    {
      let suspend_candidates: Vec<(AccountKey, String, u64, Arc<AtomicBool>)> = {
        let locked = self.inner.lock().await;
        let needs_auth_members = Self::group_needs_auth_members(&locked);
        locked
          .warm_pool
          .iter()
          .filter(|(k, entry)| {
            !entry.suspended.load(Ordering::SeqCst)
              && entry.paint_ready
              && entry.popup_label.is_none()
              && entry.last_used_ms > 0
              && now.saturating_sub(entry.last_used_ms) >= 180_000
              && locked.active_slot.as_ref().map(|s| &s.account_key) != Some(*k)
              && !locked.desktop_extra_webviews.iter().any(|(ek, ..)| ek == *k)
              && locked.in_flight_group_members.get(*k).copied().unwrap_or(0) == 0
              && !needs_auth_members.contains(*k)
          })
          .map(|(k, entry)| {
            (
              k.clone(),
              entry.webview_label.clone(),
              entry.view_instance_id,
              Arc::clone(&entry.suspended),
            )
          })
          .collect()
      };

      let busy_check_js = r#"(() => {
  try {
    const busy = Boolean(
      (window.__maamWebReplyTracker && window.__maamWebReplyTracker.pending) ||
      (window.__maamGroupJobs && Object.keys(window.__maamGroupJobs).length > 0)
    );
    return JSON.stringify({ busy });
  } catch (_) {
    return '{"busy":false}';
  }
})()"#;

      for (key, wv_label, vid, suspended_flag) in suspend_candidates {
        let Some(wv) = app.get_webview(&wv_label) else {
          continue;
        };
        if let Some(val) = Self::eval_json_callback(&wv, busy_check_js).await {
          if val.get("busy").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
          }
        }
        let still_idle = {
          let locked = self.inner.lock().await;
          locked.warm_pool.get(&key).is_some_and(|entry| {
            entry.view_instance_id == vid
              && !entry.suspended.load(Ordering::SeqCst)
              && entry.popup_label.is_none()
              && locked.active_slot.as_ref().map(|s| &s.account_key) != Some(&key)
              && !locked.desktop_extra_webviews.iter().any(|(ek, ..)| ek == &key)
              && locked.in_flight_group_members.get(&key).copied().unwrap_or(0) == 0
          })
        };
        if !still_idle {
          continue;
        }
        {
          let locked = self.inner.lock().await;
          locked.invalidate_webview_layout_cache(&wv.label());
        }
        let _ = wv.hide();
        if platform::try_suspend_windows_webview(&wv).await {
          let switched_back = {
            let locked = self.inner.lock().await;
            !locked.warm_pool.get(&key).is_some_and(|entry| {
              entry.view_instance_id == vid
                && entry.popup_label.is_none()
                && locked.active_slot.as_ref().map(|s| &s.account_key) != Some(&key)
                && !locked.desktop_extra_webviews.iter().any(|(ek, ..)| ek == &key)
                && locked.in_flight_group_members.get(&key).copied().unwrap_or(0) == 0
            })
          };
          if switched_back {
            platform::resume_windows_webview(&wv);
          } else {
            suspended_flag.store(true, Ordering::SeqCst);
          }
        }
      }
    }
  }

  async fn hide_foreground_slot(&self, app: &AppHandle, next_seq: u64, locked: &mut InnerState) {
    self.active_view_id.store(0, Ordering::SeqCst);
    if let Some(old_slot) = locked.active_slot.take() {
      #[cfg(desktop)]
      {
        let _ = next_seq;
        let mut hide_label: Option<String> = None;
        if let Some(entry) = locked.warm_pool.get_mut(&old_slot.account_key) {
          if let Some(popup_label) = entry.popup_label.take() {
            if let Some(popup_win) = app.get_webview_window(&popup_label) {
              #[cfg(target_os = "macos")]
              platform::detach_macos_popup_navigation_delegate(&popup_win);
              let _ = popup_win.close();
            }
          }
          hide_label = Some(entry.webview_label.clone());
        }
        if let Some(label) = hide_label {
          locked.invalidate_webview_layout_cache(&label);
          if let Some(wv) = app.get_webview(&label) {
            let _ = wv.hide();
          }
        }
      }
      #[cfg(not(desktop))]
      {
        let _ = (old_slot, next_seq);
      }
    }
    #[cfg(desktop)]
    {
      if let Some(main_win) = app.get_window("main") {
        let _ = main_win.set_title(APP_TITLE);
      }
      Self::apply_desktop_layout_locked(app, locked);
    }
  }

  #[cfg(desktop)]
  fn set_right_webview_input_frozen(webview: &tauri::Webview, frozen: bool) {
    #[cfg(windows)]
    {
      let _ = webview.with_webview(move |pwv| unsafe {
        let mut hwnd = windows::Win32::Foundation::HWND::default();
        if pwv.controller().ParentWindow(&mut hwnd).is_ok() && !hwnd.0.is_null() {
          let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, !frozen);
        }
      });
    }

    if frozen {
      let _ = webview.eval(
        r#"(() => {
          try {
            document.documentElement.inert = true;
            document.activeElement?.blur?.();
            if (!document.getElementById('__mgr_freeze_shield__')) {
              const s = document.createElement('div');
              s.id = '__mgr_freeze_shield__';
              s.style.cssText = 'position:fixed;inset:0;z-index:2147483647;background:transparent;cursor:not-allowed;';
              for (const ev of ['mousedown','mouseup','click','keydown','keyup','keypress','focusin','wheel','touchstart']) {
                s.addEventListener(ev, (e) => { e.stopImmediatePropagation(); e.preventDefault(); }, true);
              }
              document.documentElement.appendChild(s);
            }
          } catch (_) {}
        })()"#,
      );
    } else {
      let _ = webview.eval(
        r#"(() => {
          try {
            document.documentElement.inert = false;
            document.getElementById('__mgr_freeze_shield__')?.remove();
          } catch (_) {}
        })()"#,
      );
    }
  }

  #[cfg(desktop)]
  pub(super) fn is_view_visible_for_popup(
    active_view_id: &AtomicU64,
    visible_extra_view_ids: &std::sync::Mutex<HashSet<u64>>,
    view_instance_id: u64,
  ) -> bool {
    active_view_id.load(Ordering::SeqCst) == view_instance_id
      || visible_extra_view_ids
        .lock()
        .map(|set| set.contains(&view_instance_id))
        .unwrap_or(false)
  }

  #[cfg(desktop)]
  fn sync_visible_extra_view_ids(&self, locked: &InnerState) {
    let mut set = self.visible_extra_view_ids.lock().unwrap();
    set.clear();
    if !locked.desktop_extra_blocked {
      for (key, ..) in &locked.desktop_extra_webviews {
        if let Some(entry) = locked.warm_pool.get(key) {
          set.insert(entry.view_instance_id);
        }
      }
    }
  }

  #[cfg(desktop)]
  fn resume_warm_entry_if_needed(
    app: &AppHandle,
    entry: &WarmDesktopEntry,
    auto_approve: bool,
  ) {
    if !entry.suspended.swap(false, Ordering::SeqCst) {
      return;
    }
    if let Some(wv) = app.get_webview(&entry.webview_label) {
      #[cfg(windows)]
      platform::resume_windows_webview(&wv);
      let sync_js = format!(
        "(() => {{ try {{ window.__maamAutoApprove = {}; if (typeof window.__maamSyncAutoApproveWatcher === 'function') window.__maamSyncAutoApproveWatcher(); if (window.__maamAutoApprove && typeof window.__maamScanAutoApprove === 'function') window.__maamScanAutoApprove(); }} catch (_) {{}} }})()",
        if auto_approve { "true" } else { "false" }
      );
      let _ = wv.eval(&sync_js);
    }
    entry.probe_notify.notify_one();
  }

  #[cfg(desktop)]
  fn apply_desktop_layout_locked(app: &AppHandle, locked: &InnerState) {
    let Some(main_win) = app.get_window("main") else {
      return;
    };
    if main_win.is_minimized().unwrap_or(false) {
      return;
    }
    let Ok(phys_size) = main_win.inner_size() else {
      return;
    };
    if phys_size.width == 0 || phys_size.height == 0 {
      return;
    }
    let Ok(scale) = main_win.scale_factor() else {
      return;
    };
    let (win_w, win_h) = (
      (phys_size.width as f64) / scale,
      (phys_size.height as f64) / scale,
    );

    let zoom_x = locked.desktop_css_zoom_x.clamp(0.7, 1.6);
    let zoom_y = locked.desktop_css_zoom_y.clamp(0.7, 1.6);
    let left_pane_w = (locked.desktop_left_pane_width * zoom_x).clamp(0.0, (win_w - 240.0).max(0.0));
    let top_offset_w = (locked.desktop_top_offset * zoom_y).clamp(0.0, (win_h - 120.0).max(0.0));
    let left_phys = ((left_pane_w * scale).round().max(0.0) as u32).min(phys_size.width);
    let top_phys = ((top_offset_w * scale).round().max(0.0) as u32).min(phys_size.height);
    let right_inset_phys = ((locked.desktop_right_inset * zoom_x * scale).round().max(0.0) as u32)
      .min(phys_size.width.saturating_sub(left_phys));
    let bottom_inset_phys = ((locked.desktop_bottom_inset * zoom_y * scale).round().max(0.0) as u32)
      .min(phys_size.height.saturating_sub(top_phys));
    let drawer_w = DESKTOP_RIGHT_DRAWER_WIDTH * zoom_x;
    let right_inset_logical = locked.desktop_right_inset * zoom_x;
    let drawer_open = locked.desktop_drawer_open && (win_w - left_pane_w - right_inset_logical) >= 605.0;
    let drawer_phys = if drawer_open {
      ((drawer_w * scale).round().max(0.0) as u32)
        .min(phys_size.width.saturating_sub(left_phys).saturating_sub(right_inset_phys))
    } else {
      0
    };
    let right_phys = phys_size
      .width
      .saturating_sub(left_phys)
      .saturating_sub(drawer_phys)
      .saturating_sub(right_inset_phys);
    let wv_height_phys = phys_size
      .height
      .saturating_sub(top_phys)
      .saturating_sub(bottom_inset_phys);

    let active_committed_label = locked.active_slot.as_ref().and_then(|slot| {
      let hiding_browser_wait = locked
        .store
        .accounts
        .iter()
        .find(|a| a.provider_id == slot.account_key.provider_id && a.uuid == slot.account_key.uuid)
        .is_some_and(Self::uses_native_direct_stage);
      if slot.committed && !hiding_browser_wait {
        locked
          .warm_pool
          .get(&slot.account_key)
          .map(|e| e.webview_label.clone())
      } else {
        None
      }
    });

    let active_loading_label = locked.active_slot.as_ref().and_then(|slot| {
      if !slot.committed {
        locked
          .warm_pool
          .get(&slot.account_key)
          .map(|e| e.webview_label.clone())
      } else {
        None
      }
    });

    let stage_loading_behind = cfg!(target_os = "macos")
      && active_committed_label.is_none()
      && active_loading_label.is_some()
      && right_phys > 1
      && wv_height_phys > 1;
    let group_work_behind = cfg!(target_os = "macos")
      && active_committed_label.is_none()
      && right_phys > 1
      && wv_height_phys > 1;
    let group_work_offscreen_win = cfg!(windows)
      && right_phys > 1
      && wv_height_phys > 1;

    let base_zoom = (normalize_ui_zoom_percent(locked.store.settings.ui_zoom_percent) as f64) / 100.0;
    let mut extra_rects: HashMap<AccountKey, (i32, i32, u32, u32, Option<f64>)> = HashMap::new();
    if !locked.desktop_extra_blocked {
      for (key, lx, ly, lw, lh, extra_zoom) in &locked.desktop_extra_webviews {
        if !lw.is_finite() || !lh.is_finite() || !lx.is_finite() || !ly.is_finite() {
          continue;
        }
        let px = ((*lx * zoom_x) * scale).round().max(0.0) as u32;
        let py = ((*ly * zoom_y) * scale).round().max(0.0) as u32;
        if px >= phys_size.width || py >= phys_size.height {
          continue;
        }
        let pw = (((*lw * zoom_x) * scale).round().max(0.0) as u32)
          .min(phys_size.width.saturating_sub(px));
        let ph = (((*lh * zoom_y) * scale).round().max(0.0) as u32)
          .min(phys_size.height.saturating_sub(py));
        if pw > 1 && ph > 1 {
          extra_rects.insert(key.clone(), (px as i32, py as i32, pw, ph, *extra_zoom));
        }
      }
    }

    if let Some(mgr_wv) = app.get_webview("manager") {
      if locked.should_apply_webview_bounds("manager", (0, 0, phys_size.width, phys_size.height)) {
        let _ = mgr_wv.set_bounds(tauri::Rect {
          position: tauri::PhysicalPosition::new(0, 0).into(),
          size: tauri::PhysicalSize::new(phys_size.width, phys_size.height).into(),
        });
      }
    }

    let auto_approve = locked.store.settings.auto_approve;
    for entry in locked.warm_pool.values() {
      let keep_visible = Some(&entry.webview_label) == active_committed_label.as_ref()
        || (stage_loading_behind && Some(&entry.webview_label) == active_loading_label.as_ref())
        || extra_rects.contains_key(&entry.account_key);
      let keep_group_behind =
        group_work_behind && locked.in_flight_group_members.contains_key(&entry.account_key);
      let keep_group_offscreen_win = !keep_visible
        && group_work_offscreen_win
        && locked.in_flight_group_members.contains_key(&entry.account_key);
      if keep_group_behind {
        Self::resume_warm_entry_if_needed(app, entry, auto_approve);
        let rect = (left_phys as i32, top_phys as i32, right_phys, wv_height_phys);
        if locked.should_apply_webview_bounds(&entry.webview_label, rect) {
          if let Some(wv) = app.get_webview(&entry.webview_label) {
            let _ = wv.set_bounds(tauri::Rect {
              position: tauri::PhysicalPosition::new(rect.0, rect.1).into(),
              size: tauri::PhysicalSize::new(rect.2, rect.3).into(),
            });
            let _ = wv.show();
          }
        }
      } else if keep_group_offscreen_win {
        Self::resume_warm_entry_if_needed(app, entry, auto_approve);
        let offscreen_x = (phys_size.width.max(3000) + 1200) as i32;
        let park_w = right_phys.max(800);
        let park_h = wv_height_phys.max(600);
        let rect = (offscreen_x, top_phys as i32, park_w, park_h);
        if locked.should_apply_webview_bounds(&entry.webview_label, rect) {
          if let Some(wv) = app.get_webview(&entry.webview_label) {
            let _ = wv.set_bounds(tauri::Rect {
              position: tauri::PhysicalPosition::new(rect.0, rect.1).into(),
              size: tauri::PhysicalSize::new(rect.2, rect.3).into(),
            });
            let _ = wv.show();
          }
        }
      } else if !keep_visible {
        if locked.take_reset_extra_zoom(&entry.webview_label, base_zoom) {
          if let Some(wv) = app.get_webview(&entry.webview_label) {
            let _ = wv.set_zoom(base_zoom);
          }
        }
        if locked.should_hide_webview(&entry.webview_label) {
          if let Some(wv) = app.get_webview(&entry.webview_label) {
            let _ = wv.hide();
          }
        }
      }
    }

    #[cfg(target_os = "macos")]
    if group_work_behind {
      if let Some(mgr_wv) = app.get_webview("manager") {
        platform::raise_macos_webview_to_front(&mgr_wv);
      }
    }

    #[cfg(not(windows))]
    let has_active_committed = active_committed_label.is_some();
    if let Some(active_label) = active_committed_label {
      let active_in_extra = locked
        .active_slot
        .as_ref()
        .is_some_and(|s| extra_rects.contains_key(&s.account_key));
      if !active_in_extra {
        if let Some(acc_wv) = app.get_webview(&active_label) {
          if locked.modal_active || right_phys <= 1 || wv_height_phys <= 1 {
            if locked.should_hide_webview(&active_label) {
              let _ = acc_wv.hide();
            }
            Self::set_right_webview_input_frozen(&acc_wv, locked.modal_active);
            if locked.modal_active && extra_rects.is_empty() {
              if let Some(mgr_wv) = app.get_webview("manager") {
                platform::raise_desktop_webview_to_front(&mgr_wv);
                platform::focus_desktop_webview(&mgr_wv);
              }
            }
          } else {
            if let Some(entry) = locked
              .active_slot
              .as_ref()
              .and_then(|s| locked.warm_pool.get(&s.account_key))
            {
              Self::resume_warm_entry_if_needed(app, entry, auto_approve);
            }
            if locked.take_reset_extra_zoom(&active_label, base_zoom) {
              let _ = acc_wv.set_zoom(base_zoom);
            }
            let rect = (left_phys as i32, top_phys as i32, right_phys, wv_height_phys);
            if locked.should_apply_webview_bounds(&active_label, rect) {
              let _ = acc_wv.set_bounds(tauri::Rect {
                position: tauri::PhysicalPosition::new(rect.0, rect.1).into(),
                size: tauri::PhysicalSize::new(rect.2, rect.3).into(),
              });
              #[cfg(target_os = "macos")]
              platform::apply_macos_webview_bottom_corners(&acc_wv, 19.0);
              let _ = acc_wv.show();
            }
            platform::raise_desktop_webview_to_front(&acc_wv);
            Self::set_right_webview_input_frozen(&acc_wv, false);
          }
        }
      }
    } else if extra_rects.is_empty() {
      if let Some(mgr_wv) = app.get_webview("manager") {
        platform::raise_desktop_webview_to_front(&mgr_wv);
        if locked.modal_active || main_win.is_focused().unwrap_or(false) {
          platform::focus_desktop_webview(&mgr_wv);
        }
        #[cfg(target_os = "macos")]
        {
          if let Some(loading_label) =
            active_loading_label.filter(|_| right_phys > 1 && wv_height_phys > 1)
          {
            if locked.take_reset_extra_zoom(&loading_label, base_zoom) {
              if let Some(loading_wv) = app.get_webview(&loading_label) {
                let _ = loading_wv.set_zoom(base_zoom);
              }
            }
            let rect = (left_phys as i32, top_phys as i32, right_phys, wv_height_phys);
            if locked.should_apply_webview_bounds(&loading_label, rect) {
              if let Some(loading_wv) = app.get_webview(&loading_label) {
                let _ = loading_wv.set_bounds(tauri::Rect {
                  position: tauri::PhysicalPosition::new(rect.0, rect.1).into(),
                  size: tauri::PhysicalSize::new(rect.2, rect.3).into(),
                });
                platform::apply_macos_webview_bottom_corners(&loading_wv, 19.0);
                let _ = loading_wv.show();
                platform::raise_desktop_webview_to_front(&mgr_wv);
              }
            }
          }
        }
      }
    }

    for (key, (px, py, pw, ph, extra_zoom)) in &extra_rects {
      if let Some(entry) = locked.warm_pool.get(key) {
        Self::resume_warm_entry_if_needed(app, entry, auto_approve);
        let rect = (*px, *py, *pw, *ph);
        let target_zoom = (base_zoom * extra_zoom.unwrap_or(1.0)).clamp(0.4, 2.0);
        if let Some(wv) = app.get_webview(&entry.webview_label) {
          if locked.should_apply_extra_zoom(&entry.webview_label, target_zoom, base_zoom) {
            let _ = wv.set_zoom(target_zoom);
          }
          if locked.should_apply_webview_bounds(&entry.webview_label, rect) {
            let _ = wv.set_bounds(tauri::Rect {
              position: tauri::PhysicalPosition::new(rect.0, rect.1).into(),
              size: tauri::PhysicalSize::new(rect.2, rect.3).into(),
            });
            #[cfg(target_os = "macos")]
            platform::apply_macos_webview_bottom_corners(&wv, 14.0);
            let _ = wv.show();
          }
          platform::raise_desktop_webview_to_front(&wv);
          Self::set_right_webview_input_frozen(&wv, false);
        }
      }
    }
    if locked.desktop_extra_blocked {
      for (key, ..) in &locked.desktop_extra_webviews {
        if let Some(entry) = locked.warm_pool.get(key) {
          if locked.take_reset_extra_zoom(&entry.webview_label, base_zoom) {
            if let Some(wv) = app.get_webview(&entry.webview_label) {
              let _ = wv.set_zoom(base_zoom);
            }
          }
          if locked.should_hide_webview(&entry.webview_label) {
            if let Some(wv) = app.get_webview(&entry.webview_label) {
              let _ = wv.hide();
            }
          }
        }
      }
      #[cfg(not(windows))]
      if extra_rects.is_empty() && (!has_active_committed || locked.modal_active) {
        if let Some(mgr_wv) = app.get_webview("manager") {
          platform::raise_desktop_webview_to_front(&mgr_wv);
          let _ = mgr_wv.set_focus();
        }
      }
    }

    {
      let mut cache = locked.desktop_layout_cache.lock().unwrap_or_else(|e| e.into_inner());
      cache.retain(|label, _| {
        label == "manager" || locked.warm_pool.values().any(|e| e.webview_label == *label)
      });
      let mut zcache = locked.desktop_extra_zoom_cache.lock().unwrap_or_else(|e| e.into_inner());
      zcache.retain(|label, _| locked.warm_pool.values().any(|e| e.webview_label == *label));
    }
  }

  #[cfg(desktop)]
  pub async fn recompute_desktop_bounds(&self, app: &AppHandle) {
    let locked = self.inner.lock().await;
    Self::apply_desktop_layout_locked(app, &locked);
  }


  async fn build_diagnostic_meta(&self) -> (serde_json::Value, PathBuf) {
    let locked = self.inner.lock().await;
    let mut provider_counts: HashMap<String, usize> = HashMap::new();
    let mut auth_count = 0usize;
    for acc in &locked.store.accounts {
      *provider_counts
        .entry(acc.provider_id.as_str().to_string())
        .or_insert(0) += 1;
      if acc.auth_state == AuthState::Authenticated {
        auth_count += 1;
      }
    }
    let meta = serde_json::json!({
      "appVersion": env!("CARGO_PKG_VERSION"),
      "platform": crate::observability::normalized_platform_name(),
      "osInfo": crate::observability::os_info_label(),
      "accountCount": locked.store.accounts.len(),
      "authenticatedCount": auth_count,
      "providerCounts": provider_counts,
      "groupCount": locked.store.group_chats.len(),
      "enableProtocolTransport": locked.store.settings.enable_protocol_transport,
      "autoApprove": locked.store.settings.auto_approve,
      "preventSleep": locked.store.settings.prevent_sleep,
    });
    (meta, locked.app_data_dir.clone())
  }

  pub async fn build_diagnostic_preview(&self) -> crate::observability::DiagnosticPreview {
    let (meta, _) = self.build_diagnostic_meta().await;
    let (logs_preview, log_lines) = crate::observability::read_sanitized_logs(128 * 1024);
    let byte_size = logs_preview.len();
    crate::observability::DiagnosticPreview {
      platform: crate::observability::normalized_platform_name().to_string(),
      app_version: env!("CARGO_PKG_VERSION").to_string(),
      os_info: crate::observability::os_info_label(),
      log_lines,
      byte_size,
      meta,
      logs_preview,
    }
  }

  pub async fn export_diagnostic_bundle(
    &self,
    app: &AppHandle,
    summary: Option<String>,
  ) -> Result<crate::observability::DiagnosticExportResult, String> {
    let (meta, app_data_dir) = self.build_diagnostic_meta().await;
    let clean_summary = crate::observability::sanitize_diagnostic_text(
      summary.as_deref().unwrap_or("").trim(),
    );
    let (logs, log_lines) = crate::observability::read_sanitized_logs(256 * 1024);
    let meta_pretty = serde_json::to_string_pretty(&meta).unwrap_or_else(|_| "{}".to_string());
    let bundle = format!(
      "=== Dualdesk Diagnostic Bundle ===\nGeneratedAtMs: {}\nSummary: {}\n\n--- Environment Meta (Sanitized) ---\n{}\n\n--- Logs (Sanitized) ---\n{}\n",
      now_ms(),
      if clean_summary.is_empty() { "(none)" } else { &clean_summary },
      meta_pretty,
      if logs.is_empty() { "(no logs recorded)" } else { &logs }
    );
    let byte_size = bundle.len();
    let filename = format!("dualdesk-diag-{}.txt", now_ms() / 1000);
    #[cfg(desktop)]
    let configured_dir = self.configured_download_directory();
    #[cfg(not(desktop))]
    let configured_dir: Option<PathBuf> = None;
    let base_dir = configured_dir
      .or_else(|| app.path().download_dir().ok().filter(|p| p.is_dir()))
      .unwrap_or_else(|| app_data_dir.clone());
    let dest = base_dir.join(&filename);
    let fallback_dest = app_data_dir.join(&filename);
    let written_path = if std::fs::write(&dest, bundle.as_bytes()).is_ok() {
      dest
    } else {
      std::fs::write(&fallback_dest, bundle.as_bytes())
        .map_err(|e| format!("写入本地诊断日志失败: {e}"))?;
      fallback_dest
    };
    let path_str = written_path.to_string_lossy().to_string();
    Ok(crate::observability::DiagnosticExportResult {
      saved_local_path: Some(path_str.clone()),
      log_lines,
      byte_size,
      message: format!("已导出脱敏诊断日志：{path_str}"),
    })
  }

}

#[cfg(desktop)]
struct DesktopProbeResult {
  is_auth: bool,
  logged_out: bool,
  stale_session: bool,
  page_error: String,
  page_diag: String,
  typed: String,
  email: String,
  display_name: String,
  avatar: String,
  quota_text: String,
  quota_pct: Option<u8>,
  quota_detail: Option<QuotaDetail>,
  pending_hotkey: Option<u8>,
}
