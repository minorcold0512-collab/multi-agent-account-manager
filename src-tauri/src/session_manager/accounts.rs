use super::*;



impl SessionManager {
  pub async fn select_provider(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let next_seq = self.current_seq.fetch_add(1, Ordering::SeqCst) + 1;

    #[cfg(desktop)]
    let warm_restore = {
      let mut locked = self.inner.lock().await;
      let spec = resolve_provider(&provider_id)
        .ok_or_else(|| "未找到对应的服务配置".to_string())?;
      locked.active_group_id = None;
      locked.selected_provider_id = provider_id.clone();
      self.hide_foreground_slot(app, next_seq, &mut locked).await;
      if spec.info.enabled && locked.conflicts.is_empty() {
        locked
          .last_active_per_provider
          .get(&provider_id)
          .cloned()
          .filter(|k| {
            locked
              .warm_pool
              .get(k)
              .map(|e| e.paint_ready)
              .unwrap_or(false)
              && locked
                .store
                .accounts
                .iter()
                .any(|a| a.provider_id == k.provider_id && a.uuid == k.uuid)
          })
      } else {
        None
      }
    };

    #[cfg(desktop)]
    if let Some(restore_key) = warm_restore {
      return self.switch_account_internal(app, restore_key, false).await;
    }

    #[cfg(not(desktop))]
    {
      let mut locked = self.inner.lock().await;
      let _ = resolve_provider(&provider_id)
        .ok_or_else(|| "未找到对应的服务配置".to_string())?;
      locked.active_group_id = None;
      locked.selected_provider_id = provider_id;
      self.hide_foreground_slot(app, next_seq, &mut locked).await;
      return Ok(Self::snapshot_from_locked(&locked));
    }

    #[cfg(desktop)]
    Ok(self.get_snapshot().await)
  }

  pub async fn add_account(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_alias: &str,
    raw_timezone: Option<&str>,
    raw_cookies: Option<&str>,
  ) -> Result<ManagerSnapshot, String> {
    let (snap_opt, _, _) = self
      .add_account_inner(app, raw_provider, raw_alias, raw_timezone, raw_cookies, true)
      .await?;
    Ok(snap_opt.unwrap_or(self.get_snapshot().await))
  }

  pub(crate) async fn add_account_inner(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_alias: &str,
    raw_timezone: Option<&str>,
    raw_cookies: Option<&str>,
    switch_and_sync: bool,
  ) -> Result<(Option<ManagerSnapshot>, AccountKey, String), String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let spec = resolve_provider(&provider_id)
      .ok_or_else(|| "未找到对应的服务配置".to_string())?;
    if !spec.info.enabled {
      return Err(format!("{} 当前待接入，暂不支持添加内嵌账号", spec.info.name));
    }
    let trimmed = raw_alias.trim();
    let (alias, auto_alias) = if trimmed.is_empty() {
      ("待登录账号".to_string(), true)
    } else {
      (trimmed.to_string(), false)
    };
    let timezone = platform::parse_account_timezone(raw_timezone.unwrap_or_default())?;

    let cookie_raw_opt = raw_cookies
      .map(|s| s.trim())
      .filter(|s| !s.is_empty());

    let (parsed_cookie_specs, cookie_hint, url_opt, cookie_hosts) = {
      let hosts = spec.cookie_hosts();
      if let Some(raw_ck) = cookie_raw_opt {
        let url = Url::parse(&spec.info.entry_url).map_err(|_| "服务入口地址无效".to_string())?;
        let default_host = url
          .host_str()
          .ok_or_else(|| "服务入口域名无效".to_string())?
          .to_string();
        let specs = platform::parse_imported_cookies(
          raw_ck,
          &default_host,
          &hosts,
          (now_ms() / 1000) as i64,
        )?;
        let hint = platform::extract_identity_hint_from_cookies(&specs);
        (Some(specs), hint, Some(url), hosts)
      } else {
        (None, None, None, hosts)
      }
    };

    let (created_key, profile_dir) = {
      let mut locked = self.inner.lock().await;
      if !locked.conflicts.is_empty() {
        return Err("请先处理 UUID 归属冲突后再新增账号".to_string());
      }

      let uuid = loop {
        let candidate = Uuid::new_v4().hyphenated().to_string();
        let used_in_accounts = locked.store.accounts.iter().any(|a| a.uuid == candidate);
        let used_in_cleanup = locked.store.pending_cleanup.iter().any(|k| k.uuid == candidate);
        if !used_in_accounts && !used_in_cleanup {
          break candidate;
        }
      };

      let initial_auth = if parsed_cookie_specs.is_some() {
        AuthState::Unknown
      } else {
        AuthState::LoggedOut
      };

      let new_record = AccountRecord {
        provider_id: provider_id.clone(),
        uuid: uuid.clone(),
        alias,
        account_email: None,
        created_at_ms: now_ms(),
        auto_alias,
        timezone,
        avatar_url: None,
        quota_text: None,
        quota_percent: None,
        quota_detail: None,
        auth_state: initial_auth,
        auth_updated_at_ms: if initial_auth == AuthState::Authenticated {
          now_ms()
        } else {
          0
        },
        cookie_expires_at_ms: None,
        cookie_session_only: false,
        lightweight_chat: false,
      };
      locked.store.accounts.push(new_record);
      if let Err(err) = locked.persist_metadata() {
        locked.store.accounts.pop();
        return Err(err);
      }
      locked.selected_provider_id = provider_id.clone();
      let dir = locked.app_data_dir.join("profiles").join(&uuid);
      (AccountKey { provider_id, uuid }, dir)
    };

