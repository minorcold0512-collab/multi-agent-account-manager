use super::*;

// 单聊目标只有 Muse 账号（轻量协议或网页模式），
// 不再有内置大脑 / 外部 API / CLI 目标。
enum DirectOutcomeData {
  Protocol {
    target_key: AccountKey,
    timezone: Option<String>,
    cookie_header: String,
    outcome: crate::protocol_client::ProtocolOutcome<crate::protocol_client::ProtocolReply>,
  },
}

impl SessionManager {
  pub(super) fn uses_native_direct_stage(acc: &AccountRecord) -> bool {
    acc.auth_state == AuthState::Authenticated
      && acc.provider_id.is_muse()
      && acc.lightweight_chat
  }

  pub(crate) async fn read_protocol_cookie_header_for_key(
    &self,
    app: &AppHandle,
    key: &AccountKey,
  ) -> Result<String, String> {
    let spec = resolve_provider(&key.provider_id).ok_or_else(|| "未找到对应的服务配置".to_string())?;
    #[cfg(target_os = "macos")]
    {
      let url = Url::parse(&spec.info.entry_url).map_err(|_| "服务入口地址无效".to_string())?;
      let parsed_uuid = Uuid::parse_str(&key.uuid).map_err(|_| "无效的账号 UUID".to_string())?;
      let _guard = self.protocol_cookie_read_lock.lock().await;
      let mut res = Err("uninitialized".to_string());
      for (idx, delay_ms) in [0u64, 250, 500].iter().enumerate() {
        if *delay_ms > 0 {
          tokio::time::sleep(std::time::Duration::from_millis(*delay_ms)).await;
        }
        res = platform::read_macos_cookies_for_url(app, parsed_uuid, url.clone())
          .await
          .map(|(header, _)| header);
        if res.as_ref().map_or(false, |h| !h.trim().is_empty()) || idx == 2 {
          break;
        }
      }
      let base_key = base_account_key(key);
      if let Ok(ref header) = res {
        if !header.trim().is_empty() {
          if let Ok(mut cache) = self.windows_protocol_cookie_cache.lock() {
            cache.insert(base_key, (header.clone(), now_ms()));
          }
          return Ok(header.clone());
        }
      }
      let now = now_ms();
      if let Ok(cache) = self.windows_protocol_cookie_cache.lock() {
        if let Some((cached, ts)) = cache.get(&base_key) {
          if now.saturating_sub(*ts) < 900_000 && !cached.trim().is_empty() {
            return Ok(cached.clone());
          }
        }
      }
      if let Err(ref err) = res {
        crate::observability::log_event(
          "WARN",
          "cookie",
          &format!("read_protocol_cookie({}): {err}", key.provider_id.as_str()),
        );
      }
      return res;
    }
    #[cfg(windows)]
    {
      let _ = &self.protocol_cookie_read_lock;
      let url = Url::parse(&spec.info.entry_url).map_err(|_| "服务入口地址无效".to_string())?;
      let base_key = base_account_key(key);
      let (in_warm_pool, _profile_dir) = {
        let locked = self.inner.lock().await;
        (
          locked.warm_pool.contains_key(&base_key),
          locked.app_data_dir.join("profiles").join(&base_key.uuid),
        )
      };
      if !in_warm_pool {
        let now = now_ms();
        if let Ok(cache) = self.windows_protocol_cookie_cache.lock() {
          if let Some((header, ts)) = cache.get(&base_key) {
            if now.saturating_sub(*ts) < 300_000 && !header.trim().is_empty() {
              return Ok(header.clone());
            }
          }
        }
      }
      let mut res = self
        .read_windows_cookies_for_url(app, key, url.clone())
        .await
        .map(|(header, _)| header);
      if res.as_ref().map_or(true, |h| h.trim().is_empty()) {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        res = self
          .read_windows_cookies_for_url(app, key, url)
          .await
          .map(|(header, _)| header);
      }
      if let Ok(ref header) = res {
        if !header.trim().is_empty() {
          if let Ok(mut cache) = self.windows_protocol_cookie_cache.lock() {
            cache.insert(base_key, (header.clone(), now_ms()));
          }
          return Ok(header.clone());
        }
      }
      let now = now_ms();
      if let Ok(cache) = self.windows_protocol_cookie_cache.lock() {
        if let Some((cached, ts)) = cache.get(&base_key) {
          if now.saturating_sub(*ts) < 600_000 && !cached.trim().is_empty() {
            return Ok(cached.clone());
          }
        }
      }
      return res;
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
      let _ = (app, spec, &self.protocol_cookie_read_lock, &self.windows_protocol_cookie_cache);
      Err("当前平台暂不支持协议 Cookie 读取".to_string())
    }
  }

  #[allow(dead_code)]
  pub(crate) async fn read_protocol_cookie_header_cached_for_key(
    &self,
    app: &AppHandle,
    key: &AccountKey,
    max_age_ms: u64,
  ) -> Result<String, String> {
    let base_key = base_account_key(key);
    let now = now_ms();
    if let Ok(cache) = self.windows_protocol_cookie_cache.lock() {
      if let Some((cached, ts)) = cache.get(&base_key).or_else(|| cache.get(key)) {
        if now.saturating_sub(*ts) < max_age_ms && !cached.trim().is_empty() {
          return Ok(cached.clone());
        }
      }
    }
    self.read_protocol_cookie_header_for_key(app, key).await
  }

  pub(crate) async fn read_protocol_cookie_header_no_spawn(
    &self,
    app: &AppHandle,
    key: &AccountKey,
  ) -> Result<String, String> {
    #[cfg(windows)]
    {
      let base_key = base_account_key(key);
      let now = now_ms();
      if let Ok(cache) = self.windows_protocol_cookie_cache.lock() {
        if let Some((cached, ts)) = cache.get(&base_key).or_else(|| cache.get(key)) {
          if !cached.trim().is_empty() && now.saturating_sub(*ts) <= 300_000 {
            return Ok(cached.clone());
          }
        }
      }
      if let Some(spec) = resolve_provider(&key.provider_id) {
        let (in_warm_pool, _profile_dir) = {
          let locked = self.inner.lock().await;
          (
            locked.warm_pool.contains_key(&base_key),
            locked.app_data_dir.join("profiles").join(&base_key.uuid),
          )
        };
        if in_warm_pool {
          if let Ok(specs) = self
            .read_windows_cookie_specs_for_hosts_with_spawn(
              app,
              &base_key,
              spec.cookie_hosts(),
              false,
            )
            .await
          {
            let hdr = specs
              .into_iter()
              .filter(|c| !c.name.trim().is_empty())
              .map(|c| format!("{}={}", c.name.trim(), c.value))
              .collect::<Vec<_>>()
              .join("; ");
            if !hdr.trim().is_empty() {
              if let Ok(mut cache) = self.windows_protocol_cookie_cache.lock() {
                cache.insert(base_key, (hdr.clone(), now_ms()));
              }
              return Ok(hdr);
            }
          }
        }
      }
      return Ok(String::new());
    }
    #[cfg(not(windows))]
    {
      self.read_protocol_cookie_header_for_key(app, key).await
    }
  }

  fn apply_quota_only_locked(
    locked: &mut InnerState,
    key: &AccountKey,
    quota_text_opt: Option<String>,
    quota_pct_opt: Option<u8>,
    quota_detail_opt: Option<QuotaDetail>,
    persist: bool,
  ) -> bool {
    let Some(target) = locked
      .store
      .accounts
      .iter_mut()
      .find(|a| {
        a.provider_id == key.provider_id
          && a.uuid == key.uuid
          && a.auth_state == AuthState::Authenticated
      })
    else {
      return false;
    };
    let mut changed = false;
    if let Some(detail) = quota_detail_opt {
      if target.quota_detail.as_ref() != Some(&detail) {
        target.quota_detail = Some(detail);
        changed = true;
      }
    }
    if let Some(qt) = quota_text_opt {
      let cleaned_qt = qt.trim();
      if !cleaned_qt.is_empty() && cleaned_qt.len() <= 60 {
        let is_placeholder = cleaned_qt == "额度充足" || cleaned_qt == "正在同步额度…";
        let should_overwrite = match (&target.quota_text, is_placeholder) {
          (Some(existing), true) if existing != "额度充足" && existing != "正在同步额度…" => false,
          (Some(existing), _)
            if existing == cleaned_qt && target.quota_percent == quota_pct_opt =>
          {
            false
          }
          _ => true,
        };
        if should_overwrite {
          target.quota_text = Some(cleaned_qt.to_string());
          target.quota_percent = quota_pct_opt;
          changed = true;
        }
      }
    }
    if changed && persist {
      locked.persist_metadata().is_ok()
    } else {
      changed
    }
  }

  /// 额度同步失败：记录退避（1→2→5→10 分钟封顶）并把失败原因写到账号状态，
  /// 避免界面一直停在「正在同步额度」无提示。返回 true 表示状态已变更。
  async fn record_quota_sync_failure(
    self: &Arc<Self>,
    app: &AppHandle,
    key: &AccountKey,
    reason: &str,
    persist_and_emit: bool,
  ) -> bool {
    let (fail_count, retry_secs) = {
      let mut state = match self.quota_retry_state.lock() {
        Ok(s) => s,
        Err(_) => return false,
      };
      let entry = state.entry(key.clone()).or_insert((0, 0));
      entry.0 = entry.0.saturating_add(1);
      let secs = match entry.0 {
        1 => 60,
        2 => 120,
        3 => 300,
        _ => 600,
      };
      entry.1 = now_ms() + secs * 1000;
      (entry.0, secs)
    };
    let _ = fail_count;
    let retry_mins = (retry_secs + 59) / 60;
    let text = format!("额度同步失败（{reason}），约{retry_mins}分钟后自动重试");
    let changed = {
      let mut locked = self.inner.lock().await;
      let Some(target) = locked.store.accounts.iter_mut().find(|a| {
        a.provider_id == key.provider_id
          && a.uuid == key.uuid
          && a.auth_state == AuthState::Authenticated
      }) else {
        return false;
      };
      if target.quota_text.as_deref() == Some(text.as_str()) {
        false
      } else {
        target.quota_text = Some(text);
        true
      }
    };
    if changed && persist_and_emit {
      let snap = self.get_snapshot().await;
      self.emit_snapshot(app, &snap);
    }
    changed
  }

