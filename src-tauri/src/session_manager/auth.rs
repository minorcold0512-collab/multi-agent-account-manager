use super::*;

impl SessionManager {
  pub(super) async fn read_multi_host_cookie_header(
    &self,
    app: &AppHandle,
    key: &AccountKey,
    hosts: Vec<String>,
  ) -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
      let parsed_uuid = Uuid::parse_str(&key.uuid).map_err(|_| "无效的账号 UUID".to_string())?;
      let _guard = self.protocol_cookie_read_lock.lock().await;
      let format_specs = |specs: Vec<platform::ImportedCookieSpec>| {
        specs
          .into_iter()
          .filter(|c| !c.name.trim().is_empty())
          .map(|c| format!("{}={}", c.name.trim(), c.value))
          .collect::<Vec<_>>()
          .join("; ")
      };
      let mut res = Err("uninitialized".to_string());
      for (idx, delay_ms) in [0u64, 250, 500].iter().enumerate() {
        if *delay_ms > 0 {
          tokio::time::sleep(std::time::Duration::from_millis(*delay_ms)).await;
        }
        res = platform::read_macos_cookie_specs_for_hosts(app, parsed_uuid, hosts.clone())
          .await
          .map(format_specs);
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
          &format!("read_multi_host_cookie_header({}): {err}", key.provider_id.as_str()),
        );
      }
      return res;
    }
    #[cfg(windows)]
    {
      let specs = self
        .read_windows_cookie_specs_for_hosts(app, key, hosts)
        .await?;
      return Ok(
        specs
          .into_iter()
          .filter(|c| !c.name.trim().is_empty())
          .map(|c| format!("{}={}", c.name.trim(), c.value))
          .collect::<Vec<_>>()
          .join("; "),
      );
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
      let _ = (app, key, hosts);
      Ok(String::new())
    }
  }

  pub(super) async fn handle_external_google_oauth(
    self: &Arc<Self>,
    app: &AppHandle,
    key: AccountKey,
    view_instance_id: u64,
    oauth_url: String,
  ) {
    if key.provider_id.is_muse() {
      self
        .trigger_muse_external_google_oauth(app, key, view_instance_id, oauth_url)
        .await;
    } else {
      self.open_account_login_in_browser(app, &key, view_instance_id).await;
    }
  }

  #[cfg(desktop)]
  pub(super) async fn trigger_muse_external_google_oauth(
    &self,
    app: &AppHandle,
    key: AccountKey,
    view_instance_id: u64,
    oauth_url: String,
  ) {
    let valid_https = Url::parse(&oauth_url)
      .map(|u| u.scheme() == "https")
      .unwrap_or(false);
    if !valid_https {
      self.open_account_login_in_browser(app, &key, view_instance_id).await;
      return;
    }

    {
      let locked = self.inner.lock().await;
      let matches = locked
        .active_slot
        .as_ref()
        .map(|s| s.account_key == key && s.view_instance_id == view_instance_id)
        .unwrap_or(false);
      if !matches {
        return;
      }
    }

    let open_url = oauth_url.clone();
    let open_res = tokio::task::spawn_blocking(move || platform::open_external_browser(&open_url))
      .await
      .map_err(|e| format!("拉起系统浏览器任务异常: {e}"))
      .and_then(|r| r);

    let snap_opt = {
      let mut locked = self.inner.lock().await;
      let matches = locked
        .active_slot
        .as_ref()
        .map(|s| s.account_key == key && s.view_instance_id == view_instance_id)
        .unwrap_or(false);
      if !matches {
        None
      } else {
        locked.notice = Some(match open_res {
          Ok(()) => "已在系统浏览器打开 Google 授权页；完成授权后本页连接器状态会自动同步（如回调页提示登录，请在系统浏览器登录同一 Muse 账号）".to_string(),
          Err(err) => format!("拉起系统浏览器完成 Google 授权失败：{err}"),
        });
        Some(Self::snapshot_from_locked(&locked))
      }
    };

    if let Some(snap) = snap_opt {
      self.emit_snapshot(app, &snap);
    }
  }

}