    if let (Some(specs), Some(url)) = (parsed_cookie_specs.as_ref(), url_opt.as_ref()) {
      let write_res = self
        .write_imported_cookies_to_store(
          app,
          &created_key,
          url,
          &profile_dir,
          specs,
          &cookie_hosts,
        )
        .await;
      let win_cold_summary = match write_res {
        Ok(summary) => summary,
        Err(err) => {
          let mut locked = self.inner.lock().await;
          locked.cookie_identity_hints.remove(&created_key);
          locked
            .store
            .accounts
            .retain(|a| !(a.provider_id == created_key.provider_id && a.uuid == created_key.uuid));
          locked.persist_or_notify(MessageWrites::Unchanged);
          return Err(err);
        }
      };

      if created_key.provider_id.is_muse() {
        crate::protocol_muse::invalidate_account_caches(&created_key.uuid);
      }

      if let Some(hint) = cookie_hint {
        let mut locked = self.inner.lock().await;
        locked.cookie_identity_hints.insert(created_key.clone(), hint);
      }

      #[cfg(desktop)]
      if let Some(summary) = win_cold_summary {
        self.apply_cookie_expiry_summary(app, &created_key, summary).await;
      }
      #[cfg(not(desktop))]
      let _ = win_cold_summary;

      #[cfg(desktop)]
      if win_cold_summary.is_none() {
        self
          .refresh_account_cookie_expiry(app, created_key.clone(), true)
          .await;
      }

      let resolved_alias = {
        let locked = self.inner.lock().await;
        locked
          .store
          .accounts
          .iter()
          .find(|a| a.provider_id == created_key.provider_id && a.uuid == created_key.uuid)
          .map(|a| a.alias.clone())
          .unwrap_or_else(|| "待登录账号".to_string())
      };

      if switch_and_sync {
        let _ = self.switch_account_internal(app, created_key.clone(), false).await?;
        let snap = {
          let mut locked = self.inner.lock().await;
          locked.notice = Some("已通过 Cookie 添加一个账号".to_string());
          Self::snapshot_from_locked(&locked)
        };
        self.emit_snapshot(app, &snap);
        return Ok((Some(snap), created_key, resolved_alias));
      }

      return Ok((None, created_key, resolved_alias));
    }

