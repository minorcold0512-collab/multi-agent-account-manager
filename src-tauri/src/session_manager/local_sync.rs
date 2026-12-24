use super::*;

impl SessionManager {
  #[allow(dead_code)]
  pub(super) fn collect_provider_cookie_urls(spec: &ProviderSpec) -> Vec<Url> {
    let mut urls = Vec::new();
    let mut seen = HashSet::new();
    if let Ok(u) = Url::parse(&spec.info.entry_url) {
      if seen.insert(u.as_str().to_string()) {
        urls.push(u);
      }
    }
    for origin in &spec.info.callback_origins {
      let trimmed = origin.trim().trim_end_matches('/');
      if trimmed.is_empty() {
        continue;
      }
      if let Ok(u) = Url::parse(&format!("{trimmed}/")) {
        if seen.insert(u.as_str().to_string()) {
          urls.push(u);
        }
      }
    }
    for host in spec.cookie_hosts() {
      let clean = host.trim().trim_start_matches('.').to_ascii_lowercase();
      if clean.is_empty() {
        continue;
      }
      if let Ok(u) = Url::parse(&format!("https://{clean}/")) {
        if seen.insert(u.as_str().to_string()) {
          urls.push(u);
        }
      }
    }
    if spec.info.id.is_muse() {
      const MUSE_META_SUBDOMAIN_URLS: &[&str] = &[
        "https://www.muse.ai/",
        "https://app.muse.ai/",
        "https://auth.meta.com/",
        "https://accountscenter.meta.com/",
        "https://www.meta.com/",
        "https://www.meta.ai/",
        "https://www.facebook.com/",
        "https://m.facebook.com/",
        "https://www.instagram.com/",
      ];
      for raw in MUSE_META_SUBDOMAIN_URLS {
        if let Ok(u) = Url::parse(raw) {
          if seen.insert(u.as_str().to_string()) {
            urls.push(u);
          }
        }
      }
    }
    urls
  }

