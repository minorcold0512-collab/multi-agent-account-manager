use super::*;

impl SessionManager {
  #[allow(clippy::too_many_arguments)]
  pub(super) async fn try_protocol_member_turn(
    self: &Arc<Self>,
    app: &AppHandle,
    group_id: &str,
    member_key: &AccountKey,
    msg_id: &str,
    user_msg_id: &str,
    raw_user_content: &str,
    stage_instruction: Option<&str>,
    fallback_stage_instruction: Option<&str>,
    attachment: Option<&GroupAttachment>,
    hop_depth: u8,
  ) -> Option<Option<String>> {
    let base_key = base_account_key(member_key);
    let (timezone, bound_thread_url, group_name) = {
      let locked = self.inner.lock().await;
      let acc = Self::find_group_member_account_locked(&locked, member_key)?;
      let group_opt = locked.store.group_chats.iter().find(|g| g.id == group_id);
      let group_name = group_opt
        .map(|g| g.name.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| group_id.chars().take(8).collect());
      let bound = group_opt
        .and_then(|g| g.thread_bindings.iter().find(|tb| &tb.member == member_key))
        .map(|tb| tb.thread_url.clone());
      (acc.timezone.clone(), bound, group_name)
    };
    let _ = &timezone;

    let inlined_stage = match attachment {
      Some(att) => {
        if let Some(fb) = fallback_stage_instruction.filter(|s| !s.trim().is_empty()) {
          Some(fb.to_string())
        } else {
          let clipped: String = att.content.trim().chars().take(6000).collect();
          let header = stage_instruction.unwrap_or("请完整阅读以下附加资料并给出回答：");
          Some(format!("{header}\n\n[{}]\n{clipped}", att.filename))
        }
      }
      None => stage_instruction.map(ToString::to_string),
    };

    let Some((_, _, base_prompt, fingerprint, context_ids)) = self
      .build_turn_prompt_for_member(
        group_id,
        member_key,
        0,
        msg_id,
        user_msg_id,
        raw_user_content,
        inlined_stage.as_deref(),
        hop_depth,
      )
      .await
    else {
      return None;
    };
    let user_uploads: Vec<crate::protocol_client::DirectUploadAttachment> = self
      .load_turn_attachments_for_msg(group_id, msg_id, user_msg_id, hop_depth, true)
      .await
      .into_iter()
      .map(|(att, _)| att)
      .collect();
    let doc_block_opt = if !user_uploads.is_empty() {
      crate::doc_extract::format_extracted_documents_block(&user_uploads)
    } else {
      None
    };
    let mut prompt_parts: Vec<String> = Vec::new();
    if !base_prompt.trim().is_empty() {
      prompt_parts.push(base_prompt.trim().to_string());
    }
    if let Some(ref doc_block) = doc_block_opt {
      prompt_parts.push(doc_block.clone());
    }
    let prompt = prompt_parts.join("\n\n");
    if prompt.trim().is_empty() && user_uploads.is_empty() {
      return None;
    }

    let cookie_header = match self.read_protocol_cookie_header_for_key(app, &base_key).await {
      Ok(h) => h,
      Err(read_err) => {
        self
          .update_group_message_state(
            app,
            group_id,
            msg_id,
            GroupReplyStatus::Error,
            None,
            Some(Some(format!("读取账号登录态失败（{read_err}），请点击重试"))),
            true,
          )
          .await;
        return Some(None);
      }
    };
    if cookie_header.trim().is_empty() {
      self
        .update_group_message_state(
          app,
          group_id,
          msg_id,
          GroupReplyStatus::NeedsAuth,
          None,
          Some(Some("未读取到 Muse 登录 Cookie，请重新登录或同步登录态".to_string())),
          true,
        )
        .await;
      return Some(None);
    }

    self
      .update_group_message_state(app, group_id, msg_id, GroupReplyStatus::Sending, None, None, false)
      .await;

    let (prog_tx, mut prog_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let mgr_prog = Arc::clone(self);
    let app_prog = app.clone();
    let gid_prog = group_id.to_string();
    let mid_prog = msg_id.to_string();
    let fwd_handle = tauri::async_runtime::spawn(async move {
      while let Some(partial) = prog_rx.recv().await {
        let _ = mgr_prog
          .update_group_message_state(
            &app_prog,
            &gid_prog,
            &mid_prog,
            GroupReplyStatus::Streaming,
            Some(partial),
            None,
            false,
          )
          .await;
      }
    });

    let checkpoint = |unconfirmed: bool| -> futures_util::future::BoxFuture<'_, Result<(), String>> {
      Box::pin(self.store_group_submission(
        group_id, msg_id, unconfirmed, unconfirmed.then_some(prompt.as_str()),
      ))
    };
    let mut initial_outcome = crate::protocol_client::ProtocolOutcome::FallbackWebView(String::new());
    for proto_attempt in 0..2usize {
      self.cancel_group_muse_watcher(&base_key.uuid, group_id);
      let muse_group_title = format!("双号台群聊 · {group_name}");
      let attempt_outcome = Box::pin(self.send_muse_group_protocol_with_tracking(
        &base_key,
        &muse_group_title,
        bound_thread_url.as_deref(),
        &cookie_header,
        &prompt,
        &user_uploads,
        Some(prog_tx.clone()),
        Some(&checkpoint),
      ))
      .await;
      let should_retry_pre_send = proto_attempt == 0
        && matches!(
          &attempt_outcome,
          crate::protocol_client::ProtocolOutcome::FallbackWebView(reason)
            if crate::protocol_client::is_transient_pre_send_error_message(reason)
        )
        && {
          let locked = self.inner.lock().await;
          locked
            .store
            .group_chats
            .iter()
            .find(|group| group.id == group_id)
            .and_then(|group| group.messages.iter().find(|message| message.id == msg_id))
            .is_some_and(|message| {
              let manually_stopped = message.status == GroupReplyStatus::Error
                && message.error.as_deref() == Some("已手动停止接力");
              let submitted = message
                .task
                .as_ref()
                .is_some_and(|task| task.submission_unconfirmed);
              !manually_stopped && !submitted
            })
        };
      if should_retry_pre_send {
        crate::protocol_client::evict_protocol_http_client();
        tokio::time::sleep(std::time::Duration::from_millis(900)).await;
        continue;
      }
      initial_outcome = attempt_outcome;
      break;
    }
    let outcome = Box::pin(auto_resolve_protocol_approvals(
      &member_key.provider_id,
      &cookie_header,
      bound_thread_url.as_deref(),
      &self.auto_approve,
      true,
      initial_outcome,
      Some(prog_tx),
    ))
    .await;
    let _ = fwd_handle.await;

    match outcome {
      crate::protocol_client::ProtocolOutcome::Ok(reply) => {
        let reply_thread_url = reply.thread_url.clone();
        if let Some(new_thread_url) = reply.thread_url {
          self.save_group_thread_url_binding(app, group_id, member_key, new_thread_url).await;
        }
        self
          .record_group_context_delivery(group_id, member_key, msg_id, 0, fingerprint, context_ids)
          .await;
        let (clean_text, cached_media) = self
          .process_reply_text_and_media(reply.text, reply.media, &member_key.provider_id, &cookie_header)
          .await;
        let cached_media_count = cached_media.len();
        if !cached_media.is_empty() {
          self.update_group_message_media(app, group_id, msg_id, cached_media).await;
        }
        let updated_done = self
          .update_group_message_state(
            app,
            group_id,
            msg_id,
            GroupReplyStatus::Done,
            Some(clean_text.clone()),
            Some(None),
            true,
          )
          .await;
        if !updated_done {
          return Some(None);
        }
        let muse_sid = reply_thread_url
          .as_deref()
          .or(bound_thread_url.as_deref())
          .and_then(crate::protocol_muse::parse_muse_session_id_from_thread_url);
        let is_choice_card = clean_text.contains("[[muse_options]]")
          || crate::protocol_muse::muse_text_asks_user_choice(&clean_text);
        if let Some(sid) = muse_sid {
          if !is_choice_card {
            let wants_async = crate::protocol_muse::muse_text_promises_async_media(&clean_text)
              || (cached_media_count == 0
                && (crate::protocol_muse::muse_text_mentions_media_kind(raw_user_content).is_some()
                  || crate::protocol_muse::muse_text_mentions_media_kind(&clean_text).is_some()));
            let max_watch_secs = if wants_async { 720 } else { 180 };
            self.spawn_group_muse_followup_watcher(
              app,
              group_id.to_string(),
              base_key.uuid.clone(),
              msg_id.to_string(),
              sid,
              clean_text.clone(),
              cached_media_count,
              None,
              max_watch_secs,
              cookie_header.clone(),
            );
          }
        }
        Some(Some(clean_text))
      }
      crate::protocol_client::ProtocolOutcome::NeedsAuth(reason) => {
        self.invalidate_windows_protocol_cookie_cache(&base_key);
        crate::observability::log_event(
          "WARN",
          "group",
          &format!("member {} NeedsAuth: {reason}", member_key.provider_id.as_str()),
        );
        self
          .update_group_message_state(
            app,
            group_id,
            msg_id,
            GroupReplyStatus::NeedsAuth,
            None,
            Some(Some(reason)),
            true,
          )
          .await;
        Some(None)
      }
      crate::protocol_client::ProtocolOutcome::NeedsApproval { partial_text, thread_url, approval } => {
        if let Some(new_thread_url) = thread_url {
          self.save_group_thread_url_binding(app, group_id, member_key, new_thread_url).await;
        }
        let partial_opt = if partial_text.trim().is_empty() { None } else { Some(partial_text) };
        self
          .update_group_message_approval_state(
            app,
            group_id,
            msg_id,
            GroupReplyStatus::WaitingApproval,
            partial_opt,
            Some(None),
            Some(Some(approval)),
            true,
          )
          .await;
        Some(None)
      }
      crate::protocol_client::ProtocolOutcome::FallbackWebView(reason) => {
        crate::observability::log_event(
          "WARN",
          "group",
          &format!("member {} FallbackWebView: {reason}", member_key.provider_id.as_str()),
        );
        let submission_unconfirmed = {
          let locked = self.inner.lock().await;
          locked
            .store
            .group_chats
            .iter()
            .find(|group| group.id == group_id)
            .and_then(|group| group.messages.iter().find(|message| message.id == msg_id))
            .and_then(|message| message.task.as_ref())
            .map(|task| task.submission_unconfirmed)
            .unwrap_or(false)
        };
        if submission_unconfirmed || !reason.contains("CVM") {
          self
            .update_group_message_state(
              app,
              group_id,
              msg_id,
              GroupReplyStatus::Error,
              None,
              Some(Some(reason)),
              true,
            )
            .await;
          return Some(None);
        }
        self
          .update_group_message_state(
            app,
            group_id,
            msg_id,
            GroupReplyStatus::Queued,
            None,
            Some(None),
            false,
          )
          .await;
        None
      }
    }
  }