    let resolved_alias = {
      let locked = self.inner.lock().await;
      locked
        .store
        .accounts
        .iter()
        .find(|a| a.provider_id == created_key.provider_id && a.uuid == created_key.uuid)
        .map(|a| a.alias.clone())
        .unwrap_or_else(|| "待登录账号".to_string())
    };
    if switch_and_sync {
      let snap = self.switch_account_internal(app, created_key.clone(), false).await?;
      Ok((Some(snap), created_key, resolved_alias))
    } else {
      Ok((None, created_key, resolved_alias))
    }
  }


  pub async fn update_account_settings(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
    raw_alias: &str,
    raw_timezone: Option<&str>,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let alias = raw_alias.trim();
    if alias.is_empty() && raw_timezone.is_none() {
      return Err("账号别名不能为空".to_string());
    }
    let timezone_update = raw_timezone.map(platform::parse_account_timezone).transpose()?;

    let mut locked = self.inner.lock().await;
    let spec = resolve_provider(&provider_id)
      .ok_or_else(|| "未找到对应的服务配置".to_string())?;
    let index = locked
      .store
      .accounts
      .iter()
      .position(|a| a.provider_id == provider_id && a.uuid == uuid)
      .ok_or_else(|| "未找到匹配的账号记录".to_string())?;
    let mut updated = locked.store.accounts[index].clone();
    if !alias.is_empty() {
      if updated.account_email.is_none() {
        updated.account_email = crate::storage::normalize_account_email(&updated.alias);
      }
      updated.alias = alias.to_string();
      updated.auto_alias = false;
    }
    if let Some(tz) = timezone_update {
      updated.timezone = tz;
    }
    let timezone_changed = updated.timezone != locked.store.accounts[index].timezone;
    if timezone_changed && !locked.conflicts.is_empty() {
      return Err("请先处理 UUID 归属冲突后再修改时区".to_string());
    }
    if updated == locked.store.accounts[index] {
      return Ok(Self::snapshot_from_locked(&locked));
    }
    let previous = std::mem::replace(&mut locked.store.accounts[index], updated);
    if let Err(err) = locked.persist_metadata() {
      locked.store.accounts[index] = previous;
      return Err(err);
    }

    #[cfg(desktop)]
    if timezone_changed {
      let key = AccountKey {
        provider_id: provider_id.clone(),
        uuid: uuid.clone(),
      };
      let native_stage = Self::uses_native_direct_stage(&locked.store.accounts[index]);
      let was_active = locked.active_slot.as_ref().is_some_and(|slot| slot.account_key == key);
      locked.prewarm_failed.remove(&key);
      if let Some(entry) = locked.warm_pool.remove(&key) {
        Self::close_warm_entry(app, entry);
      }
      if was_active && !native_stage {
        let next_seq = self.current_seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.hide_foreground_slot(app, next_seq, &mut locked).await;
        locked.notice = None;
        let account = locked.store.accounts[index].clone();
        let app_data_dir = locked.app_data_dir.clone();
        let view_instance_id = self.view_counter.fetch_add(1, Ordering::SeqCst);
        drop(locked);
        return self
          .open_desktop_session(app, account, app_data_dir, next_seq, view_instance_id, false)
          .await;
      } else {
        Self::apply_desktop_layout_locked(app, &locked);
      }
    }

    if let Some(slot) = &locked.active_slot {
      if slot.committed && slot.account_key.provider_id == provider_id && slot.account_key.uuid == uuid {
        let title = format!("{} · {}", spec.info.short_name, locked.store.accounts[index].alias);
        #[cfg(desktop)]
        if let Some(main_win) = app.get_window("main") {
          let _ = main_win.set_title(&title);
        }
      }
    }

    let snap = Self::snapshot_from_locked(&locked);
    drop(locked);
    Ok(snap)
  }

  pub async fn copy_account_cookie(
    &self,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
  ) -> Result<(), String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let key = AccountKey {
      provider_id: provider_id.clone(),
      uuid,
    };
    let locked = self.inner.lock().await;
    if !locked.conflicts.is_empty() {
      return Err("存在 UUID 归属冲突，请先完成归属裁决".to_string());
    }
    if locked.store.pending_cleanup.contains(&key)
      || !locked.store.accounts.iter().any(|account| {
        account.provider_id == key.provider_id && account.uuid == key.uuid
      })
    {
      return Err("账号归属核对失败，未找到可用的账号".to_string());
    }
    let spec = resolve_provider(&provider_id)
      .ok_or_else(|| "未找到对应的服务配置".to_string())?;
    if !spec.info.enabled {
      return Err("该服务尚未开放应用内嵌".to_string());
    }
    let url = Url::parse(&spec.info.entry_url).map_err(|_| "服务入口地址无效".to_string())?;

    #[cfg(target_os = "macos")]
    {
      drop(locked);
      let uuid = Uuid::parse_str(&key.uuid).map_err(|_| "账号资料标识无效".to_string())?;
      let specs =
        platform::read_macos_cookie_specs_for_hosts(app, uuid, spec.cookie_hosts()).await?;
      if specs.is_empty() {
        return Err("该账号暂无可复制的 Cookie，请先登录".to_string());
      }
      if let Ok((_, summary)) = platform::read_macos_cookies_for_url(app, uuid, url).await {
        self.apply_cookie_expiry_summary(app, &key, summary).await;
      }
      let json = platform::format_exported_cookies_json(&specs, (now_ms() / 1000) as i64);
      platform::write_cookie_clipboard(app, json).await
    }
    #[cfg(windows)]
    {
      let allowed_hosts = spec.cookie_hosts();
      drop(locked);
      let specs_res = self
        .read_windows_cookie_specs_for_hosts(app, &key, allowed_hosts)
        .await;
      let summary_res = self.read_windows_cookies_for_url(app, &key, url).await;
      let specs = specs_res?;
      if specs.is_empty() {
        return Err("该账号暂无可复制的 Cookie，请先登录".to_string());
      }
      if let Ok((_, summary)) = summary_res {
        self.apply_cookie_expiry_summary(app, &key, summary).await;
      }
      let json = platform::format_exported_cookies_json(&specs, (now_ms() / 1000) as i64);
      platform::write_cookie_clipboard(app, json).await
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
      drop(locked);
      let _ = (app, url);
      Err("当前平台不支持复制 Cookie".to_string())
    }
  }

  pub(super) fn invalidate_windows_protocol_cookie_cache(&self, key: &AccountKey) {
    if let Ok(mut cache) = self.windows_protocol_cookie_cache.lock() {
      cache.remove(key);
    }
  }

  #[cfg(windows)]
  pub(super) async fn read_windows_webview_cookies(
    webview: tauri::Webview,
    url: Url,
  ) -> Result<(String, platform::CookieExpirySummary), String> {
    let task = tauri::async_runtime::spawn_blocking(move || {
      let current_ms = now_ms();
      let cookies = webview
        .cookies_for_url(url)
        .map_err(|_| "读取账号 Cookie 失败".to_string())?;
      let mut pairs = Vec::with_capacity(cookies.len());
      let mut metas = Vec::with_capacity(cookies.len());
      for cookie in &cookies {
        let (session_only, expires_at_ms) = match cookie.expires_datetime() {
          None => (true, None),
          Some(dt) => match platform::unix_secs_i64_to_ms(dt.unix_timestamp()) {
            Some(exp) if exp > current_ms => (false, Some(exp)),
            _ => continue,
          },
        };
        let name = cookie.name().to_string();
        metas.push(platform::CookieMeta {
          name: name.clone(),
          http_only: cookie.http_only().unwrap_or(false),
          session_only,
          expires_at_ms,
        });
        pairs.push(format!("{}={}", cookie.name(), cookie.value()));
      }
      let header = pairs.join("; ");
      let summary = platform::summarize_cookie_expiry(&metas, current_ms);
      Ok((header, summary))
    });
    tokio::time::timeout(std::time::Duration::from_secs(12), task)
      .await
      .map_err(|_| "读取账号 Cookie 超时".to_string())?
      .map_err(|_| "读取账号 Cookie 中断".to_string())?
  }

  #[cfg(windows)]
  pub(super) async fn resolve_or_create_windows_cookie_webview(
    &self,
    app: &AppHandle,
    key: &AccountKey,
    label_prefix: &str,
  ) -> Result<Option<(PathBuf, Uuid, tauri::Webview, Option<tokio::sync::OwnedSemaphorePermit>)>, String> {
    self
      .resolve_or_create_windows_cookie_webview_inner(app, key, label_prefix, true)
      .await
  }

  #[cfg(windows)]
  async fn resolve_or_create_windows_cookie_webview_inner(
    &self,
    app: &AppHandle,
    key: &AccountKey,
    label_prefix: &str,
    allow_cold_spawn: bool,
  ) -> Result<Option<(PathBuf, Uuid, tauri::Webview, Option<tokio::sync::OwnedSemaphorePermit>)>, String> {
    let uuid = Uuid::parse_str(&key.uuid).map_err(|_| "账号资料标识无效".to_string())?;
    let (profile_dir, existing) = {
      let locked = self.inner.lock().await;
      let p_dir = locked.app_data_dir.join("profiles").join(&key.uuid);
      let existing_wv = locked
        .warm_pool
        .get(key)
        .and_then(|entry| app.get_webview(&entry.webview_label));
      (p_dir, existing_wv)
    };

    if let Some(webview) = existing {
      return Ok(Some((profile_dir, uuid, webview, None)));
    }
    if !allow_cold_spawn || !profile_dir.is_dir() {
      return Ok(None);
    }

    let permit = Arc::clone(&self.windows_cookie_read_semaphore)
      .acquire_owned()
      .await
      .map_err(|_| "Cookie 读取队列不可用".to_string())?;
    {
      let locked = self.inner.lock().await;
      if let Some(webview) = locked
        .warm_pool
        .get(key)
        .and_then(|entry| app.get_webview(&entry.webview_label))
      {
        return Ok(Some((profile_dir, uuid, webview, None)));
      }
    }

    let window = app.get_window("main").ok_or_else(|| "主窗口不存在".to_string())?;
    let (position, size) = Self::initial_hidden_child_rect(&window);
    let instance_id = self.view_counter.fetch_add(1, Ordering::SeqCst);
    let webview = platform::create_windows_account_webview(&window, &profile_dir, position, size, || {
      let builder = tauri::webview::WebviewBuilder::new(
        format!("{label_prefix}-{instance_id}"),
        tauri::WebviewUrl::External("about:blank".parse().expect("valid blank url")),
      )
      .data_directory(profile_dir.clone())
      .on_navigation(|url| url.as_str() == "about:blank")
      .focused(false);
      Ok(builder.additional_browser_args(platform::WINDOWS_DEFAULT_ACCOUNT_BROWSER_ARGS))
    }).await?;
    let _ = webview.hide();
    Ok(Some((profile_dir, uuid, webview, Some(permit))))
  }

  #[cfg(windows)]
  pub(super) async fn read_windows_cookies_for_url(
    &self,
    app: &AppHandle,
    key: &AccountKey,
    url: Url,
  ) -> Result<(String, platform::CookieExpirySummary), String> {
    let Some((profile_dir, uuid, webview, permit)) = self
      .resolve_or_create_windows_cookie_webview(app, key, "cookie")
      .await?
    else {
      return Err("该账号暂无可复制的 Cookie，请先登录".to_string());
    };

    let result = async {
      platform::verify_desktop_profile_binding(&webview, uuid, &profile_dir).await?;
      Self::read_windows_webview_cookies(webview.clone(), url).await
    }
    .await;
    if permit.is_some() {
      let _ = webview.close();
    }
    drop(permit);
    result
  }

  #[cfg(windows)]
  pub(super) async fn read_windows_cookie_specs_for_hosts(
    &self,
    app: &AppHandle,
    key: &AccountKey,
    allowed_hosts: Vec<String>,
  ) -> Result<Vec<platform::ImportedCookieSpec>, String> {
    self
      .read_windows_cookie_specs_for_hosts_with_spawn(app, key, allowed_hosts, true)
      .await
  }

  #[cfg(windows)]
  pub(super) async fn read_windows_cookie_specs_for_hosts_with_spawn(
    &self,
    app: &AppHandle,
    key: &AccountKey,
    allowed_hosts: Vec<String>,
    allow_cold_spawn: bool,
  ) -> Result<Vec<platform::ImportedCookieSpec>, String> {
    let Some((profile_dir, uuid, webview, permit)) = self
      .resolve_or_create_windows_cookie_webview_inner(app, key, "sync-cookie", allow_cold_spawn)
      .await?
    else {
      return Ok(Vec::new());
    };

    let result = async {
      platform::verify_desktop_profile_binding(&webview, uuid, &profile_dir).await?;
      platform::read_windows_cookie_specs(&webview, allowed_hosts).await
    }
    .await;

    if permit.is_some() {
      let _ = webview.close();
    }
    drop(permit);
    result
  }



  pub(super) fn clear_deferred_windows_cookies(profile_dir: &Path) {
    let _ = std::fs::remove_file(profile_dir.join(".deferred-sync-cookies.json"));
  }

  #[cfg_attr(not(windows), allow(dead_code))]
  pub(super) fn build_cookie_header_for_hosts(
    specs: &[platform::ImportedCookieSpec],
    cookie_hosts: &[String],
  ) -> String {
    let hosts: Vec<String> = cookie_hosts
      .iter()
      .map(|h| h.trim().trim_start_matches('.').to_ascii_lowercase())
      .filter(|h| !h.is_empty())
      .collect();
    let filtered = specs
      .iter()
      .filter(|c| {
        if c.name.trim().is_empty() {
          return false;
        }
        if hosts.is_empty() {
          return true;
        }
        let d = c.domain.trim().trim_start_matches('.').to_ascii_lowercase();
        hosts.iter().any(|h| d == *h || d.ends_with(&format!(".{h}")))
      })
      .map(|c| format!("{}={}", c.name.trim(), c.value))
      .collect::<Vec<_>>()
      .join("; ");
    if !filtered.trim().is_empty() {
      return filtered;
    }
    specs
      .iter()
      .filter(|c| !c.name.trim().is_empty())
      .map(|c| format!("{}={}", c.name.trim(), c.value))
      .collect::<Vec<_>>()
      .join("; ")
  }


  pub(super) async fn write_imported_cookies_to_store(
    &self,
    app: &AppHandle,
    key: &AccountKey,
    url: &Url,
    profile_dir: &Path,
    specs: &[platform::ImportedCookieSpec],
    clear_hosts: &[String],
  ) -> Result<Option<platform::CookieExpirySummary>, String> {
    #[cfg(target_os = "macos")]
    {
      let _ = (url, profile_dir);
      let parsed_uuid = Uuid::parse_str(&key.uuid).map_err(|_| "账号资料标识无效".to_string())?;
      platform::write_macos_cookies_to_store(app, parsed_uuid, specs, clear_hosts).await?;
      let seeded_header = specs
        .iter()
        .filter(|c| !c.name.trim().is_empty())
        .map(|c| format!("{}={}", c.name.trim(), c.value))
        .collect::<Vec<_>>()
        .join("; ");
      if let Ok(mut cache) = self.windows_protocol_cookie_cache.lock() {
        let cache_key = base_account_key(key);
        if seeded_header.is_empty() {
          cache.remove(&cache_key);
        } else {
          cache.insert(cache_key, (seeded_header, now_ms()));
        }
      }
      return Ok(None);
    }

    #[cfg(all(desktop, not(target_os = "macos")))]
    {
      let _ = url;
      let parsed_uuid = Uuid::parse_str(&key.uuid).map_err(|_| "账号资料标识无效".to_string())?;
      #[cfg(not(windows))]
      let tauri_cookies = specs
        .iter()
        .map(platform::imported_cookie_to_tauri)
        .collect::<Result<Vec<_>, _>>()?;

      let existing_wv = {
        let locked = self.inner.lock().await;
        locked
          .warm_pool
          .get(key)
          .and_then(|entry| app.get_webview(&entry.webview_label))
      };

      let (wv, created_temp) = match existing_wv {
        Some(wv) => (wv, false),
        None => {
          let window = app.get_window("main").ok_or_else(|| "主窗口不存在".to_string())?;
          let instance_id = self.view_counter.fetch_add(1, Ordering::SeqCst);
          let build = || tauri::webview::WebviewBuilder::new(
            format!("cookie-import-{instance_id}"),
            tauri::WebviewUrl::External("about:blank".parse().expect("valid blank url")),
          )
          .on_navigation(|nav_url| nav_url.as_str() == "about:blank")
          .focused(false)
          .data_directory(profile_dir.to_path_buf());
          let (position, size) = Self::initial_hidden_child_rect(&window);
          #[cfg(windows)]
          let temp_wv = platform::create_windows_account_webview(&window, profile_dir, position, size, || {
            Ok(build().additional_browser_args(platform::WINDOWS_DEFAULT_ACCOUNT_BROWSER_ARGS))
          }).await?;
          #[cfg(not(windows))]
          let temp_wv = window
            .add_child(build(), position, size)
            .map_err(|_| "无法创建 Cookie 导入视图，请重试".to_string())?;
          let _ = temp_wv.hide();
          (temp_wv, true)
        }
      };

      let apply_res: Result<Option<platform::CookieExpirySummary>, String> = async {
        platform::verify_desktop_profile_binding(&wv, parsed_uuid, profile_dir).await?;
        #[cfg(windows)]
        platform::write_windows_cookie_specs(&wv, specs, clear_hosts).await?;
        #[cfg(not(windows))]
        {
          if !clear_hosts.is_empty() {
            if let Ok(existing_cookies) = wv.cookies() {
              for old in existing_cookies {
                if let Some(dom) = old.domain() {
                  let clean_dom = dom.trim_start_matches('.').to_ascii_lowercase();
                  let matched = clear_hosts.iter().any(|h| {
                    let ch = h.trim().trim_start_matches('.').to_ascii_lowercase();
                    !ch.is_empty() && (clean_dom == ch || clean_dom.ends_with(&format!(".{ch}")))
                  });
                  if matched {
                    let _ = wv.delete_cookie(old);
                  }
                }
              }
            }
          }
          for cookie in tauri_cookies {
            wv.set_cookie(cookie)
              .map_err(|err| format!("写入 Cookie 失败: {err}"))?;
          }
        }
        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
        #[cfg(windows)]
        {
          if created_temp {
            if let Ok((_, summary)) = Self::read_windows_webview_cookies(wv.clone(), url.clone()).await
            {
              return Ok(Some(summary));
            }
          }
        }
        Ok(None)
      }
      .await;

      if created_temp {
        let _ = wv.close();
      }
      if apply_res.is_ok() {
        Self::clear_deferred_windows_cookies(profile_dir);
        let seeded_header = specs
          .iter()
          .filter(|c| !c.name.trim().is_empty())
          .map(|c| format!("{}={}", c.name.trim(), c.value))
          .collect::<Vec<_>>()
          .join("; ");
        if let Ok(mut cache) = self.windows_protocol_cookie_cache.lock() {
          let cache_key = base_account_key(key);
          if seeded_header.is_empty() {
            cache.remove(&cache_key);
          } else {
            cache.insert(cache_key, (seeded_header, now_ms()));
          }
        }
      }
      apply_res
    }

    #[cfg(not(desktop))]
    {
      let _ = (self, app, key, url, profile_dir, specs);
      Err("当前平台不支持导入 Cookie".to_string())
    }
  }

  pub async fn import_account_cookies(
    self: &Arc<Self>,
    app: &AppHandle,
    raw_provider: &str,
    raw_uuid: &str,
    raw_cookies: &str,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let uuid = normalize_uuid(raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
    let key = AccountKey {
      provider_id: provider_id.clone(),
      uuid: uuid.clone(),
    };

    let (spec, url, default_host, profile_dir) = {
      let locked = self.inner.lock().await;
      if !locked.conflicts.is_empty() {
        return Err("存在 UUID 归属冲突，请先完成归属裁决".to_string());
      }
      if locked.store.pending_cleanup.contains(&key) {
        return Err("该账号正在清理缓存，请稍后再试".to_string());
      }
      let account = locked
        .store
        .accounts
        .iter()
        .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
        .ok_or_else(|| "未找到对应的账号记录".to_string())?;
      let spec = resolve_provider(&provider_id)
        .ok_or_else(|| "未找到对应的服务配置".to_string())?;
      if !spec.info.enabled {
        return Err("该服务尚未开放应用内嵌".to_string());
      }
      let url = Url::parse(&spec.info.entry_url).map_err(|_| "服务入口地址无效".to_string())?;
      let default_host = url
        .host_str()
        .ok_or_else(|| "服务入口域名无效".to_string())?
        .to_string();
      (
        spec,
        url,
        default_host,
        locked.app_data_dir.join("profiles").join(&key.uuid),
      )
    };

    let cookie_hosts = spec.cookie_hosts();
    let specs = platform::parse_imported_cookies(
      raw_cookies,
      &default_host,
      &cookie_hosts,
      (now_ms() / 1000) as i64,
    )?;
    let cookie_hint = platform::extract_identity_hint_from_cookies(&specs);

    let win_cold_summary = self
      .write_imported_cookies_to_store(
        app,
        &key,
        &url,
        &profile_dir,
        &specs,
        &cookie_hosts,
      )
      .await?;
    if provider_id.is_muse() {
      crate::protocol_muse::invalidate_account_caches(&uuid);
    }

    #[cfg(desktop)]
    {
      let (was_active, was_warm) = {
        let mut locked = self.inner.lock().await;
        locked.account_page_errors.remove(&key);
        locked.prewarm_failed.remove(&key);
        locked.cookie_checked_at.remove(&key);
        if let Some(hint) = cookie_hint {
          locked.cookie_identity_hints.insert(key.clone(), hint);
        }
        if let Some(target) = locked
          .store
          .accounts
          .iter_mut()
          .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
        {
          target.auth_state = AuthState::Unknown;
          target.auth_updated_at_ms = now_ms();
          target.cookie_expires_at_ms = None;
          target.cookie_session_only = false;
        }
        locked.persist_or_notify(MessageWrites::Unchanged);
        let active = locked
          .active_slot
          .as_ref()
          .is_some_and(|s| s.account_key == key);
        let warm = locked.warm_pool.contains_key(&key);
        (active, warm)
      };

      if was_active || was_warm {
        let _ = self.reload_account(app, raw_provider, raw_uuid).await?;
        let snap = {
          let mut locked = self.inner.lock().await;
          locked.notice = Some("已通过 Cookie 更新账号登录态并刷新页面".to_string());
          Self::snapshot_from_locked(&locked)
        };
        self.emit_snapshot(app, &snap);
        return Ok(snap);
      }

      if let Some(summary) = win_cold_summary {
        self.apply_cookie_expiry_summary(app, &key, summary).await;
      } else {
        self.refresh_account_cookie_expiry(app, key.clone(), true).await;
      }

      let snap = {
        let mut locked = self.inner.lock().await;
        locked.notice = Some("已通过 Cookie 更新账号登录态，点击账号即可加载".to_string());
        Self::snapshot_from_locked(&locked)
      };
      self.emit_snapshot(app, &snap);
      Ok(snap)
    }

    #[cfg(not(desktop))]
    {
      let _ = (win_cold_summary, cookie_hint);
      Err("当前平台不支持导入 Cookie".to_string())
    }
  }

  pub async fn remove_account(
    &self,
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

    let (closed_desktop_view, profile_dir) = {
      let mut locked = self.inner.lock().await;
      if !locked.conflicts.is_empty() {
        return Err("存在 UUID 归属冲突，请先完成归属裁决".to_string());
      }
      let idx = locked
        .store
        .accounts
        .iter()
        .position(|a| a.provider_id == provider_id && a.uuid == uuid)
        .ok_or_else(|| "账号归属核对失败，未找到该账号".to_string())?;

      let previous = locked.store.clone();
      locked.store.accounts.remove(idx);
      locked.store.direct_chats.retain(|chat| {
        chat.account_uuid != uuid
          || chat.provider_id.as_ref().unwrap_or(&ProviderId::muse()) != &provider_id
      });
      for group in &mut locked.store.group_chats {
        group
          .members
          .retain(|m| base_account_key(m) != key);
        group
          .member_roles
          .retain(|mr| base_account_key(&mr.member) != key);
        group
          .thread_bindings
          .retain(|tb| base_account_key(&tb.member) != key);
        if group.commander.as_ref().is_some_and(|c| base_account_key(c) == key) {
          group.commander = group.members.first().cloned();
        }
      }
      if locked.store.last_committed.as_ref() == Some(&key) {
        locked.store.last_committed = None;
      }
      if !locked.store.pending_cleanup.contains(&key) {
        locked.store.pending_cleanup.push(key.clone());
      }
      if let Err(error) = locked.persist_metadata() {
        locked.store = previous;
        return Err(error);
      }
      drop(previous);
      #[cfg(desktop)]
      locked
        .group_context_synced
        .retain(|(_, k), _| base_account_key(k) != key);
      locked
        .group_member_context_ids
        .retain(|(_, k), _| base_account_key(k) != key);
      if locked.last_active_per_provider.get(&provider_id) == Some(&key) {
        locked.last_active_per_provider.remove(&provider_id);
      }
      locked.account_page_errors.remove(&key);
      locked.cookie_identity_hints.remove(&key);
      let active_matches = locked
        .active_slot
        .as_ref()
        .map(|s| s.account_key == key)
        .unwrap_or(false);
      if active_matches {
        let next_seq = self.current_seq.fetch_add(1, Ordering::SeqCst) + 1;
        self.hide_foreground_slot(app, next_seq, &mut locked).await;
      }

      #[cfg(desktop)]
      {
        locked.prewarm_failed.remove(&key);
        locked.cookie_checked_at.remove(&key);
        let closed = if let Some(warm_entry) = locked.warm_pool.remove(&key) {
          Self::close_warm_entry(app, warm_entry);
          Self::apply_desktop_layout_locked(app, &locked);
          true
        } else {
          false
        };
        let pdir = locked.app_data_dir.join("profiles").join(&uuid);
        (closed, pdir)
      }
      #[cfg(not(desktop))]
      {
        let pdir = locked.app_data_dir.join("profiles").join(&uuid);
        (false, pdir)
      }
    };

    Self::clear_deferred_windows_cookies(&profile_dir);

    if closed_desktop_view {
      tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    }

    if self.delete_profile_for_key(app, &uuid).await.is_ok() {
      let mut locked = self.inner.lock().await;
      locked.store.pending_cleanup.retain(|k| k != &key);
      locked.persist_or_notify(MessageWrites::Unchanged);
    }
    // 删账号已落盘（secure_delete=ON）：checkpoint 截断 WAL，
    // 让已删账号/直聊数据尽快从 WAL 文件消失。群聊记录保留
    // （仅移除成员），媒体缓存为扁平共享目录不按账号组织，
    // 无法按账号清理，靠 prune 上限淘汰。
    {
      let locked = self.inner.lock().await;
      locked.storage.checkpoint();
    }

    Ok(self.get_snapshot().await)
  }

  pub async fn reorder_accounts(
    &self,
    raw_provider: &str,
    ordered_uuids: Vec<String>,
  ) -> Result<ManagerSnapshot, String> {
    let provider_id = ProviderId::parse(raw_provider).ok_or_else(|| "无效的服务标识".to_string())?;
    let mut locked = self.inner.lock().await;
    if !locked.conflicts.is_empty() {
      return Err("存在 UUID 归属冲突，请先处理冲突后再调整顺序".to_string());
    }

    let slot_indices: Vec<usize> = locked
      .store
      .accounts
      .iter()
      .enumerate()
      .filter_map(|(idx, acc)| (acc.provider_id == provider_id).then_some(idx))
      .collect();

    if ordered_uuids.len() != slot_indices.len() {
      return Err("账号数量变化，请刷新后重试".to_string());
    }

    let existing_by_uuid: HashMap<String, usize> = slot_indices
      .iter()
      .map(|&idx| (locked.store.accounts[idx].uuid.clone(), idx))
      .collect();

    let mut seen = HashSet::with_capacity(ordered_uuids.len());
    let mut reordered = Vec::with_capacity(ordered_uuids.len());
    for raw_uuid in ordered_uuids {
      let uuid = normalize_uuid(&raw_uuid).ok_or_else(|| "无效的账号 UUID".to_string())?;
      if !seen.insert(uuid.clone()) {
        return Err("存在重复的账号排序项".to_string());
      }
      let &src_idx = existing_by_uuid
        .get(&uuid)
        .ok_or_else(|| "账号列表已变更，请刷新后重试".to_string())?;
      reordered.push(locked.store.accounts[src_idx].clone());
    }

    let unchanged = slot_indices
      .iter()
      .zip(reordered.iter())
      .all(|(&idx, record)| locked.store.accounts[idx].uuid == record.uuid);
    if unchanged {
      return Ok(Self::snapshot_from_locked(&locked));
    }

    let previous = locked.store.accounts.clone();
    for (slot_idx, record) in slot_indices.into_iter().zip(reordered.into_iter()) {
      locked.store.accounts[slot_idx] = record;
    }
    if let Err(err) = locked.persist_metadata() {
      locked.store.accounts = previous;
      return Err(err);
    }

    Ok(Self::snapshot_from_locked(&locked))
  }

  pub async fn reorder_providers(
    &self,
    ordered_provider_ids: Vec<String>,
  ) -> Result<ManagerSnapshot, String> {
    if ordered_provider_ids.is_empty() {
      return Err("服务排序列表不能为空".to_string());
    }
    let valid_ids: Vec<String> = all_provider_infos()
      .into_iter()
      .map(|p| p.id.as_str().to_string())
      .collect();
    let valid_set: HashSet<&str> = valid_ids.iter().map(String::as_str).collect();
    let mut seen = HashSet::with_capacity(ordered_provider_ids.len());
    let mut next_order = Vec::with_capacity(valid_ids.len());
    for raw_id in ordered_provider_ids {
      let id = raw_id.trim().to_ascii_lowercase();
      if id.is_empty() || !valid_set.contains(id.as_str()) {
        return Err("无效的服务标识".to_string());
      }
      if !seen.insert(id.clone()) {
        return Err("存在重复的服务排序项".to_string());
      }
      next_order.push(id);
    }

    let mut locked = self.inner.lock().await;
    for existing in &locked.store.settings.provider_order {
      if valid_set.contains(existing.as_str()) && seen.insert(existing.clone()) {
        next_order.push(existing.clone());
      }
    }
    for id in valid_ids {
      if seen.insert(id.clone()) {
        next_order.push(id);
      }
    }

    if locked.store.settings.provider_order == next_order {
      return Ok(Self::snapshot_from_locked(&locked));
    }
    let previous = std::mem::replace(&mut locked.store.settings.provider_order, next_order);
    if let Err(err) = locked.persist_metadata() {
      locked.store.settings.provider_order = previous;
      return Err(err);
    }
    Ok(Self::snapshot_from_locked(&locked))
  }

  pub async fn reorder_group_chats(
    &self,
    ordered_group_ids: Vec<String>,
  ) -> Result<ManagerSnapshot, String> {
    let mut locked = self.inner.lock().await;
    let total = locked.store.group_chats.len();
    if ordered_group_ids.len() != total {
      return Err("群聊数量已变化，请刷新后重试".to_string());
    }
    let idx_by_id: HashMap<String, usize> = locked
      .store
      .group_chats
      .iter()
      .enumerate()
      .map(|(idx, g)| (g.id.clone(), idx))
      .collect();
    let mut seen = HashSet::with_capacity(total);
    let mut reordered = Vec::with_capacity(total);
    for raw_id in ordered_group_ids {
      let id = raw_id.trim().to_string();
      if id.is_empty() || !seen.insert(id.clone()) {
        return Err("存在无效或重复的群聊排序项".to_string());
      }
      let &src_idx = idx_by_id
        .get(&id)
        .ok_or_else(|| "群聊列表已变更，请刷新后重试".to_string())?;
      reordered.push(locked.store.group_chats[src_idx].clone());
    }

    let unchanged = locked
      .store
      .group_chats
      .iter()
      .zip(reordered.iter())
      .all(|(cur, next)| cur.id == next.id);
    if unchanged {
      return Ok(Self::snapshot_from_locked(&locked));
    }

    let previous = std::mem::replace(&mut locked.store.group_chats, reordered);
    if let Err(err) = locked.persist_metadata() {
      locked.store.group_chats = previous;
      return Err(err);
    }
    Ok(Self::snapshot_from_locked(&locked))
  }
}