  pub(super) async fn build_sync_bundle_payload(
    &self,
    app: &AppHandle,
    account_keys: Option<&[String]>,
    include_history: bool,
    include_full_config: bool,
    allow_cold_webview_cookies: bool,
  ) -> Result<(crate::sync_bundle::SyncBundlePayload, usize), String> {
    #[cfg(not(windows))]
    let _ = allow_cold_webview_cookies;
    let (accounts, group_chats, direct_chats, prompt_templates, notes, provider_order, app_config) = {
      let locked = self.inner.lock().await;
      if !locked.conflicts.is_empty() {
        return Err("存在 UUID 归属冲突，请先处理冲突后再导出".to_string());
      }
      let all_accounts = locked
        .store
        .accounts
        .iter()
        .filter(|a| {
          !locked
            .store
            .pending_cleanup
            .iter()
            .any(|p| p.provider_id == a.provider_id && p.uuid == a.uuid)
        })
        .cloned()
        .collect::<Vec<_>>();
      let total_count = all_accounts.len();
      let selected_set = account_keys.map(|keys| {
        keys
          .iter()
          .map(|k| k.trim().to_ascii_lowercase())
          .collect::<HashSet<String>>()
      });
      let accounts = all_accounts
        .into_iter()
        .filter(|a| {
          if let Some(ref set) = selected_set {
            let key = format!(
              "{}:{}",
              a.provider_id.as_str().to_ascii_lowercase(),
              a.uuid.to_ascii_lowercase()
            );
            set.contains(&key)
          } else {
            true
          }
        })
        .collect::<Vec<_>>();
      if selected_set.is_some() && total_count > 0 && accounts.is_empty() {
        return Err("请至少选择一个要同步的账号".to_string());
      }
      let mut group_chats = if accounts.len() < total_count {
        let kept_keys = accounts
          .iter()
          .map(|a| (a.provider_id.clone(), a.uuid.to_ascii_lowercase()))
          .collect::<HashSet<(ProviderId, String)>>();
        locked
          .store
          .group_chats
          .iter()
          .cloned()
          .filter_map(|mut grp| {
            let member_kept = |m: &AccountKey| -> bool {
              let base = base_account_key(m);
              kept_keys.contains(&(base.provider_id, base.uuid.to_ascii_lowercase()))
            };
            grp.members.retain(&member_kept);
            grp.member_roles.retain(|r| member_kept(&r.member));
            grp.thread_bindings.retain(|tb| member_kept(&tb.member));
            if grp.commander.as_ref().is_some_and(|c| !grp.members.contains(c)) {
              grp.commander = grp.members.first().cloned();
            }
            if !grp.members.is_empty() {
              Some(grp)
            } else {
              None
            }
          })
          .collect::<Vec<_>>()
      } else {
        locked.store.group_chats.clone()
      };
      let mut direct_chats = if accounts.len() < total_count {
        let kept_keys = accounts
          .iter()
          .map(|a| (a.provider_id.clone(), a.uuid.to_ascii_lowercase()))
          .collect::<HashSet<(ProviderId, String)>>();
        locked
          .store
          .direct_chats
          .iter()
          .cloned()
          .filter(|c| {
            let pid = c.provider_id.clone().unwrap_or_else(ProviderId::muse);
            kept_keys.contains(&(pid, c.account_uuid.to_ascii_lowercase()))
          })
          .collect::<Vec<_>>()
      } else {
        locked.store.direct_chats.clone()
      };
      if include_history {
        locked.storage.include_history(&mut group_chats, &mut direct_chats)?;
        let strip_heavy_inline_media = |messages: &mut [GroupChatMessage]| {
          for msg in messages.iter_mut() {
            for m in msg.media.iter_mut() {
              if m.url.trim_start().starts_with("data:") && m.url.len() > 64 * 1024 {
                m.url.clear();
              }
            }
          }
        };
        for grp in group_chats.iter_mut() {
          strip_heavy_inline_media(&mut grp.messages);
        }
        for dc in direct_chats.iter_mut() {
          strip_heavy_inline_media(&mut dc.messages);
          for topic in dc.archived_topics.iter_mut() {
            strip_heavy_inline_media(&mut topic.messages);
          }
        }
      }
      let app_config = if include_full_config {
        let s = &locked.store.settings;
        Some(crate::sync_bundle::SyncAppConfigBundle {
          preferences: Some(crate::sync_bundle::SyncAppPreferences {
            minimize_to_tray: Some(s.minimize_to_tray),
            prevent_sleep: Some(s.prevent_sleep),
            global_shortcut: Some(s.global_shortcut.clone()),
            ui_zoom_percent: Some(s.ui_zoom_percent),
            auto_approve: Some(s.auto_approve),
            max_warm_desktop_views: Some(s.max_warm_desktop_views),
            idle_reclaim_mins: Some(s.idle_reclaim_mins),
            silent_sync_interval_mins: Some(s.silent_sync_interval_mins),
            enable_protocol_transport: Some(s.enable_protocol_transport),
            reply_notification_enabled: Some(s.reply_notification_enabled),
            reply_sound_enabled: Some(s.reply_sound_enabled),
            reply_sound_preset: Some(s.reply_sound_preset.clone()),
            reply_sound_volume: Some(s.reply_sound_volume),
            notify_only_when_background: Some(s.notify_only_when_background),
            ai_note_access_enabled: Some(s.ai_note_access_enabled),
          }),
        })
      } else {
        None
      };
      (
        accounts,
        group_chats,
        direct_chats,
        locked.store.prompt_templates.clone(),
        locked.store.notes.clone(),
        locked.store.settings.provider_order.clone(),
        app_config,
      )
    };

    let mut account_cookies: std::collections::BTreeMap<String, Vec<platform::ImportedCookieSpec>> =
      std::collections::BTreeMap::new();
    let mut cookie_account_count = 0usize;
    let profiles_root = {
      let locked = self.inner.lock().await;
      locked.app_data_dir.join("profiles")
    };

    for acc in &accounts {
      let Some(spec) = resolve_provider(&acc.provider_id) else {
        continue;
      };
      if !spec.info.enabled {
        continue;
      }
      if acc.auth_state == AuthState::LoggedOut {
        continue;
      }
      let key_str = format!("{}:{}", acc.provider_id.as_str(), acc.uuid);
      let mut cookie_specs: Vec<platform::ImportedCookieSpec> = Vec::new();

      #[cfg(target_os = "macos")]
      {
        let _ = app;
        if let Ok(parsed_uuid) = Uuid::parse_str(&acc.uuid) {
          if let Ok(list) = platform::read_macos_cookie_specs_for_hosts(
            app,
            parsed_uuid,
            spec.cookie_hosts(),
          )
          .await
          {
            cookie_specs = list;
          }
        }
      }

      #[cfg(windows)]
      {
        let key = AccountKey {
          provider_id: acc.provider_id.clone(),
          uuid: acc.uuid.clone(),
        };
        let _ = &profiles_root;
        if cookie_specs.is_empty() {
          if let Ok(list) = self
            .read_windows_cookie_specs_for_hosts_with_spawn(
              app,
              &key,
              spec.cookie_hosts(),
              allow_cold_webview_cookies,
            )
            .await
          {
            cookie_specs = list;
          }
        }
      }

      #[cfg(not(any(target_os = "macos", windows)))]
      {
        let _ = (app, &spec);
      }

      let mut has_account_auth = false;
      if !cookie_specs.is_empty() {
        {
          let mut cache = self
            .cookie_spec_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
          cache.insert(key_str.clone(), cookie_specs.clone());
        }
        account_cookies.insert(key_str.clone(), cookie_specs);
        has_account_auth = true;
      }
      if has_account_auth {
        cookie_account_count += 1;
      }
    }

    let payload = crate::sync_bundle::SyncBundlePayload {
      schema_version: 1,
      exported_at_ms: now_ms(),
      source_platform: platform::current_platform_name().to_string(),
      accounts,
      account_cookies,
      group_chats,
      direct_chats,
      prompt_templates,
      notes,
      provider_order,
      app_config,
    };
    Ok((payload, cookie_account_count))
  }

  pub(super) fn merge_message_media_sync_blobs(
    existing: &mut GroupChatMessage,
    incoming: &GroupChatMessage,
  ) -> bool {
    if incoming.media.is_empty() {
      return false;
    }
    if existing.media.is_empty() {
      existing.media = incoming.media.clone();
      return true;
    }
    let mut changed = false;
    for inc in &incoming.media {
      let Some(ref sha) = inc.sync_blob_sha256 else {
        continue;
      };
      if let Some(target) = existing.media.iter_mut().find(|em| {
        em.sync_blob_sha256.is_none()
          && ((em.local_path.is_some() && em.local_path == inc.local_path)
            || (!em.url.is_empty() && em.url == inc.url)
            || (em.name.is_some() && em.name == inc.name && em.kind == inc.kind))
      }) {
        target.sync_blob_sha256 = Some(sha.clone());
        changed = true;
      }
    }
    changed
  }