  async fn refresh_account_quota_only_inner(
    self: &Arc<Self>,
    app: &AppHandle,
    key: AccountKey,
    allow_cold_spawn: bool,
    persist_and_emit: bool,
  ) -> bool {
    if !key.provider_id.is_muse() {
      return false;
    }
    // 失败退避期内不重试，避免高频刷新加重限流。
    {
      let now = now_ms();
      if let Ok(state) = self.quota_retry_state.lock() {
        if let Some((_, next_retry_ms)) = state.get(&key) {
          if now < *next_retry_ms {
            return false;
          }
        }
      }
    }
    {
      let locked = self.inner.lock().await;
      if !locked.store.accounts.iter().any(|a| {
        a.provider_id == key.provider_id
          && a.uuid == key.uuid
          && a.auth_state == AuthState::Authenticated
      }) {
        return false;
      }
    }
    let cookie_header = if allow_cold_spawn {
      self.read_protocol_cookie_header_for_key(app, &key).await
    } else {
      self.read_protocol_cookie_header_no_spawn(app, &key).await
    }
    .unwrap_or_default();
    if cookie_header.trim().is_empty() {
      return self
        .record_quota_sync_failure(app, &key, "登录失效", persist_and_emit)
        .await;
    }
    let (qt, qp, qd, qerr) = match crate::protocol_muse::fetch_account_status(&cookie_header).await {
      crate::protocol_client::ProtocolOutcome::Ok(st) => {
        (st.quota_text, st.quota_percent, st.quota_detail, st.quota_error)
      }
      crate::protocol_client::ProtocolOutcome::NeedsAuth(_) => {
        return self
          .record_quota_sync_failure(app, &key, "登录失效", persist_and_emit)
          .await;
      }
      crate::protocol_client::ProtocolOutcome::FallbackWebView(msg) => {
        let reason_owned;
        let reason = if crate::protocol_client::is_rate_limit_error_message(&msg) {
          "服务限流"
        } else if msg.contains("403") || msg.contains("风控") {
          "网络异常（403拦截）"
        } else if msg.contains("解析失败") {
          "网络异常（响应解析失败）"
        } else if msg.contains("初始化") {
          "网络异常（客户端初始化失败）"
        } else {
          reason_owned = format!("网络异常（{}）", msg.chars().take(60).collect::<String>());
          &reason_owned
        };
        return self
          .record_quota_sync_failure(app, &key, reason, persist_and_emit)
          .await;
      }
      crate::protocol_client::ProtocolOutcome::NeedsApproval { .. } => {
        return self
          .record_quota_sync_failure(app, &key, "网络异常", persist_and_emit)
          .await;
      }
    };
    if qt.is_none() && qp.is_none() && qd.is_none() {
      let reason = qerr.unwrap_or_else(|| "未获取到额度数据".to_string());
      return self
        .record_quota_sync_failure(app, &key, &reason, persist_and_emit)
        .await;
    }
    if let Ok(mut state) = self.quota_retry_state.lock() {
      state.remove(&key);
    }
    let changed = {
      let mut locked = self.inner.lock().await;
      Self::apply_quota_only_locked(&mut locked, &key, qt, qp, qd, persist_and_emit)
    };
    if changed && persist_and_emit {
      let snap = self.get_snapshot().await;
      self.emit_snapshot(app, &snap);
    }
    changed
  }

