use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteAdapterConfig {
  pub id: String,
  pub name: String,
  #[serde(default)]
  pub host_patterns: Vec<String>,
  #[serde(default)]
  pub composer_selectors: Vec<String>,
  #[serde(default)]
  pub send_button_selectors: Vec<String>,
  #[serde(default)]
  pub stop_button_selectors: Vec<String>,
  #[serde(default)]
  pub message_list_selectors: Vec<String>,
  #[serde(default)]
  pub assistant_message_selectors: Vec<String>,
  #[serde(default)]
  pub new_chat_selectors: Vec<String>,
  #[serde(default)]
  pub new_chat_url: Option<String>,
  #[serde(default)]
  pub thread_url_patterns: Vec<String>,
  #[serde(default)]
  pub transient_status_words: Vec<String>,
  #[serde(default)]
  pub chat_api_patterns: Vec<String>,
  #[serde(default)]
  pub prefer_enter_submit: bool,
  #[serde(default)]
  pub async_agent: bool,
}

fn svec(items: &[&str]) -> Vec<String> {
  items.iter().map(|s| (*s).to_string()).collect()
}

pub fn builtin_site_adapters() -> Vec<SiteAdapterConfig> {
  vec![
    SiteAdapterConfig {
      id: "muse".to_string(),
      name: "Muse · Meta".to_string(),
      host_patterns: svec(&["muse.ai", "*.muse.ai"]),
      composer_selectors: svec(&[
        "textarea[placeholder*=\"消息\"]",
        "textarea[placeholder*=\"message\" i]",
        "textarea",
      ]),
      send_button_selectors: svec(&[
        "button[aria-label*=\"发送\"]",
        "button[title*=\"发送\"]",
        "button[aria-label*=\"Send\" i]",
        "button[title*=\"Send\" i]",
        "button[type=\"submit\"]",
      ]),
      stop_button_selectors: svec(&[
        "button[aria-label*=\"停止\"]",
        "button[data-testid*=\"stop\" i]",
      ]),
      message_list_selectors: svec(&["[data-testid=\"message-list\"]"]),
      assistant_message_selectors: svec(&[
        "[data-message-author-role=\"assistant\"]",
        "[data-testid*=\"assistant\" i]",
      ]),
      new_chat_selectors: Vec::new(),
      new_chat_url: None,
      thread_url_patterns: Vec::new(),
      transient_status_words: svec(&[
        "正在预热",
        "预热中",
        "空闲中",
        "已连接",
        "连接中",
        "正在连接",
        "仍在发送中",
        "发送中",
        "努力工作中",
        "工作中",
        "努力思考中",
        "检索中",
        "正在检索",
        "正在回复",
        "回复中",
        "正在分析",
        "分析中",
        "正在查询",
        "查询中",
        "正在处理",
        "处理中",
        "正在生成",
        "生成中",
        "正在准备",
        "准备中",
        "搜索中",
        "正在搜索",
        "正在搜索网页",
        "正在联网搜索",
        "Researching channels",
        "Researching",
        "Searching",
        "加载中",
        "待命中",
      ]),
      chat_api_patterns: svec(&["/api/", "/events", "/chat", "/view"]),
      prefer_enter_submit: false,
      async_agent: true,
    },
  ]
}

/// 双号台只有 Muse 一个站点：适配器为内置 Muse 规则，
/// 不再支持自定义站点覆盖文件。
pub fn muse_site_adapter() -> SiteAdapterConfig {
  builtin_site_adapters()
    .into_iter()
    .next()
    .expect("muse adapter")
}

pub fn resolve_adapter_for_host(_host: &str) -> SiteAdapterConfig {
  muse_site_adapter()
}