  fn merge_chat_messages(local: &mut Vec<GroupChatMessage>, incoming: Vec<GroupChatMessage>) {
    let mut positions: HashMap<_, _> = local.iter().enumerate()
      .map(|(index, message)| (message.id.clone(), index)).collect();
    let previous = local.len();
    for message in incoming {
      if let Some(&index) = positions.get(&message.id) {
        Self::merge_message_media_sync_blobs(&mut local[index], &message);
      } else {
        positions.insert(message.id.clone(), local.len());
        local.push(message);
      }
    }
    if local.len() != previous {
      local.sort_by_key(|message| message.created_at_ms);
    }
  }

  fn merge_chat_topic(chat: &mut DirectChatRecord, topic: DirectChatTopic) {
    if chat.active_topic_id.as_ref() == Some(&topic.id) {
      Self::merge_chat_messages(&mut chat.messages, topic.messages);
    } else if let Some(local) = chat.archived_topics.iter_mut().find(|item| item.id == topic.id) {
      Self::merge_chat_messages(&mut local.messages, topic.messages);
    } else {
      chat.archived_topics.push(topic);
    }
  }

  pub(super) async fn apply_sync_bundle(
    self: &Arc<Self>,
    app: &AppHandle,
    payload: crate::sync_bundle::SyncBundlePayload,
    include_full_config: bool,
  ) -> Result<ImportSyncBundleResponse, String> {
    let mut added_accounts = 0usize;
    let mut updated_accounts = 0usize;
    let mut merged_groups = 0usize;
    let mut restored_app_config = false;
    let mut pending_cookie_writes: Vec<(
      AccountKey,
      ProviderSpec,
      PathBuf,
      Vec<platform::ImportedCookieSpec>,
    )> = Vec::new();
    let mut accepted_cookie_ts: HashMap<(ProviderId, String), u64> = HashMap::new();

    {
      let mut locked = self.inner.lock().await;
      if !locked.conflicts.is_empty() {
        return Err("存在 UUID 归属冲突，请先处理冲突后再导入".to_string());
      }
      let previous = locked.store.clone();

      for tpl in payload.prompt_templates {
        if tpl.id.trim().is_empty()
          || tpl.shortcut.trim().is_empty()
          || tpl.title.trim().is_empty()
          || tpl.content.trim().is_empty()
        {
          continue;
        }
        let exists = locked.store.prompt_templates.iter().any(|existing| {
          existing.id == tpl.id || existing.shortcut.eq_ignore_ascii_case(&tpl.shortcut)
        });
        if !exists {
          locked.store.prompt_templates.push(tpl);
        }
      }

      for incoming_note in payload.notes {
        if incoming_note.id.trim().is_empty()
          || (incoming_note.title.trim().is_empty() && incoming_note.content.trim().is_empty())
        {
          continue;
        }
        if let Some(existing) = locked.store.notes.iter_mut().find(|n| n.id == incoming_note.id) {
          if incoming_note.updated_at_ms > existing.updated_at_ms {
            *existing = incoming_note;
          }
        } else {
          locked.store.notes.push(incoming_note);
        }
      }
      locked.store.notes.sort_by(|a, b| {
        b.pinned
          .cmp(&a.pinned)
          .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
      });
      if locked.store.notes.len() > 500 {
        locked.store.notes.truncate(500);
      }

      let mut incoming_account_order: HashMap<(ProviderId, String), usize> = HashMap::new();
      let mut incoming_provider_counts: HashMap<ProviderId, usize> = HashMap::new();
      for (idx, incoming) in payload.accounts.iter().enumerate() {
        if let Some(norm_uuid) = normalize_uuid(&incoming.uuid) {
          let key = (incoming.provider_id.clone(), norm_uuid);
          if let std::collections::hash_map::Entry::Vacant(e) = incoming_account_order.entry(key) {
            e.insert(idx);
            *incoming_provider_counts
              .entry(incoming.provider_id.clone())
              .or_insert(0) += 1;
          }
        }
      }

      for mut incoming in payload.accounts {
        let Some(norm_uuid) = normalize_uuid(&incoming.uuid) else {
          continue;
        };
        if resolve_provider(&incoming.provider_id).is_none() {
          continue;
        }
        incoming.uuid = norm_uuid.clone();
        if locked.store.accounts.iter().any(|existing| {
          existing.uuid == norm_uuid && existing.provider_id != incoming.provider_id
        }) {
          continue;
        }
        let tz_valid = incoming
          .timezone
          .as_deref()
          .and_then(|t| platform::parse_account_timezone(t).ok().flatten());

        let acc_key = AccountKey {
          provider_id: incoming.provider_id.clone(),
          uuid: incoming.uuid.clone(),
        };
        #[cfg(desktop)]
        let active_login_guard_ms: Option<u64> = if locked
          .active_slot
          .as_ref()
          .is_some_and(|s| s.account_key == acc_key)
        {
          locked.warm_pool.get(&acc_key).and_then(|e| {
            if e.captured_identity_hint.is_some()
              || now_ms().saturating_sub(e.last_used_ms) < 120_000
            {
              Some(e.last_used_ms)
            } else {
              None
            }
          })
        } else {
          None
        };
        #[cfg(not(desktop))]
        let active_login_guard_ms: Option<u64> = None;

        if let Some(existing) = locked.store.accounts.iter_mut().find(|a| {
          a.provider_id == incoming.provider_id && a.uuid == incoming.uuid
        }) {
          let incoming_key_str = format!("{}:{}", incoming.provider_id.as_str(), incoming.uuid);
          let has_incoming_meta_cookie = incoming.provider_id.is_muse()
            && payload.account_cookies.get(&incoming_key_str).is_some_and(|list| {
              list.iter().any(|c| {
                let d = c.domain.trim().trim_start_matches('.').to_ascii_lowercase();
                d == "meta.com"
                  || d.ends_with(".meta.com")
                  || d == "meta.ai"
                  || d.ends_with(".meta.ai")
              })
            });
          let incoming_authenticated =
            incoming.auth_state == AuthState::Authenticated;
          let blocked_by_active_login = existing.auth_state != AuthState::Authenticated
            && active_login_guard_ms.is_some_and(|login_ts| {
              incoming.auth_updated_at_ms == 0 || incoming.auth_updated_at_ms < login_ts
            });
          let accept_cookie = if blocked_by_active_login {
            false
          } else if existing.auth_state == AuthState::Authenticated {
            incoming_authenticated
              && (incoming.auth_updated_at_ms > existing.auth_updated_at_ms
                || (incoming.auth_updated_at_ms == 0 && existing.auth_updated_at_ms == 0)
                || (has_incoming_meta_cookie
                  && incoming.auth_updated_at_ms == existing.auth_updated_at_ms))
          } else if existing.auth_state == AuthState::LoggedOut {
            incoming_authenticated
              && (incoming.auth_updated_at_ms > existing.auth_updated_at_ms
                || (incoming.auth_updated_at_ms == 0 && existing.auth_updated_at_ms == 0))
          } else {
            incoming_authenticated
              && (incoming.auth_updated_at_ms >= existing.auth_updated_at_ms
                || existing.auth_updated_at_ms == 0)
          };
          if accept_cookie {
            accepted_cookie_ts.insert(
              (incoming.provider_id.clone(), incoming.uuid.clone()),
              incoming.auth_updated_at_ms,
            );
          }
          if !incoming.alias.trim().is_empty()
            && (accept_cookie
              || existing.auto_alias
              || !incoming.auto_alias
              || incoming.auth_updated_at_ms >= existing.auth_updated_at_ms)
          {
            existing.alias = incoming.alias.clone();
            existing.auto_alias = incoming.auto_alias;
          }
          if incoming.account_email.is_some()
            && (existing.account_email.is_none()
              || accept_cookie
              || incoming.auth_updated_at_ms >= existing.auth_updated_at_ms)
          {
            existing.account_email = incoming.account_email.clone();
          }
          if incoming.created_at_ms > 0
            && (existing.created_at_ms == 0 || incoming.created_at_ms < existing.created_at_ms)
          {
            existing.created_at_ms = incoming.created_at_ms;
          }
          if tz_valid.is_some() {
            existing.timezone = tz_valid;
          }
          if incoming.avatar_url.is_some()
            && (existing.avatar_url.is_none()
              || accept_cookie
              || incoming.auth_updated_at_ms >= existing.auth_updated_at_ms)
          {
            existing.avatar_url = incoming.avatar_url;
          }
          if incoming.lightweight_chat {
            existing.lightweight_chat = true;
          }
          updated_accounts += 1;
        } else {
          let mut rec = incoming;
          accepted_cookie_ts.insert(
            (rec.provider_id.clone(), rec.uuid.clone()),
            rec.auth_updated_at_ms,
          );
          rec.timezone = tz_valid;
          rec.auth_state = AuthState::Unknown;
          rec.cookie_expires_at_ms = None;
          rec.cookie_session_only = false;
          if rec.alias.trim().is_empty() {
            rec.alias = format!("账号 {}", locked.store.accounts.len() + 1);
            rec.auto_alias = true;
          }
          locked.store.accounts.push(rec);
          added_accounts += 1;
        }
      }

      for (pid, incoming_count) in incoming_provider_counts {
        if incoming_count < 2 {
          continue;
        }
        let slot_indices: Vec<usize> = locked
          .store
          .accounts
          .iter()
          .enumerate()
          .filter_map(|(idx, acc)| (acc.provider_id == pid).then_some(idx))
          .collect();
        if slot_indices.len() > 1 {
          let mut prov_accounts: Vec<_> = slot_indices
            .iter()
            .map(|&idx| locked.store.accounts[idx].clone())
            .collect();
          prov_accounts.sort_by_key(|acc| {
            incoming_account_order
              .get(&(acc.provider_id.clone(), acc.uuid.clone()))
              .copied()
              .unwrap_or(usize::MAX)
          });
          for (slot_idx, acc) in slot_indices.into_iter().zip(prov_accounts.into_iter()) {
            locked.store.accounts[slot_idx] = acc;
          }
        }
      }

      if !payload.provider_order.is_empty() {
        let valid_ids: HashSet<String> = all_provider_infos()
          .into_iter()
          .map(|p| p.id.as_str().to_string())
          .collect();
        let mut seen_order = HashSet::new();
        let mut next_order = Vec::new();
        for raw_id in payload.provider_order {
          let id = raw_id.trim().to_ascii_lowercase();
          if !id.is_empty() && valid_ids.contains(&id) && seen_order.insert(id.clone()) {
            next_order.push(id);
          }
        }
        for existing_id in &locked.store.settings.provider_order {
          let id = existing_id.trim().to_ascii_lowercase();
          if !id.is_empty() && valid_ids.contains(&id) && seen_order.insert(id.clone()) {
            next_order.push(id);
          }
        }
        if !next_order.is_empty() {
          locked.store.settings.provider_order = next_order;
        }
      }

      let mut incoming_group_order: HashMap<String, usize> = HashMap::new();
      for (idx, grp) in payload.group_chats.iter().enumerate() {
        let gid = grp.id.trim();
        if !gid.is_empty() {
          incoming_group_order.entry(gid.to_string()).or_insert(idx);
        }
      }

      for mut grp in payload.group_chats {
        if grp.id.trim().is_empty() || grp.name.trim().is_empty() {
          continue;
        }
        let accs_snapshot = locked.store.accounts.clone();
        let member_valid = |m: &AccountKey| -> bool {
          let base = base_account_key(m);
          accs_snapshot
            .iter()
            .any(|a| a.provider_id == base.provider_id && a.uuid == base.uuid)
        };
        grp.members.retain(&member_valid);
        grp.member_roles.retain(|r| member_valid(&r.member));
        grp.thread_bindings.retain(|tb| member_valid(&tb.member));
        if grp.commander.as_ref().is_some_and(|c| !grp.members.contains(c)) {
          grp.commander = grp.members.first().cloned();
        }
        if let Some(existing) = locked.store.group_chats.iter_mut().find(|g| g.id == grp.id) {
          for m in grp.members {
            if !existing.members.contains(&m) {
              existing.members.push(m);
            }
          }
          for role in grp.member_roles {
            if existing.members.contains(&role.member)
              && !existing.member_roles.iter().any(|r| r.member == role.member)
            {
              existing.member_roles.push(role);
            }
          }
          if existing.workflow_mode == GroupWorkflowMode::Parallel
            && grp.workflow_mode != GroupWorkflowMode::Parallel
          {
            existing.workflow_mode = grp.workflow_mode;
            existing.max_relay_hops = grp.max_relay_hops;
          }
          existing.cross_member_context = grp.cross_member_context;
          if existing.commander.is_none() && grp.commander.is_some() {
            existing.commander = grp.commander.filter(|c| existing.members.contains(c));
          }
          if existing.shared_context.trim().is_empty() && !grp.shared_context.trim().is_empty() {
            existing.shared_context = grp.shared_context;
          }
          for sk in grp.shared_skills {
            if !existing.shared_skills.iter().any(|s| s.id == sk.id) {
              existing.shared_skills.push(sk);
            }
          }
          existing.allow_relay_return = grp.allow_relay_return;
          existing.max_revisits_per_member = grp.max_revisits_per_member;
          for tpl in grp.relay_templates {
            if let Some(cur) = existing.relay_templates.iter_mut().find(|t| t.id == tpl.id) {
              if tpl.updated_at_ms >= cur.updated_at_ms {
                *cur = tpl;
              }
            } else {
              existing.relay_templates.push(tpl);
            }
          }
          Self::merge_chat_messages(&mut existing.messages, grp.messages);
        } else if !grp.members.is_empty() {
          locked.store.group_chats.push(grp);
          merged_groups += 1;
        }
      }

      if !incoming_group_order.is_empty() && locked.store.group_chats.len() > 1 {
        locked.store.group_chats.sort_by_key(|g| {
          incoming_group_order
            .get(g.id.as_str())
            .copied()
            .unwrap_or(usize::MAX)
        });
      }

      for mut dc in payload.direct_chats {
        let Some(norm_uuid) = normalize_uuid(&dc.account_uuid) else {
          continue;
        };
        let target_pid = dc.provider_id.clone().unwrap_or_else(ProviderId::muse);
        let owner_exists = locked
          .store
          .accounts
          .iter()
          .any(|a| a.provider_id == target_pid && a.uuid == norm_uuid);
        if !owner_exists {
          continue;
        }
        dc.account_uuid = norm_uuid.clone();
        dc.provider_id = Some(target_pid.clone());
        for m in &mut dc.messages {
          if matches!(
            m.status,
            GroupReplyStatus::Queued | GroupReplyStatus::Sending | GroupReplyStatus::Streaming
          ) {
            m.stage_label = None;
            if m.content.trim().is_empty() {
              m.status = GroupReplyStatus::Error;
              m.error.get_or_insert_with(|| "同步时上轮回复未完成".to_string());
            } else {
              m.status = GroupReplyStatus::Done;
            }
          }
        }
        if let Some(existing) = locked.store.direct_chats.iter_mut().find(|c| {
          c.provider_id.as_ref().unwrap_or(&ProviderId::muse()) == &target_pid
            && c.account_uuid == norm_uuid
        }) {
          if existing.messages.is_empty() && existing.active_topic_id.is_none() {
            existing.active_topic_id = dc.active_topic_id.clone().filter(|id| {
              !existing.archived_topics.iter().any(|topic| &topic.id == id)
            });
            if existing.active_topic_id.is_some() {
              existing.active_topic_title = dc.active_topic_title.clone();
            }
          }
          let separate_topic = dc.active_topic_id.as_ref().is_some_and(|id| {
            existing.archived_topics.iter().any(|topic| &topic.id == id)
              || (existing.active_topic_id.is_some() && existing.active_topic_id.as_ref() != Some(id)
                && !existing.messages.iter().any(|local| dc.messages.iter().any(|msg| msg.id == local.id)))
          });
          if separate_topic {
            Self::archive_current_direct_topic(&mut dc);
          } else {
            if existing.thread_url.is_none() {
              existing.thread_url = dc.thread_url;
            }
            Self::merge_chat_messages(&mut existing.messages, dc.messages);
          }
          for topic in dc.archived_topics {
            Self::merge_chat_topic(existing, topic);
          }
          if existing.archived_topics.len() > 30 {
            existing.archived_topics.truncate(30);
          }
        } else {
          locked.store.direct_chats.push(dc);
        }
      }

      if include_full_config {
        if let Some(app_cfg) = payload.app_config {
          if let Some(prefs) = app_cfg.preferences {
            let s = &mut locked.store.settings;
            if let Some(v) = prefs.minimize_to_tray {
              s.minimize_to_tray = v;
            }
            if let Some(v) = prefs.prevent_sleep {
              s.prevent_sleep = v;
            }
            if let Some(v) = prefs.global_shortcut {
              s.global_shortcut = v;
            }
            if let Some(v) = prefs.ui_zoom_percent {
              s.ui_zoom_percent = v.clamp(70, 150);
            }
            if let Some(v) = prefs.auto_approve {
              s.auto_approve = v;
            }
            if let Some(v) = prefs.max_warm_desktop_views {
              s.max_warm_desktop_views = v.clamp(1, 12);
            }
            if let Some(v) = prefs.idle_reclaim_mins {
              s.idle_reclaim_mins = crate::storage::normalize_idle_reclaim_mins(v);
            }
            if let Some(v) = prefs.silent_sync_interval_mins {
              s.silent_sync_interval_mins = v.min(120);
            }
            if let Some(v) = prefs.enable_protocol_transport {
              s.enable_protocol_transport = v;
            }
            if let Some(v) = prefs.reply_notification_enabled {
              s.reply_notification_enabled = v;
            }
            if let Some(v) = prefs.reply_sound_enabled {
              s.reply_sound_enabled = v;
            }
            if let Some(v) = prefs.reply_sound_preset {
              s.reply_sound_preset = v;
            }
            if let Some(v) = prefs.reply_sound_volume {
              s.reply_sound_volume = v.clamp(0, 100);
            }
            if let Some(v) = prefs.notify_only_when_background {
              s.notify_only_when_background = v;
            }
            if let Some(v) = prefs.ai_note_access_enabled {
              s.ai_note_access_enabled = v;
            }
            restored_app_config = true;
          }
        }
      }

      let app_data_dir = locked.app_data_dir.clone();
      for acc in &locked.store.accounts {
        if !accepted_cookie_ts.contains_key(&(acc.provider_id.clone(), acc.uuid.clone())) {
          continue;
        }
        let key_str = format!("{}:{}", acc.provider_id.as_str(), acc.uuid);
        let Some(specs) = payload.account_cookies.get(&key_str) else {
          continue;
        };
        if specs.is_empty() {
          continue;
        }
        let Some(spec) = resolve_provider(&acc.provider_id) else {
          continue;
        };
        if !spec.info.enabled {
          continue;
        }
        let merged_specs = specs.clone();
        let key = AccountKey {
          provider_id: acc.provider_id.clone(),
          uuid: acc.uuid.clone(),
        };
        pending_cookie_writes.push((
          key,
          spec,
          app_data_dir.join("profiles").join(&acc.uuid),
          merged_specs,
        ));
      }

      if let Err(error) = locked.persist() {
        locked.store = previous;
        return Err(error);
      }
    }

    let mut skipped_cookie_accounts = 0usize;
    let mut first_cookie_err: Option<String> = None;
    let mut refreshed_keys: Vec<AccountKey> = Vec::new();

    let mut cookie_ok_keys: HashSet<AccountKey> = HashSet::new();

    for (key, spec, profile_dir, specs) in pending_cookie_writes {
      let incoming_ts = accepted_cookie_ts
        .get(&(key.provider_id.clone(), key.uuid.clone()))
        .copied()
        .unwrap_or(0);
      let skip_due_to_newer_local_auth = {
        let locked = self.inner.lock().await;
        locked.store.accounts.iter().any(|a| {
          a.provider_id == key.provider_id
            && a.uuid == key.uuid
            && a.auth_state == AuthState::Authenticated
            && a.auth_updated_at_ms > 0
            && a.auth_updated_at_ms >= incoming_ts
        })
      };
      if skip_due_to_newer_local_auth {
        continue;
      }
      let Ok(url) = Url::parse(&spec.info.entry_url) else {
        skipped_cookie_accounts += 1;
        continue;
      };
      let mut clear_hosts = spec.cookie_hosts();
      if key.provider_id.is_muse() {
        let has_meta_cookie = specs.iter().any(|c| {
          let d = c.domain.trim().trim_start_matches('.').to_ascii_lowercase();
          d == "meta.com"
            || d.ends_with(".meta.com")
            || d == "meta.ai"
            || d.ends_with(".meta.ai")
        });
        if !has_meta_cookie {
          const PROTECTED_META_HOSTS: &[&str] = &[
            "meta.com",
            "meta.ai",
            "facebook.com",
            "fb.com",
            "instagram.com",
            "oculus.com",
          ];
          clear_hosts.retain(|h| {
            let norm = h.trim().trim_start_matches('.').to_ascii_lowercase();
            !PROTECTED_META_HOSTS
              .iter()
              .any(|p| norm == *p || norm.ends_with(&format!(".{p}")))
          });
        }
      }
      match self
        .write_imported_cookies_to_store(app, &key, &url, &profile_dir, &specs, &clear_hosts)
        .await
      {
        Ok(_) => {
          if let Ok(mut cache) = self.windows_protocol_cookie_cache.lock() {
            cache.remove(&key);
          }
          if !specs.is_empty() {
            let mut sc = self
              .cookie_spec_cache
              .lock()
              .unwrap_or_else(|e| e.into_inner());
            sc.insert(format!("{}:{}", key.provider_id.as_str(), key.uuid), specs.clone());
          }
          cookie_ok_keys.insert(key.clone());
          if !refreshed_keys.contains(&key) {
            refreshed_keys.push(key);
          }
        }
        Err(err) => {
          crate::log_sanitized!(
            "[sync-cookie-import] failed {:?} {}: {}",
            key.provider_id, key.uuid, err
          );
          if first_cookie_err.is_none() {
            first_cookie_err = Some(err);
          }
          skipped_cookie_accounts += 1;
        }
      }
    }

    let imported_cookie_accounts = cookie_ok_keys.len();

    let snap = {
      let mut locked = self.inner.lock().await;
      let sync_mark_ts = now_ms();
      locked
        .recent_synced_cookie_keys
        .retain(|_, ts| sync_mark_ts.saturating_sub(*ts) <= 60_000);
      for key in &refreshed_keys {
        locked.account_page_errors.remove(key);
        locked
          .recent_synced_cookie_keys
          .insert(key.clone(), sync_mark_ts);
        #[cfg(desktop)]
        {
          locked.prewarm_failed.remove(key);
          locked.cookie_checked_at.remove(key);
        }
        if let Some(target) = locked
          .store
          .accounts
          .iter_mut()
          .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
        {
          target.auth_state = AuthState::Unknown;
          if let Some(&ts) = accepted_cookie_ts.get(&(key.provider_id.clone(), key.uuid.clone())) {
            if ts > target.auth_updated_at_ms {
              target.auth_updated_at_ms = ts;
            }
          }
          target.cookie_expires_at_ms = None;
          target.cookie_session_only = false;
        }
      }
      if restored_app_config {
        self.auto_approve.store(locked.store.settings.auto_approve, Ordering::SeqCst);
        self.ui_zoom_percent.store(locked.store.settings.ui_zoom_percent, Ordering::SeqCst);
        #[cfg(desktop)]
        crate::platform::set_prevent_sleep(locked.store.settings.prevent_sleep);
      }
      locked.persist_metadata()?;
      let mut notice = format!(
        "同步完成：新增 {} 个账号，更新 {} 个账号，写入 {} 个账号登录态",
        added_accounts, updated_accounts, imported_cookie_accounts
      );
      if restored_app_config {
        notice.push_str("，已恢复全量配置（偏好）");
      }
      if skipped_cookie_accounts > 0 {
        let reason = first_cookie_err.unwrap_or_else(|| "未知错误".to_string());
        notice.push_str(&format!(
          "，{} 个账号登录态写入失败（{}）",
          skipped_cookie_accounts, reason
        ));
      }
      locked.notice = Some(notice);
      Self::snapshot_from_locked(&locked)
    };

    self.emit_snapshot(app, &snap);

    if !refreshed_keys.is_empty() {
      let mgr = Arc::clone(self);
      let app_bg = app.clone();
      let bg_keys = refreshed_keys;
      tauri::async_runtime::spawn(async move {
        let sem = Arc::new(tokio::sync::Semaphore::new(4));
        let mut handles = Vec::with_capacity(bg_keys.len());
        for key in bg_keys {
          let permit = match sem.clone().acquire_owned().await {
            Ok(p) => p,
            Err(_) => break,
          };
          let mgr_item = Arc::clone(&mgr);
          let app_item = app_bg.clone();
          handles.push(tauri::async_runtime::spawn(async move {
            let _permit = permit;
            if key.provider_id.is_muse() {
              let _ = tokio::time::timeout(
                std::time::Duration::from_secs(15),
                mgr_item.refresh_lightweight_account_status(&app_item, key.clone(), false),
              )
              .await;
            }
            #[cfg(desktop)]
            {
              let should_reload = {
                let locked = mgr_item.inner.lock().await;
                let has_live_view = locked
                  .active_slot
                  .as_ref()
                  .is_some_and(|s| s.account_key == key)
                  || locked.warm_pool.contains_key(&key);
                let skip_direct_reload = locked
                  .store
                  .accounts
                  .iter()
                  .find(|a| a.provider_id == key.provider_id && a.uuid == key.uuid)
                  .is_some_and(|acc| SessionManager::uses_native_direct_stage(acc));
                has_live_view && !skip_direct_reload
              };
              if should_reload {
                let _ = tokio::time::timeout(
                  std::time::Duration::from_secs(15),
                  mgr_item.reload_account(&app_item, key.provider_id.as_str(), &key.uuid),
                )
                .await;
              }
            }
          }));
        }
        for h in handles {
          let _ = h.await;
        }
      });
    }

    Ok(ImportSyncBundleResponse {
      snapshot: snap,
      summary: crate::sync_bundle::SyncImportSummary {
        added_accounts,
        updated_accounts,
        imported_cookie_accounts,
        skipped_cookie_accounts,
        merged_groups,
        restored_app_config,
      },
    })
  }