  #[cfg(desktop)]
  pub async fn run_protocol_smoke_test(&self, app: &AppHandle) {
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let targets = {
      let locked = self.inner.lock().await;
      locked
        .store
        .accounts
        .iter()
        .filter(|a| a.auth_state == AuthState::Authenticated && a.provider_id.is_muse())
        .filter_map(|acc| {
          resolve_provider(&acc.provider_id).map(|spec| {
            (acc.uuid.clone(), acc.alias.clone(), spec.info.entry_url)
          })
        })
        .collect::<Vec<_>>()
    };
    crate::log_sanitized!("[smoke] found {} authenticated Muse targets", targets.len());
    for (uuid, alias, entry_url) in targets {
      let Ok(url) = Url::parse(&entry_url) else { continue };
      #[cfg(not(target_os = "macos"))]
      let _ = &url;
      let cookie_header = {
        #[cfg(target_os = "macos")]
        {
          let Ok(u) = Uuid::parse_str(&uuid) else { continue };
          platform::read_macos_cookies_for_url(app, u, url)
            .await
            .map(|(h, _)| h)
            .unwrap_or_default()
        }
        #[cfg(not(target_os = "macos"))]
        {
          String::new()
        }
      };
      crate::log_sanitized!("[smoke] testing Muse '{}' cookie_len={}", alias, cookie_header.len());
      let auth = crate::protocol_muse::auth_check(&cookie_header).await;
      crate::log_sanitized!("[smoke] muse auth_check => {:?}", auth);
      let reply = crate::protocol_muse::send_and_stream_reply(
        &cookie_header,
        "请只回复两个字母：OK",
        &[],
        None,
      )
      .await;
      crate::log_sanitized!("[smoke] muse send_and_stream_reply => {:?}", reply);
    }
    crate::log_sanitized!("[smoke] done, exiting");
    app.exit(0);
  }

  #[allow(clippy::too_many_arguments)]
  pub(super) async fn run_group_member_turn(
    self: &Arc<Self>,
    app: &AppHandle,
    group_id: &str,
    member_key: &AccountKey,
    msg_id: &str,
    user_msg_id: &str,
    raw_user_content: &str,
    stage_instruction: Option<&str>,
    fallback_stage_instruction: Option<&str>,
    attachment: Option<&GroupAttachment>,
    hop_depth: u8,
  ) -> Option<String> {
    self
      .run_group_member_turn_inner(
        app,
        group_id,
        member_key,
        msg_id,
        user_msg_id,
        raw_user_content,
        stage_instruction,
        fallback_stage_instruction,
        attachment,
        hop_depth,
        true,
      )
      .await
  }

  #[allow(clippy::too_many_arguments)]
  pub(super) async fn run_group_member_turn_inner(
    self: &Arc<Self>,
    app: &AppHandle,
    group_id: &str,
    member_key: &AccountKey,
    msg_id: &str,
    user_msg_id: &str,
    raw_user_content: &str,
    stage_instruction: Option<&str>,
    fallback_stage_instruction: Option<&str>,
    attachment: Option<&GroupAttachment>,
    hop_depth: u8,
    allow_read_followup: bool,
  ) -> Option<String> {
    {
      let mut locked = self.inner.lock().await;
      let message = locked.store.group_chats.iter_mut().find(|group| group.id == group_id)?
        .messages.iter_mut().find(|message| message.id == msg_id)?;
      if message.status == GroupReplyStatus::Error
        && message.error.as_deref() == Some("已手动停止接力")
      {
        return None;
      }
      if message.task.is_none() {
        let mut task = GroupReplyTask::new(user_msg_id, raw_user_content, GroupTaskKind::Reply);
        task.instruction = stage_instruction.map(str::to_owned);
        task.fallback_instruction = fallback_stage_instruction.map(str::to_owned);
        task.attachment = attachment.cloned();
        message.task = Some(Box::new(task));
      }
    }

    let member_guard = {
      let member_lock = {
        let mut locked = self.inner.lock().await;
        Arc::clone(locked.group_member_locks.entry(base_account_key(member_key)).or_default())
      };
      let guard = member_lock.lock_owned().await;
      let stopped_while_waiting = {
        let locked = self.inner.lock().await;
        let stopped = locked
          .store
          .group_chats
          .iter()
          .find(|group| group.id == group_id)
          .and_then(|group| group.messages.iter().find(|message| message.id == msg_id))
          .is_none_or(|message| {
            message.status == GroupReplyStatus::Error
              && message.error.as_deref() == Some("已手动停止接力")
          });
        stopped
      };
      if stopped_while_waiting {
        return None;
      }
      guard
    };
    let reply_opt = {
        let mut proto_done: Option<Option<String>> = None;
        if member_key.provider_id.is_muse() {
          proto_done = Box::pin(self.try_protocol_member_turn(
            app,
            group_id,
            member_key,
            msg_id,
            user_msg_id,
            raw_user_content,
            stage_instruction,
            fallback_stage_instruction,
            attachment,
            hop_depth,
          ))
          .await;
        }
        if let Some(res) = proto_done {
          res
        } else {
          #[cfg(desktop)]
          {
            {
              let mut locked = self.inner.lock().await;
              *locked
                .in_flight_group_members
                .entry(member_key.clone())
                .or_insert(0) += 1;
              Self::apply_desktop_layout_locked(app, &locked);
            }
            let reply = if let Ok(_permit) = Arc::clone(&self.group_worker_semaphore).acquire_owned().await {
              self
                .execute_webview_member_turn(
                  app,
                  group_id,
                  member_key,
                  msg_id,
                  user_msg_id,
                  raw_user_content,
                  stage_instruction,
                  fallback_stage_instruction,
                  attachment,
                  hop_depth,
                )
                .await
            } else {
              None
            };

            {
              let mut locked = self.inner.lock().await;
              if let Some(cnt) = locked.in_flight_group_members.get_mut(member_key) {
                *cnt = cnt.saturating_sub(1);
                if *cnt == 0 {
                  locked.in_flight_group_members.remove(member_key);
                }
              }
              if let Some(entry) = locked.warm_pool.get_mut(member_key) {
                entry.last_used_ms = now_ms();
              }
              Self::apply_desktop_layout_locked(app, &locked);
            }
            reply
          }
          #[cfg(not(desktop))]
          {
            let _ = (fallback_stage_instruction, attachment);
            self
              .update_group_message_state(
                app,
                group_id,
                msg_id,
                GroupReplyStatus::Error,
                None,
                Some(Some("群聊网页发送仅支持桌面端".to_string())),
                true,
              )
              .await;
            None
          }
        }
    };
    drop(member_guard);

    if let Some(ref reply_text) = reply_opt {
      if let Some(followup_prompt) = self
        .process_ai_note_actions_for_group(
          app,
          group_id,
          msg_id,
          reply_text,
          raw_user_content,
          allow_read_followup,
        )
        .await
      {
        if allow_read_followup {
          if let Some(followup_msg_id) = self
            .append_group_note_followup_message(app, group_id, msg_id, member_key, hop_depth)
            .await
          {
            let followup_res = Box::pin(self.run_group_member_turn_inner(
              app,
              group_id,
              member_key,
              &followup_msg_id,
              user_msg_id,
              raw_user_content,
              Some(followup_prompt.as_str()),
              None,
              None,
              hop_depth,
              false,
            ))
            .await;
            if followup_res.is_some() {
              return followup_res;
            }
          }
        }
      }
    }

    reply_opt
  }