  pub(crate) async fn refresh_web_accounts_quota_via_api(
    self: &Arc<Self>,
    app: &AppHandle,
    allow_cold_spawn: bool,
  ) {
    if self
      .quota_refresh_running
      .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
      .is_err()
    {
      return;
    }
    struct QuotaRefreshGuard(Arc<SessionManager>);
    impl Drop for QuotaRefreshGuard {
      fn drop(&mut self) {
        self.0.quota_refresh_running.store(false, Ordering::SeqCst);
      }
    }
    let _guard = QuotaRefreshGuard(Arc::clone(self));
    let keys: Vec<AccountKey> = {
      let locked = self.inner.lock().await;
      locked
        .store
        .accounts
        .iter()
        .filter(|a| {
          a.auth_state == AuthState::Authenticated
            && !a.lightweight_chat
            && a.provider_id.is_muse()
        })
        .map(|a| AccountKey {
          provider_id: a.provider_id.clone(),
          uuid: a.uuid.clone(),
        })
        .collect()
    };
    let mut any_changed = false;
    for (idx, key) in keys.into_iter().enumerate() {
      if idx > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(2000 + (now_ms() % 3000))).await;
      }
      if let Ok(true) = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        self.refresh_account_quota_only_inner(app, key, allow_cold_spawn, false),
      )
      .await
      {
        any_changed = true;
      }
    }
    if any_changed {
      let snap_opt = {
        let mut locked = self.inner.lock().await;
        if locked.persist_metadata().is_ok() {
          Some(Self::snapshot_from_locked(&locked))
        } else {
          None
        }
      };
      if let Some(snap) = snap_opt {
        self.emit_snapshot(app, &snap);
      }
    }
  }

  pub(super) fn is_direct_thread_url(provider_id: &ProviderId, raw_url: &str) -> bool {
    let Ok(u) = Url::parse(raw_url.trim()) else {
      return false;
    };
    if u.scheme() != "https" || !provider_id.is_muse() {
      return false;
    }
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let path = u.path();
    (host == "muse.ai" || host.ends_with(".muse.ai"))
      && ((path.starts_with("/c/") && path.len() > 3)
        || (path.starts_with("/chat/") && path.len() > 6)
        || (path.starts_with("/hatch/") && path.len() > 7))
  }

  pub(super) fn build_muse_direct_prompt(messages: &[GroupChatMessage], latest_user_content: &str) -> Option<String> {
    let history: Vec<String> = messages
      .iter()
      .rev()
      .filter(|m| m.status == GroupReplyStatus::Done && !m.content.trim().is_empty())
      .take(6)
      .collect::<Vec<_>>()
      .into_iter()
      .rev()
      .map(|m| {
        let speaker = if m.role == "user" { "用户" } else { "助手" };
        let snippet = m.content.trim().chars().take(600).collect::<String>();
        format!("{}: {}", speaker, snippet)
      })
      .collect();
    if history.is_empty() {
      None
    } else {
      Some(format!(
        "以下是同一会话中的近期上下文，请承接语境继续回复用户最新问题：\n{}\n\n用户最新问题：{}",
        history.join("\n"),
        latest_user_content
      ))
    }
  }

  pub async fn refresh_lightweight_account_status(
    self: &Arc<Self>,
    app: &AppHandle,
    key: AccountKey,
    emit_notice: bool,
  ) -> Result<ManagerSnapshot, String> {
    let (was_authenticated, auth_updated_at_ms) = {
      let locked = self.inner.lock().await;
      let acc = locked
        .store
        .accounts
        .iter()
        .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
        .ok_or_else(|| "未找到对应的账号记录".to_string())?
        .clone();
      (
        acc.auth_state == AuthState::Authenticated,
        acc.auth_updated_at_ms,
      )
    };
    let cookie_header = match self.read_protocol_cookie_header_for_key(app, &key).await {
      Ok(hdr) => hdr,
      Err(err) => {
        let mut locked = self.inner.lock().await;
        if emit_notice {
          locked.notice = Some(err);
        }
        let snap = Self::snapshot_from_locked(&locked);
        drop(locked);
        self.emit_snapshot(app, &snap);
        return Ok(snap);
      }
    };
    if cookie_header.trim().is_empty()
      && (was_authenticated || now_ms().saturating_sub(auth_updated_at_ms) <= 120_000)
    {
      let mut locked = self.inner.lock().await;
      if emit_notice {
        locked.notice = Some("暂未读取到最新登录 Cookie，请稍后重试".to_string());
      }
      let snap = Self::snapshot_from_locked(&locked);
      drop(locked);
      self.emit_snapshot(app, &snap);
      return Ok(snap);
    }

    let mut outcome =
      crate::protocol_muse::fetch_account_status(&cookie_header).await;
    if matches!(outcome, crate::protocol_client::ProtocolOutcome::NeedsAuth(_)) && was_authenticated {
      self.invalidate_windows_protocol_cookie_cache(&base_account_key(&key));
      if let Ok(fresh_cookie) = self.read_protocol_cookie_header_for_key(app, &key).await {
        if !fresh_cookie.trim().is_empty() && fresh_cookie != cookie_header {
          outcome =
            crate::protocol_muse::fetch_account_status(&fresh_cookie).await;
        }
      }
    }
    match outcome {
      crate::protocol_client::ProtocolOutcome::Ok(st) => {
        let _ = self
          .apply_detected_metadata(
            app,
            key.clone(),
            0,
            None,
            None,
            None,
            st.quota_text,
            st.quota_percent,
            st.quota_detail,
          )
          .await;
        #[cfg(target_os = "macos")]
        self.refresh_account_cookie_expiry(app, key.clone(), emit_notice).await;
        let mut locked = self.inner.lock().await;
        if emit_notice {
          locked.notice = Some("已同步 Muse 轻量协议状态与额度".to_string());
        }
        let snap = Self::snapshot_from_locked(&locked);
        drop(locked);
        self.emit_snapshot(app, &snap);
        Ok(snap)
      }
      crate::protocol_client::ProtocolOutcome::NeedsAuth(msg) => {
        self.apply_logged_out_state(app, key, 0).await;
        let mut locked = self.inner.lock().await;
        if emit_notice {
          locked.notice = Some(msg);
        }
        let snap = Self::snapshot_from_locked(&locked);
        drop(locked);
        self.emit_snapshot(app, &snap);
        Ok(snap)
      }
      crate::protocol_client::ProtocolOutcome::FallbackWebView(err) => {
        let mut locked = self.inner.lock().await;
        if emit_notice {
          locked.notice = Some(err);
        }
        let snap = Self::snapshot_from_locked(&locked);
        drop(locked);
        self.emit_snapshot(app, &snap);
        Ok(snap)
      }
      crate::protocol_client::ProtocolOutcome::NeedsApproval { .. } => Ok(self.get_snapshot().await),
    }
  }

  pub async fn set_account_lightweight_chat(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
    enabled: bool,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    if !provider_id.is_muse() {
      return Err("仅 Muse 账号支持切换模式".to_string());
    }
    let key = AccountKey {
      provider_id: provider_id.clone(),
      uuid: uuid.clone(),
    };
    let (is_active, is_authed, snap) = {
      let mut locked = self.inner.lock().await;
      let idx = locked
        .store
        .accounts
        .iter()
        .position(|a| a.provider_id == provider_id && a.uuid == uuid)
        .ok_or_else(|| "未找到对应的账号记录".to_string())?;
      let changed = locked.store.accounts[idx].lightweight_chat != enabled;
      let mut store_dirty = false;
      if changed {
        locked.store.accounts[idx].lightweight_chat = enabled;
        store_dirty = true;
      }
      let is_active = locked
        .active_slot
        .as_ref()
        .is_some_and(|s| s.account_key == key);
      let is_authed = locked.store.accounts[idx].auth_state == AuthState::Authenticated;
      let alias = locked.store.accounts[idx].alias.clone();
      if enabled {
        #[cfg(desktop)]
        {
          if let Some(entry) = locked.warm_pool.remove(&key) {
            if let Some(wv) = app.get_webview(&entry.webview_label) {
              if let Ok(cur_url) = wv.url() {
                if Self::is_direct_thread_url(&provider_id, cur_url.as_str()) {
                  let url_str = cur_url.to_string();
                  if let Some(chat) = locked.store.direct_chats.iter_mut().find(|c| {
                    c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &provider_id
                      && c.account_uuid == uuid
                  }) {
                    if chat.thread_url.as_deref() != Some(url_str.as_str()) {
                      chat.thread_url = Some(url_str);
                      store_dirty = true;
                    }
                  } else {
                    locked.store.direct_chats.push(DirectChatRecord {
                      provider_id: Some(provider_id.clone()),
                      account_uuid: uuid.clone(),
                      thread_url: Some(url_str),
                      last_remote_event_id: None,
                      active_topic_id: None,
                      active_topic_title: None,
                      archived_topics: Vec::new(),
                      messages: Vec::new(),
                    });
                    store_dirty = true;
                  }
                }
              }
            }
            Self::close_warm_entry(app, entry);
          }
          if is_active {
            Self::apply_desktop_layout_locked(app, &locked);
          }
        }
        locked.pending_open_urls.remove(&key);
        if changed {
          locked.notice = Some(format!("已为「{}」开启原生轻量单聊，已释放网页视图", alias));
        }
      } else {
        if let Some(thread_url) = locked
          .store
          .direct_chats
          .iter()
          .find(|c| {
            c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &provider_id
              && c.account_uuid == uuid
          })
          .and_then(|c| c.thread_url.clone())
          .filter(|tu| Self::is_direct_thread_url(&provider_id, tu))
        {
          locked.pending_open_urls.insert(key.clone(), thread_url);
        }
        if changed {
          locked.notice = Some(format!("已将「{}」切换回网页端模式", alias));
        }
      }
      if store_dirty {
        locked.persist_metadata()?;
      }
      let snap = Self::snapshot_from_locked(&locked);
      (is_active, is_authed, snap)
    };
    self.emit_snapshot(app, &snap);
    if !enabled && is_active {
      return self.switch_account_internal(app, key, true).await;
    }
    if enabled && !is_authed {
      let _ = self.refresh_lightweight_account_status(app, key, false).await;
      return Ok(self.get_snapshot().await);
    }
    Ok(snap)
  }

  pub async fn batch_set_lightweight_chat(
    self: &Arc<Self>,
    app: &AppHandle,
    enabled: bool,
  ) -> Result<ManagerSnapshot, String> {
    let (changed_count, need_switch_key, snap) = {
      let mut locked = self.inner.lock().await;
      let mut target_keys: Vec<(ProviderId, String)> = Vec::new();
      let mut changed_count = 0usize;
      for acc in &mut locked.store.accounts {
        if !acc.provider_id.is_muse() {
          continue;
        }
        target_keys.push((acc.provider_id.clone(), acc.uuid.clone()));
        if acc.lightweight_chat != enabled {
          acc.lightweight_chat = enabled;
          changed_count += 1;
        }
      }
      if enabled {
        for (provider_id, uuid) in &target_keys {
          let key = AccountKey {
            provider_id: provider_id.clone(),
            uuid: uuid.clone(),
          };
          locked.pending_open_urls.remove(&key);
          #[cfg(desktop)]
          if let Some(entry) = locked.warm_pool.remove(&key) {
            if let Some(wv) = app.get_webview(&entry.webview_label) {
              if let Ok(cur_url) = wv.url() {
                if Self::is_direct_thread_url(provider_id, cur_url.as_str()) {
                  let url_str = cur_url.to_string();
                  if let Some(chat) = locked.store.direct_chats.iter_mut().find(|c| {
                    c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == provider_id
                      && c.account_uuid == *uuid
                  }) {
                    chat.thread_url = Some(url_str);
                  } else {
                    locked.store.direct_chats.push(DirectChatRecord {
                      provider_id: Some(provider_id.clone()),
                      account_uuid: uuid.clone(),
                      thread_url: Some(url_str),
                      last_remote_event_id: None,
                      active_topic_id: None,
                      active_topic_title: None,
                      archived_topics: Vec::new(),
                      messages: Vec::new(),
                    });
                  }
                }
              }
            }
            Self::close_warm_entry(app, entry);
          }
        }
        #[cfg(desktop)]
        Self::apply_desktop_layout_locked(app, &locked);
      } else {
        for (provider_id, uuid) in &target_keys {
          let key = AccountKey {
            provider_id: provider_id.clone(),
            uuid: uuid.clone(),
          };
          if let Some(thread_url) = locked
            .store
            .direct_chats
            .iter()
            .find(|c| {
              c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == provider_id
                && c.account_uuid == *uuid
            })
            .and_then(|c| c.thread_url.clone())
            .filter(|tu| Self::is_direct_thread_url(provider_id, tu))
          {
            locked.pending_open_urls.insert(key, thread_url);
          }
        }
      }
      if changed_count > 0 {
        locked.notice = Some(if enabled {
          format!("已将 {changed_count} 个账号切换为原生轻量模式")
        } else {
          format!("已将 {changed_count} 个账号切回网页端模式")
        });
        locked.persist_metadata()?;
      } else {
        locked.notice = Some("当前没有需要切换的账号".to_string());
      }
      let need_switch_key = if !enabled {
        locked
          .active_slot
          .as_ref()
          .map(|s| s.account_key.clone())
          .filter(|k| k.provider_id.is_muse())
      } else {
        None
      };
      (changed_count, need_switch_key, Self::snapshot_from_locked(&locked))
    };
    self.emit_snapshot(app, &snap);
    if let Some(active_key) = need_switch_key {
      if changed_count > 0 {
        return self.switch_account_internal(app, active_key, true).await;
      }
    }
    Ok(snap)
  }

  #[allow(clippy::too_many_arguments)]
  pub(super) async fn update_direct_reply(
    self: &Arc<Self>,
    app: &AppHandle,
    provider_id: &ProviderId,
    account_uuid: &str,
    msg_id: &str,
    status: GroupReplyStatus,
    content: Option<String>,
    error: Option<Option<String>>,
    media: Option<Vec<GroupMediaAttachment>>,
    thread_url: Option<String>,
    pending_approval: Option<Option<DirectApprovalRequest>>,
    persist: bool,
  ) {
    let (snap, notify_info) = {
      let mut locked = self.inner.lock().await;
      let display_alias = locked
        .store
        .accounts
        .iter()
        .find(|a| &a.provider_id == provider_id && a.uuid == account_uuid)
        .map(|a| a.alias.clone())
        .unwrap_or_else(|| account_uuid.chars().take(6).collect());
      let provider_label = resolve_provider(provider_id)
        .map(|s| s.info.short_name)
        .unwrap_or_else(|| provider_id.as_str().to_string());
      let Some(chat) = locked.store.direct_chats.iter_mut().find(|c| {
        c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == provider_id
          && c.account_uuid == account_uuid
      }) else {
        return;
      };
      let new_thread_url = thread_url.filter(|s| !s.trim().is_empty());
      let crate::storage::DirectChatRecord {
        messages: active_messages,
        archived_topics,
        thread_url: active_thread_url,
        ..
      } = chat;
      let (msg, owner_thread_url): (&mut GroupChatMessage, &mut Option<String>) =
        if active_messages.iter().any(|m| m.id == msg_id) {
          let Some(m) = active_messages.iter_mut().find(|m| m.id == msg_id) else {
            return;
          };
          (m, active_thread_url)
        } else {
          let Some(topic) = archived_topics
            .iter_mut()
            .find(|t| t.messages.iter().any(|m| m.id == msg_id))
          else {
            return;
          };
          let crate::storage::DirectChatTopic {
            messages: topic_messages,
            thread_url: topic_thread_url,
            ..
          } = topic;
          let Some(m) = topic_messages.iter_mut().find(|m| m.id == msg_id) else {
            return;
          };
          (m, topic_thread_url)
        };
      let text_only = !persist && msg.status == GroupReplyStatus::Streaming && status == msg.status
        && !msg.content.trim().is_empty() && content.as_ref().is_some_and(|text| !text.trim().is_empty())
        && error.is_none() && media.is_none() && pending_approval.is_none()
        && new_thread_url.is_none() && msg.note_actions.is_empty();
      if let Some(tu) = new_thread_url {
        *owner_thread_url = Some(tu);
      }
      let prev_status = msg.status;
      msg.status = status;
      msg.stage_label = match status {
        GroupReplyStatus::Sending => Some("思考中…".to_string()),
        GroupReplyStatus::Streaming => Some("输入中…".to_string()),
        GroupReplyStatus::WaitingApproval => Some("等待授权…".to_string()),
        _ => None,
      };
      if let Some(txt) = content {
        msg.content = txt;
      }
      if let Some(err_opt) = error {
        msg.error = err_opt;
      }
      if let Some(items) = media {
        msg.media = items;
      }
      if let Some(ap_opt) = pending_approval {
        msg.pending_approval = ap_opt;
      }
      let has_content = !msg.content.trim().is_empty() || !msg.media.is_empty();
      let notify_info = if prev_status != GroupReplyStatus::Done
        && status == GroupReplyStatus::Done
        && msg.role == "assistant"
        && has_content
      {
        let preview = Self::format_notification_preview(
          &msg.content, !msg.media.is_empty(), self.ui_english.load(Ordering::Relaxed),
        );
        Some((format!("{provider_label} · {display_alias}"), preview))
      } else {
        None
      };
      let stream_text = text_only.then(|| msg.content.clone());
      let need_snapshot_for_terminal = persist
        && matches!(
          status,
          GroupReplyStatus::Done
            | GroupReplyStatus::Error
            | GroupReplyStatus::NeedsAuth
            | GroupReplyStatus::WaitingApproval
        );
      if persist {
        if let Err(error) = locked.persist_message(msg_id) {
          let target = format!("{}:{account_uuid}", provider_id.as_str());
          if let Some(message) = Self::find_message_mut_locked(&mut locked.store, "direct", &target, msg_id) {
            message.status = GroupReplyStatus::Error;
            message.error = Some(error.clone());
          }
          locked.notice = Some(error);
          let snapshot = Self::snapshot_from_locked(&locked);
          drop(locked);
          self.emit_snapshot(app, &snapshot);
          return;
        }
      }
      if let Some(text) = stream_text {
        let key = format!("direct:{}:{account_uuid}", provider_id.as_str());
        if Self::emit_stream_text(app, &key, msg_id, &text) {
          return;
        }
      }
      (Self::snapshot_from_locked(&locked), notify_info)
    };
    self.emit_snapshot(app, &snap);
    if let Some((title, body)) = notify_info {
      self
        .notify_ai_reply(
          app,
          "direct",
          title,
          body,
          Some(provider_id.as_str().to_string()),
          Some(account_uuid.to_string()),
          None,
        )
        .await;
    }
  }


  pub async fn send_direct_message(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
    raw_content: &str,
    attachments: Option<Vec<crate::protocol_client::DirectUploadAttachment>>,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    if !provider_id.is_muse() {
      return Err("该服务暂不支持原生协议单聊".to_string());
    }
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let content = raw_content.trim().chars().take(60000).collect::<String>();
    let atts = attachments.unwrap_or_default();
    if atts.len() > 6 {
      return Err("单次最多附加 6 个文件".to_string());
    }
    for att in &atts {
      if att.data_base64.trim().is_empty() && att.local_path.as_deref().is_some_and(|p| !p.trim().is_empty()) {
        continue;
      }
      if att.data_base64.len() > 70_000_000 {
        return Err(format!("文件「{}」体积超过 50MB 限制", att.name));
      }
    }
    if content.is_empty() && atts.is_empty() {
      return Err("请输入要发送的消息内容".to_string());
    }

    let key = AccountKey {
      provider_id: provider_id.clone(),
      uuid: uuid.clone(),
    };
    let (timezone, bound_thread_url, last_remote_event_id, context_prompt, user_msg_id, assistant_msg_id, snap) = {
      let mut locked = self.inner.lock().await;
      let (alias, timezone) = {
        let spec = resolve_provider(&provider_id)
          .ok_or_else(|| "未找到对应的服务配置".to_string())?;
        let acc = locked
          .store
          .accounts
          .iter()
          .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
          .ok_or_else(|| format!("未找到对应的 {} 账号", spec.info.short_name))?
          .clone();
        if acc.auth_state != AuthState::Authenticated {
          return Err(format!("请先完成该 {} 账号的登录授权", spec.info.short_name));
        }
        (acc.alias, acc.timezone.clone())
      };

      let user_media = if atts.is_empty() {
        Vec::new()
      } else {
        Self::cache_user_upload_attachments(&locked.app_data_dir, &atts)?
      };
      #[cfg(desktop)]
      let cached_attach_note = if !user_media.is_empty() {
        Self::format_cached_attachment_paths(&locked.app_data_dir, &user_media, false)
      } else {
        None
      };
      let now = now_ms();
      let user_msg_id = Uuid::new_v4().hyphenated().to_string();
      let user_msg = GroupChatMessage {
        id: user_msg_id.clone(),
        role: "user".to_string(),
        sender: None,
        sender_name: "我".to_string(),
        content: content.clone(),
        created_at_ms: now,
        status: GroupReplyStatus::Done,
        targets: vec![key.clone()],
        error: None,
        stage_label: None,
        hop_depth: 0,
        auto_routed_channel: None,
        media: user_media,
        pending_approval: None,
        remote_id: None,
        note_actions: Vec::new(),
        reply_to_id: None,
        task: None,
      };
      let assistant_id = Uuid::new_v4().hyphenated().to_string();
      let assistant_msg = GroupChatMessage {
        id: assistant_id.clone(),
        role: "assistant".to_string(),
        sender: Some(key.clone()),
        sender_name: alias,
        content: String::new(),
        created_at_ms: now.saturating_add(1),
        status: GroupReplyStatus::Sending,
        targets: Vec::new(),
        error: None,
        stage_label: Some("思考中…".to_string()),
        hop_depth: 0,
        auto_routed_channel: None,
        media: Vec::new(),
        pending_approval: None,
        remote_id: None,
        note_actions: Vec::new(),
        reply_to_id: None,
        task: None,
      };

      let pos = locked
        .store
        .direct_chats
        .iter()
        .position(|c| {
          c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &key.provider_id
            && c.account_uuid == uuid
        })
        .unwrap_or_else(|| {
          locked.store.direct_chats.push(DirectChatRecord {
            provider_id: Some(key.provider_id.clone()),
            account_uuid: uuid.clone(),
            thread_url: None,
            last_remote_event_id: None,
            active_topic_id: None,
            active_topic_title: None,
            archived_topics: Vec::new(),
            messages: Vec::new(),
          });
          locked.store.direct_chats.len() - 1
        });
      let bound_thread = locked.store.direct_chats[pos].thread_url.clone();
      let last_remote_event_id = locked.store.direct_chats[pos].last_remote_event_id.clone();
      let mut ctx_prompt = {
        let base_p = if content.is_empty() && !atts.is_empty() {
          "请查看并处理我上传的附件。"
        } else {
          content.as_str()
        };
        Self::build_muse_direct_prompt(&locked.store.direct_chats[pos].messages, base_p)
          .or_else(|| {
            if content.is_empty() && !atts.is_empty() {
              Some(base_p.to_string())
            } else {
              None
            }
          })
      };
      if locked.store.settings.ai_note_access_enabled {
        let note_prefix = note_agent::build_note_index_prompt(&locked.store.notes);
        let base_user = ctx_prompt.take().unwrap_or_else(|| {
          if content.is_empty() && !atts.is_empty() {
            "请查看并处理我上传的附件。".to_string()
          } else {
            content.clone()
          }
        });
        ctx_prompt = Some(format!("{note_prefix}\n\n{base_user}"));
      }
      #[cfg(desktop)]
      if let Some(ref attach_note) = cached_attach_note {
        let base_user = ctx_prompt.take().unwrap_or_else(|| {
          if content.is_empty() && !atts.is_empty() {
            "请查看并处理我上传的附件。".to_string()
          } else {
            content.clone()
          }
        });
        ctx_prompt = Some(format!("{base_user}\n\n{attach_note}"));
      }
      let msgs = &mut locked.store.direct_chats[pos].messages;
      for prev in msgs.iter_mut() {
        if prev.role == "assistant"
          && prev.status == GroupReplyStatus::Streaming
          && !prev.content.trim().is_empty()
        {
          prev.status = GroupReplyStatus::Done;
          prev.stage_label = None;
        }
      }
      msgs.push(user_msg);
      msgs.push(assistant_msg);
      if let Err(error) = locked.persist_metadata() {
        let messages = &mut locked.store.direct_chats[pos].messages;
        messages.truncate(messages.len() - 2);
        return Err(error);
      }
      let snap = Self::snapshot_from_locked(&locked);
      (timezone, bound_thread, last_remote_event_id, ctx_prompt, user_msg_id, assistant_id, snap)
    };
    self.emit_snapshot(app, &snap);
    self.dispatch_direct_turn(
      app,
      key,
      timezone,
      content,
      atts,
      bound_thread_url,
      last_remote_event_id,
      context_prompt,
      Some(user_msg_id),
      assistant_msg_id,
      true,
    );

    Ok(snap)
  }

  #[allow(clippy::too_many_arguments)]
  pub(super) fn dispatch_direct_turn(
    self: &Arc<Self>,
    app: &AppHandle,
    key: AccountKey,
    timezone: Option<String>,
    content: String,
    attachments: Vec<crate::protocol_client::DirectUploadAttachment>,
    bound_thread_url: Option<String>,
    _last_remote_event_id: Option<String>,
    context_prompt: Option<String>,
    _user_msg_id: Option<String>,
    assistant_msg_id: String,
    allow_read_followup: bool,
  ) {
    let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
    {
      if let Ok(mut map) = self.direct_inflight_cancels.lock() {
        map.insert((key.provider_id.clone(), key.uuid.clone(), assistant_msg_id.clone()), cancel_tx);
      }
    }
    let mgr = Arc::clone(self);
    let app_handle = app.clone();
    let orig_content = content.clone();
    tauri::async_runtime::spawn(async move {
      let cancel_key = (key.provider_id.clone(), key.uuid.clone(), assistant_msg_id.clone());
      let cookie_header = mgr
        .read_protocol_cookie_header_for_key(&app_handle, &key)
        .await
        .unwrap_or_default();
      if cookie_header.trim().is_empty() {
        if let Ok(mut map) = mgr.direct_inflight_cancels.lock() {
          map.remove(&cancel_key);
        }
        mgr
          .update_direct_reply(
            &app_handle,
            &key.provider_id,
            &key.uuid,
            &assistant_msg_id,
            GroupReplyStatus::NeedsAuth,
            None,
            Some(Some(
              "未读取到登录 Cookie，请切回网页端刷新或重新登录".to_string(),
            )),
            None,
            None,
            Some(None),
            true,
          )
          .await;
        return;
      }

      let (prog_tx, mut prog_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
      let mgr_prog = Arc::clone(&mgr);
      let app_prog = app_handle.clone();
      let pid_prog = key.provider_id.clone();
      let uuid_prog = key.uuid.clone();
      let mid_prog = assistant_msg_id.clone();
      let fwd_handle = tauri::async_runtime::spawn(async move {
        let mut last_emit = std::time::Instant::now()
          .checked_sub(std::time::Duration::from_secs(1))
          .unwrap_or_else(std::time::Instant::now);
        let mut latest_text: Option<String> = None;
        while let Some(partial) = prog_rx.recv().await {
          latest_text = Some(partial);
          if last_emit.elapsed() >= std::time::Duration::from_millis(120) {
            if let Some(txt) = latest_text.take() {
              last_emit = std::time::Instant::now();
              mgr_prog
                .update_direct_reply(
                  &app_prog,
                  &pid_prog,
                  &uuid_prog,
                  &mid_prog,
                  GroupReplyStatus::Streaming,
                  Some(txt),
                  None,
                  None,
                  None,
                  None,
                  false,
                )
                .await;
            }
          }
        }
        if let Some(txt) = latest_text {
          mgr_prog
            .update_direct_reply(
              &app_prog,
              &pid_prog,
              &uuid_prog,
              &mid_prog,
              GroupReplyStatus::Streaming,
              Some(txt),
              None,
              None,
              None,
              None,
              false,
            )
            .await;
        }
      });

      let outcome_opt = tokio::select! {
        _ = &mut cancel_rx => None,
        res = async {
          let _channel_guard = mgr.acquire_account_protocol_channel(&key).await;
          let prompt_to_send = context_prompt.as_deref().unwrap_or(&content);
          let initial_outcome = mgr
            .send_muse_protocol_with_tracking(
              &key,
              &cookie_header,
              prompt_to_send,
              &attachments,
              Some(prog_tx.clone()),
              None,
            )
            .await;
          auto_resolve_protocol_approvals(
            &key.provider_id,
            &cookie_header,
            bound_thread_url.as_deref(),
            &mgr.auto_approve,
            true,
            initial_outcome,
            Some(prog_tx),
          )
          .await
        } => Some(res),
      };

      if let Ok(mut map) = mgr.direct_inflight_cancels.lock() {
        map.remove(&cancel_key);
      }
      if outcome_opt.is_none() {
        fwd_handle.abort();
        let _ = mgr.finalize_cancelled_direct_reply(&app_handle, &key, &assistant_msg_id).await;
        return;
      }
      let _ = fwd_handle.await;

      match outcome_opt.unwrap() {
        crate::protocol_client::ProtocolOutcome::Ok(mut reply) => {
          let (clean_text, cached_media) = mgr
            .process_reply_text_and_media(
              std::mem::take(&mut reply.text),
              reply.media,
              &key.provider_id,
              &cookie_header,
            )
            .await;
          reply.text = clean_text;
          let media = if cached_media.is_empty() {
            None
          } else {
            Some(cached_media)
          };
          let final_reply_copy = reply.text.clone();
          mgr
            .update_direct_reply(
              &app_handle,
              &key.provider_id,
              &key.uuid,
              &assistant_msg_id,
              GroupReplyStatus::Done,
              Some(reply.text),
              Some(None),
              media,
              reply.thread_url,
              Some(None),
              true,
            )
            .await;
          mgr
            .handle_direct_reply_note_actions(
              &app_handle,
              &key,
              &timezone,
              &orig_content,
              &assistant_msg_id,
              &final_reply_copy,
              allow_read_followup,
            )
            .await;
          let mgr_q = Arc::clone(&mgr);
          let app_q = app_handle.clone();
          let key_q = key.clone();
          tauri::async_runtime::spawn(async move {
            let _ = mgr_q.refresh_lightweight_account_status(&app_q, key_q, false).await;
          });
        }
        crate::protocol_client::ProtocolOutcome::NeedsAuth(msg) => {
          mgr.invalidate_windows_protocol_cookie_cache(&base_account_key(&key));
          mgr
            .update_direct_reply(
              &app_handle,
              &key.provider_id,
              &key.uuid,
              &assistant_msg_id,
              GroupReplyStatus::NeedsAuth,
              None,
              Some(Some(msg)),
              None,
              None,
              Some(None),
              true,
            )
            .await;
        }
        crate::protocol_client::ProtocolOutcome::NeedsApproval {
          partial_text,
          thread_url,
          approval,
        } => {
          let partial_opt = if partial_text.trim().is_empty() {
            None
          } else {
            Some(partial_text)
          };
          mgr
            .update_direct_reply(
              &app_handle,
              &key.provider_id,
              &key.uuid,
              &assistant_msg_id,
              GroupReplyStatus::WaitingApproval,
              partial_opt,
              Some(None),
              None,
              thread_url,
              Some(Some(approval)),
              true,
            )
            .await;
        }
        crate::protocol_client::ProtocolOutcome::FallbackWebView(msg) => {
          mgr
            .update_direct_reply(
              &app_handle,
              &key.provider_id,
              &key.uuid,
              &assistant_msg_id,
              GroupReplyStatus::Error,
              None,
              Some(Some(msg)),
              None,
              None,
              Some(None),
              true,
            )
            .await;
        }
      }
    });
  }

  #[allow(clippy::too_many_arguments)]
  async fn execute_protocol_target_once(
    mgr: &Arc<Self>,
    app_handle: &AppHandle,
    target_key: &AccountKey,
    timezone: Option<String>,
    prompt_to_send: &str,
    attachments: &[crate::protocol_client::DirectUploadAttachment],
    bound_thread_url: Option<&str>,
    use_muse_side_chat: bool,
    prog_tx: tokio::sync::mpsc::UnboundedSender<String>,
  ) -> DirectOutcomeData {
    let cookie_header = match mgr
      .read_protocol_cookie_header_for_key(app_handle, target_key)
      .await
    {
      Ok(c) => c,
      Err(hint) => {
        return DirectOutcomeData::Protocol {
          target_key: target_key.clone(),
          timezone,
          cookie_header: String::new(),
          outcome: crate::protocol_client::ProtocolOutcome::NeedsAuth(hint),
        };
      }
    };
    if cookie_header.trim().is_empty() {
      return DirectOutcomeData::Protocol {
        target_key: target_key.clone(),
        timezone,
        cookie_header: String::new(),
        outcome: crate::protocol_client::ProtocolOutcome::NeedsAuth(
          "未检测到该账号的有效登录状态，请先完成登录".to_string(),
        ),
      };
    }
    let doc_block_opt = crate::doc_extract::format_extracted_documents_block(attachments);
    let effective_prompt_owned: String;
    let prompt_for_proto: &str = if let Some(doc_block) = doc_block_opt {
      effective_prompt_owned = if prompt_to_send.trim().is_empty() {
        doc_block
      } else {
        format!("{prompt_to_send}\n\n{doc_block}")
      };
      &effective_prompt_owned
    } else {
      prompt_to_send
    };
    let _channel_guard = mgr.acquire_account_protocol_channel(target_key).await;
    let initial_outcome = if use_muse_side_chat {
      mgr
        .send_muse_side_chat_with_tracking(
          target_key,
          crate::protocol_muse::BRAIN_SIDE_CHAT_TITLE,
          &cookie_header,
          prompt_for_proto,
          attachments,
          Some(prog_tx.clone()),
          None,
        )
        .await
    } else {
      mgr
        .send_muse_protocol_with_tracking(
          target_key,
          &cookie_header,
          prompt_for_proto,
          attachments,
          Some(prog_tx.clone()),
          None,
        )
        .await
    };
    let outcome = auto_resolve_protocol_approvals(
      &target_key.provider_id,
      &cookie_header,
      bound_thread_url,
      &mgr.auto_approve,
      true,
      initial_outcome,
      Some(prog_tx),
    )
    .await;
    DirectOutcomeData::Protocol {
      target_key: target_key.clone(),
      timezone,
      cookie_header,
      outcome,
    }
  }

  pub(super) async fn finalize_cancelled_direct_reply(
    self: &Arc<Self>,
    app: &AppHandle,
    key: &AccountKey,
    msg_id: &str,
  ) -> ManagerSnapshot {
    let snap = {
      let mut locked = self.inner.lock().await;
      let mut cancelled = false;
      if let Some(chat) = locked.store.direct_chats.iter_mut().find(|c| {
        c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &key.provider_id
          && c.account_uuid == key.uuid
      }) {
        if let Some(msg) = chat.messages.iter_mut().find(|m| m.id == msg_id) {
          if matches!(
            msg.status,
            GroupReplyStatus::Queued
              | GroupReplyStatus::Sending
              | GroupReplyStatus::Streaming
              | GroupReplyStatus::WaitingApproval
          ) {
            msg.stage_label = None;
            msg.pending_approval = None;
            if msg.content.trim().is_empty() {
              msg.status = GroupReplyStatus::Error;
              msg.error = Some("已手动停止生成".to_string());
            } else {
              msg.status = GroupReplyStatus::Done;
              msg.error = None;
            }
            cancelled = true;
          }
        }
      }
      if cancelled {
        locked.persist_or_notify(MessageWrites::Only(msg_id));
      }
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    snap
  }

  pub async fn cancel_direct_message(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
    msg_id: &str,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let key = AccountKey {
      provider_id: provider_id.clone(),
      uuid: uuid.clone(),
    };
    if let Ok(mut map) = self.direct_inflight_cancels.lock() {
      if let Some(tx) = map.remove(&(provider_id.clone(), uuid.clone(), msg_id.to_string())) {
        let _ = tx.send(());
      }
    }
    Ok(self.finalize_cancelled_direct_reply(app, &key, msg_id).await)
  }

  pub async fn retry_direct_message(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
    msg_id: &str,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    if !provider_id.is_muse() {
      return Err("该服务暂不支持原生协议单聊".to_string());
    }
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let key = AccountKey {
      provider_id: provider_id.clone(),
      uuid: uuid.clone(),
    };
    let (timezone, content, retry_atts, bound_thread_url, last_remote_event_id, context_prompt, retry_user_id, snap) = {
      let mut locked = self.inner.lock().await;
      let timezone = {
        let spec = resolve_provider(&provider_id)
          .ok_or_else(|| "未找到对应的服务配置".to_string())?;
        let acc = locked
          .store
          .accounts
          .iter()
          .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
          .ok_or_else(|| format!("未找到对应的 {} 账号", spec.info.short_name))?
          .clone();
        if acc.auth_state != AuthState::Authenticated {
          return Err(format!("请先完成该 {} 账号的登录授权", spec.info.short_name));
        }
        acc.timezone.clone()
      };
      let pos = locked
        .store
        .direct_chats
        .iter()
        .position(|c| {
          c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &key.provider_id
            && c.account_uuid == uuid
        })
        .ok_or_else(|| "未找到对应的单聊会话记录".to_string())?;
      let msg_idx = locked.store.direct_chats[pos]
        .messages
        .iter()
        .position(|m| m.id == msg_id && m.role == "assistant")
        .ok_or_else(|| "未找到可重试的回复消息".to_string())?;
      if !matches!(
        locked.store.direct_chats[pos].messages[msg_idx].status,
        GroupReplyStatus::Error | GroupReplyStatus::NeedsAuth
      ) {
        return Err("仅支持对失败或待授权的消息点击重试".to_string());
      }
      let user_msg = locked.store.direct_chats[pos].messages[..msg_idx]
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .ok_or_else(|| "找不到该回复对应的用户消息".to_string())?;
      let retry_user_id = user_msg.id.clone();
      let retry_user_media = user_msg.media.clone();
      let retry_atts: Vec<crate::protocol_client::DirectUploadAttachment> =
        Self::load_cached_attachments_from_media(&locked.app_data_dir, &retry_user_media, true)
          .into_iter()
          .map(|(att, _)| att)
          .collect();
      let prompt = user_msg.content.trim().chars().take(60000).collect::<String>();
      if prompt.is_empty() && retry_atts.is_empty() {
        return Err("纯附件消息缓存已失效，请重新选择附件发送".to_string());
      }
      #[cfg(desktop)]
      let retry_cached_attach_note = if !retry_user_media.is_empty() {
        Self::format_cached_attachment_paths(&locked.app_data_dir, &retry_user_media, false)
      } else {
        None
      };
      let mut ctx_prompt = {
        let base_p = if prompt.is_empty() && !retry_atts.is_empty() {
          "请查看并处理我上传的附件。"
        } else {
          prompt.as_str()
        };
        Self::build_muse_direct_prompt(&locked.store.direct_chats[pos].messages[..msg_idx], base_p)
          .or_else(|| {
            if prompt.is_empty() && !retry_atts.is_empty() {
              Some(base_p.to_string())
            } else {
              None
            }
          })
      };
      if locked.store.settings.ai_note_access_enabled {
        let note_prefix = note_agent::build_note_index_prompt(&locked.store.notes);
        let base_user = ctx_prompt.take().unwrap_or_else(|| {
          if prompt.is_empty() && !retry_atts.is_empty() {
            "请查看并处理我上传的附件。".to_string()
          } else {
            prompt.clone()
          }
        });
        ctx_prompt = Some(format!("{note_prefix}\n\n{base_user}"));
      }
      #[cfg(desktop)]
      if let Some(ref attach_note) = retry_cached_attach_note {
        let base_user = ctx_prompt.take().unwrap_or_else(|| {
          if prompt.is_empty() && !retry_atts.is_empty() {
            "请查看并处理我上传的附件。".to_string()
          } else {
            prompt.clone()
          }
        });
        ctx_prompt = Some(format!("{base_user}\n\n{attach_note}"));
      }
      let bound_thread = locked.store.direct_chats[pos].thread_url.clone();
      let last_remote_event_id = locked.store.direct_chats[pos].last_remote_event_id.clone();
      let target_msg = &mut locked.store.direct_chats[pos].messages[msg_idx];
      target_msg.status = GroupReplyStatus::Sending;
      target_msg.content.clear();
      target_msg.error = None;
      target_msg.stage_label = Some("思考中…".to_string());
      target_msg.media.clear();
      target_msg.pending_approval = None;
      locked.persist()?;
      let snap = Self::snapshot_from_locked(&locked);
      (timezone, prompt, retry_atts, bound_thread, last_remote_event_id, ctx_prompt, retry_user_id, snap)
    };
    self.emit_snapshot(app, &snap);
    self.dispatch_direct_turn(
      app,
      key,
      timezone,
      content,
      retry_atts,
      bound_thread_url,
      last_remote_event_id,
      context_prompt,
      Some(retry_user_id),
      msg_id.to_string(),
      true,
    );
    Ok(snap)
  }

  pub async fn resolve_direct_approval(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
    msg_id: &str,
    decision: &str,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let clean_decision = decision.trim().to_string();
    if clean_decision.is_empty() {
      return Err("审批决策参数不能为空".to_string());
    }
    let key = AccountKey {
      provider_id: provider_id.clone(),
      uuid: uuid.clone(),
    };

    let (timezone, orig_content, bound_thread_url, approval, base_text, snap) = {
      let mut locked = self.inner.lock().await;
      let spec = resolve_provider(&provider_id)
        .ok_or_else(|| "未找到对应的服务配置".to_string())?;
      let acc = locked
        .store
        .accounts
        .iter()
        .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
        .ok_or_else(|| format!("未找到对应的 {} 账号", spec.info.short_name))?
        .clone();
      if acc.auth_state != AuthState::Authenticated {
        return Err(format!("请先完成该 {} 账号的登录授权", spec.info.short_name));
      }
      let timezone = acc.timezone.clone();
      let pos = locked
        .store
        .direct_chats
        .iter()
        .position(|c| {
          c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &key.provider_id
            && c.account_uuid == uuid
        })
        .ok_or_else(|| "未找到对应的单聊会话记录".to_string())?;
      let bound_thread = locked.store.direct_chats[pos].thread_url.clone();
      let msg_idx = locked.store.direct_chats[pos]
        .messages
        .iter()
        .position(|m| m.id == msg_id && m.role == "assistant")
        .ok_or_else(|| "未找到对应的授权消息".to_string())?;
      let orig_content = locked.store.direct_chats[pos]
        .messages[..msg_idx]
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .map(|m| m.content.clone())
        .unwrap_or_default();
      let approval = locked.store.direct_chats[pos].messages[msg_idx]
        .pending_approval
        .take()
        .ok_or_else(|| "当前消息没有待处理的授权请求".to_string())?;
      let base_text = locked.store.direct_chats[pos].messages[msg_idx]
        .content
        .clone();
      let msg_mut = &mut locked.store.direct_chats[pos].messages[msg_idx];
      msg_mut.status = GroupReplyStatus::Streaming;
      msg_mut.error = None;
      msg_mut.stage_label = Some(if clean_decision.to_ascii_lowercase().contains("deny") {
        "已拒绝，等待回复…".to_string()
      } else {
        "已授权，继续执行…".to_string()
      });
      locked.persist()?;
      let snap = Self::snapshot_from_locked(&locked);
      (timezone, orig_content, bound_thread, approval, base_text, snap)
    };
    self.emit_snapshot(app, &snap);

    let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
    {
      if let Ok(mut map) = self.direct_inflight_cancels.lock() {
        map.insert((key.provider_id.clone(), key.uuid.clone(), msg_id.to_string()), cancel_tx);
      }
    }

    let mgr = Arc::clone(self);
    let app_handle = app.clone();
    let mid = msg_id.to_string();
    tauri::async_runtime::spawn(async move {
      let cancel_key = (key.provider_id.clone(), key.uuid.clone(), mid.clone());
      let cookie_header = mgr
        .read_protocol_cookie_header_for_key(&app_handle, &key)
        .await
        .unwrap_or_default();
      if cookie_header.trim().is_empty() {
        if let Ok(mut map) = mgr.direct_inflight_cancels.lock() {
          map.remove(&cancel_key);
        }
        mgr
          .update_direct_reply(
            &app_handle,
            &key.provider_id,
            &key.uuid,
            &mid,
            GroupReplyStatus::NeedsAuth,
            None,
            Some(Some("未读取到登录 Cookie，请切回网页端刷新或重新登录".to_string())),
            None,
            None,
            Some(None),
            true,
          )
          .await;
        return;
      }

      let (prog_tx, mut prog_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
      let mgr_prog = Arc::clone(&mgr);
      let app_prog = app_handle.clone();
      let pid_prog = key.provider_id.clone();
      let uuid_prog = key.uuid.clone();
      let mid_prog = mid.clone();
      let base_prog = base_text.clone();
      let fwd_handle = tauri::async_runtime::spawn(async move {
        let mut last_emit = std::time::Instant::now()
          .checked_sub(std::time::Duration::from_secs(1))
          .unwrap_or_else(std::time::Instant::now);
        let mut latest_text: Option<String> = None;
        while let Some(partial) = prog_rx.recv().await {
          let merged = merge_protocol_reply_text(&base_prog, &partial);
          latest_text = Some(merged);
          if last_emit.elapsed() >= std::time::Duration::from_millis(120) {
            if let Some(txt) = latest_text.take() {
              last_emit = std::time::Instant::now();
              mgr_prog
                .update_direct_reply(
                  &app_prog,
                  &pid_prog,
                  &uuid_prog,
                  &mid_prog,
                  GroupReplyStatus::Streaming,
                  Some(txt),
                  None,
                  None,
                  None,
                  None,
                  false,
                )
                .await;
            }
          }
        }
        if let Some(txt) = latest_text {
          mgr_prog
            .update_direct_reply(
              &app_prog,
              &pid_prog,
              &uuid_prog,
              &mid_prog,
              GroupReplyStatus::Streaming,
              Some(txt),
              None,
              None,
              None,
              None,
              false,
            )
            .await;
        }
      });

      let outcome_opt = tokio::select! {
        _ = &mut cancel_rx => None,
        res = async {
          let _channel_guard = mgr.acquire_account_protocol_channel(&key).await;
          let muse_sid = bound_thread_url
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
          let initial_outcome = mgr
            .resolve_muse_approval_with_tracking(
              &key,
              &cookie_header,
              muse_sid.as_deref(),
              &approval.approval_id,
              &clean_decision,
              approval.message_revision,
              approval.allow_always_scope.as_deref(),
              Some(prog_tx.clone()),
              !is_negative_approval_decision(&clean_decision),
            )
            .await;
          auto_resolve_protocol_approvals(
            &key.provider_id,
            &cookie_header,
            bound_thread_url.as_deref(),
            &mgr.auto_approve,
            !is_negative_approval_decision(&clean_decision),
            initial_outcome,
            Some(prog_tx),
          )
          .await
        } => Some(res),
      };

      if let Ok(mut map) = mgr.direct_inflight_cancels.lock() {
        map.remove(&cancel_key);
      }
      if outcome_opt.is_none() {
        fwd_handle.abort();
        let _ = mgr.finalize_cancelled_direct_reply(&app_handle, &key, &mid).await;
        return;
      }
      let _ = fwd_handle.await;

      match outcome_opt.unwrap() {
        crate::protocol_client::ProtocolOutcome::Ok(reply) => {
          let final_text = merge_protocol_reply_text(&base_text, &reply.text);
          let media = if reply.media.is_empty() {
            None
          } else {
            Some(reply.media)
          };
          mgr
            .update_direct_reply(
              &app_handle,
              &key.provider_id,
              &key.uuid,
              &mid,
              GroupReplyStatus::Done,
              Some(final_text.clone()),
              Some(None),
              media,
              reply.thread_url,
              Some(None),
              true,
            )
            .await;
          mgr
            .handle_direct_reply_note_actions(
              &app_handle,
              &key,
              &timezone,
              &orig_content,
              &mid,
              &final_text,
              true,
            )
            .await;
          let mgr_q = Arc::clone(&mgr);
          let app_q = app_handle.clone();
          let key_q = key.clone();
          tauri::async_runtime::spawn(async move {
            let _ = mgr_q.refresh_lightweight_account_status(&app_q, key_q, false).await;
          });
        }
        crate::protocol_client::ProtocolOutcome::NeedsAuth(msg) => {
          mgr.invalidate_windows_protocol_cookie_cache(&base_account_key(&key));
          mgr
            .update_direct_reply(
              &app_handle,
              &key.provider_id,
              &key.uuid,
              &mid,
              GroupReplyStatus::NeedsAuth,
              None,
              Some(Some(msg)),
              None,
              None,
              Some(None),
              true,
            )
            .await;
        }
        crate::protocol_client::ProtocolOutcome::NeedsApproval {
          partial_text,
          thread_url,
          approval: next_ap,
        } => {
          let merged = merge_protocol_reply_text(&base_text, &partial_text);
          let partial_opt = if merged.trim().is_empty() {
            None
          } else {
            Some(merged)
          };
          mgr
            .update_direct_reply(
              &app_handle,
              &key.provider_id,
              &key.uuid,
              &mid,
              GroupReplyStatus::WaitingApproval,
              partial_opt,
              Some(None),
              None,
              thread_url,
              Some(Some(next_ap)),
              true,
            )
            .await;
        }
        crate::protocol_client::ProtocolOutcome::FallbackWebView(msg) => {
          mgr
            .update_direct_reply(
              &app_handle,
              &key.provider_id,
              &key.uuid,
              &mid,
              GroupReplyStatus::Error,
              None,
              Some(Some(msg)),
              None,
              None,
              Some(None),
              true,
            )
            .await;
        }
      }
    });

    Ok(snap)
  }

  pub async fn resolve_group_approval(
    self: &Arc<Self>,
    app: &AppHandle,
    group_id: String,
    msg_id: String,
    decision: String,
    input_text: Option<String>,
  ) -> Result<ManagerSnapshot, String> {
    let clean_decision = decision.trim().to_string();
    if clean_decision.is_empty() {
      return Err("审批决策参数不能为空".to_string());
    }

    let (
      approval,
      member_key,
      base_text,
      bound_thread_url,
      app_data_dir,
      msg_hop_depth,
      last_user_msg_id,
      last_user_content,
      snap,
    ) = {
      let mut locked = self.inner.lock().await;
      let g_idx = locked
        .store
        .group_chats
        .iter()
        .position(|g| g.id == group_id)
        .ok_or_else(|| "未找到对应的群聊".to_string())?;
      let msg_idx = locked.store.group_chats[g_idx]
        .messages
        .iter()
        .position(|m| m.id == msg_id && m.role == "assistant")
        .ok_or_else(|| "未找到对应的群聊消息".to_string())?;
      let msg_hop_depth = locked.store.group_chats[g_idx].messages[msg_idx].hop_depth;
      let group = &locked.store.group_chats[g_idx];
      let (last_user_msg_id, last_user_content) = group.messages[msg_idx].task.as_ref()
        .map(|task| (task.user_msg_id.clone(), task.prompt.clone()))
        .or_else(|| group.messages[..msg_idx].iter().rev().find(|m| m.role == "user")
          .map(|m| (m.id.clone(), m.content.clone())))
        .unwrap_or_default();
      let pending_ref = locked.store.group_chats[g_idx].messages[msg_idx]
        .pending_approval
        .as_ref()
        .ok_or_else(|| "当前消息没有待处理的交互或授权请求".to_string())?;
      let member_key = locked.store.group_chats[g_idx].messages[msg_idx]
        .sender
        .clone()
        .ok_or_else(|| "找不到该消息对应的成员".to_string())?;
      let is_webview_bridge =
        pending_ref.provider == "webview_input" || pending_ref.provider == "webview_click";
      if !is_webview_bridge {
        let acc = Self::find_group_member_account_locked(&locked, &member_key)
          .ok_or_else(|| "未找到该成员对应的账号记录".to_string())?
          .clone();
        if acc.auth_state != AuthState::Authenticated {
          return Err("请先完成该账号的登录授权".to_string());
        }
      }
      let prev_ap = locked.store.group_chats[g_idx].messages[msg_idx].pending_approval.take();
      let approval = prev_ap
        .clone()
        .ok_or_else(|| "当前消息没有待处理的交互或授权请求".to_string())?;
      let base_text = locked.store.group_chats[g_idx].messages[msg_idx]
        .content
        .clone();
      let bound_thread = locked.store.group_chats[g_idx]
        .thread_bindings
        .iter()
        .find(|tb| tb.member == member_key)
        .map(|tb| tb.thread_url.clone());

      let (prev_status, prev_error) = {
        let msg_mut = &mut locked.store.group_chats[g_idx].messages[msg_idx];
        let prev_status = msg_mut.status;
        let prev_error = msg_mut.error.clone();
        msg_mut.status = GroupReplyStatus::Streaming;
        msg_mut.error = None;
        (prev_status, prev_error)
      };
      if let Err(err) = locked.persist() {
        let msg_mut = &mut locked.store.group_chats[g_idx].messages[msg_idx];
        msg_mut.pending_approval = prev_ap;
        msg_mut.status = prev_status;
        msg_mut.error = prev_error;
        return Err(err);
      }
      let snap = Self::snapshot_from_locked(&locked);
      (
        approval,
        member_key,
        base_text,
        bound_thread,
        locked.app_data_dir.clone(),
        msg_hop_depth,
        last_user_msg_id,
        last_user_content,
        snap,
      )
    };
    self.emit_snapshot(app, &snap);

    if approval.provider == "webview_input" || approval.provider == "webview_click" {
      let sender_opt = self
        .group_webview_interactions
        .lock()
        .ok()
        .and_then(|mut map| map.remove(&msg_id));
      let Some(tx) = sender_opt else {
        let err_msg = "交互会话已失效，请点击重试或切回网页端处理".to_string();
        self
          .update_group_message_state(
            app,
            &group_id,
            &msg_id,
            GroupReplyStatus::Error,
            None,
            Some(Some(err_msg.clone())),
            true,
          )
          .await;
        return Err(err_msg);
      };
      let _ = tx.send((clean_decision, input_text));
      return Ok(self.get_snapshot().await);
    }

    let mgr = Arc::clone(self);
    let app_handle = app.clone();
    let gid = group_id.clone();
    let mid = msg_id.clone();
    tauri::async_runtime::spawn(async move {
      let base_key = base_account_key(&member_key);
      let cookie_header = mgr
        .read_protocol_cookie_header_for_key(&app_handle, &base_key)
        .await
        .unwrap_or_default();
      if cookie_header.trim().is_empty() {
        mgr
          .update_group_message_state(
            &app_handle,
            &gid,
            &mid,
            GroupReplyStatus::NeedsAuth,
            None,
            Some(Some("未读取到登录 Cookie，请切回网页端刷新或重新登录".to_string())),
            true,
          )
          .await;
        return;
      }

      let (prog_tx, mut prog_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
      let mgr_prog = Arc::clone(&mgr);
      let app_prog = app_handle.clone();
      let gid_prog = gid.clone();
      let mid_prog = mid.clone();
      let base_prog = base_text.clone();
      let fwd_handle = tauri::async_runtime::spawn(async move {
        let mut last_emit = std::time::Instant::now()
          .checked_sub(std::time::Duration::from_secs(1))
          .unwrap_or_else(std::time::Instant::now);
        let mut latest_text: Option<String> = None;
        while let Some(partial) = prog_rx.recv().await {
          latest_text = Some(merge_protocol_reply_text(&base_prog, &partial));
          if last_emit.elapsed() >= std::time::Duration::from_millis(120) {
            if let Some(txt) = latest_text.take() {
              last_emit = std::time::Instant::now();
              let _ = mgr_prog
                .update_group_message_state(
                  &app_prog,
                  &gid_prog,
                  &mid_prog,
                  GroupReplyStatus::Streaming,
                  Some(txt),
                  None,
                  false,
                )
                .await;
            }
          }
        }
        if let Some(txt) = latest_text {
          let _ = mgr_prog
            .update_group_message_state(
              &app_prog,
              &gid_prog,
              &mid_prog,
              GroupReplyStatus::Streaming,
              Some(txt),
              None,
              false,
            )
            .await;
        }
      });

      let member_lock = {
        let mut locked = mgr.inner.lock().await;
        Arc::clone(
          locked
            .group_member_locks
            .entry(base_account_key(&member_key))
            .or_default(),
        )
      };
      let _member_guard = member_lock.lock_owned().await;
      mgr.cancel_group_muse_watcher(&member_key.uuid, &gid);
      let muse_sid = bound_thread_url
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
      let initial_outcome = Box::pin(mgr.resolve_muse_approval_with_tracking(
        &member_key,
        &cookie_header,
        muse_sid.as_deref(),
        &approval.approval_id,
        &clean_decision,
        approval.message_revision,
        approval.allow_always_scope.as_deref(),
        Some(prog_tx.clone()),
        !is_negative_approval_decision(&clean_decision),
      ))
      .await;

      let outcome = Box::pin(auto_resolve_protocol_approvals(
        &member_key.provider_id,
        &cookie_header,
        bound_thread_url.as_deref(),
        &mgr.auto_approve,
        !is_negative_approval_decision(&clean_decision),
        initial_outcome,
        Some(prog_tx),
      ))
      .await;
      drop(_member_guard);
      let _ = fwd_handle.await;

      match outcome {
        crate::protocol_client::ProtocolOutcome::Ok(reply) => {
          let reply_thread_url = reply.thread_url.clone();
          if let Some(new_thread) = reply.thread_url {
            mgr
              .save_group_thread_url_binding(&app_handle, &gid, &member_key, new_thread)
              .await;
          }
          let cached_media_count = if !reply.media.is_empty() {
            let cached = Self::cache_group_media_attachments(
              &app_data_dir,
              &member_key.provider_id,
              &cookie_header,
              reply.media,
            )
            .await;
            let n = cached.len();
            mgr
              .update_group_message_media(&app_handle, &gid, &mid, cached)
              .await;
            n
          } else {
            0
          };
          let final_text = merge_protocol_reply_text(&base_text, &reply.text);
          let updated_done = mgr
            .update_group_message_state(
              &app_handle,
              &gid,
              &mid,
              GroupReplyStatus::Done,
              Some(final_text.clone()),
              Some(None),
              true,
            )
            .await;
          if !updated_done {
            return;
          }
          if member_key.provider_id.is_muse()
            && !is_negative_approval_decision(&clean_decision)
          {
            let muse_sid = reply_thread_url
              .as_deref()
              .or(bound_thread_url.as_deref())
              .and_then(crate::protocol_muse::parse_muse_session_id_from_thread_url)
              .or_else(|| {
                approval
                  .conversation_id
                  .as_deref()
                  .map(str::trim)
                  .filter(|s| !s.is_empty())
                  .map(ToString::to_string)
              });
            let is_choice_card = final_text.contains("[[muse_options]]")
              || crate::protocol_muse::muse_text_asks_user_choice(&final_text);
            if let Some(sid) = muse_sid {
              if !is_choice_card {
                let total_media_count = {
                  let locked = mgr.inner.lock().await;
                  locked
                    .store
                    .group_chats
                    .iter()
                    .find(|g| g.id == gid)
                    .and_then(|g| g.messages.iter().find(|m| m.id == mid))
                    .map(|m| m.media.len())
                    .unwrap_or(cached_media_count)
                };
                let wants_async = crate::protocol_muse::muse_text_promises_async_media(&final_text)
                  || (total_media_count == 0
                    && crate::protocol_muse::muse_text_mentions_media_kind(&final_text).is_some());
                let max_watch_secs = if wants_async { 720 } else { 180 };
                mgr.spawn_group_muse_followup_watcher(
                  &app_handle,
                  gid.clone(),
                  member_key.uuid.clone(),
                  mid.clone(),
                  sid,
                  final_text.clone(),
                  total_media_count,
                  Some(approval.approval_id.clone()),
                  max_watch_secs,
                  cookie_header.clone(),
                );
              }
            }
          }
          let workflow_resume_mid = mid.clone();
          mgr.resume_group_workflow_after_recovery(&app_handle, &gid, &workflow_resume_mid).await;
        }
        crate::protocol_client::ProtocolOutcome::NeedsAuth(msg) => {
          mgr.invalidate_windows_protocol_cookie_cache(&base_account_key(&member_key));
          mgr
            .update_group_message_state(
              &app_handle,
              &gid,
              &mid,
              GroupReplyStatus::NeedsAuth,
              None,
              Some(Some(msg)),
              true,
            )
            .await;
        }
        crate::protocol_client::ProtocolOutcome::NeedsApproval {
          partial_text,
          thread_url,
          approval: next_ap,
        } => {
          if let Some(new_thread) = thread_url {
            mgr
              .save_group_thread_url_binding(&app_handle, &gid, &member_key, new_thread)
              .await;
          }
          let merged = merge_protocol_reply_text(&base_text, &partial_text);
          let partial_opt = if merged.trim().is_empty() {
            None
          } else {
            Some(merged)
          };
          mgr
            .update_group_message_approval_state(
              &app_handle,
              &gid,
              &mid,
              GroupReplyStatus::WaitingApproval,
              partial_opt,
              Some(None),
              Some(Some(next_ap)),
              true,
            )
            .await;
        }
        crate::protocol_client::ProtocolOutcome::FallbackWebView(msg) => {
          mgr
            .update_group_message_state(
              &app_handle,
              &gid,
              &mid,
              GroupReplyStatus::Error,
              None,
              Some(Some(msg)),
              true,
            )
            .await;
        }
      }
    });

    Ok(snap)
  }


  pub(super) fn build_topic_title_from_messages(messages: &[crate::storage::GroupChatMessage]) -> String {
    let first_user = messages
      .iter()
      .find(|m| m.role == "user" && !m.content.trim().is_empty())
      .or_else(|| messages.iter().find(|m| !m.content.trim().is_empty()))
      .map(|m| m.content.split_whitespace().collect::<Vec<_>>().join(" "));
    match first_user {
      Some(txt) if !txt.trim().is_empty() => {
        let mut chars = txt.trim().chars();
        let head: String = chars.by_ref().take(24).collect();
        if chars.next().is_some() {
          format!("{head}…")
        } else {
          head
        }
      }
      _ => "历史话题".to_string(),
    }
  }


  pub(super) fn archive_current_direct_topic(chat: &mut DirectChatRecord) {
    if chat.messages.is_empty() {
      return;
    }
    let topic_id = chat
      .active_topic_id
      .take()
      .filter(|s| !s.trim().is_empty())
      .unwrap_or_else(|| format!("topic-{}", Uuid::new_v4().simple()));
    let title = chat
      .active_topic_title
      .take()
      .filter(|s| !s.trim().is_empty())
      .unwrap_or_else(|| Self::build_topic_title_from_messages(&chat.messages));
    let archived = DirectChatTopic {
      id: topic_id.clone(),
      title,
      thread_url: chat.thread_url.take(),
      last_remote_event_id: chat.last_remote_event_id.take(),
      updated_at_ms: now_ms(),
      messages: std::mem::take(&mut chat.messages),
    };
    chat.archived_topics.retain(|t| t.id != topic_id);
    chat.archived_topics.insert(0, archived);
    if chat.archived_topics.len() > 30 {
      chat.archived_topics.truncate(30);
    }
  }

  pub async fn clear_direct_chat(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let snap = {
      let mut locked = self.inner.lock().await;
      let display_label = resolve_provider(&provider_id)
        .ok_or_else(|| "未找到对应的服务配置".to_string())?
        .info
        .short_name;
      if let Some(chat) = locked.store.direct_chats.iter_mut().find(|c| {
        c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &provider_id
          && c.account_uuid == uuid
      }) {
        Self::archive_current_direct_topic(chat);
        chat.active_topic_id = Some(format!("topic-{}", Uuid::new_v4().simple()));
        chat.active_topic_title = None;
        chat.thread_url = None;
        chat.last_remote_event_id = None;
        chat.messages.clear();
      }
      locked.persist_metadata()?;
      locked.notice = Some(format!("已归档并开启新的 {} 对话", display_label));
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }

  pub async fn switch_direct_chat_topic(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
    topic_id: &str,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let snap = {
      let mut locked = self.inner.lock().await;
      let chat = locked
        .store
        .direct_chats
        .iter_mut()
        .find(|c| {
          c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &provider_id
            && c.account_uuid == uuid
        })
        .ok_or_else(|| "未找到对应的直聊记录".to_string())?;
      let pos = chat
        .archived_topics
        .iter()
        .position(|t| t.id == topic_id)
        .ok_or_else(|| "未找到目标历史话题".to_string())?;
      let target = chat.archived_topics.remove(pos);
      Self::archive_current_direct_topic(chat);
      let switched_title = target.title.clone();
      chat.active_topic_id = Some(target.id);
      chat.active_topic_title = Some(target.title);
      chat.thread_url = target.thread_url;
      chat.last_remote_event_id = target.last_remote_event_id;
      chat.messages = target.messages;
      locked.persist_metadata()?;
      locked.notice = Some(format!("已切换到话题：{}", switched_title));
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }

  pub async fn delete_direct_chat_topic(
    &self,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
    topic_id: &str,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let snap = {
      let mut locked = self.inner.lock().await;
      if let Some(chat) = locked.store.direct_chats.iter_mut().find(|c| {
        c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &provider_id
          && c.account_uuid == uuid
      }) {
        if topic_id == "__current__" {
          chat.messages.clear();
          chat.thread_url = None;
          chat.last_remote_event_id = None;
          chat.active_topic_id = None;
          chat.active_topic_title = None;
        } else {
          chat.archived_topics.retain(|t| t.id != topic_id);
        }
        locked.persist_metadata()?;
      }
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }

  pub async fn save_prompt_template(
    &self,
    app: &AppHandle,
    id: Option<&str>,
    raw_shortcut: &str,
    raw_title: &str,
    raw_content: &str,
  ) -> Result<ManagerSnapshot, String> {
    let shortcut = raw_shortcut
      .trim()
      .trim_start_matches('/')
      .chars()
      .filter(|c| !c.is_whitespace())
      .take(24)
      .collect::<String>()
      .to_ascii_lowercase();
    let title = raw_title.trim().chars().take(40).collect::<String>();
    let content = raw_content.trim().chars().take(4000).collect::<String>();
    if shortcut.is_empty() {
      return Err("快捷命令不能为空".to_string());
    }
    if title.is_empty() {
      return Err("模板名称不能为空".to_string());
    }
    if content.is_empty() {
      return Err("模板内容不能为空".to_string());
    }
    let clean_id = id.map(str::trim).filter(|s| !s.is_empty());
    let snap = {
      let mut locked = self.inner.lock().await;
      if locked.store.prompt_templates.iter().any(|t| {
        t.shortcut.eq_ignore_ascii_case(&shortcut) && clean_id.is_none_or(|cid| t.id != cid)
      }) {
        return Err(format!("快捷指令 /{shortcut} 已存在"));
      }
      if let Some(target_id) = clean_id {
        if let Some(existing) = locked
          .store
          .prompt_templates
          .iter_mut()
          .find(|t| t.id == target_id)
        {
          existing.shortcut = shortcut;
          existing.title = title;
          existing.content = content;
        } else {
          locked.store.prompt_templates.push(PromptTemplate {
            id: target_id.to_string(),
            shortcut,
            title,
            content,
          });
        }
      } else {
        locked.store.prompt_templates.push(PromptTemplate {
          id: format!("tpl-{}", Uuid::new_v4().simple()),
          shortcut,
          title,
          content,
        });
      }
      locked.persist_metadata()?;
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }

  pub async fn delete_prompt_template(
    &self,
    app: &AppHandle,
    id: &str,
  ) -> Result<ManagerSnapshot, String> {
    let clean_id = id.trim();
    let snap = {
      let mut locked = self.inner.lock().await;
      let before = locked.store.prompt_templates.len();
      locked.store.prompt_templates.retain(|t| t.id != clean_id);
      if locked.store.prompt_templates.len() != before {
        locked.persist_metadata()?;
      }
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }
}