  pub async fn export_sync_bundle(
    &self,
    app: &AppHandle,
    passphrase: String,
    account_keys: Option<Vec<String>>,
    include_full_config: bool,
  ) -> Result<crate::sync_bundle::ExportSyncBundleResponse, String> {
    let (payload, cookie_account_count) = self
      .build_sync_bundle_payload(
        app,
        account_keys.as_deref(),
        true,
        include_full_config,
        true,
      )
      .await?;
    let account_count = payload.accounts.len();
    let bundle_json = Self::encrypt_sync_bundle_async(payload, passphrase.clone()).await?;
    if bundle_json.len() > crate::sync_bundle::MAX_SYNC_BODY_BYTES {
      return Err("加密备份超过 128 MB 导入上限，请分批选择账号导出".to_string());
    }
    let filename = format!("account-manager-sync-{}.maam", now_ms() / 1000);

    #[cfg(desktop)]
    let (saved_path, download_id) = {
      let base_dir = self
        .configured_download_directory()
        .or_else(|| app.path().download_dir().ok().filter(|p| p.is_dir()))
        .unwrap_or_else(|| app.path().app_data_dir().unwrap_or_else(|_| PathBuf::from(".")));
      if let Ok(dest) = Self::write_download_file(&base_dir, &filename, |output| {
        std::io::Write::write_all(output, bundle_json.as_bytes())
      }) {
        let id = self.download_counter.fetch_add(1, Ordering::SeqCst);
        self
          .recent_downloads
          .lock()
          .unwrap()
          .insert(id, dest.clone());
        (Some(dest.to_string_lossy().to_string()), Some(id))
      } else {
        (None, None)
      }
    };
    #[cfg(not(desktop))]
    let (saved_path, download_id): (Option<String>, Option<u64>) = (None, None);

    Ok(crate::sync_bundle::ExportSyncBundleResponse {
      filename,
      saved_path,
      download_id,
      bundle_json,
      account_count,
      cookie_account_count,
    })
  }