  #[cfg(desktop)]
  pub(super) async fn wake_and_settle_group_webview(wv: &tauri::Webview) {
    let wake_js = r#"(() => {
      try {
        window.dispatchEvent(new Event('focus'));
        document.dispatchEvent(new Event('visibilitychange'));
        window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true }));
        const txt = (document.body && document.body.innerText) || '';
        const connecting = /(?:正在连接|连接中|正在预热|预热中|正在启动|初始化中|Connecting|Reconnecting|Warming up|Starting|离线|重连中)/i.test(txt.slice(0, 900));
        return JSON.stringify({ connecting });
      } catch (_) {
        return JSON.stringify({ connecting: false });
      }
    })()"#;
    let first = Self::eval_json_callback(wv, wake_js).await;
    tokio::time::sleep(std::time::Duration::from_millis(380)).await;
    if first
      .and_then(|v| v.get("connecting").and_then(|b| b.as_bool()))
      .unwrap_or(false)
    {
      for _ in 0..18 {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let still = Self::eval_json_callback(wv, wake_js)
          .await
          .and_then(|v| v.get("connecting").and_then(|b| b.as_bool()))
          .unwrap_or(false);
        if !still {
          break;
        }
      }
    }
  }

  #[cfg(desktop)]
  pub(super) async fn discard_hung_group_webview(&self, app: &AppHandle, group_id: &str, key: &AccountKey) {
    let mut locked = self.inner.lock().await;
    locked
      .group_context_synced
      .remove(&(group_id.to_string(), key.clone()));
    if locked.active_slot.as_ref().map(|s| &s.account_key) != Some(key) {
      if let Some(entry) = locked.warm_pool.remove(key) {
        Self::close_warm_entry(app, entry);
      }
    }
  }

  #[cfg(desktop)]
  pub(super) async fn try_attach_binary_files_in_webview(
    wv: &tauri::Webview,
    adapter: &SiteAdapterConfig,
    uploads: &[crate::protocol_client::DirectUploadAttachment],
  ) -> bool {
    if uploads.is_empty() {
      return true;
    }
    use base64::Engine as _;
    let mut ready_uploads: Vec<crate::protocol_client::DirectUploadAttachment> = Vec::new();
    let pending_to_load: Vec<crate::protocol_client::DirectUploadAttachment> = uploads.to_vec();
    let loaded = tokio::task::spawn_blocking(move || {
      const MAX_WEBVIEW_TOTAL_BYTES: usize = 64 * 1024 * 1024;
      let mut out = Vec::new();
      let mut total_bytes: usize = 0;
      for att in pending_to_load {
        if !att.data_base64.trim().is_empty() {
          let approx = (att.data_base64.len() / 4) * 3;
          if att.data_base64.len() <= 70_000_000
            && total_bytes.saturating_add(approx) <= MAX_WEBVIEW_TOTAL_BYTES
          {
            total_bytes = total_bytes.saturating_add(approx);
            out.push(att);
          }
          continue;
        }
        if let Some(lp) = att.local_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
          if let Ok(meta) = std::fs::metadata(lp) {
            let len = meta.len() as usize;
            if meta.is_file()
              && meta.len() <= 50 * 1024 * 1024
              && total_bytes.saturating_add(len) <= MAX_WEBVIEW_TOTAL_BYTES
            {
              if let Ok(bytes) = std::fs::read(lp) {
                let mut cloned = att.clone();
                cloned.data_base64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                cloned.size = bytes.len();
                total_bytes = total_bytes.saturating_add(bytes.len());
                out.push(cloned);
              }
            }
          }
        }
      }
      out
    })
    .await
    .unwrap_or_default();
    ready_uploads.extend(loaded);
    if ready_uploads.is_empty() {
      return false;
    }

    let total_b64: usize = ready_uploads.iter().map(|u| u.data_base64.len()).sum();
    if ready_uploads.len() > 1 && total_b64 <= 36_000_000 {
      let batch_js = build_group_attach_binary_files_js(adapter, &ready_uploads);
      let dispatched = Self::eval_json_callback(wv, &batch_js)
        .await
        .and_then(|v| v.get("dispatched").and_then(|b| b.as_bool()))
        .unwrap_or(false);
      if dispatched {
        let last_name = ready_uploads
          .last()
          .map(|u| u.name.as_str())
          .unwrap_or("");
        let check_js = build_group_check_attached_js(adapter, last_name);
        let mut ready = false;
        for _ in 0..12 {
          tokio::time::sleep(std::time::Duration::from_millis(450)).await;
          if Self::eval_json_callback(wv, &check_js)
            .await
            .and_then(|v| v.get("ready").and_then(|b| b.as_bool()))
            .unwrap_or(false)
          {
            ready = true;
            break;
          }
        }
        return ready;
      }
    }

    let mut any_ok = false;
    for att in &ready_uploads {
      let attach_js = build_group_attach_binary_file_js(adapter, att);
      let dispatched = Self::eval_json_callback(wv, &attach_js)
        .await
        .and_then(|v| v.get("dispatched").and_then(|b| b.as_bool()))
        .unwrap_or(false);
      if dispatched {
        any_ok = true;
        let check_js = build_group_check_attached_js(adapter, &att.name);
        for _ in 0..8 {
          tokio::time::sleep(std::time::Duration::from_millis(450)).await;
          if Self::eval_json_callback(wv, &check_js)
            .await
            .and_then(|v| v.get("ready").and_then(|b| b.as_bool()))
            .unwrap_or(false)
          {
            break;
          }
        }
      }
    }
    any_ok
  }

  #[cfg(desktop)]
  pub(super) async fn try_attach_file_in_webview(
    wv: &tauri::Webview,
    adapter: &SiteAdapterConfig,
    attachment: &GroupAttachment,
  ) -> bool {
    let attach_js = build_group_attach_file_js(adapter, attachment);
    let dispatched = Self::eval_json_callback(wv, &attach_js)
      .await
      .and_then(|v| v.get("dispatched").and_then(|b| b.as_bool()))
      .unwrap_or(false);
    if !dispatched {
      return false;
    }
    let check_js = build_group_check_attached_js(adapter, &attachment.filename);
    for _ in 0..6 {
      tokio::time::sleep(std::time::Duration::from_millis(400)).await;
      if Self::eval_json_callback(wv, &check_js)
        .await
        .and_then(|v| v.get("ready").and_then(|b| b.as_bool()))
        .unwrap_or(false)
      {
        return true;
      }
    }
    false
  }


  #[cfg(desktop)]
  #[allow(clippy::too_many_arguments)]
  pub(super) async fn execute_webview_member_turn(
    self: &Arc<Self>,
    app: &AppHandle,
    group_id: &str,
    member_key: &AccountKey,
    msg_id: &str,
    user_msg_id: &str,
    raw_user_content: &str,
    stage_instruction: Option<&str>,
    fallback_stage_instruction: Option<&str>,
    attachment: Option<&GroupAttachment>,
    hop_depth: u8,
  ) -> Option<String> {
    if !self
      .update_group_message_state(
        app,
        group_id,
        msg_id,
        GroupReplyStatus::Sending,
        None,
        Some(None),
        false,
      )
      .await
    {
      return None;
    }

    let (wv, view_instance_id) =
      match self.ensure_group_member_webview_ready(app, member_key).await {
        Ok(pair) => pair,
        Err(err) => {
          self
            .update_group_message_state(
              app,
              group_id,
              msg_id,
              GroupReplyStatus::Error,
              Some(String::new()),
              Some(Some(err)),
              true,
            )
            .await;
          return None;
        }
      };

    self
      .prepare_group_member_thread(group_id, member_key, &wv)
      .await;

    {
      Self::wake_and_settle_group_webview(&wv).await;

      let Some((_, _, prompt_text, mut fingerprint, mut context_ids)) = self
        .build_turn_prompt_for_member(
          group_id,
          member_key,
          view_instance_id,
          msg_id,
          user_msg_id,
          raw_user_content,
          stage_instruction,
          hop_depth,
        )
        .await
      else {
        return None;
      };

      let (adapter, pre_send_norm) = {
        let url_opt = wv.url().ok();
        let host = url_opt
          .as_ref()
          .and_then(|u| u.host_str())
          .unwrap_or("")
          .to_string();
        let pre = url_opt.as_ref().map(Self::normalize_url_for_thread);
        (site_adapters::resolve_adapter_for_host(&host), pre)
      };

      let mut effective_prompt_text = prompt_text;
      let turn_uploads: Vec<crate::protocol_client::DirectUploadAttachment> = self
        .load_turn_attachments_for_msg(group_id, msg_id, user_msg_id, hop_depth, true)
        .await
        .into_iter()
        .map(|(att, _)| att)
        .collect();
      if let Some(att) = attachment {
        let had_combined = !turn_uploads.is_empty();
        let attached_ok = if had_combined {
          use base64::Engine as _;
          let mut combined = Vec::with_capacity(turn_uploads.len() + 1);
          combined.push(crate::protocol_client::DirectUploadAttachment {
            name: att.filename.clone(),
            mime_type: "text/markdown".to_string(),
            size: att.content.len(),
            data_base64: base64::engine::general_purpose::STANDARD.encode(att.content.as_bytes()),
            local_path: None,
            extracted_text: None,
          });
          combined.extend(turn_uploads.iter().cloned());
          Self::try_attach_binary_files_in_webview(&wv, &adapter, &combined).await
        } else {
          Self::try_attach_file_in_webview(&wv, &adapter, att).await
        };
        if !attached_ok {
          if let Some(fb_stage) = fallback_stage_instruction {
            if let Some((_, _, fb_prompt, fb_fingerprint, fb_context_ids)) = self
              .build_turn_prompt_for_member(
                group_id,
                member_key,
                view_instance_id,
                msg_id,
                user_msg_id,
                raw_user_content,
                Some(fb_stage),
                hop_depth,
              )
              .await
            {
              effective_prompt_text = fb_prompt;
              fingerprint = fb_fingerprint;
              context_ids = fb_context_ids;
            }
          }
          if !had_combined && !turn_uploads.is_empty() {
            let _ = Self::try_attach_binary_files_in_webview(&wv, &adapter, &turn_uploads).await;
          }
        }
      } else if !turn_uploads.is_empty() {
        let _ = Self::try_attach_binary_files_in_webview(&wv, &adapter, &turn_uploads).await;
      }

      if let Err(error) = self
        .store_group_submission(group_id, msg_id, true, Some(&effective_prompt_text))
        .await
      {
        self.update_group_message_state(
          app, group_id, msg_id, GroupReplyStatus::Error, None, Some(Some(error)), true,
        ).await;
        return None;
      }
      let send_js = build_group_send_js(&adapter, msg_id, &effective_prompt_text);
      let mut send_res_opt = None;
      for attempt in 0..24 {
        let Some(send_res) = Self::eval_json_callback(&wv, &send_js).await else {
          break;
        };
        let ok = send_res.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
        let status_str = send_res.get("status").and_then(|v| v.as_str()).unwrap_or("error");
        if ok || status_str != "no_composer" || attempt == 23 {
          send_res_opt = Some(send_res);
          break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
      }
      {
        let should_refocus_manager = {
          let locked = self.inner.lock().await;
          locked.active_slot.is_none() && self.main_window_focused.load(Ordering::Relaxed)
        };
        if should_refocus_manager {
          if let Some(mgr_wv) = app.get_webview("manager") {
            #[cfg(windows)]
            platform::focus_desktop_webview(&mgr_wv);
            #[cfg(not(windows))]
            let _ = mgr_wv.set_focus();
          }
        }
      }
      if let Some(send_res) = send_res_opt.filter(|result| result.get("ok").and_then(|v| v.as_bool()) != Some(true)) {
        let status_str = send_res.get("status").and_then(|v| v.as_str()).unwrap_or("error");
        if matches!(status_str, "no_composer" | "logged_out" | "needs_auth" | "page_error") {
          let _ = self.store_group_submission(group_id, msg_id, false, None).await;
        }
        let err_msg = send_res
          .get("error")
          .and_then(|v| v.as_str())
          .filter(|error| !error.trim().is_empty())
          .unwrap_or("向该账号发送消息失败")
          .to_string();
        let final_status = if status_str == "logged_out" || status_str == "needs_auth" {
          self
            .apply_logged_out_state(app, member_key.clone(), view_instance_id)
            .await;
          GroupReplyStatus::NeedsAuth
        } else if status_str == "page_error" {
          self
            .apply_page_error_state(app, member_key.clone(), view_instance_id, err_msg.clone())
            .await;
          GroupReplyStatus::Error
        } else {
          GroupReplyStatus::Error
        };
        self
          .update_group_message_state(
            app,
            group_id,
            msg_id,
            final_status,
            Some(String::new()),
            Some(Some(err_msg)),
            true,
          )
          .await;
        return None;
      }

      if !self
        .update_group_message_state(
          app,
          group_id,
          msg_id,
          GroupReplyStatus::Streaming,
          Some(String::new()),
          Some(None),
          false,
        )
        .await
      {
        return None;
      }

      let poll_js = build_group_poll_js(&adapter, msg_id);
      let mut last_pushed_text = String::new();
      let mut last_pushed_is_transient = false;
      let mut poll_eval_misses = 0usize;
      let mut delivered_context = Some(context_ids);
      for _ in 0..420 {
        tokio::time::sleep(std::time::Duration::from_millis(450)).await;
        let res = match Self::eval_json_callback(&wv, &poll_js).await {
          Some(v) => {
            poll_eval_misses = 0;
            v
          }
          None => {
            poll_eval_misses += 1;
            if app.get_webview(wv.label()).is_some() && poll_eval_misses < 6 {
              continue;
            }
            self.discard_hung_group_webview(app, group_id, member_key).await;
            self
              .update_group_message_state(
                app,
                group_id,
                msg_id,
                GroupReplyStatus::Error,
                Some(if last_pushed_is_transient {
                  String::new()
                } else {
                  last_pushed_text
                }),
                Some(Some("页面视图已关闭或刷新，连接中断".to_string())),
                true,
              )
              .await;
            return None;
          }
        };

        let state = res.get("state").and_then(|v| v.as_str()).unwrap_or("streaming");
        let is_transient = res.get("transient").and_then(|v| v.as_bool()).unwrap_or(false);
        let raw_text = res
          .get("text")
          .and_then(|v| v.as_str())
          .unwrap_or("")
          .trim()
          .to_string();
        let text = if is_transient {
          raw_text
        } else {
          Self::clean_extracted_reply_text(&raw_text)
        };
        let err_opt = res
          .get("error")
          .and_then(|v| v.as_str())
          .map(|s| s.trim().to_string())
          .filter(|s| !s.is_empty());
        if state == "done" || (!is_transient && !text.is_empty() && state == "streaming") {
          if let Some(context_ids) = delivered_context.take() {
            self
              .record_group_context_delivery(group_id, member_key, msg_id, view_instance_id, fingerprint, context_ids)
              .await;
          }
        }

        match state {
          "stalled_retry" => {
            self
              .update_group_message_state(
                app,
                group_id,
                msg_id,
                GroupReplyStatus::Error,
                Some(String::new()),
                Some(Some("发送后页面仍在发送中未发出，请切换至该账号页面检查网络后重试".to_string())),
                true,
              )
              .await;
            return None;
          }
          "done" => {
            let mut final_text = if !text.is_empty() {
              text
            } else if !last_pushed_is_transient {
              last_pushed_text
            } else {
              String::new()
            };
            let collected_media: Vec<GroupMediaAttachment> = res
              .get("media")
              .and_then(|v| v.as_array())
              .map(|arr| {
                arr
                  .iter()
                  .filter_map(|item| {
                    let url = item.get("url")?.as_str()?.trim();
                    if url.is_empty() {
                      return None;
                    }
                    let mime_type = item
                      .get("mimeType")
                      .and_then(|v| v.as_str())
                      .map(ToString::to_string);
                    let name = item
                      .get("name")
                      .and_then(|v| v.as_str())
                      .map(ToString::to_string);
                    let raw_kind = item
                      .get("kind")
                      .and_then(|v| v.as_str())
                      .unwrap_or("file");
                    let kind = crate::protocol_client::classify_media_kind(
                      url,
                      mime_type.as_deref(),
                      name.as_deref(),
                    );
                    let final_kind = if raw_kind != "file" { raw_kind } else { kind };
                    Some(GroupMediaAttachment {
                      kind: final_kind.to_string(),
                      url: url.to_string(),
                      mime_type,
                      name,
                      local_path: None,
                      text_preview: None,
                      size_bytes: None,
                      sync_blob_sha256: None,
                    })
                  })
                  .collect()
              })
              .unwrap_or_default();
            let base_key = base_account_key(member_key);
            let cookie_header = self
              .read_protocol_cookie_header_for_key(app, &base_key)
              .await
              .unwrap_or_default();
            let (clean_text, cached_media) = self
              .process_reply_text_and_media(
                final_text,
                collected_media,
                &base_key.provider_id,
                &cookie_header,
              )
              .await;
            if !cached_media.is_empty() {
              self
                .update_group_message_media(app, group_id, msg_id, cached_media)
                .await;
            }
            let updated_done = self
              .update_group_message_state(
                app,
                group_id,
                msg_id,
                GroupReplyStatus::Done,
                Some(clean_text.clone()),
                Some(None),
                true,
              )
              .await;
            if !updated_done {
              return None;
            }
            let final_text = clean_text;
            self
              .persist_group_thread_binding(
                app,
                group_id,
                member_key,
                pre_send_norm.as_deref(),
                &wv,
                &adapter,
              )
              .await;
            return Some(final_text);
          }
          "waiting_approval" => {
            let ap_val = res.get("approval").cloned().unwrap_or(serde_json::Value::Null);
            let kind = ap_val
              .get("kind")
              .and_then(|v| v.as_str())
              .unwrap_or("webview_click")
              .to_string();
            let input_mode = ap_val
              .get("inputMode")
              .and_then(|v| v.as_str())
              .map(ToString::to_string);
            let input_placeholder = ap_val
              .get("inputPlaceholder")
              .and_then(|v| v.as_str())
              .map(ToString::to_string);
            let summary = ap_val
              .get("summary")
              .and_then(|v| v.as_str())
              .map(|s| s.trim().to_string())
              .filter(|s| !s.is_empty())
              .unwrap_or_else(|| "页面需要授权或输入确认信息以继续".to_string());
            let mut options: Vec<DirectApprovalOption> = ap_val
              .get("options")
              .and_then(|v| v.as_array())
              .map(|arr| {
                arr
                  .iter()
                  .filter_map(|o| {
                    Some(DirectApprovalOption {
                      label: o.get("label")?.as_str()?.to_string(),
                      decision: o.get("decision")?.as_str()?.to_string(),
                      destructive: o.get("destructive").and_then(|v| v.as_bool()).unwrap_or(false),
                    })
                  })
                  .collect()
              })
              .unwrap_or_default();
            if options.is_empty() {
              options.push(DirectApprovalOption {
                label: "继续".to_string(),
                decision: "click:allow".to_string(),
                destructive: false,
              });
            }
            let partial_opt = if !text.is_empty() {
              Some(text.clone())
            } else if !last_pushed_is_transient && !last_pushed_text.is_empty() {
              Some(last_pushed_text.clone())
            } else {
              None
            };
            let req = DirectApprovalRequest {
              provider: kind.clone(),
              approval_id: msg_id.to_string(),
              conversation_id: None,
              dispatch_id: None,
              display_hint: None,
              message_revision: None,
              allow_always_scope: None,
              input_mode,
              input_placeholder,
              summary,
              options,
            };
            let (tx, rx) = tokio::sync::oneshot::channel::<(String, Option<String>)>();
            if let Ok(mut map) = self.group_webview_interactions.lock() {
              map.insert(msg_id.to_string(), tx);
            }
            let updated_wait = self
              .update_group_message_approval_state(
                app,
                group_id,
                msg_id,
                GroupReplyStatus::WaitingApproval,
                partial_opt,
                Some(None),
                Some(Some(req)),
                true,
              )
              .await;
            if !updated_wait {
              if let Ok(mut map) = self.group_webview_interactions.lock() {
                map.remove(msg_id);
              }
              return None;
            }
            let wait_res = tokio::time::timeout(std::time::Duration::from_secs(600), rx).await;
            if let Ok(mut map) = self.group_webview_interactions.lock() {
              map.remove(msg_id);
            }
            match wait_res {
              Ok(Ok((decision, input_text))) => {
                if kind == "webview_input" && decision == "deny" {
                  self
                    .update_group_message_state(
                      app,
                      group_id,
                      msg_id,
                      GroupReplyStatus::Error,
                      None,
                      Some(Some("已取消交互输入".to_string())),
                      true,
                    )
                    .await;
                  return None;
                }
                let act_js = build_webview_interaction_js(&kind, &decision, input_text.as_deref());
                let _ = Self::eval_json_callback(&wv, &act_js).await;
                self
                  .update_group_message_state(
                    app,
                    group_id,
                    msg_id,
                    GroupReplyStatus::Streaming,
                    None,
                    Some(None),
                    false,
                  )
                  .await;
                tokio::time::sleep(std::time::Duration::from_millis(700)).await;
                continue;
              }
              _ => {
                self
                  .update_group_message_state(
                    app,
                    group_id,
                    msg_id,
                    GroupReplyStatus::Error,
                    None,
                    Some(Some("等待交互确认超时，请重试或前往网页端处理".to_string())),
                    true,
                  )
                  .await;
                return None;
              }
            }
          }
          "needs_auth" => {
            let final_text = if !text.is_empty() {
              text
            } else if !last_pushed_is_transient {
              last_pushed_text
            } else {
              String::new()
            };
            self
              .update_group_message_state(
                app,
                group_id,
                msg_id,
                GroupReplyStatus::NeedsAuth,
                Some(final_text),
                Some(Some(
                  err_opt.unwrap_or_else(|| "检测到授权确认弹窗，请前往该账号页面点击允许".to_string()),
                )),
                true,
              )
              .await;
            return None;
          }
          "error" => {
            let final_text = if !text.is_empty() {
              text
            } else if !last_pushed_is_transient {
              last_pushed_text
            } else {
              String::new()
            };
            self
              .update_group_message_state(
                app,
                group_id,
                msg_id,
                GroupReplyStatus::Error,
                Some(final_text),
                Some(Some(err_opt.unwrap_or_else(|| "生成回复失败".to_string()))),
                true,
              )
              .await;
            return None;
          }
          _ => {
            if !is_transient && !text.is_empty() && text != last_pushed_text {
              last_pushed_text = text.clone();
              last_pushed_is_transient = false;
              if !self
                .update_group_message_state(
                  app,
                  group_id,
                  msg_id,
                  GroupReplyStatus::Streaming,
                  Some(text),
                  None,
                  false,
                )
                .await
              {
                return None;
              }
            }
          }
        }
      }

      if !last_pushed_text.is_empty() && !last_pushed_is_transient {
        self
          .update_group_message_state(
            app,
            group_id,
            msg_id,
            GroupReplyStatus::Error,
            Some(last_pushed_text),
            Some(Some("回复尚未完成，请同步原请求".to_string())),
            true,
          )
          .await;
        return None;
      }
    }

    self
      .update_group_message_state(
        app,
        group_id,
        msg_id,
        GroupReplyStatus::Error,
        Some(String::new()),
        Some(Some("等待回复超时，请切换至该账号页面查看详情".to_string())),
        true,
      )
      .await;
    None
  }

  #[cfg_attr(not(desktop), allow(dead_code))]
  pub(super) fn select_a2a_relay_targets(
    reply_text: &str,
    speaker: &AccountKey,
    eligible_members: &[(AccountKey, String)],
    visited: &[AccountKey],
    max_per_hop: usize,
    allow_return: bool,
    max_revisits: u8,
  ) -> Vec<AccountKey> {
    let (mention_all, mentioned) = Self::parse_at_mentions(reply_text, eligible_members);
    let candidates: Vec<AccountKey> = if mention_all {
      eligible_members.iter().map(|(k, _)| k.clone()).collect()
    } else {
      mentioned
    };
    let revisit_cap = max_revisits.clamp(1, 10) as usize;
    candidates
      .into_iter()
      .filter(|k| {
        if k == speaker {
          return false;
        }
        if allow_return {
          visited.iter().filter(|v| *v == k).count() < revisit_cap
        } else {
          !visited.contains(k)
        }
      })
      .take(max_per_hop)
      .collect()
  }

  pub(super) fn resolve_template_step_on_explicit_handoff(
    steps: &[GroupRelayTemplateStep],
    cur_step_idx: u8,
    target: &AccountKey,
  ) -> Option<usize> {
    if steps.is_empty() {
      return None;
    }
    let cur_idx = cur_step_idx as usize;
    if steps.get(cur_idx + 1).is_some_and(|step| &step.member == target) {
      return Some(cur_idx + 1);
    }
    let rewind_end = cur_idx.min(steps.len() - 1);
    if let Some(prev_idx) = (0..=rewind_end).rev().find(|&idx| &steps[idx].member == target) {
      return Some(prev_idx);
    }
    ((cur_idx + 2)..steps.len()).find(|&idx| &steps[idx].member == target)
  }

  fn build_template_step_context(
    tpl: &GroupRelayTemplate,
    step_idx: usize,
    is_return: bool,
  ) -> (u8, String, String) {
    let step = &tpl.steps[step_idx];
    let total = tpl.steps.len();
    let step_no = step_idx + 1;
    let mut parts = Vec::new();
    let stage_label = if is_return {
      parts.push(format!(
        "【退回重做】按接力模板「{}」第 {}/{} 步处理",
        tpl.name, step_no, total
      ));
      format!("退回·{} {}/{}", tpl.name, step_no, total)
    } else {
      parts.push(format!(
        "按接力模板「{}」第 {}/{} 步执行",
        tpl.name, step_no, total
      ));
      format!("模板·{} {}/{}", tpl.name, step_no, total)
    };
    if !step.stage_prompt.trim().is_empty() {
      parts.push(format!("要求：{}", step.stage_prompt.trim()));
    }
    if !step.expected_deliverable.trim().is_empty() {
      parts.push(format!("期望交付物：{}", step.expected_deliverable.trim()));
    }
    if is_return {
      parts.push("完成后请 @ 下一步成员，或直接回复以按模板继续接力。".to_string());
    }
    (step_idx as u8, stage_label, parts.join("\n"))
  }

  pub(super) fn build_a2a_relay_prompt(
    speaker_alias: &str,
    reply_text: &str,
    media_count: usize,
  ) -> String {
    let snippet: String = reply_text.trim().chars().take(2000).collect();
    let body = if snippet.is_empty() && media_count > 0 {
      "（上一跳仅产出媒体，无正文说明）".to_string()
    } else if snippet.is_empty() {
      "（上一跳无正文说明）".to_string()
    } else {
      snippet
    };
    let mut prompt = format!("请接力回应上一跳「{speaker_alias}」的协作结果：\n{body}");
    if media_count > 0 {
      prompt.push_str(&format!("\n\n[上一跳附带 {media_count} 个媒体]"));
    }
    prompt
  }

  pub async fn stop_group_relay(
    &self,
    app: &AppHandle,
    group_id: String,
  ) -> Result<ManagerSnapshot, String> {
    self.bump_group_stop_version(&group_id);
    let (snap, stopped_msg_ids) = {
      let mut locked = self.inner.lock().await;
      let g_idx = locked
        .store
        .group_chats
        .iter()
        .position(|g| g.id == group_id)
        .ok_or_else(|| "未找到对应的群聊".to_string())?;
      let prev_messages = locked.store.group_chats[g_idx].messages.clone();
      let ts = now_ms();
      let mut stopped_msg_ids: Vec<String> = Vec::new();
      for msg in &mut locked.store.group_chats[g_idx].messages {
        if msg.role == "assistant"
          && matches!(
            msg.status,
            GroupReplyStatus::Queued
              | GroupReplyStatus::Sending
              | GroupReplyStatus::Streaming
              | GroupReplyStatus::WaitingApproval
          )
        {
          stopped_msg_ids.push(msg.id.clone());
          msg.status = GroupReplyStatus::Error;
          msg.error = Some("已手动停止接力".to_string());
          msg.pending_approval = None;
        }
      }
      if let Err(err) = locked.persist() {
        locked.store.group_chats[g_idx].messages = prev_messages;
        return Err(err);
      }
      (Self::snapshot_from_locked(&locked), stopped_msg_ids)
    };
    if let Ok(mut map) = self.group_webview_interactions.lock() {
      for mid in &stopped_msg_ids {
        if let Some(tx) = map.remove(mid) {
          let _ = tx.send(("deny".to_string(), None));
        }
      }
    }
    self.cancel_group_muse_watchers_for_group(&group_id);
    self.emit_snapshot(app, &snap);
    Ok(snap)
  }

  pub(super) fn is_low_entropy_ack_reply(
    reply_text: &str,
    media_count: usize,
    members: &[(AccountKey, String)],
  ) -> bool {
    if media_count > 0 {
      return false;
    }
    let trimmed = reply_text.trim();
    if trimmed.contains("http://") || trimmed.contains("https://") || trimmed.contains("```") {
      return false;
    }
    if trimmed.lines().filter(|l| !l.trim().is_empty()).count() > 2 {
      return false;
    }
    let stripped = Self::strip_routing_mentions(trimmed, members);
    let body = stripped
      .replace("请回复@我", "")
      .replace("请回复 @我", "")
      .replace("请@我", "")
      .trim_matches(|c: char| c.is_whitespace() || matches!(c, '。' | '.' | '，' | ',' | '！' | '!' | '：' | ':'))
      .trim()
      .to_string();
    if body.chars().count() > 60 {
      return false;
    }
    if body.is_empty() {
      return true;
    }
    let low = body.to_ascii_lowercase();
    let has_ack = [
      "收到", "已收到", "好的", "明白", "了解", "记下了", "知道了", "没问题",
      "待复检", "待帧检", "等结果", "等复检", "不重复生成",
      "ok", "noted", "roger", "ack", "got it", "received", "confirmed",
    ]
    .iter()
    .any(|kw| low.contains(kw));
    if !has_ack {
      return false;
    }
    let has_work_action = [
      "已完成", "已生成", "已修复", "已修改", "重做", "修改", "退回",
      "不对", "有误", "错误", "重新", "改成", "调整", "新增", "补充",
      "问题", "缺陷", "建议", "通过", "不合格",
    ]
    .iter()
    .any(|kw| low.contains(kw));
    !has_work_action
  }

  pub(super) fn should_circuit_break_a2a_pingpong(
    chain_done_msgs: &[(&AccountKey, &str, usize)],
    current_speaker: &AccountKey,
    current_reply: &str,
    current_media_count: usize,
    next_target: &AccountKey,
    members: &[(AccountKey, String)],
  ) -> Option<String> {
    if Self::is_low_entropy_ack_reply(current_reply, current_media_count, members)
      && chain_done_msgs.last().is_some_and(|(sender, _, _)| *sender == next_target)
    {
      return Some("已拦截空转：双方仅确认收到，自动结束接力".to_string());
    }
    if current_media_count == 0
      && Self::strip_routing_mentions(current_reply, members).chars().count() <= 80
      && chain_done_msgs.len() >= 2
    {
      let prev1 = chain_done_msgs[chain_done_msgs.len() - 1];
      let prev2 = chain_done_msgs[chain_done_msgs.len() - 2];
      if prev1.0 == next_target
        && prev2.0 == current_speaker
        && prev1.2 == 0
        && prev2.2 == 0
        && Self::strip_routing_mentions(prev1.1, members).chars().count() <= 80
        && Self::strip_routing_mentions(prev2.1, members).chars().count() <= 80
      {
        return Some("已拦截空转：同对成员连续短回复往返，自动结束接力".to_string());
      }
    }
    None
  }

  pub(super) fn is_group_review_stage(stage_label: Option<&str>) -> bool {
    matches!(stage_label, Some("方案初稿" | "交叉评审" | "综合定稿"))
  }

  pub(super) fn build_group_review_stage(
    member_key: &AccountKey,
    stage_label: Option<&str>,
    completed: &[(String, String)],
  ) -> (String, Option<String>, Option<GroupAttachment>) {
    let _ = member_key;
    let plain_style = false;
    if completed.is_empty() {
      let instruction = if plain_style {
        "请针对「当前问题」给出清晰完整的初始方案与关键依据，请直接在回复正文完整输出内容，不要省略。"
      } else {
        "请针对「当前问题」给出清晰完整的初始方案与关键依据。"
      };
      return (instruction.to_string(), None, None);
    }

    let full_prev_summary = completed
      .iter()
      .enumerate()
      .map(|(index, (speaker, text))| {
        let clean_label = if plain_style {
          format!("草稿要点{}", index + 1)
        } else if speaker.contains('@') {
          format!("阶段{}初稿", index + 1)
        } else {
          format!("前稿（{speaker}）")
        };
        format!("### {clean_label}\n{}", text.trim())
      })
      .collect::<Vec<_>>()
      .join("\n\n");
    let is_final = stage_label == Some("综合定稿");
    let format_with_body = |body: &str| match (plain_style, is_final) {
      (true, true) => format!("请结合以下待完善方案与修改建议，为我整理输出最终可直接落地的完整结论，请直接在回复正文完整输出内容，不要省略：\n{body}"),
      (true, false) => format!("以下是一份待完善的方案要点，请直接为我指出其中的漏洞、边界风险与遗漏并给出具体修改建议，请直接在回复正文完整输出内容，不要省略：\n{body}"),
      (false, true) => format!("请结合以下初稿与审阅意见，整合输出最终可直接落地的完整结论：\n{body}"),
      (false, false) => format!("请检查以下初稿中的漏洞、边界风险与遗漏，并给出具体修正建议：\n{body}"),
    };

    let char_count = full_prev_summary.chars().count();
    if char_count <= REVIEW_INLINE_CHAR_LIMIT {
      return (format_with_body(&full_prev_summary), None, None);
    }

    let filename = format!("review-stage-{}.md", completed.len());
    let attachment_note = match (plain_style, is_final) {
      (true, true) => format!("请完整阅读我附带的 `{filename}` 文档（内含前期方案与修改建议），为我整理输出最终可直接落地的完整结论，请直接在回复正文完整输出内容，不要省略。"),
      (true, false) => format!("请完整阅读我附带的 `{filename}` 文档（内含待完善的方案要点），直接为我指出其中的漏洞、边界风险与遗漏并给出具体修改建议，请直接在回复正文完整输出内容，不要省略。"),
      (false, true) => format!("请完整阅读附件 `{filename}` 中的初稿与审阅意见，整合输出最终可直接落地的完整结论。"),
      (false, false) => format!("请完整阅读附件 `{filename}` 中的前期方案内容，检查其中的漏洞、边界风险与遗漏，并给出具体修正建议。"),
    };
    let mut fallback_body: String = full_prev_summary.chars().take(REVIEW_FALLBACK_CHAR_LIMIT).collect();
    if char_count > REVIEW_FALLBACK_CHAR_LIMIT {
      fallback_body.push_str("\n...(后续超长内容已略)");
    }
    (
      attachment_note,
      Some(format_with_body(&fallback_body)),
      Some(GroupAttachment {
        filename,
        mime_type: "text/markdown".to_string(),
        content: full_prev_summary,
      }),
    )
  }

  pub(super) async fn run_group_review_pipeline(
    self: Arc<Self>,
    app: AppHandle,
    group_id: String,
    user_msg_id: String,
    raw_user_content: String,
    jobs: Vec<(usize, AccountKey, String, Option<String>, Option<ProviderId>)>,
  ) {
    self
      .run_group_review_pipeline_from(
        app,
        group_id,
        user_msg_id,
        raw_user_content,
        Vec::new(),
        jobs,
      )
      .await;
  }

  pub(super) async fn run_group_review_pipeline_from(
    self: Arc<Self>,
    app: AppHandle,
    group_id: String,
    user_msg_id: String,
    raw_user_content: String,
    initial_completed: Vec<(String, String)>,
    jobs: Vec<(usize, AccountKey, String, Option<String>, Option<ProviderId>)>,
  ) {
    let stop_ver = self.group_stop_version(&group_id);
    let mut completed: Vec<(String, String)> = initial_completed;
    for (pos, (_, member_key, msg_id, stage_label, auto_ch)) in jobs.iter().enumerate() {
      if self.group_stop_version(&group_id) != stop_ver {
        break;
      }
      let (stage_inst, fallback_stage_inst, attachment) =
        Self::build_group_review_stage(member_key, stage_label.as_deref(), &completed);

      let reply_opt = self
        .run_group_member_turn_with_failover(
          &app,
          &group_id,
          member_key,
          msg_id,
          &user_msg_id,
          &raw_user_content,
          Some(&stage_inst),
          fallback_stage_inst.as_deref(),
          attachment.as_ref(),
          0,
          auto_ch.as_ref(),
        )
        .await;

      if let Some((actual_key, reply_text)) = reply_opt {
        let alias = {
          let locked = self.inner.lock().await;
          Self::resolve_member_alias_locked(&locked, &actual_key)
            .unwrap_or_else(|| actual_key.uuid.chars().take(6).collect())
        };
        completed.push((alias, reply_text));
      } else {
        let is_waiting_approval = {
          let locked = self.inner.lock().await;
          locked
            .store
            .group_chats
            .iter()
            .find(|g| g.id == group_id)
            .and_then(|g| g.messages.iter().find(|m| m.id == *msg_id))
            .is_some_and(|m| m.status == GroupReplyStatus::WaitingApproval)
        };
        if is_waiting_approval {
          break;
        }
        for (_, _, rem_msg_id, _, _) in &jobs[pos + 1..] {
          self
            .update_group_message_state(
              &app,
              &group_id,
              rem_msg_id,
              GroupReplyStatus::Error,
              None,
              Some(Some("前序评审阶段未完成，已中止后续流程".to_string())),
              true,
            )
            .await;
        }
        break;
      }
    }
  }

  #[allow(clippy::too_many_arguments)]
  pub(super) fn run_group_a2a_chain(
    self: Arc<Self>,
    app: AppHandle,
    group_id: String,
    member_key: AccountKey,
    msg_id: String,
    user_msg_id: String,
    raw_user_content: String,
    hop_depth: u8,
    recovered_reply: Option<String>,
  ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
    Box::pin(async move {
    let stop_ver = self.group_stop_version(&group_id);
    let (task_instruction, auto_ch) = {
      let locked = self.inner.lock().await;
      let msg = locked
        .store
        .group_chats
        .iter()
        .find(|g| g.id == group_id)
        .and_then(|g| g.messages.iter().find(|m| m.id == msg_id));
      let instr = msg
        .and_then(|m| m.task.as_ref())
        .and_then(|t| t.instruction.clone());
      let auto_ch = if hop_depth == 0 {
        msg
          .and_then(|m| m.auto_routed_channel.as_deref())
          .and_then(ProviderId::parse)
      } else {
        None
      };
      (instr, auto_ch)
    };
    let stage_hint = if let Some(instr) = task_instruction.filter(|s| !s.trim().is_empty()) {
      Some(instr)
    } else if hop_depth > 0 {
      Some(format!("A2A 接力第 {hop_depth} 跳"))
    } else {
      None
    };
    let (actual_key, reply_text) = if let Some(reply) = recovered_reply {
      (member_key, reply)
    } else {
      match self
        .run_group_member_turn_with_failover(
          &app, &group_id, &member_key, &msg_id, &user_msg_id, &raw_user_content,
          stage_hint.as_deref(), None, None, hop_depth, auto_ch.as_ref(),
        )
        .await
      {
        Some(reply) => reply,
        None => {
          if self.group_stop_version(&group_id) != stop_ver {
            return;
          }
          return;
        }
      }
    };

    if self.group_stop_version(&group_id) != stop_ver {
      return;
    }

    enum NextHopOutcome {
      Spawn {
        snap: ManagerSnapshot,
        spawned: Vec<(AccountKey, String, String, Option<u8>)>,
      },
      EmitOnly(ManagerSnapshot),
    }

    let outcome = {
      let mut locked = self.inner.lock().await;
      if self.group_stop_version(&group_id) != stop_ver {
        return;
      }
      let Some(g_idx) = locked
        .store
        .group_chats
        .iter()
        .position(|g| g.id == group_id)
      else {
        return;
      };

      let ts = now_ms();
      let Some((msg_media_count, msg_stage_label, msg_task_kind)) = locked.store.group_chats[g_idx]
        .messages
        .iter()
        .find(|message| message.id == msg_id)
        .map(|message| {
          (
            message.media.len(),
            message.stage_label.clone(),
            message.task.as_ref().map(|t| t.kind),
          )
        })
      else {
        return;
      };

      let max_hops = locked.store.group_chats[g_idx]
        .max_relay_hops
        .clamp(1, MAX_GROUP_RELAY_HOPS);
      let allow_return = locked.store.group_chats[g_idx].allow_relay_return;
      let max_revisits = locked.store.group_chats[g_idx].max_revisits_per_member;
      let eligible_members = Self::collect_group_eligible_members_locked(&locked, g_idx);

      // 接力模板进度由 stage_label「模板·{name} {i}/{n}」/「退回·{name} {i}/{n}」解析，
      // 不再依赖任务卡持久化状态。
      let card_template_info: Option<(String, u8)> = msg_stage_label.as_deref().and_then(|label| {
        let rest = label.strip_prefix("模板·").or_else(|| label.strip_prefix("退回·"))?;
        let (name, progress) = rest.rsplit_once(' ')?;
        let (cur, _total) = progress.split_once('/')?;
        let cur_idx: u8 = cur.trim().parse::<u8>().ok()?.saturating_sub(1);
        let tpl = locked.store.group_chats[g_idx]
          .relay_templates
          .iter()
          .find(|t| t.name == name)?;
        Some((tpl.id.clone(), cur_idx))
      });
      let active_tpl = card_template_info.as_ref().and_then(|(tpl_id, _)| {
        locked.store.group_chats[g_idx]
          .relay_templates
          .iter()
          .find(|t| t.id == *tpl_id)
          .cloned()
      });
      let effective_max_hops = active_tpl
        .as_ref()
        .map(|tpl| {
          max_hops
            .max((tpl.steps.len().saturating_sub(1)) as u8)
            .min(MAX_GROUP_RELAY_HOPS)
        })
        .unwrap_or(max_hops);

      let is_a2a_mode = locked.store.group_chats[g_idx].workflow_mode == GroupWorkflowMode::A2aRelay
        || msg_task_kind == Some(GroupTaskKind::A2aRelay)
        || card_template_info.is_some();

      let mut next_targets: Vec<AccountKey> = Vec::new();
      let mut next_template_step: Option<(u8, String, String)> = None;
      let mut explicit_handoff_used = false;
      let mut blocked_reason: Option<String> = None;
      let mut pingpong_intercepted_msg: Option<Option<String>> = None;

      if is_a2a_mode && hop_depth < effective_max_hops {
        let mut visited: Vec<AccountKey> = locked.store.group_chats[g_idx]
          .messages
          .iter()
          .filter(|message| {
            message.task.as_ref().is_some_and(|task| {
              task.kind == GroupTaskKind::A2aRelay && task.user_msg_id == user_msg_id
            })
          })
          .filter_map(|message| message.sender.clone())
          .collect();
        visited.push(actual_key.clone());

        let explicit_targets = if reply_text.trim().is_empty() {
          Vec::new()
        } else {
          Self::select_a2a_relay_targets(
            &reply_text,
            &actual_key,
            &eligible_members,
            &visited,
            2,
            allow_return,
            max_revisits,
          )
        };
        if !explicit_targets.is_empty() {
          let mut chain_done: Vec<&GroupChatMessage> = locked.store.group_chats[g_idx]
            .messages
            .iter()
            .filter(|m| {
              m.id != msg_id
                && m.role == "assistant"
                && m.status == GroupReplyStatus::Done
                && m.sender.is_some()
                && m.task.as_ref().is_some_and(|task| {
                  task.kind == GroupTaskKind::A2aRelay && task.user_msg_id == user_msg_id
                })
            })
            .collect();
          chain_done.sort_by_key(|m| m.created_at_ms);
          let chain_done_refs: Vec<(&AccountKey, &str, usize)> = chain_done
            .iter()
            .filter_map(|m| Some((m.sender.as_ref()?, m.content.as_str(), m.media.len())))
            .collect();
          let mut pingpong_reason: Option<String> = None;
          let filtered_targets: Vec<AccountKey> = explicit_targets
            .into_iter()
            .filter(|t| {
              if let Some(reason) = Self::should_circuit_break_a2a_pingpong(
                &chain_done_refs,
                &actual_key,
                &reply_text,
                msg_media_count,
                t,
                &eligible_members,
              ) {
                if pingpong_reason.is_none() {
                  pingpong_reason = Some(reason);
                }
                false
              } else {
                true
              }
            })
            .collect();
          if filtered_targets.is_empty() {
            if let Some(reason) = pingpong_reason {
              if let Some(cur_msg) = locked.store.group_chats[g_idx]
                .messages
                .iter_mut()
                .find(|m| m.id == msg_id)
              {
                pingpong_intercepted_msg = Some(cur_msg.stage_label.clone());
                cur_msg.stage_label = Some("已拦截空转".to_string());
              }
              blocked_reason = Some(reason);
            }
          } else {
            explicit_handoff_used = true;
            next_targets = filtered_targets;
            if let (Some(tpl), Some((_, cur_step_idx))) = (active_tpl.as_ref(), card_template_info.as_ref()) {
              if let Some(mapped_idx) = Self::resolve_template_step_on_explicit_handoff(
                &tpl.steps,
                *cur_step_idx,
                &next_targets[0],
              ) {
                next_template_step = Some(Self::build_template_step_context(
                  tpl,
                  mapped_idx,
                  mapped_idx <= *cur_step_idx as usize,
                ));
              }
            }
          }
        } else if let (Some(tpl), Some((_, cur_step_idx))) = (active_tpl.as_ref(), card_template_info.as_ref()) {
          let next_idx = (*cur_step_idx as usize) + 1;
          if next_idx < tpl.steps.len() {
            let step = &tpl.steps[next_idx];
            if eligible_members.iter().any(|(k, _)| *k == step.member) {
              next_targets.push(step.member.clone());
              next_template_step = Some(Self::build_template_step_context(tpl, next_idx, false));
            } else {
              blocked_reason = Some(format!(
                "接力模板第 {}/{} 步成员当前不可用或已离开群聊",
                next_idx + 1,
                tpl.steps.len()
              ));
            }
          }
        }
      } else if is_a2a_mode {
        if let (Some(tpl), Some((_, cur_step_idx))) = (active_tpl.as_ref(), card_template_info.as_ref()) {
          if (*cur_step_idx as usize) + 1 < tpl.steps.len() {
            blocked_reason = Some(format!(
              "已达最大接力跳数上限（{effective_max_hops}），模板后续步骤未继续"
            ));
          }
        }
      }

      if next_targets.is_empty() {
        let _ = &blocked_reason;
        if pingpong_intercepted_msg.is_some() {
          if locked.persist().is_err() {
            if let Some(prev_label) = pingpong_intercepted_msg {
              if let Some(cur_msg) = locked.store.group_chats[g_idx]
                .messages
                .iter_mut()
                .find(|m| m.id == msg_id)
              {
                cur_msg.stage_label = prev_label;
              }
            }
            None
          } else {
            Some(NextHopOutcome::EmitOnly(Self::snapshot_from_locked(&locked)))
          }
        } else {
          None
        }
      } else {
        let speaker_raw_alias = Self::resolve_member_alias_locked(&locked, &actual_key)
          .unwrap_or_else(|| actual_key.uuid.chars().take(6).collect());
        let speaker_alias = Self::format_disambiguated_member_mention_token(
          &actual_key,
          &speaker_raw_alias,
          &eligible_members,
        );
        let next_hop = hop_depth + 1;
        let resolve_step_for_target = |tk: &AccountKey| -> Option<(u8, String, String)> {
          if let (Some(tpl), Some((_, cur_step_idx))) = (active_tpl.as_ref(), card_template_info.as_ref()) {
            if explicit_handoff_used {
              Self::resolve_template_step_on_explicit_handoff(&tpl.steps, *cur_step_idx, tk)
                .map(|mapped_idx| {
                  Self::build_template_step_context(tpl, mapped_idx, mapped_idx <= *cur_step_idx as usize)
                })
            } else {
              let next_idx = (*cur_step_idx as usize) + 1;
              (next_idx < tpl.steps.len() && tpl.steps[next_idx].member == *tk)
                .then(|| Self::build_template_step_context(tpl, next_idx, false))
            }
          } else {
            None
          }
        };
        let primary_template_step = resolve_step_for_target(&next_targets[0]).or(next_template_step);
        let stage_label = primary_template_step
          .as_ref()
          .map(|s| s.1.clone())
          .unwrap_or_else(|| format!("A2A 接力 #{next_hop}"));

        let relay_prompt = Self::build_a2a_relay_prompt(
          &speaker_alias,
          &reply_text,
          msg_media_count,
        );
        let mut spawned = Vec::with_capacity(next_targets.len());
        let previous_len = locked.store.group_chats[g_idx].messages.len();
        let first_next = next_targets[0].clone();
        let _ = &first_next;
        let target_count = next_targets.len();

        for (offset, target_key) in next_targets.into_iter().enumerate() {
          let alias = Self::resolve_member_alias_locked(&locked, &target_key)
            .unwrap_or_else(|| target_key.uuid.chars().take(6).collect());
          let target_step = if offset == 0 {
            primary_template_step.clone()
          } else {
            resolve_step_for_target(&target_key)
          };
          let target_stage_label = target_step
            .as_ref()
            .map(|s| s.1.clone())
            .unwrap_or_else(|| {
              if target_count == 1 {
                stage_label.clone()
              } else {
                format!("A2A 接力 #{next_hop}")
              }
            });
          let target_step_instr = target_step.as_ref().map(|s| s.2.clone());
          let reply_msg_id = Uuid::new_v4().hyphenated().to_string();
          let mut next_task = GroupReplyTask::new(&user_msg_id, &relay_prompt, GroupTaskKind::A2aRelay);
          next_task.instruction = target_step_instr;
          next_task.source_msg_id = Some(msg_id.clone());
          locked.store.group_chats[g_idx].messages.push(GroupChatMessage {
            id: reply_msg_id.clone(),
            role: "assistant".to_string(),
            sender: Some(target_key.clone()),
            sender_name: alias,
            content: String::new(),
            created_at_ms: ts + (offset as u64) + 1,
            status: GroupReplyStatus::Queued,
            targets: Vec::new(),
            error: None,
            stage_label: Some(target_stage_label),
            hop_depth: next_hop,
            auto_routed_channel: None,
            media: Vec::new(),
            pending_approval: None,
            remote_id: None,
            note_actions: Vec::new(),
            reply_to_id: None,
            task: Some(Box::new(next_task)),
          });
          spawned.push((target_key, reply_msg_id, relay_prompt.clone(), Some(next_hop)));
        }

        if locked.persist_metadata().is_err() {
          locked.store.group_chats[g_idx].messages.truncate(previous_len);
          return;
        }
        let snap = Self::snapshot_from_locked(&locked);
        Some(NextHopOutcome::Spawn {
          snap,
          spawned: spawned
            .into_iter()
            .map(|(tk, rid, rp, _)| (tk, rid, rp, Some(next_hop)))
            .collect(),
        })
      }
    };

    match outcome {
      Some(NextHopOutcome::EmitOnly(snap)) => {
        self.emit_snapshot(&app, &snap);
      }
      Some(NextHopOutcome::Spawn { snap, spawned }) => {
        if self.group_stop_version(&group_id) != stop_ver {
          return;
        }
        self.emit_snapshot(&app, &snap);
        for (target_key, new_msg_id, relay_prompt, next_hop_opt) in spawned {
          let next_hop = next_hop_opt.unwrap_or(hop_depth + 1);
          let mgr = Arc::clone(&self);
          let app_h = app.clone();
          let gid = group_id.clone();
          let uid = user_msg_id.clone();
          tauri::async_runtime::spawn(mgr.run_group_a2a_chain(
            app_h,
            gid,
            target_key,
            new_msg_id,
            uid,
            relay_prompt,
            next_hop,
            None,
          ));
        }
      }
      None => {}
    }
    })
  }

  pub(super) fn commander_workers(
    locked: &InnerState,
    group_index: usize,
    commander_key: &AccountKey,
  ) -> Vec<crate::group_orchestrator::CommanderWorker> {
      let group = &locked.store.group_chats[group_index];
      let eligible = Self::collect_group_eligible_members_locked(locked, group_index);
      let mut workers = Vec::new();
      for (wk, walias) in &eligible {
        if wk == commander_key {
          continue;
        }
        let slot = crate::group_orchestrator::slot_label(workers.len());
        let provider_short = Self::channel_display_label_locked(locked, &wk.provider_id);
        let display_tag =
          Self::format_disambiguated_member_mention_token(wk, walias, &eligible);
        let role_desc = group
          .member_roles
          .iter()
          .find(|mr| mr.member == *wk)
          .map(|mr| mr.role.trim().to_string())
          .filter(|r| !r.is_empty());
        workers.push(crate::group_orchestrator::CommanderWorker {
          key: wk.clone(),
          slot,
          alias: walias.clone(),
          provider_short,
          display_tag,
          role: role_desc,
        });
      }
      workers
  }

  #[allow(clippy::too_many_arguments)]
  pub(super) async fn run_group_commander_pipeline(
    self: Arc<Self>,
    app: AppHandle,
    group_id: String,
    user_msg_id: String,
    raw_user_content: String,
    commander_key: AccountKey,
    initial_cmd_msg_id: String,
    initial_auto_ch: Option<ProviderId>,
    recovered_reply: Option<(String, u8)>,
  ) {
    let run_lock = {
      let mut locked = self.inner.lock().await;
      locked.group_commander_locks.retain(|_, lock| lock.strong_count() > 0);
      let entry = locked.group_commander_locks.entry((group_id.clone(), user_msg_id.clone())).or_default();
      entry.upgrade().unwrap_or_else(|| {
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        *entry = Arc::downgrade(&lock);
        lock
      })
    };
    let Ok(_run_guard) = run_lock.try_lock() else { return };
    let stop_ver = self.group_stop_version(&group_id);
    let (max_rounds, commander_alias, workers, saved_instruction) = {
      let mut locked = self.inner.lock().await;
      let Some(group_index) = locked.store.group_chats.iter().position(|group| group.id == group_id)
      else {
        return;
      };
      let max_rounds = locked.store.group_chats[group_index].max_relay_hops.clamp(1, 3);
      let commander_alias = Self::resolve_member_alias_locked(&locked, &commander_key)
        .unwrap_or_else(|| "指挥官".to_string());
      let workers = Self::commander_workers(&locked, group_index, &commander_key);
      let Some(task) = locked.store.group_chats[group_index].messages.iter_mut()
        .find(|message| message.id == initial_cmd_msg_id)
        .and_then(|message| message.task.as_mut())
      else {
        return;
      };
      let max_rounds = *task.commander_round_limit.get_or_insert(max_rounds);
      if task.kind == GroupTaskKind::CommanderPlan && task.instruction.is_none() {
        task.await_dispatch = false;
      }
      (max_rounds, commander_alias, workers, task.instruction.clone())
    };

    let init_stage = saved_instruction.unwrap_or_else(|| crate::group_orchestrator::build_commander_system_instruction(
      1,
      max_rounds,
      &raw_user_content,
      &workers,
    ));
    let (actual_cmd_key, first_reply, start_round) = if let Some((reply, completed_round)) = recovered_reply {
      (commander_key, reply, completed_round + 1)
    } else {
      let Some((actual_key, reply)) = self
        .run_group_member_turn_with_failover(
          &app, &group_id, &commander_key, &initial_cmd_msg_id, &user_msg_id, &raw_user_content,
          Some(&init_stage), None, None, 0, initial_auto_ch.as_ref(),
        ).await
      else {
        return;
      };
      (actual_key, reply, 1)
    };

    if true {
      let display_first =
        crate::group_orchestrator::replace_slot_mentions_for_display(&first_reply, &workers);
      if display_first != first_reply {
        self
          .update_group_message_state(
            &app,
            &group_id,
            &initial_cmd_msg_id,
            GroupReplyStatus::Done,
            Some(display_first),
            Some(None),
            true,
          )
          .await;
      }
    }

    let mut pending_plan =
      crate::group_orchestrator::parse_commander_plan(&first_reply, &workers, &actual_cmd_key);

    for round in start_round..=max_rounds {
      if self.group_stop_version(&group_id) != stop_ver {
        break;
      }
      let tasks = match pending_plan {
        crate::group_orchestrator::CommanderPlan::Dispatch { tasks, .. } => tasks,
        crate::group_orchestrator::CommanderPlan::FinalAnswer(_) => Vec::new(),
      };

      let worker_jobs = {
        let mut locked = self.inner.lock().await;
        let Some(g_idx) = locked
          .store
          .group_chats
          .iter()
          .position(|g| g.id == group_id)
        else {
          return;
        };
        let messages = &locked.store.group_chats[g_idx].messages;
        if !messages.iter().any(|message| message.id == initial_cmd_msg_id) {
          return;
        }
        let same_round = |message: &GroupChatMessage, kind| {
          message.hop_depth == round && message.task.as_ref().is_some_and(|task| {
            task.kind == kind && task.user_msg_id == user_msg_id
          })
        };
        if messages.iter().any(|message| same_round(message, GroupTaskKind::CommanderSummary)) {
          return;
        }
        let already_dispatched = messages.iter().any(|message| same_round(message, GroupTaskKind::CommanderWorker));
        if already_dispatched && messages.iter().any(|message|
          same_round(message, GroupTaskKind::CommanderWorker) &&
            matches!(message.status, GroupReplyStatus::Queued | GroupReplyStatus::Sending | GroupReplyStatus::Streaming)
        ) {
          return;
        }
        if already_dispatched {
          None
        } else {
        if tasks.is_empty() {
          break;
        }
        let previous_len = messages.len();
        let ts = now_ms();
        let stage_label = format!("指挥派单 · R{round}");
        let mut created = Vec::with_capacity(tasks.len());
        for (offset, task) in tasks.into_iter().enumerate() {
          let w_msg_id = Uuid::new_v4().hyphenated().to_string();
          let inst = crate::group_orchestrator::build_worker_task_instruction(
            &commander_alias,
            &raw_user_content,
            &task.instruction,
          );
          let mut reply_task = GroupReplyTask::new(&user_msg_id, &raw_user_content, GroupTaskKind::CommanderWorker);
          reply_task.instruction = Some(inst.clone());
          reply_task.worker_label = Some((task.target_slot, task.target_display_tag));
          locked.store.group_chats[g_idx].messages.push(GroupChatMessage {
            id: w_msg_id.clone(),
            role: "assistant".to_string(),
            sender: Some(task.target_member.clone()),
            sender_name: task.target_alias.clone(),
            content: String::new(),
            created_at_ms: ts + (offset as u64) + 1,
            status: GroupReplyStatus::Queued,
            targets: Vec::new(),
            error: None,
            stage_label: Some(stage_label.clone()),
            hop_depth: round,
            auto_routed_channel: None,
            media: Vec::new(),
            pending_approval: None,
            remote_id: None,
            note_actions: Vec::new(),
            reply_to_id: None,
            task: Some(Box::new(reply_task)),
          });
          created.push((task.target_member, w_msg_id, inst));
        }
        if locked.persist_metadata().is_err() {
          locked.store.group_chats[g_idx].messages.truncate(previous_len);
          return;
        }
        Some((Self::snapshot_from_locked(&locked), created))
        }
      };

      if let Some((snapshot, jobs)) = worker_jobs {
        self.emit_snapshot(&app, &snapshot);
        let worker_futs = jobs.into_iter().enumerate().map(|(idx, (member, msg_id, instruction))| {
          let manager = &self;
          let app = &app;
          let group_id = &group_id;
          let user_msg_id = &user_msg_id;
          let prompt = &raw_user_content;
        async move {
          if idx > 0 {
            tokio::time::sleep(std::time::Duration::from_millis((idx as u64) * (2000 + (now_ms() % 3000)))).await;
          }
          manager
            .run_group_member_turn_with_failover(
              app, group_id, &member, &msg_id, user_msg_id, prompt,
              Some(&instruction),
              None,
              None,
              round,
              None,
            )
            .await
        }
        });
        futures_util::future::join_all(worker_futs).await;
      }

      let (synth_msg_id, synth_inst) = {
        let mut locked = self.inner.lock().await;
        if self.group_stop_version(&group_id) != stop_ver {
          return;
        }
        let Some(g_idx) = locked
          .store
          .group_chats
          .iter()
          .position(|g| g.id == group_id)
        else {
          return;
        };
        let group = &locked.store.group_chats[g_idx];
        let Ok(worker_outcomes) = Self::commander_worker_results(group, &user_msg_id, round)
        else {
          return;
        };
        let synth_inst = crate::group_orchestrator::build_commander_synthesis_instruction(
          round, max_rounds, &raw_user_content, &worker_outcomes,
        );
        let sid = Uuid::new_v4().hyphenated().to_string();
        let stage_label = format!("指挥汇总 · R{round}");
        let mut task = GroupReplyTask::new(&user_msg_id, &raw_user_content, GroupTaskKind::CommanderSummary);
        task.instruction = Some(synth_inst.clone());
        task.await_dispatch = false;
        task.commander_round_limit = Some(max_rounds);
        locked.store.group_chats[g_idx].messages.push(GroupChatMessage {
          id: sid.clone(),
          role: "assistant".to_string(),
          sender: Some(actual_cmd_key.clone()),
          sender_name: commander_alias.clone(),
          content: String::new(),
          created_at_ms: now_ms(),
          status: GroupReplyStatus::Queued,
          targets: Vec::new(),
          error: None,
          stage_label: Some(stage_label),
          hop_depth: round,
          auto_routed_channel: None,
          media: Vec::new(),
          pending_approval: None,
          remote_id: None,
          note_actions: Vec::new(),
          reply_to_id: None,
          task: Some(Box::new(task)),
        });
        if locked.persist_metadata().is_err() {
          locked.store.group_chats[g_idx].messages.pop();
          return;
        }
        self.emit_snapshot(&app, &Self::snapshot_from_locked(&locked));
        (sid, synth_inst)
      };

      let Some((_, synth_reply)) = self
        .run_group_member_turn_with_failover(
          &app,
          &group_id,
          &actual_cmd_key,
          &synth_msg_id,
          &user_msg_id,
          &raw_user_content,
          Some(&synth_inst),
          None,
          None,
          round,
          None,
        )
        .await
      else {
        break;
      };

      if true {
        let display_synth =
          crate::group_orchestrator::replace_slot_mentions_for_display(&synth_reply, &workers);
        if display_synth != synth_reply {
          self
            .update_group_message_state(
              &app,
              &group_id,
              &synth_msg_id,
              GroupReplyStatus::Done,
              Some(display_synth),
              Some(None),
              true,
            )
            .await;
        }
      }

      if round >= max_rounds {
        break;
      }
      pending_plan =
        crate::group_orchestrator::parse_commander_plan(&synth_reply, &workers, &actual_cmd_key);
    }
  }
}
