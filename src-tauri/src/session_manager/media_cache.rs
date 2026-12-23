use super::*;

impl SessionManager {
  pub(super) fn detect_media_mime_from_magic(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
      return Some("image/png");
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
      return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
      return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
      return Some("image/webp");
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
      let brand = &bytes[8..12];
      if brand == b"heic" || brand == b"heix" || brand == b"mif1" {
        return Some("image/heic");
      }
      if brand == b"avif" {
        return Some("image/avif");
      }
      return Some("video/mp4");
    }
    if bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) {
      return Some("video/webm");
    }
    if bytes.starts_with(b"ID3") || bytes.starts_with(&[0xff, 0xfb]) {
      return Some("audio/mpeg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
      return Some("audio/wav");
    }
    if bytes.starts_with(b"%PDF-") {
      return Some("application/pdf");
    }
    None
  }

  pub(super) fn safe_media_cache_ext(mime: Option<&str>, name: Option<&str>, url: &str) -> &'static str {
    for raw in [name.unwrap_or(""), url.split(['?', '#']).next().unwrap_or("")] {
      if let Some((_, ext)) = raw.trim().rsplit_once('.') {
        let e = ext.to_ascii_lowercase();
        let matched = match e.as_str() {
          "png" => Some("png"),
          "jpg" | "jpeg" => Some("jpg"),
          "webp" => Some("webp"),
          "gif" => Some("gif"),
          "svg" => Some("svg"),
          "bmp" => Some("bmp"),
          "avif" => Some("avif"),
          "heic" => Some("heic"),
          "heif" => Some("heif"),
          "ico" => Some("ico"),
          "mp4" | "m4v" => Some("mp4"),
          "webm" => Some("webm"),
          "mov" => Some("mov"),
          "mkv" => Some("mkv"),
          "avi" => Some("avi"),
          "mp3" => Some("mp3"),
          "wav" => Some("wav"),
          "ogg" => Some("ogg"),
          "m4a" => Some("m4a"),
          "flac" => Some("flac"),
          "aac" => Some("aac"),
          "opus" => Some("opus"),
          "txt" => Some("txt"),
          "md" | "markdown" => Some("md"),
          "pdf" => Some("pdf"),
          "doc" => Some("doc"),
          "docx" => Some("docx"),
          "xls" => Some("xls"),
          "xlsx" => Some("xlsx"),
          "ppt" => Some("ppt"),
          "pptx" => Some("pptx"),
          "csv" => Some("csv"),
          "tsv" => Some("tsv"),
          "json" => Some("json"),
          "xml" => Some("xml"),
          "yaml" | "yml" => Some("yaml"),
          "log" => Some("log"),
          "html" | "htm" => Some("html"),
          "css" => Some("css"),
          "sql" => Some("sql"),
          "sh" => Some("sh"),
          "toml" => Some("toml"),
          "ini" => Some("ini"),
          "py" => Some("py"),
          "rs" => Some("rs"),
          "ts" => Some("ts"),
          "tsx" => Some("tsx"),
          "js" => Some("js"),
          "jsx" => Some("jsx"),
          "zip" => Some("zip"),
          "7z" => Some("7z"),
          "tar" => Some("tar"),
          "gz" | "tgz" => Some("gz"),
          "rar" => Some("rar"),
          "dmg" => Some("dmg"),
          "exe" => Some("exe"),
          "apk" => Some("apk"),
          "ipa" => Some("ipa"),
          _ => None,
        };
        if let Some(m) = matched {
          return m;
        }
      }
    }
    if let Some(m) = mime.map(|s| s.to_ascii_lowercase()) {
      if m.contains("png") {
        return "png";
      }
      if m.contains("jpeg") || m.contains("jpg") {
        return "jpg";
      }
      if m.contains("webp") {
        return "webp";
      }
      if m.contains("gif") {
        return "gif";
      }
      if m.contains("svg") {
        return "svg";
      }
      if m.contains("mp4") {
        return "mp4";
      }
      if m.contains("webm") {
        return "webm";
      }
      if m.contains("quicktime") {
        return "mov";
      }
      if m.contains("mpeg") && m.starts_with("audio/") {
        return "mp3";
      }
      if m.contains("wav") {
        return "wav";
      }
      if m.contains("pdf") {
        return "pdf";
      }
      if m.contains("json") {
        return "json";
      }
      if m.contains("markdown") {
        return "md";
      }
      if m.contains("csv") {
        return "csv";
      }
      if m.contains("html") {
        return "html";
      }
      if m.starts_with("text/") {
        return "txt";
      }
    }
    "bin"
  }

  pub(crate) fn mime_from_cache_filename(filename: &str) -> &'static str {
    let ext = filename
      .rsplit_once('.')
      .map(|(_, e)| e.to_ascii_lowercase())
      .unwrap_or_default();
    match ext.as_str() {
      "png" => "image/png",
      "jpg" | "jpeg" => "image/jpeg",
      "webp" => "image/webp",
      "gif" => "image/gif",
      "svg" => "image/svg+xml",
      "bmp" => "image/bmp",
      "avif" => "image/avif",
      "heic" => "image/heic",
      "heif" => "image/heif",
      "ico" => "image/x-icon",
      "mp4" | "m4v" => "video/mp4",
      "webm" => "video/webm",
      "mov" => "video/quicktime",
      "mkv" => "video/x-matroska",
      "avi" => "video/x-msvideo",
      "mp3" => "audio/mpeg",
      "wav" => "audio/wav",
      "ogg" | "opus" => "audio/ogg",
      "m4a" => "audio/mp4",
      "flac" => "audio/flac",
      "aac" => "audio/aac",
      "pdf" => "application/pdf",
      "txt" | "log" | "py" | "rs" | "ts" | "tsx" | "js" | "jsx" | "css" | "sql" | "sh" | "toml" | "ini" | "tsv" => {
        "text/plain; charset=utf-8"
      }
      "md" | "markdown" => "text/markdown; charset=utf-8",
      "csv" => "text/csv; charset=utf-8",
      "json" => "application/json; charset=utf-8",
      "xml" => "application/xml; charset=utf-8",
      "html" | "htm" => "text/html; charset=utf-8",
      "yaml" | "yml" => "text/yaml; charset=utf-8",
      "zip" => "application/zip",
      _ => "application/octet-stream",
    }
  }

  #[cfg(desktop)]
  pub(super) fn resolve_markdown_local_path(raw_target: &str) -> Option<std::path::PathBuf> {
    let trimmed = raw_target
      .trim()
      .trim_matches(['<', '>'])
      .split_whitespace()
      .next()
      .unwrap_or("")
      .trim();
    if trimmed.is_empty() {
      return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
      || lower.starts_with("https://")
      || lower.starts_with("mailto:")
      || lower.starts_with("data:")
      || lower.starts_with("javascript:")
      || lower.starts_with('#')
    {
      return None;
    }
    if lower.starts_with("file://") {
      if let Ok(parsed) = url::Url::parse(trimmed) {
        if let Ok(p) = parsed.to_file_path() {
          return Some(p);
        }
      }
      let stripped = trimmed.trim_start_matches("file://");
      return Some(std::path::PathBuf::from(stripped));
    }
    if trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with("~\\") {
      let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(std::path::PathBuf::from)?;
      let rest = trimmed.trim_start_matches('~').trim_start_matches(['/', '\\']);
      return Some(if rest.is_empty() { home } else { home.join(rest) });
    }
    let bytes = trimmed.as_bytes();
    let is_win_abs = bytes.len() >= 3
      && bytes[0].is_ascii_alphabetic()
      && bytes[1] == b':'
      && (bytes[2] == b'\\' || bytes[2] == b'/');
    if trimmed.starts_with('/') || is_win_abs {
      return Some(std::path::PathBuf::from(trimmed));
    }
    None
  }

  #[cfg(desktop)]
  pub(super) fn extract_and_cache_local_markdown_media(
    app_data_dir: &std::path::Path,
    text: &str,
  ) -> (String, Vec<GroupMediaAttachment>) {
    use base64::Engine as _;

    const MAX_LOCAL_FILES: usize = 12;
    const MAX_LOCAL_FILE_BYTES: u64 = 50 * 1024 * 1024;
    let cache_dir = app_data_dir.join("media_cache");
    let mut cache_dir_ready = false;
    let mut seen_paths = HashSet::<std::path::PathBuf>::new();
    let mut out_media = Vec::<GroupMediaAttachment>::new();
    let mut cleaned = String::with_capacity(text.len());
    let mut cursor = 0usize;

    while cursor < text.len() {
      let rest = &text[cursor..];
      let Some(open_rel) = rest.find('[') else {
        cleaned.push_str(rest);
        break;
      };
      let bracket_start = cursor + open_rel;
      let is_image = bracket_start > 0 && text.as_bytes()[bracket_start - 1] == b'!';
      let prefix_start = if is_image { bracket_start - 1 } else { bracket_start };
      cleaned.push_str(&text[cursor..prefix_start]);

      let after_open = &text[bracket_start + 1..];
      let Some(close_bracket_rel) = after_open.find("](") else {
        cleaned.push_str(&text[prefix_start..bracket_start + 1]);
        cursor = bracket_start + 1;
        continue;
      };
      let label = &after_open[..close_bracket_rel];
      if label.contains('\n') || label.contains('[') {
        cleaned.push_str(&text[prefix_start..bracket_start + 1]);
        cursor = bracket_start + 1;
        continue;
      }
      let target_start = bracket_start + 1 + close_bracket_rel + 2;
      let after_paren = &text[target_start..];
      let (raw_target, close_paren_end_rel) = if let Some(inner) = after_paren.strip_prefix('<') {
        if let Some(gt_rel) = inner.find(">)") {
          (&inner[..gt_rel], 1 + gt_rel + 1)
        } else {
          let Some(close_paren_rel) = after_paren.find(')') else {
            cleaned.push_str(&text[prefix_start..bracket_start + 1]);
            cursor = bracket_start + 1;
            continue;
          };
          (&after_paren[..close_paren_rel], close_paren_rel)
        }
      } else {
        let Some(close_paren_rel) = after_paren.find(')') else {
          cleaned.push_str(&text[prefix_start..bracket_start + 1]);
          cursor = bracket_start + 1;
          continue;
        };
        (&after_paren[..close_paren_rel], close_paren_rel)
      };
      if raw_target.contains('\n') {
        cleaned.push_str(&text[prefix_start..bracket_start + 1]);
        cursor = bracket_start + 1;
        continue;
      }
      let token_end = target_start + close_paren_end_rel + 1;
      let full_token = &text[prefix_start..token_end];

      if let Some(path) = Self::resolve_markdown_local_path(raw_target) {
        let meta_ok = std::fs::metadata(&path)
          .ok()
          .filter(|m| m.is_file() && m.len() <= MAX_LOCAL_FILE_BYTES);
        if meta_ok.is_some() {
          let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
          if seen_paths.contains(&canonical) {
            if !is_image {
              cleaned.push_str(label);
            }
            cursor = token_end;
            continue;
          }
          if out_media.len() < MAX_LOCAL_FILES {
            if let Ok(bytes) = std::fs::read(&canonical) {
              if (bytes.len() as u64) <= MAX_LOCAL_FILE_BYTES {
                if !cache_dir_ready {
                  let _ = std::fs::create_dir_all(&cache_dir);
                  cache_dir_ready = true;
                }
                let file_name = canonical
                  .file_name()
                  .map(|s| s.to_string_lossy().to_string())
                  .unwrap_or_else(|| "file.bin".to_string());
                let kind = crate::protocol_client::classify_media_kind("", None, Some(&file_name));
                let ext = Self::safe_media_cache_ext(None, Some(&file_name), "");
                let cache_name = format!("{}.{}", Uuid::new_v4().simple(), ext);
                if std::fs::write(cache_dir.join(&cache_name), &bytes).is_ok() {
                  seen_paths.insert(canonical);
                  let resolved_mime = Self::mime_from_cache_filename(&cache_name).to_string();
                  let text_preview =
                    Self::extract_utf8_text_preview(&bytes, Some(&resolved_mime), Some(&file_name), "");
                  let inline_url = if kind == "image" && bytes.len() <= 256 * 1024 {
                    format!(
                      "data:{};base64,{}",
                      resolved_mime,
                      base64::engine::general_purpose::STANDARD.encode(&bytes)
                    )
                  } else {
                    String::new()
                  };
                  out_media.push(GroupMediaAttachment {
                    kind: kind.to_string(),
                    url: inline_url,
                    mime_type: Some(resolved_mime),
                    name: Some(file_name.clone()),
                    local_path: Some(cache_name),
                    text_preview,
                    size_bytes: Some(bytes.len() as u64),
                    sync_blob_sha256: None,
                  });
                  if !is_image {
                    cleaned.push_str(if label.trim().is_empty() {
                      &file_name
                    } else {
                      label
                    });
                  }
                  cursor = token_end;
                  continue;
                }
              }
            }
          }
        }
      }

      cleaned.push_str(full_token);
      cursor = token_end;
    }

    if !out_media.is_empty() {
      Self::prune_media_cache_dir(&cache_dir);
    }
    let normalized = if out_media.is_empty() {
      text.to_string()
    } else {
      cleaned
        .lines()
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
    };
    (normalized, out_media)
  }

  pub(super) async fn process_reply_text_and_media(
    &self,
    raw_text: String,
    mut remote_media: Vec<GroupMediaAttachment>,
    provider_id: &ProviderId,
    cookie_header: &str,
  ) -> (String, Vec<GroupMediaAttachment>) {
    let app_data_dir = {
      let locked = self.inner.lock().await;
      locked.app_data_dir.clone()
    };
    #[cfg(desktop)]
    let (clean_text, mut all_media) =
      Self::extract_and_cache_local_markdown_media(&app_data_dir, &raw_text);
    #[cfg(not(desktop))]
    let (clean_text, mut all_media) = (raw_text, Vec::<GroupMediaAttachment>::new());

    for item in crate::protocol_client::extract_markdown_media(&clean_text) {
      if !remote_media.iter().any(|m| m.url == item.url) {
        remote_media.push(item);
      }
    }
    if !remote_media.is_empty() {
      let cached_remote =
        Self::cache_group_media_attachments(&app_data_dir, provider_id, cookie_header, remote_media)
      .await;
      all_media.extend(cached_remote);
    }
    (clean_text, all_media)
  }

  pub(super) fn decode_data_url_bytes(raw_url: &str) -> Option<(String, Vec<u8>)> {
    use base64::Engine as _;
    let rest = raw_url.trim().strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    if !meta.to_ascii_lowercase().contains(";base64") {
      return None;
    }
    let mime = meta
      .split(';')
      .next()
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .unwrap_or("application/octet-stream")
      .to_string();
    if payload.len() > 70_000_000 {
      return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD
      .decode(payload.trim())
      .ok()?;
    Some((mime, bytes))
  }

  pub(super) fn extract_utf8_text_preview(
    bytes: &[u8],
    mime: Option<&str>,
    name: Option<&str>,
    url: &str,
  ) -> Option<String> {
    if !crate::protocol_client::is_text_previewable(mime, name, url) {
      return None;
    }
    let slice = if bytes.len() > 32 * 1024 {
      &bytes[..32 * 1024]
    } else {
      bytes
    };
    let text = String::from_utf8_lossy(slice);
    let ctrl_count = text
      .chars()
      .take(512)
      .filter(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
      .count();
    if ctrl_count > 6 {
      return None;
    }
    let clipped: String = text.chars().take(16 * 1024).collect();
    if clipped.trim().is_empty() {
      None
    } else {
      Some(clipped)
    }
  }

  #[cfg(test)]
  pub(super) fn should_send_cookie_for_media_url(provider_id: &ProviderId, target_url: &str) -> bool {
    crate::protocol_client::is_provider_first_party_media_url(provider_id, target_url)
  }

  pub(super) fn prune_media_cache_dir(cache_dir: &Path) {
    let Ok(rd) = std::fs::read_dir(cache_dir) else {
      return;
    };
    let mut entries: Vec<(std::path::PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total_bytes: u64 = 0;
    for ent in rd.flatten() {
      let path = ent.path();
      let Ok(meta) = ent.metadata() else {
        continue;
      };
      if !meta.is_file() {
        continue;
      }
      let len = meta.len();
      let modified = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
      total_bytes = total_bytes.saturating_add(len);
      entries.push((path, len, modified));
    }
    if entries.len() <= 400 && total_bytes <= 1024 * 1024 * 1024 {
      return;
    }
    entries.sort_by_key(|(_, _, modified)| *modified);
    let recent_cutoff = std::time::SystemTime::now()
      .checked_sub(std::time::Duration::from_secs(10 * 60))
      .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    let mut remaining_count = entries.len();
    for (path, len, modified) in entries {
      if remaining_count <= 300 && total_bytes <= 700 * 1024 * 1024 {
        break;
      }
      if modified > recent_cutoff {
        continue;
      }
      if std::fs::remove_file(&path).is_ok() {
        remaining_count = remaining_count.saturating_sub(1);
        total_bytes = total_bytes.saturating_sub(len);
      }
    }
  }

  fn resolve_safe_muse_temp_path(raw_name: &str) -> Option<std::path::PathBuf> {
    let trimmed = raw_name.trim();
    if !trimmed.starts_with("dualdesk-muse-media-")
      || Self::validate_media_cache_filename(trimmed).is_err()
    {
      return None;
    }
    let temp_dir = std::env::temp_dir();
    let candidate = temp_dir.join(trimmed);
    let sym_meta = std::fs::symlink_metadata(&candidate).ok()?;
    if sym_meta.file_type().is_symlink() || !sym_meta.is_file() {
      return None;
    }
    let canon_temp = temp_dir.canonicalize().ok()?;
    let canon_cand = candidate.canonicalize().ok()?;
    if canon_cand.parent() != Some(canon_temp.as_path()) {
      return None;
    }
    Some(canon_cand)
  }

  pub(super) async fn cache_group_media_attachments(
    app_data_dir: &Path,
    provider_id: &ProviderId,
    cookie_header: &str,
    items: Vec<GroupMediaAttachment>,
  ) -> Vec<GroupMediaAttachment> {
    use base64::Engine as _;
    if items.is_empty() {
      return items;
    }
    let cache_dir = app_data_dir.join("media_cache");
    let _ = std::fs::create_dir_all(&cache_dir);
    let mut out = Vec::with_capacity(items.len().min(10));
    let mut wrote_file = false;

    if provider_id.is_muse() {
      for dropped in items.iter().skip(10) {
        if let Some(raw_tmp) = dropped.url.trim().strip_prefix("muse-temp://") {
          if let Some(tmp_path) = Self::resolve_safe_muse_temp_path(raw_tmp) {
            let _ = std::fs::remove_file(&tmp_path);
          }
        }
      }
    }

    for mut item in items.into_iter().take(10) {
      if item.local_path.as_ref().is_some_and(|p| !p.is_empty()) {
        out.push(item);
        continue;
      }
      let trimmed_url = item.url.trim().to_string();
      let mut fetched_mime = item.mime_type.clone();
      let mut bytes_opt: Option<Vec<u8>> = None;

      if let Some(raw_tmp) = trimmed_url.strip_prefix("muse-temp://") {
        if !provider_id.is_muse() {
          item.url.clear();
          continue;
        }
        let Some(tmp_path) = Self::resolve_safe_muse_temp_path(raw_tmp) else {
          item.url.clear();
          continue;
        };
        let Ok(meta) = std::fs::metadata(&tmp_path) else {
          let _ = std::fs::remove_file(&tmp_path);
          item.url.clear();
          continue;
        };
        if !meta.is_file() {
          let _ = std::fs::remove_file(&tmp_path);
          item.url.clear();
          continue;
        }
        let file_len = meta.len();
        let refined_kind = crate::protocol_client::classify_media_kind(
          &trimmed_url,
          fetched_mime.as_deref(),
          item.name.as_deref(),
        );
        if item.kind == "file" || refined_kind != "file" {
          item.kind = refined_kind.to_string();
        }
        let ext = Self::safe_media_cache_ext(
          fetched_mime.as_deref(),
          item.name.as_deref(),
          raw_tmp,
        );
        let cache_name = format!("{}.{}", Uuid::new_v4().simple(), ext);
        let cache_path = cache_dir.join(&cache_name);
        let moved = std::fs::rename(&tmp_path, &cache_path).or_else(|_| {
          std::fs::copy(&tmp_path, &cache_path)?;
          let _ = std::fs::remove_file(&tmp_path);
          Ok::<_, std::io::Error>(())
        });
        if moved.is_ok() {
          wrote_file = true;
          item.local_path = Some(cache_name);
          item.size_bytes = Some(file_len);
          item.mime_type = fetched_mime.clone();
          item.url.clear();
          out.push(item);
        } else {
          let _ = std::fs::remove_file(&tmp_path);
          let _ = std::fs::remove_file(&cache_path);
        }
        continue;
      } else if let Some((mime, bytes)) = Self::decode_data_url_bytes(&trimmed_url) {
        fetched_mime = Some(mime);
        let max_data_bytes = if item.kind == "video" { 50 } else { 15 } * 1024 * 1024;
        if bytes.len() <= max_data_bytes {
          bytes_opt = Some(bytes);
        }
      } else if let Some(mut response) =
        crate::protocol_client::fetch_media_response_with_timeout(
          provider_id,
          cookie_header,
          &trimmed_url,
          if item.kind == "video" { 180 } else { 45 },
        )
        .await
      {
        if let Some(content_type) = response
          .headers()
          .get(reqwest::header::CONTENT_TYPE)
          .and_then(|value| value.to_str().ok())
          .map(|value| value.split(';').next().unwrap_or(value).trim().to_string())
          .filter(|value| !value.is_empty())
        {
          fetched_mime = Some(content_type);
        }
        if item.name.is_none() {
          if let Some(disposition) = response
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|value| value.to_str().ok())
          {
            if let Some(index) = disposition.to_ascii_lowercase().find("filename=") {
              let name = disposition[index + 9..]
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches(['"', '\''])
                .trim();
              if !name.is_empty() {
                item.name = Some(name.to_string());
              }
            }
          }
        }
        let max_bytes = if item.kind == "image" {
          15
        } else if item.kind == "video" {
          200
        } else {
          50
        } * 1024
          * 1024;
        bytes_opt = crate::protocol_client::read_media_bytes(&mut response, max_bytes).await;
      }

      if let Some(bytes) = bytes_opt {
        let missing_or_generic_mime = fetched_mime
          .as_deref()
          .map(str::trim)
          .is_none_or(|m| m.is_empty() || m.eq_ignore_ascii_case("application/octet-stream"));
        if missing_or_generic_mime {
          if let Some(sniffed) = Self::detect_media_mime_from_magic(&bytes) {
            fetched_mime = Some(sniffed.to_string());
          }
        }
        let refined_kind = crate::protocol_client::classify_media_kind(
          &trimmed_url,
          fetched_mime.as_deref(),
          item.name.as_deref(),
        );
        let mime_is_non_media = fetched_mime
          .as_deref()
          .is_some_and(|m| {
            let low = m.trim().to_ascii_lowercase();
            low.starts_with("text/")
              || (!low.starts_with("image/") && !low.starts_with("video/") && !low.starts_with("audio/") && low != "application/octet-stream")
          });
        if item.kind == "file" || refined_kind != "file" || mime_is_non_media {
          item.kind = refined_kind.to_string();
        }
        let ext = Self::safe_media_cache_ext(
          fetched_mime.as_deref(),
          item.name.as_deref(),
          &trimmed_url,
        );
        let cache_name = format!("{}.{}", Uuid::new_v4().simple(), ext);
        let cache_path = cache_dir.join(&cache_name);
        if std::fs::write(&cache_path, &bytes).is_ok() {
          wrote_file = true;
          item.local_path = Some(cache_name);
          item.size_bytes = Some(bytes.len() as u64);
          item.mime_type = fetched_mime.clone();
          if item.text_preview.is_none() {
            item.text_preview = Self::extract_utf8_text_preview(
              &bytes,
              fetched_mime.as_deref(),
              item.name.as_deref(),
              &trimmed_url,
            );
          }
          if item.kind == "image" && bytes.len() <= 256 * 1024 {
            let mime = fetched_mime
              .as_deref()
              .filter(|s| s.starts_with("image/"))
              .unwrap_or("image/png");
            item.url = format!(
              "data:{};base64,{}",
              mime,
              base64::engine::general_purpose::STANDARD.encode(&bytes)
            );
          } else if trimmed_url.starts_with("data:") && (item.kind != "image" || bytes.len() > 256 * 1024) {
            item.url.clear();
          }
        }
      }

      out.push(item);
    }
    if wrote_file {
      Self::prune_media_cache_dir(&cache_dir);
    }
    out
  }

  #[cfg(desktop)]
  pub(super) fn format_cached_attachment_paths(
    app_data_dir: &std::path::Path,
    media: &[GroupMediaAttachment],
    include_cached: bool,
  ) -> Option<String> {
    if media.is_empty() {
      return None;
    }
    let cache_dir = app_data_dir.join("media_cache");
    let lines: Vec<String> = media
      .iter()
      .filter_map(|m| {
        let disp_name = m.name.as_deref().unwrap_or("附件");
        let mime = m.mime_type.as_deref().unwrap_or("application/octet-stream");
        if let Some(abs_path) = m
          .text_preview
          .as_deref()
          .and_then(|s| s.strip_prefix("本地大文件路径："))
          .map(str::trim)
          .filter(|s| !s.is_empty())
        {
          return Some(format!(
            "- {} ({}, {}, 未经 Base64 上传，请使用本地工具读取) => {}",
            disp_name, m.kind, mime, abs_path
          ));
        }
        if !include_cached {
          return None;
        }
        let local_name = m.local_path.as_deref()?.trim();
        if local_name.is_empty() {
          return None;
        }
        let abs = cache_dir.join(local_name);
        Some(format!(
          "- {} ({}, {}) => {}",
          disp_name,
          m.kind,
          mime,
          abs.display()
        ))
      })
      .collect();
    if lines.is_empty() {
      None
    } else {
      Some(format!("[本地附件文件路径]\n{}", lines.join("\n")))
    }
  }

  pub(super) fn cache_user_upload_attachments(
    app_data_dir: &std::path::Path,
    atts: &[crate::protocol_client::DirectUploadAttachment],
  ) -> Result<Vec<GroupMediaAttachment>, String> {
    use base64::Engine as _;
    let cache_dir = app_data_dir.join("media_cache");
    let _ = std::fs::create_dir_all(&cache_dir);
    let mut out = Vec::with_capacity(atts.len());
    for att in atts {
      let raw_mime = att.mime_type.trim();
      let mime_opt = if raw_mime.is_empty() {
        None
      } else {
        Some(raw_mime)
      };
      let kind = crate::protocol_client::classify_media_kind("", mime_opt, Some(&att.name));
      if att.data_base64.trim().is_empty() {
        if let Some(ref abs_path) = att.local_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
          if let Some(raw_cache) = abs_path.strip_prefix("cache:") {
            let safe_name = Self::validate_media_cache_filename(raw_cache)?;
            let path = cache_dir.join(safe_name);
            let meta = std::fs::metadata(&path)
              .map_err(|_| format!("群共享附件「{}」本地缓存不存在或已清理", att.name))?;
            if !meta.is_file() {
              return Err(format!("群共享附件「{}」不是普通文件", att.name));
            }
            let resolved_mime = mime_opt
              .map(ToString::to_string)
              .unwrap_or_else(|| Self::mime_from_cache_filename(safe_name).to_string());
            let resolved_kind = crate::protocol_client::classify_media_kind(
              "",
              Some(&resolved_mime),
              Some(&att.name),
            );
            out.push(GroupMediaAttachment {
              kind: resolved_kind.to_string(),
              url: String::new(),
              mime_type: Some(resolved_mime),
              name: Some(att.name.clone()),
              local_path: Some(safe_name.to_string()),
              text_preview: None,
              size_bytes: Some(meta.len()),
              sync_blob_sha256: None,
            });
            continue;
          }
          let fallback_ext = Self::safe_media_cache_ext(mime_opt, Some(&att.name), &att.name);
          let resolved_mime = mime_opt
            .map(ToString::to_string)
            .unwrap_or_else(|| Self::mime_from_cache_filename(&format!("file.{fallback_ext}")).to_string());
          out.push(GroupMediaAttachment {
            kind: kind.to_string(),
            url: String::new(),
            mime_type: Some(resolved_mime),
            name: Some(att.name.clone()),
            local_path: None,
            text_preview: Some(format!("本地大文件路径：{abs_path}")),
            size_bytes: Some(att.size as u64),
            sync_blob_sha256: None,
          });
          continue;
        }
      }
      let bytes = base64::engine::general_purpose::STANDARD
        .decode(att.data_base64.trim())
        .map_err(|e| format!("解析上传附件「{}」失败: {e}", att.name))?;
      let ext = Self::safe_media_cache_ext(mime_opt, Some(&att.name), &att.name);
      let cache_name = format!("{}.{}", Uuid::new_v4().simple(), ext);
      let cache_path = cache_dir.join(&cache_name);
      std::fs::write(&cache_path, &bytes).map_err(|e| format!("缓存上传附件「{}」失败: {e}", att.name))?;
      let text_preview = att
        .extracted_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(1_500).collect::<String>())
        .or_else(|| Self::extract_utf8_text_preview(&bytes, mime_opt, Some(&att.name), &att.name))
        .or_else(|| crate::doc_extract::extract_attachment_text(att))
        .map(|s| s.chars().take(1_500).collect::<String>());
      let resolved_mime = mime_opt
        .map(ToString::to_string)
        .unwrap_or_else(|| Self::mime_from_cache_filename(&cache_name).to_string());
      let inline_url = if kind == "image" && bytes.len() <= 256 * 1024 {
        format!(
          "data:{};base64,{}",
          resolved_mime,
          base64::engine::general_purpose::STANDARD.encode(&bytes)
        )
      } else {
        String::new()
      };
      out.push(GroupMediaAttachment {
        kind: kind.to_string(),
        url: inline_url,
        mime_type: Some(resolved_mime),
        name: Some(att.name.clone()),
        local_path: Some(cache_name),
        text_preview,
        size_bytes: Some(bytes.len() as u64),
        sync_blob_sha256: None,
      });
    }
    if out.iter().any(|m| m.local_path.is_some()) {
      Self::prune_media_cache_dir(&cache_dir);
    }
    Ok(out)
  }

  fn is_attachable_media(m: &GroupMediaAttachment) -> bool {
    m.local_path
      .as_deref()
      .is_some_and(|s| !s.trim().is_empty())
      || m
        .text_preview
        .as_deref()
        .is_some_and(|s| s.trim().starts_with("本地大文件路径："))
  }

  fn collect_message_chain_media(
    group: &GroupChatRecord,
    root_msg_id: &str,
    out: &mut Vec<GroupMediaAttachment>,
    seen: &mut HashSet<String>,
  ) {
    const MAX_CHAIN_MEDIA: usize = 6;
    if out.len() >= MAX_CHAIN_MEDIA {
      return;
    }
    let mut queue: Vec<&str> = vec![root_msg_id];
    let mut visited_msgs: HashSet<&str> = HashSet::from([root_msg_id]);
    let mut idx = 0usize;
    while let Some(cur_id) = queue.get(idx).copied() {
      idx += 1;
      let Some(msg) = group.messages.iter().find(|m| m.id == cur_id) else {
        continue;
      };
      for m in &msg.media {
        if out.len() >= MAX_CHAIN_MEDIA {
          return;
        }
        if !Self::is_attachable_media(m) {
          continue;
        }
        let dedup_key = if let Some(lp) = m
          .local_path
          .as_deref()
          .map(str::trim)
          .filter(|s| !s.is_empty())
        {
          format!("lp:{lp}")
        } else if let Some(raw_abs) = m
          .text_preview
          .as_deref()
          .and_then(|s| s.strip_prefix("本地大文件路径："))
          .map(str::trim)
          .filter(|s| !s.is_empty())
        {
          format!("abs:{raw_abs}")
        } else if !m.url.trim().is_empty() {
          format!("url:{}", m.url.trim())
        } else if let Some(name) = m
          .name
          .as_deref()
          .map(str::trim)
          .filter(|s| !s.is_empty())
        {
          format!("name:{name}")
        } else {
          continue;
        };
        if seen.insert(dedup_key) {
          out.push(m.clone());
        }
      }
      for followup in &group.messages {
        if followup.role == "assistant"
          && followup.reply_to_id.as_deref() == Some(cur_id)
          && visited_msgs.insert(followup.id.as_str())
        {
          queue.push(followup.id.as_str());
        }
      }
    }
  }

  pub(super) fn load_cached_attachments_from_media(
    app_data_dir: &std::path::Path,
    items: &[GroupMediaAttachment],
    load_bytes: bool,
  ) -> Vec<(crate::protocol_client::DirectUploadAttachment, std::path::PathBuf)> {
    use base64::Engine as _;
    const MAX_SINGLE_BYTES: u64 = 50 * 1024 * 1024;
    const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
    const MAX_STREAM_LOCAL_BYTES: u64 = 200 * 1024 * 1024;
    if items.is_empty() {
      return Vec::new();
    }
    let cache_dir = app_data_dir.join("media_cache");
    let mut out = Vec::new();
    let mut total_bytes: u64 = 0;
    for item in items {
      let Some(ref local_name) = item.local_path else {
        #[cfg(desktop)]
        if let Some(raw_abs) = item
          .text_preview
          .as_deref()
          .and_then(|s| s.strip_prefix("本地大文件路径："))
          .map(str::trim)
          .filter(|s| !s.is_empty())
        {
          let abs_path = std::path::PathBuf::from(raw_abs);
          if let Ok(meta) = std::fs::metadata(&abs_path) {
            if meta.is_file() {
              let name = item
                .name
                .clone()
                .or_else(|| abs_path.file_name().map(|s| s.to_string_lossy().to_string()))
                .unwrap_or_else(|| "file.bin".to_string());
              let mime_type = item
                .mime_type
                .clone()
                .unwrap_or_else(|| Self::mime_from_cache_filename(&name).to_string());
              out.push((
                crate::protocol_client::DirectUploadAttachment {
                  name,
                  mime_type,
                  size: meta.len() as usize,
                  data_base64: String::new(),
                  local_path: Some(raw_abs.to_string()),
                  extracted_text: None,
                },
                abs_path,
              ));
            }
          }
        }
        continue;
      };
      if Self::validate_media_cache_filename(local_name).is_err() {
        continue;
      }
      let path = cache_dir.join(local_name);
      let Ok(meta) = std::fs::metadata(&path) else {
        continue;
      };
      if !meta.is_file() || meta.len() > MAX_STREAM_LOCAL_BYTES {
        continue;
      }
      let (size, data_base64) = if load_bytes {
        if meta.len() <= MAX_SINGLE_BYTES && total_bytes.saturating_add(meta.len()) <= MAX_TOTAL_BYTES {
          let Ok(bytes) = std::fs::read(&path) else {
            continue;
          };
          if (bytes.len() as u64) > MAX_SINGLE_BYTES
            || total_bytes.saturating_add(bytes.len() as u64) > MAX_TOTAL_BYTES
          {
            #[cfg(desktop)]
            {
              (meta.len() as usize, String::new())
            }
            #[cfg(not(desktop))]
            {
              continue;
            }
          } else {
            total_bytes = total_bytes.saturating_add(bytes.len() as u64);
            (
              bytes.len(),
              base64::engine::general_purpose::STANDARD.encode(&bytes),
            )
          }
        } else {
          #[cfg(desktop)]
          {
            (meta.len() as usize, String::new())
          }
          #[cfg(not(desktop))]
          {
            continue;
          }
        }
      } else {
        (meta.len() as usize, String::new())
      };
      let name = item
        .name
        .clone()
        .unwrap_or_else(|| local_name.clone());
      let mime_type = item
        .mime_type
        .clone()
        .unwrap_or_else(|| Self::mime_from_cache_filename(local_name).to_string());
      out.push((
        crate::protocol_client::DirectUploadAttachment {
          name,
          mime_type,
          size,
          data_base64,
          local_path: Some(path.to_string_lossy().to_string()),
          extracted_text: item
            .text_preview
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with("本地大文件路径："))
            .map(ToString::to_string),
        },
        path,
      ));
    }
    out
  }

  pub(super) async fn load_turn_attachments_for_msg(
    &self,
    group_id: &str,
    msg_id: &str,
    user_msg_id: &str,
    hop_depth: u8,
    load_bytes: bool,
  ) -> Vec<(crate::protocol_client::DirectUploadAttachment, std::path::PathBuf)> {
    let (app_data_dir, collected) = {
      let locked = self.inner.lock().await;
      let Some(grp) = locked.store.group_chats.iter().find(|g| g.id == group_id) else {
        return Vec::new();
      };
      let mut out: Vec<GroupMediaAttachment> = Vec::new();
      let mut seen: HashSet<String> = HashSet::new();
      let msg_opt = grp.messages.iter().find(|m| m.id == msg_id);
      let user_msg_opt = grp.messages.iter().find(|m| m.id == user_msg_id);
      let user_reply_to_id = user_msg_opt
        .and_then(|m| m.reply_to_id.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
      let task_kind = msg_opt
        .and_then(|m| m.task.as_deref())
        .map(|t| t.kind);
      let effective_hop = msg_opt.map(|m| m.hop_depth).unwrap_or(hop_depth);

      if effective_hop == 0 {
        Self::collect_message_chain_media(grp, user_msg_id, &mut out, &mut seen);
        if let Some(rid) = user_reply_to_id {
          Self::collect_message_chain_media(grp, rid, &mut out, &mut seen);
        }
        if grp.workflow_mode == GroupWorkflowMode::Review {
          for m in &grp.messages {
            if m.id == msg_id {
              break;
            }
            if m.role == "assistant"
              && m.status == GroupReplyStatus::Done
              && m
                .task
                .as_deref()
                .is_some_and(|t| t.user_msg_id == user_msg_id)
            {
              Self::collect_message_chain_media(grp, &m.id, &mut out, &mut seen);
            }
          }
        }
        if grp.cross_member_context && out.is_empty() {
          let member_pairs: Vec<(AccountKey, String)> = grp
            .members
            .iter()
            .filter_map(|mk| {
              let alias = Self::resolve_member_alias_locked(&locked, mk)?;
              Some((mk.clone(), alias))
            })
            .collect();
          let user_text_lower = user_msg_opt
            .map(|m| Self::strip_routing_mentions(&m.content, &member_pairs).to_lowercase())
            .unwrap_or_default();
          let target_base = msg_opt
            .and_then(|m| m.sender.as_ref())
            .map(base_account_key);
          let cutoff = grp
            .messages
            .iter()
            .position(|m| m.id == msg_id)
            .unwrap_or(grp.messages.len());
          let mut seen_members: HashSet<AccountKey> = HashSet::new();
          for mk in &grp.members {
            let bmk = base_account_key(mk);
            if target_base.as_ref() == Some(&bmk) || !seen_members.insert(bmk) {
              continue;
            }
            let Some(alias) = Self::resolve_member_alias_locked(&locked, mk) else {
              continue;
            };
            let alias_clean = alias.trim().to_lowercase();
            if alias_clean.chars().count() < 2 || !user_text_lower.contains(&alias_clean) {
              continue;
            }
            if let Some(latest) = grp.messages[..cutoff].iter().rev().find(|m| {
              m.role == "assistant"
                && m.id != msg_id
                && m.status == GroupReplyStatus::Done
                && m.sender.as_ref().is_some_and(|s| s == mk)
                && m.media.iter().any(Self::is_attachable_media)
            }) {
              Self::collect_message_chain_media(grp, &latest.id, &mut out, &mut seen);
            }
          }
        }
      } else {
        match task_kind {
          Some(GroupTaskKind::CommanderWorker) => {
            if effective_hop == 1 {
              Self::collect_message_chain_media(grp, user_msg_id, &mut out, &mut seen);
              if let Some(rid) = user_reply_to_id {
                Self::collect_message_chain_media(grp, rid, &mut out, &mut seen);
              }
              for m in &grp.messages {
                if m.hop_depth == 0
                  && m
                    .task
                    .as_deref()
                    .is_some_and(|t| t.user_msg_id == user_msg_id && t.kind == GroupTaskKind::CommanderPlan)
                {
                  Self::collect_message_chain_media(grp, &m.id, &mut out, &mut seen);
                }
              }
            } else {
              let prev_round = effective_hop.saturating_sub(1);
              for m in &grp.messages {
                if m.hop_depth == prev_round
                  && m.task.as_deref().is_some_and(|t| {
                    t.user_msg_id == user_msg_id
                      && matches!(
                        t.kind,
                        GroupTaskKind::CommanderWorker | GroupTaskKind::CommanderSummary
                      )
                  })
                {
                  Self::collect_message_chain_media(grp, &m.id, &mut out, &mut seen);
                }
              }
              if out.is_empty() {
                Self::collect_message_chain_media(grp, user_msg_id, &mut out, &mut seen);
                if let Some(rid) = user_reply_to_id {
                  Self::collect_message_chain_media(grp, rid, &mut out, &mut seen);
                }
              }
            }
          }
          Some(GroupTaskKind::CommanderSummary) => {
            for m in &grp.messages {
              if m.hop_depth == effective_hop
                && m.status == GroupReplyStatus::Done
                && m.task.as_deref().is_some_and(|t| {
                  t.user_msg_id == user_msg_id && t.kind == GroupTaskKind::CommanderWorker
                })
              {
                Self::collect_message_chain_media(grp, &m.id, &mut out, &mut seen);
              }
            }
            if out.is_empty() && effective_hop > 1 {
              for r in (1..effective_hop).rev() {
                for m in &grp.messages {
                  if m.hop_depth == r
                    && m.status == GroupReplyStatus::Done
                    && m.task.as_deref().is_some_and(|t| {
                      t.user_msg_id == user_msg_id
                        && matches!(
                          t.kind,
                          GroupTaskKind::CommanderWorker | GroupTaskKind::CommanderSummary
                        )
                    })
                  {
                    Self::collect_message_chain_media(grp, &m.id, &mut out, &mut seen);
                  }
                }
                if !out.is_empty() {
                  break;
                }
              }
            }
            if out.is_empty() {
              Self::collect_message_chain_media(grp, user_msg_id, &mut out, &mut seen);
              if let Some(rid) = user_reply_to_id {
                Self::collect_message_chain_media(grp, rid, &mut out, &mut seen);
              }
            }
          }
          Some(GroupTaskKind::A2aRelay) => {
            let source_id_opt = msg_opt
              .and_then(|m| m.task.as_deref())
              .and_then(|t| t.source_msg_id.as_deref())
              .map(str::trim)
              .filter(|s| !s.is_empty())
              .map(ToString::to_string)
              .or_else(|| {
                let prev_hop = effective_hop.saturating_sub(1);
                grp
                  .messages
                  .iter()
                  .rev()
                  .find(|m| {
                    m.role == "assistant"
                      && m.hop_depth == prev_hop
                      && m.id != msg_id
                      && m
                        .task
                        .as_deref()
                        .is_some_and(|t| t.user_msg_id == user_msg_id)
                  })
                  .map(|m| m.id.clone())
              });
            if let Some(src_id) = source_id_opt {
              Self::collect_message_chain_media(grp, &src_id, &mut out, &mut seen);
            }
            if out.is_empty() {
              if effective_hop == 1 {
                Self::collect_message_chain_media(grp, user_msg_id, &mut out, &mut seen);
              } else {
                for cand in grp.messages.iter().rev() {
                  if cand.role != "assistant"
                    || cand.id == msg_id
                    || cand.hop_depth >= effective_hop
                  {
                    continue;
                  }
                  if !cand
                    .task
                    .as_deref()
                    .is_some_and(|t| t.user_msg_id == user_msg_id)
                  {
                    continue;
                  }
                  Self::collect_message_chain_media(grp, &cand.id, &mut out, &mut seen);
                  if !out.is_empty() {
                    break;
                  }
                }
                if out.is_empty() {
                  Self::collect_message_chain_media(grp, user_msg_id, &mut out, &mut seen);
                }
              }
            }
          }
          _ => {
            if effective_hop == 1
              && msg_opt
                .and_then(|m| m.stage_label.as_deref())
                .is_some_and(|lbl| lbl.starts_with("指挥派单 · R1"))
            {
              Self::collect_message_chain_media(grp, user_msg_id, &mut out, &mut seen);
            }
          }
        }
      }
      (locked.app_data_dir.clone(), out)
    };
    if collected.is_empty() {
      return Vec::new();
    }
    tokio::task::spawn_blocking(move || {
      Self::load_cached_attachments_from_media(&app_data_dir, &collected, load_bytes)
    })
    .await
    .unwrap_or_default()
  }

  pub(super) fn validate_media_cache_filename(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
      || trimmed.contains('/')
      || trimmed.contains('\\')
      || trimmed.contains(':')
      || trimmed.contains("..")
      || trimmed.starts_with('.')
    {
      return Err("无效的缓存文件名".to_string());
    }
    let mut comps = std::path::Path::new(trimmed).components();
    match (comps.next(), comps.next()) {
      (Some(std::path::Component::Normal(_)), None) => Ok(trimmed),
      _ => Err("无效的缓存文件名".to_string()),
    }
  }

  pub(super) async fn ensure_media_cache_file_local(
    &self,
    _app: &AppHandle,
    safe_name: &str,
  ) -> Result<PathBuf, String> {
    let locked = self.inner.lock().await;
    let path = locked.app_data_dir.join("media_cache").join(safe_name);
    if path.exists() {
      Ok(path)
    } else {
      Err("缓存媒体文件不存在".to_string())
    }
  }

  pub async fn load_cached_media(
    &self,
    app: &AppHandle,
    cache_file: String,
  ) -> Result<CachedMediaPayload, String> {
    use base64::Engine as _;
    let safe_name = Self::validate_media_cache_filename(&cache_file)?.to_string();
    let path = self.ensure_media_cache_file_local(app, &safe_name).await?;
    let meta = std::fs::metadata(&path).map_err(|_| "缓存媒体文件不存在".to_string())?;
    if meta.len() > 26 * 1024 * 1024 {
      return Err("缓存文件体积过大，请使用保存功能到本地查看".to_string());
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("读取缓存媒体失败: {e}"))?;
    let mime_type = Self::mime_from_cache_filename(&safe_name).to_string();
    let text_content = Self::extract_utf8_text_preview(
      &bytes,
      Some(mime_type.as_str()),
      Some(safe_name.as_str()),
      &safe_name,
    )
    .or_else(|| {
      let tmp_att = crate::protocol_client::DirectUploadAttachment {
        name: safe_name.clone(),
        mime_type: mime_type.clone(),
        data_base64: String::new(),
        size: bytes.len(),
        local_path: Some(path.to_string_lossy().into_owned()),
        extracted_text: None,
      };
      crate::doc_extract::extract_attachment_text(&tmp_att)
    });
    Ok(CachedMediaPayload {
      filename: safe_name,
      mime_type,
      size_bytes: bytes.len() as u64,
      data_base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
      text_content,
    })
  }

  pub async fn save_cached_media_to_downloads(
    &self,
    app: &AppHandle,
    cache_file: String,
    suggested_name: Option<String>,
  ) -> Result<String, String> {
    let safe_cache = Self::validate_media_cache_filename(&cache_file)?;
    let src_path = self.ensure_media_cache_file_local(app, safe_cache).await?;
    let ext = safe_cache.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("bin");
    let desired_name = suggested_name
      .as_deref()
      .map(str::trim)
      .filter(|name| !name.is_empty())
      .unwrap_or(safe_cache);
    let mut filename = Self::sanitize_download_filename(desired_name);
    if !filename.contains('.') {
      filename.push('.');
      filename.push_str(ext);
    }

    #[cfg(not(desktop))]
    {
      let _ = (app, src_path, filename);
      Err("保存媒体仅支持桌面端".to_string())
    }

    #[cfg(desktop)]
    {
      let directory = self
        .configured_download_directory()
        .or_else(|| app.path().download_dir().ok().filter(|path| path.is_dir()))
        .or_else(|| app.path().desktop_dir().ok())
        .or_else(|| app.path().app_data_dir().ok())
        .ok_or_else(|| "无法获取下载目录".to_string())?;
      let dest = tauri::async_runtime::spawn_blocking(move || {
        Self::copy_download_file(&src_path, &directory, &filename)
      })
      .await
      .map_err(|err| err.to_string())?
      .map_err(|err| format!("保存文件失败: {err}"))?;
      let _ = platform::reveal_path_in_file_manager(&dest);
      Ok(dest.to_string_lossy().into_owned())
    }
  }

  pub async fn save_media_url_to_downloads(
    &self,
    app: &AppHandle,
    raw_url: String,
    suggested_name: Option<String>,
    mime_type: Option<String>,
    provider_id: Option<String>,
    account_uuid: Option<String>,
  ) -> Result<String, String> {
    let trimmed = raw_url.trim().to_string();
    if trimmed.is_empty() {
      return Err("媒体地址为空".to_string());
    }
    let mut fetched_mime = mime_type
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(ToString::to_string);
    let mut desired_name = suggested_name
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
      .map(ToString::to_string);
    let max_bytes: usize = 200 * 1024 * 1024;

    let bytes = if let Some((mime, data)) = Self::decode_data_url_bytes(&trimmed) {
      if data.len() > max_bytes {
        return Err("媒体文件超过 200MB 上限".to_string());
      }
      fetched_mime = Some(mime);
      data
    } else if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
      let mut resolved_pid = provider_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(ProviderId::parse);
      let mut base_key: Option<AccountKey> = None;
      if let (Some(pid), Some(uid)) = (
        resolved_pid.clone(),
        account_uuid
          .as_deref()
          .map(str::trim)
          .filter(|s| !s.is_empty()),
      ) {
        let locked = self.inner.lock().await;
        if let Some(acc) = locked
          .store
          .accounts
          .iter()
          .find(|a| a.provider_id == pid && a.uuid == uid)
          .cloned()
        {
          let _ = &acc;
          base_key = Some(base_account_key(&AccountKey {
            provider_id: pid,
            uuid: uid.to_string(),
          }));
        }
      }
      let cookie_header = if let Some(ref key) = base_key {
        self.read_protocol_cookie_header_for_key(app, key).await.unwrap_or_default()
      } else {
        String::new()
      };
      let pid_for_fetch = resolved_pid.take().unwrap_or_else(ProviderId::muse);
      let mut resp = crate::protocol_client::fetch_media_response_with_timeout(
        &pid_for_fetch,
        cookie_header.as_str(),
        &trimmed,
        120,
      )
      .await
      .ok_or_else(|| "下载媒体失败，请检查网络或登录后重试".to_string())?;
      if let Some(content_type) = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(';').next().unwrap_or(value).trim().to_string())
        .filter(|value| !value.is_empty())
      {
        fetched_mime = Some(content_type);
      }
      if desired_name.is_none() {
        if let Some(disposition) = resp
          .headers()
          .get(reqwest::header::CONTENT_DISPOSITION)
          .and_then(|value| value.to_str().ok())
        {
          if let Some(index) = disposition.to_ascii_lowercase().find("filename=") {
            let name = disposition[index + 9..]
              .split(';')
              .next()
              .unwrap_or("")
              .trim()
              .trim_matches(['"', '\''])
              .trim();
            if !name.is_empty() {
              desired_name = Some(name.to_string());
            }
          }
        }
      }
      crate::protocol_client::read_media_bytes(&mut resp, max_bytes)
        .await
        .ok_or_else(|| "读取媒体数据失败或文件超过 200MB 上限".to_string())?
    } else {
      return Err("不支持的媒体链接协议".to_string());
    };

    let ext = Self::safe_media_cache_ext(
      fetched_mime.as_deref(),
      desired_name.as_deref(),
      &trimmed,
    );
    let raw_filename = desired_name
      .as_deref()
      .unwrap_or("media");
    let mut filename = Self::sanitize_download_filename(raw_filename);
    if !filename.contains('.') {
      filename.push('.');
      filename.push_str(ext);
    }

    #[cfg(not(desktop))]
    {
      let _ = (app, filename, bytes);
      Err("保存媒体仅支持桌面端".to_string())
    }

    #[cfg(desktop)]
    {
      let directory = self
        .configured_download_directory()
        .or_else(|| app.path().download_dir().ok().filter(|path| path.is_dir()))
        .or_else(|| app.path().desktop_dir().ok())
        .or_else(|| app.path().app_data_dir().ok())
        .ok_or_else(|| "无法获取下载目录".to_string())?;
      let dest = tauri::async_runtime::spawn_blocking(move || {
        Self::write_download_file(&directory, &filename, |output| {
          use std::io::Write;
          output.write_all(&bytes)
        })
      })
      .await
      .map_err(|err| err.to_string())?
      .map_err(|err| format!("保存文件失败: {err}"))?;
      let _ = platform::reveal_path_in_file_manager(&dest);
      Ok(dest.to_string_lossy().into_owned())
    }
  }



  #[cfg(desktop)]
  pub(super) fn copy_download_file(source: &Path, directory: &Path, filename: &str) -> std::io::Result<PathBuf> {
    let mut input = std::fs::File::open(source)?;
    Self::write_download_file(directory, filename, |output| {
      std::io::copy(&mut input, output).map(|_| ())
    })
  }

  #[cfg(desktop)]
  pub(super) fn write_download_file(
    directory: &Path,
    filename: &str,
    write_contents: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
  ) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(directory)?;
    let stem = Path::new(filename)
      .file_stem()
      .and_then(|stem| stem.to_str())
      .unwrap_or(filename);
    let suffix = Path::new(filename)
      .extension()
      .and_then(|ext| ext.to_str())
      .map_or(String::new(), |ext| format!(".{ext}"));
    let mut counter = 0;
    loop {
      let destination = if counter == 0 {
        directory.join(filename)
      } else {
        directory.join(format!("{stem} ({counter}){suffix}"))
      };
      match std::fs::OpenOptions::new().write(true).create_new(true).open(&destination) {
        Ok(mut output) => {
          if let Err(err) = write_contents(&mut output) {
            drop(output);
            let _ = std::fs::remove_file(&destination);
            return Err(err);
          }
          return Ok(destination);
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => counter += 1,
        Err(err) => return Err(err),
      }
    }
  }








  pub(super) fn cancel_group_muse_watcher(&self, muse_uuid: &str, group_id: &str) {
    if let Ok(mut map) = self.group_muse_watchers.lock() {
      if let Some(tx) = map.remove(&(muse_uuid.to_string(), group_id.to_string())) {
        let _ = tx.send(true);
      }
    }
  }

  pub(super) fn cancel_group_muse_watchers_for_group(&self, group_id: &str) {
    if let Ok(mut map) = self.group_muse_watchers.lock() {
      let keys_to_remove: Vec<(String, String)> = map
        .keys()
        .filter(|(_, gid)| gid == group_id)
        .cloned()
        .collect();
      for k in keys_to_remove {
        if let Some(tx) = map.remove(&k) {
          let _ = tx.send(true);
        }
      }
    }
  }

  #[allow(clippy::too_many_arguments)]
  pub(super) fn spawn_group_muse_followup_watcher(
    self: &Arc<Self>,
    app: &AppHandle,
    group_id: String,
    muse_uuid: String,
    initial_msg_id: String,
    session_id: String,
    initial_reply_text: String,
    initial_media_count: usize,
    ignored_approval_id: Option<String>,
    max_watch_secs: u64,
    cookie_header: String,
  ) {
    let clean_sid = session_id.trim().to_string();
    if clean_sid.is_empty() || cookie_header.trim().is_empty() {
      return;
    }
    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    let watcher_key = (muse_uuid.clone(), group_id.clone());
    if let Ok(mut map) = self.group_muse_watchers.lock() {
      if let Some(old_tx) = map.insert(watcher_key.clone(), cancel_tx.clone()) {
        let _ = old_tx.send(true);
      }
    }

    let mgr = Arc::clone(self);
    let app_h = app.clone();
    let mut ignored_approvals = std::collections::HashSet::new();
    if let Some(aid) = ignored_approval_id
      .as_deref()
      .map(str::trim)
      .filter(|s| !s.is_empty())
    {
      ignored_approvals.insert(aid.to_string());
    }
    tauri::async_runtime::spawn(async move {
      let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
      let p_ck = cookie_header.clone();
      let p_sid = clean_sid.clone();
      let p_text = initial_reply_text.clone();
      let poller_handle = tauri::async_runtime::spawn(async move {
        crate::protocol_muse::run_muse_session_followup_watcher(
          p_ck,
          p_sid,
          p_text,
          initial_media_count,
          ignored_approvals,
          max_watch_secs,
          cancel_rx,
          ev_tx,
        )
        .await;
      });

      while let Some(ev) = ev_rx.recv().await {
        match ev {
          crate::protocol_muse::MuseFollowupEvent::Completed { text, media } => {
            let (clean_text, cached_media) = mgr
              .process_reply_text_and_media(text, media, &ProviderId::muse(), &cookie_header)
              .await;
            if clean_text.trim().is_empty() && cached_media.is_empty() {
              continue;
            }
            let mut emitted_snap: Option<ManagerSnapshot> = None;
            let mut msg_missing = false;
            {
              let mut locked = mgr.inner.lock().await;
              if let Some(g) = locked.store.group_chats.iter_mut().find(|g| g.id == group_id) {
                if let Some(existing) = g.messages.iter_mut().find(|gm| gm.id == initial_msg_id) {
                  let mut mutated = false;
                  if !clean_text.trim().is_empty() && clean_text.trim() != existing.content.trim() {
                    existing.content = clean_text;
                    mutated = true;
                  }
                  for new_item in cached_media {
                    let dup = existing.media.iter().any(|em| {
                      em.local_path
                        .as_ref()
                        .zip(new_item.local_path.as_ref())
                        .is_some_and(|(a, b)| a == b)
                        || (!em.url.is_empty() && em.url == new_item.url)
                    });
                    if !dup {
                      existing.media.push(new_item);
                      mutated = true;
                    }
                  }
                  if mutated {
                    existing.status = GroupReplyStatus::Done;
                    existing.error = None;
                    existing.pending_approval = None;
                    locked.persist_or_notify(MessageWrites::All);
                    emitted_snap = Some(Self::snapshot_from_locked(&locked));
                  }
                } else {
                  msg_missing = true;
                }
              } else {
                msg_missing = true;
              }
            }
            if let Some(snap) = emitted_snap {
              mgr.emit_snapshot(&app_h, &snap);
            }
            if msg_missing {
              let _ = cancel_tx.send(true);
              break;
            }
          }
          crate::protocol_muse::MuseFollowupEvent::NeedsApproval { approval } => {
            mgr
              .update_group_message_approval_state(
                &app_h,
                &group_id,
                &initial_msg_id,
                GroupReplyStatus::WaitingApproval,
                None,
                Some(None),
                Some(Some(approval)),
                true,
              )
              .await;
            break;
          }
        }
      }

      let _ = poller_handle.await;
      if let Ok(mut map) = mgr.group_muse_watchers.lock() {
        if let Some(cur_tx) = map.get(&watcher_key) {
          if cur_tx.same_channel(&cancel_tx) {
            map.remove(&watcher_key);
          }
        }
      }
    });
  }


  pub(super) async fn update_group_message_media(
    self: &Arc<Self>,
    app: &AppHandle,
    group_id: &str,
    msg_id: &str,
    media: Vec<crate::storage::GroupMediaAttachment>,
  ) {
    if media.is_empty() {
      return;
    }
    let snap = {
      let mut locked = self.inner.lock().await;
      let Some(g) = locked.store.group_chats.iter_mut().find(|g| g.id == group_id) else {
        return;
      };
      let Some(m) = g.messages.iter_mut().find(|m| m.id == msg_id) else {
        return;
      };
      m.media = media;
      if let Err(error) = locked.persist_message(msg_id) {
        locked.notice = Some(error);
      }
      Self::snapshot_from_locked(&locked)
    };
    self.emit_snapshot(app, &snap);
  }
}