#[cfg(desktop)]
pub const NET_HOOK_INIT_JS: &str = r#"(() => {
  try {
    if (window !== window.top) return;
    if (window.__maamNet && window.__maamNet.installed) return;
    const state = {
      installed: true,
      seq: 0,
      entries: [],
      wsLastAt: 0,
      wsText: '',
      wsEvents: [],
      esLastAt: 0,
      esText: ''
    };
    window.__maamNet = state;

    const TELEMETRY_RE = /google-analytics|googletagmanager|\/_mp\/|\/cdn-cgi\/rum|\/otlp\/|\/pixel\/|\/billing\/summary|\/unread-count|\/consent\/status|\/client-ip|\.(?:js|css|png|jpg|jpeg|svg|woff2?|ico)(?:\?|$)/i;
    const UPLOAD_URL_RE = /\/(?:fs\/|upload|files\/|attachments?\/|media\/|presign|blob)/i;
    const isBinaryBody = (body) => {
      if (!body) return false;
      try {
        if (typeof FormData !== 'undefined' && body instanceof FormData) return true;
        if (typeof Blob !== 'undefined' && body instanceof Blob) return true;
        if (body instanceof ArrayBuffer || ArrayBuffer.isView(body)) return true;
        if (typeof ReadableStream !== 'undefined' && body instanceof ReadableStream) return true;
      } catch (_) {}
      return false;
    };
    const isSameOrApiOrigin = (rawUrl) => {
      try {
        const u = new URL(rawUrl, location.origin);
        return u.origin === location.origin;
      } catch (_) {
        return false;
      }
    };
    const pushEntry = (entry) => {
      state.entries.push(entry);
      if (state.entries.length > 40) {
        state.entries.splice(0, state.entries.length - 40);
      }
    };

    const pickTextFromJson = (obj) => {
      if (!obj || typeof obj !== 'object') return '';
      if (Array.isArray(obj.choices) && obj.choices[0]) {
        const c = obj.choices[0];
        if (c.delta && typeof c.delta.content === 'string') return c.delta.content;
        if (c.message && typeof c.message.content === 'string') return c.message.content;
        if (typeof c.text === 'string') return c.text;
      }
      if (obj.delta && typeof obj.delta.text === 'string') return obj.delta.text;
      if (obj.type === 'content_block_delta' && obj.delta && typeof obj.delta.text === 'string') return obj.delta.text;
      if (obj.o === 'append' && typeof obj.v === 'string') return obj.v;
      if (obj.message && obj.message.author && obj.message.author.role === 'assistant' && obj.message.content && Array.isArray(obj.message.content.parts)) {
        const joined = obj.message.content.parts.filter((p) => typeof p === 'string').join('');
        if (joined) return '\x00REPLACE:' + joined;
      }
      if (typeof obj.completion === 'string') return obj.completion;
      if (typeof obj.delta === 'string') return obj.delta;
      if (typeof obj.text === 'string' && !obj.role) return obj.text;
      if (typeof obj.answer === 'string') return obj.answer;
      if (typeof obj.reply === 'string') return obj.reply;
      return '';
    };

    const consumeStream = async (resp, entry) => {
      let reader = null;
      let hitLimit = false;
      try {
        reader = resp.body && resp.body.getReader ? resp.body.getReader() : null;
        if (!reader) {
          entry.done = true;
          return;
        }
        const decoder = new TextDecoder('utf-8', { fatal: false });
        let buf = '';
        let totalBytes = 0;
        let isSseMode = entry.contentType.includes('event-stream');
        while (true) {
          if (totalBytes >= 262144) {
            hitLimit = true;
            break;
          }
          const { done, value } = await reader.read();
          if (done) break;
          if (!value || !value.byteLength) continue;
          totalBytes += value.byteLength;
          entry.updatedAt = Date.now();
          const chunk = decoder.decode(value, { stream: true });
          buf += chunk;
          if (!isSseMode && chunk.includes('data:')) {
            isSseMode = true;
            entry.isStream = true;
          }
          if (isSseMode) {
            const lines = buf.split(/\r?\n/);
            buf = lines.pop() || '';
            for (const rawLine of lines) {
              const line = rawLine.trim();
              if (!line.startsWith('data:')) continue;
              const payload = line.slice(5).trim();
              if (!payload) continue;
              if (payload === '[DONE]') {
                entry.done = true;
                continue;
              }
              try {
                const parsed = JSON.parse(payload);
                const piece = pickTextFromJson(parsed);
                if (piece.startsWith('\x00REPLACE:')) {
                  entry.text = piece.slice(9);
                } else if (piece) {
                  entry.text += piece;
                }
              } catch (_) {}
            }
          }
        }
        if (!entry.text && buf.trim()) {
          try {
            const parsed = JSON.parse(buf.trim());
            const piece = pickTextFromJson(parsed);
            if (piece.startsWith('\x00REPLACE:')) {
              entry.text = piece.slice(9);
            } else if (piece) {
              entry.text = piece;
            }
          } catch (_) {}
        }
        entry.done = true;
        entry.updatedAt = Date.now();
      } catch (_) {
        entry.done = true;
        entry.updatedAt = Date.now();
      } finally {
        if (reader) {
          if (hitLimit) {
            try { await reader.cancel(); } catch (_) {}
          }
          try { reader.releaseLock(); } catch (_) {}
        }
      }
    };

    if (typeof window.fetch === 'function') {
      const origFetch = window.fetch.bind(window);
      window.fetch = function(input, init) {
        let url = '';
        let method = 'GET';
        let skipInspect = false;
        try {
          url = typeof input === 'string' ? input : (input && input.url ? String(input.url) : '');
          method = ((init && init.method) || (input && input.method) || 'GET').toUpperCase();
          skipInspect = !url || TELEMETRY_RE.test(url) || method === 'PUT' || isBinaryBody(init && init.body) || UPLOAD_URL_RE.test(url) || !isSameOrApiOrigin(url);
        } catch (_) {
          skipInspect = true;
        }
        const p = origFetch(input, init);
        try {
          if (skipInspect) return p;
          const startedAt = Date.now();
          const entry = {
            id: ++state.seq,
            url: url.slice(0, 220),
            method,
            startedAt,
            updatedAt: startedAt,
            elapsedMs: 0,
            status: 0,
            contentType: '',
            isStream: false,
            done: false,
            text: '',
            errorSnippet: ''
          };
          pushEntry(entry);
          p.then((resp) => {
            try {
              if (!resp || resp.bodyUsed) { entry.done = true; return; }
              const nowTs = Date.now();
              entry.status = resp.status || 0;
              entry.updatedAt = nowTs;
              entry.elapsedMs = nowTs - startedAt;
              const ct = (resp.headers && resp.headers.get ? (resp.headers.get('content-type') || '') : '').toLowerCase();
              entry.contentType = ct;
              if (entry.status >= 400 && resp.clone) {
                resp.clone().text().then((t) => {
                  entry.errorSnippet = (t || '').replace(/\s+/g, ' ').trim().slice(0, 240);
                  entry.done = true;
                  entry.updatedAt = Date.now();
                }).catch(() => { entry.done = true; });
                return;
              }
              const looksStream = !ct.includes('octet-stream') && (ct.includes('event-stream') || ct.includes('ndjson') || ct.includes('stream'));
              const looksChatPost = method === 'POST' && (ct.includes('json') || ct.includes('text') || looksStream);
              if (resp.ok && resp.clone && method === 'POST' && looksStream) {
                entry.isStream = true;
                void consumeStream(resp.clone(), entry);
                return;
              }
              if (resp.ok && resp.clone && method === 'POST' && looksChatPost) {
                const isApiJson = url.includes('/api/') && ct.includes('json');
                resp.clone().text().then((raw) => {
                  try {
                    const sliced = (raw || '').slice(0, 262144).trim();
                    if (sliced) {
                      const d = JSON.parse(sliced);
                      if (d && typeof d === 'object') {
                        const piece = pickTextFromJson(d);
                        if (piece.startsWith('\x00REPLACE:')) entry.text = piece.slice(9);
                        else if (piece) entry.text += piece;
                        if (isApiJson) {
                          const hasErr = Boolean(d.error || d.errors || d.code || d.ok === false || d.authenticated === false);
                          if (hasErr || url.includes('/api/session') || url.includes('/api/auth/')) {
                            entry.errorSnippet = JSON.stringify({
                              keys: Object.keys(d).slice(0, 12),
                              error: d.error,
                              errors: d.errors,
                              code: d.code,
                              message: d.message,
                              status: d.status,
                              vm_resolution_issue: d.vm_resolution_issue,
                              ok: d.ok,
                              authenticated: d.authenticated
                            }).slice(0, 240);
                          }
                        }
                      }
                    }
                  } catch (_) {}
                  entry.done = true;
                  entry.updatedAt = Date.now();
                }).catch(() => { entry.done = true; });
                return;
              }
              if (resp.clone && url.includes('/api/') && ct.includes('json')) {
                resp.clone().json().then((d) => {
                  if (d && typeof d === 'object') {
                    const hasErr = Boolean(d.error || d.errors || d.code || d.ok === false || d.authenticated === false);
                    if (hasErr || url.includes('/api/session') || url.includes('/api/auth/')) {
                      entry.errorSnippet = JSON.stringify({
                        keys: Object.keys(d).slice(0, 12),
                        error: d.error,
                        errors: d.errors,
                        code: d.code,
                        message: d.message,
                        status: d.status,
                        vm_resolution_issue: d.vm_resolution_issue,
                        ok: d.ok,
                        authenticated: d.authenticated
                      }).slice(0, 240);
                    }
                  }
                }).catch(() => {});
              }
              entry.done = true;
            } catch (_) {
              entry.done = true;
            }
          }).catch((err) => {
            const nowTs = Date.now();
            entry.done = true;
            entry.updatedAt = nowTs;
            entry.elapsedMs = nowTs - startedAt;
            entry.errorSnippet = String(err || '').slice(0, 200);
          });
        } catch (_) {}
        return p;
      };
    }

    if (typeof window.EventSource === 'function') {
      const OrigES = window.EventSource;
      window.EventSource = new Proxy(OrigES, {
        construct(target, args, newTarget) {
          const es = Reflect.construct(target, args, newTarget);
          try {
            const u = String(args && args[0] ? args[0] : '');
            if (!TELEMETRY_RE.test(u)) {
              es.addEventListener('message', (ev) => {
                state.esLastAt = Date.now();
                const raw = String(ev && ev.data ? ev.data : '').trim();
                if (!raw || raw === '[DONE]') return;
                try {
                  const parsed = JSON.parse(raw);
                  const piece = pickTextFromJson(parsed);
                  if (piece.startsWith('\x00REPLACE:')) state.esText = piece.slice(9);
                  else if (piece) state.esText += piece;
                } catch (_) {}
              });
            }
          } catch (_) {}
          return es;
        }
      });
    }

    const netHost = (location.hostname || '').toLowerCase();
    const skipWsHook = ['muse.ai', 'museai.com', 'metaaivm.com', 'ecto1usercontent.com', 'metaaiusercontent.com', 'meta-agents-apps.workers.dev', 'd2wd4rtwmj1kpu.cloudfront.net', 'hatch.ai', 'meta.ai', 'meta.com'].some((d) => netHost === d || netHost.endsWith('.' + d));
    if (!skipWsHook && typeof window.WebSocket === 'function') {
      const OrigWS = window.WebSocket;
      window.WebSocket = new Proxy(OrigWS, {
        construct(target, args, newTarget) {
          const ws = Reflect.construct(target, args, newTarget);
          try {
            const u = String(args && args[0] ? args[0] : '');
            if (!TELEMETRY_RE.test(u)) {
              state.wsEvents.push({ t: 'open', u: u.slice(0, 120) });
              if (state.wsEvents.length > 10) state.wsEvents.shift();
              ws.addEventListener('error', () => {
                state.wsEvents.push({ t: 'err', u: u.slice(0, 120) });
                if (state.wsEvents.length > 10) state.wsEvents.shift();
              });
              ws.addEventListener('close', (ev) => {
                state.wsEvents.push({ t: 'close', code: ev && ev.code, reason: ev && ev.reason });
                if (state.wsEvents.length > 10) state.wsEvents.shift();
              });
              ws.addEventListener('message', (ev) => {
                state.wsLastAt = Date.now();
                if (typeof ev.data === 'string' && ev.data.startsWith('{')) {
                  try {
                    const parsed = JSON.parse(ev.data);
                    const piece = pickTextFromJson(parsed);
                    if (piece.startsWith('\x00REPLACE:')) state.wsText = piece.slice(9);
                    else if (piece && piece.length <= 32000) state.wsText += piece;
                  } catch (_) {}
                }
              });
            }
          } catch (_) {}
          return ws;
        }
      });
    }
  } catch (_) {}
})()"#;

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn resolves_muse_adapter() {
    assert_eq!(resolve_adapter_for_host("muse.ai").id, "muse");
    assert_eq!(builtin_site_adapters().len(), 1);
  }
}