  pub async fn import_sync_bundle(
    self: &Arc<Self>,
    app: &AppHandle,
    bundle_json: String,
    passphrase: String,
    include_full_config: bool,
  ) -> Result<ImportSyncBundleResponse, String> {
    let payload = Self::decrypt_sync_bundle_async(bundle_json, passphrase).await?;
    self
      .apply_sync_bundle(app, payload, include_full_config)
      .await
  }

  pub async fn start_lan_sync_share(
    &self,
    app: &AppHandle,
    passphrase: Option<String>,
    account_keys: Option<Vec<String>>,
    include_full_config: bool,
  ) -> Result<crate::sync_bundle::LanSyncShareInfo, String> {
    let _ = self.stop_lan_sync_share(app).await;

    let pass = match passphrase.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
      Some(p) => crate::sync_bundle::validate_sync_passphrase(p)?,
      None => crate::sync_bundle::generate_lan_passphrase(),
    };

    let (payload, cookie_account_count) = self
      .build_sync_bundle_payload(
        app,
        account_keys.as_deref(),
        false,
        include_full_config,
        true,
      )
      .await?;
    let account_count = payload.accounts.len();
    let encrypted = Self::encrypt_sync_bundle_async(payload, pass.clone()).await?;
    let started = crate::sync_bundle::spawn_lan_sync_server(encrypted, pass.clone(), 3, 180).await?;

    {
      let mut locked = self.inner.lock().await;
      if let Some(prev) = locked.lan_sync_cancel.take() {
        let _ = prev.send(());
      }
      locked.lan_sync_cancel = Some(started.cancel_tx);
    }

    Ok(crate::sync_bundle::LanSyncShareInfo {
      address: started.address,
      passphrase: pass,
      sync_uri: started.sync_uri,
      qr_svg: started.qr_svg,
      expires_at_ms: started.expires_at_ms,
      max_downloads: started.max_downloads,
      account_count,
      cookie_account_count,
    })
  }

  pub async fn stop_lan_sync_share(&self, _app: &AppHandle) -> Result<(), String> {
    let mut locked = self.inner.lock().await;
    if let Some(cancel) = locked.lan_sync_cancel.take() {
      let _ = cancel.send(());
    }
    Ok(())
  }

  pub async fn pull_lan_sync_share(
    self: &Arc<Self>,
    app: &AppHandle,
    address: String,
    passphrase: String,
    include_full_config: bool,
  ) -> Result<ImportSyncBundleResponse, String> {
    let (ip, port, pass) = crate::sync_bundle::parse_lan_target(&address, &passphrase)?;
    let encrypted = crate::sync_bundle::fetch_lan_sync_bundle(ip, port, &pass).await?;
    let payload = Self::decrypt_sync_bundle_async(encrypted, pass).await?;
    self
      .apply_sync_bundle(app, payload, include_full_config)
      .await
  }

  pub async fn scan_sync_qr_code(&self, app: &AppHandle) -> Result<ScanQrResult, String> {
    let _ = app;
    Err("桌面端请使用加密备份文件或输入局域网同步地址".to_string())
  }

  async fn encrypt_sync_bundle_async(
    payload: crate::sync_bundle::SyncBundlePayload,
    passphrase: String,
  ) -> Result<String, String> {
    tokio::task::spawn_blocking(move || crate::sync_bundle::encrypt_sync_bundle(&payload, &passphrase))
      .await
      .map_err(|e| format!("加密任务中断: {e}"))?
  }

  async fn decrypt_sync_bundle_async(
    bundle_json: String,
    passphrase: String,
  ) -> Result<crate::sync_bundle::SyncBundlePayload, String> {
    tokio::task::spawn_blocking(move || crate::sync_bundle::decrypt_sync_bundle(&bundle_json, &passphrase))
      .await
      .map_err(|e| format!("解密任务中断: {e}"))?
  }

}
