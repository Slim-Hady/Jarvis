//! Zero-setup native Chrome DevTools Protocol (CDP) browser controller (`ADR-BB-04`).
//!
//! Controls Microsoft Edge, Google Chrome, Chromium, or Brave automatically over
//! loopback `127.0.0.1:9222` with **zero manual extension installation** and a
//! persistent profile (`~/.local/share/jarvis/browser-profile/`) so logins stay saved.
//!
//! Security invariant (`FR-11`): Password fields (`type="password"`) are strictly
//! excluded from DOM inspection and automated typing.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::{debug, info, warn};

use crate::browser_bridge::{BrowserElementInfo, BrowserStateSnapshot, BrowserTabInfo};
use crate::providers::openai_compat::shared_http_client;

pub const CDP_PORT: u16 = 9222;

/// Non-blocking (`<= 25 ms`) check for whether a CDP browser is already listening on `127.0.0.1:9222`.
pub fn is_cdp_port_open_fast() -> bool {
    let addr: std::net::SocketAddr = ([127, 0, 0, 1], CDP_PORT).into();
    std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(25)).is_ok()
}

/// Detects an installed Chromium-family browser binary that natively supports CDP.
pub fn find_cdp_browser_binary() -> Option<(String, PathBuf)> {
    #[cfg(target_os = "linux")]
    let candidates: &[(&str, &[&str])] = &[
        ("Microsoft Edge", &["microsoft-edge", "microsoft-edge-stable", "/usr/bin/microsoft-edge"]),
        ("Google Chrome", &["google-chrome", "google-chrome-stable", "/usr/bin/google-chrome"]),
        ("Chromium", &["chromium", "chromium-browser", "/usr/bin/chromium"]),
        ("Brave", &["brave-browser", "brave", "/usr/bin/brave-browser"]),
    ];

    #[cfg(target_os = "windows")]
    let candidates: &[(&str, &[&str])] = &[
        (
            "Microsoft Edge",
            &[
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
                r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            ],
        ),
        (
            "Google Chrome",
            &[
                r"C:\Program Files\Google\Chrome\Application\chrome.exe",
                r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
            ],
        ),
    ];

    #[cfg(target_os = "macos")]
    let candidates: &[(&str, &[&str])] = &[
        ("Google Chrome", &["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"]),
        ("Microsoft Edge", &["/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"]),
        ("Brave", &["/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"]),
    ];

    for (label, bins) in candidates {
        for bin in *bins {
            let p = PathBuf::from(bin);
            if p.is_file() {
                return Some(((*label).to_string(), p));
            }
            if let Ok(path_var) = std::env::var("PATH") {
                for dir in std::env::split_paths(&path_var) {
                    let full = dir.join(bin);
                    if full.is_file() {
                        return Some(((*label).to_string(), full));
                    }
                }
            }
        }
    }
    None
}

#[derive(Clone, Debug)]
struct CdpTarget {
    id: String,
    title: String,
    url: String,
    ws_url: String,
}

/// Checks if a CDP browser is already listening on `127.0.0.1:9222` and returns its page tabs.
async fn list_cdp_targets() -> Option<Vec<CdpTarget>> {
    let url = format!("http://127.0.0.1:{CDP_PORT}/json/list");
    let resp = shared_http_client()
        .get(&url)
        .timeout(Duration::from_millis(600))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.text().await.ok()?;
    let arr: Vec<Value> = serde_json::from_str(&body).ok()?;

    let mut targets = Vec::new();
    for item in arr {
        if item.get("type").and_then(Value::as_str) != Some("page") {
            continue;
        }
        let id = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let title = item.get("title").and_then(Value::as_str).unwrap_or("").to_string();
        let url = item.get("url").and_then(Value::as_str).unwrap_or("").to_string();
        let ws_url = item
            .get("webSocketDebuggerUrl")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !id.is_empty() && !ws_url.is_empty() && !url.starts_with("devtools://") {
            targets.push(CdpTarget {
                id,
                title,
                url,
                ws_url,
            });
        }
    }
    Some(targets)
}

/// Returns the browser name if a CDP session is currently reachable on `127.0.0.1:9222`.
pub async fn cdp_connected_browser_name() -> Option<String> {
    let url = format!("http://127.0.0.1:{CDP_PORT}/json/version");
    let resp = shared_http_client()
        .get(&url)
        .timeout(Duration::from_millis(350))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.text().await.ok()?;
    let val: Value = serde_json::from_str(&body).ok()?;
    let raw = val.get("Browser").and_then(Value::as_str).unwrap_or("Chromium CDP");
    if raw.contains("Edg") {
        Some("Microsoft Edge (Auto CDP)".to_string())
    } else if raw.contains("Chrome") {
        Some("Chrome (Auto CDP)".to_string())
    } else {
        Some(format!("{raw} (Auto CDP)"))
    }
}

/// Launches the installed Chromium-family browser automatically with remote debugging on
/// `127.0.0.1:9222` and a persistent Jarvis profile directory (`profile_dir`).
pub async fn ensure_cdp_browser_running(
    profile_dir: &Path,
    initial_url: Option<&str>,
) -> Result<String, String> {
    if let Some(name) = cdp_connected_browser_name().await {
        return Ok(name);
    }

    let (label, bin) = find_cdp_browser_binary().ok_or_else(|| {
        "No Chromium-compatible browser (Edge, Chrome, Chromium, or Brave) found for automatic browser control."
            .to_string()
    })?;

    std::fs::create_dir_all(profile_dir)
        .map_err(|e| format!("Failed to create browser profile dir: {e}"))?;

    let mut cmd = Command::new(&bin);
    cmd.args([
        format!("--remote-debugging-port={CDP_PORT}"),
        format!("--user-data-dir={}", profile_dir.display()),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--remote-allow-origins=*".to_string(),
        "--password-store=basic".to_string(),
    ]);
    if let Some(u) = initial_url.filter(|s| !s.trim().is_empty()) {
        cmd.arg(u);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    info!(
        target: "jarvis::cdp",
        browser = %label,
        port = CDP_PORT,
        "launching zero-setup CDP-controlled browser"
    );
    cmd.spawn()
        .map_err(|e| format!("Failed to launch {label}: {e}"))?;

    // Wait up to 4.5s for CDP HTTP endpoint to come up cleanly.
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if let Some(name) = cdp_connected_browser_name().await {
            return Ok(name);
        }
    }

    Err(format!(
        "Launched {label}, but its DevTools bridge on port {CDP_PORT} did not respond in time."
    ))
}

/// Inspects live open tabs and visible clickable controls in the active CDP tab.
pub async fn cdp_get_state() -> Option<BrowserStateSnapshot> {
    let targets = list_cdp_targets().await?;
    if targets.is_empty() {
        return None;
    }

    // CDP returns the most recently active tab first in `/json/list`.
    let active = &targets[0];
    let tabs: Vec<BrowserTabInfo> = targets
        .iter()
        .enumerate()
        .map(|(i, t)| BrowserTabInfo {
            id: i as i64 + 1,
            title: t.title.clone(),
            url: t.url.clone(),
            active: i == 0,
        })
        .collect();

    let mut elements = Vec::new();
    let mut page_excerpt = String::new();

    if active.url.starts_with("http://") || active.url.starts_with("https://") {
        if let Ok(val) = cdp_eval_json(&active.ws_url, JS_INSPECT_DOM).await {
            if let Some(arr) = val.get("elements").and_then(Value::as_array) {
                for item in arr {
                    if let Ok(el) = serde_json::from_value::<BrowserElementInfo>(item.clone()) {
                        elements.push(el);
                    }
                }
            }
            if let Some(ex) = val.get("page_excerpt").and_then(Value::as_str) {
                page_excerpt = ex.to_string();
            }
        }
    }

    Some(BrowserStateSnapshot {
        tabs,
        active_url: active.url.clone(),
        active_title: active.title.clone(),
        elements,
        page_excerpt,
    })
}

/// Executes any Jarvis browser command natively over CDP (`127.0.0.1:9222`),
/// automatically starting the managed browser if needed on `new_tab` / `navigate`.
pub async fn cdp_execute_command(
    cmd: &str,
    args: &Value,
    profile_dir: &Path,
) -> Result<Value, String> {
    match cmd {
        "new_tab" => {
            let raw = args.get("url").and_then(Value::as_str).unwrap_or("").trim();
            let normalized = if raw.is_empty() {
                "about:blank".to_string()
            } else if raw.contains("://") || raw.starts_with("about:") {
                raw.to_string()
            } else {
                format!("https://{raw}")
            };

            let was_running = cdp_connected_browser_name().await.is_some();
            if !was_running {
                ensure_cdp_browser_running(
                    profile_dir,
                    if normalized == "about:blank" {
                        None
                    } else {
                        Some(normalized.as_str())
                    },
                )
                .await?;
                return Ok(json!({ "url": normalized }));
            }

            let new_tab_endpoint = if normalized == "about:blank" {
                format!("http://127.0.0.1:{CDP_PORT}/json/new")
            } else {
                format!("http://127.0.0.1:{CDP_PORT}/json/new?{normalized}")
            };
            let resp = shared_http_client()
                .put(&new_tab_endpoint)
                .timeout(Duration::from_secs(4))
                .send()
                .await
                .map_err(|e| format!("Failed to open new CDP tab: {e}"))?;
            if !resp.status().is_success() {
                // Older Chromium builds accept GET on /json/new
                let _ = shared_http_client().get(&new_tab_endpoint).send().await;
            }
            Ok(json!({ "url": normalized }))
        }

        "switch_tab" => {
            let q = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let targets = list_cdp_targets()
                .await
                .ok_or_else(|| "Jarvis browser is not open yet.".to_string())?;
            let found = targets
                .iter()
                .find(|t| {
                    t.title.to_ascii_lowercase().contains(&q)
                        || t.url.to_ascii_lowercase().contains(&q)
                })
                .ok_or_else(|| format!("No open tab matches \"{q}\"."))?;
            let activate_url = format!("http://127.0.0.1:{CDP_PORT}/json/activate/{}", found.id);
            let _ = shared_http_client().get(&activate_url).send().await;
            Ok(json!({ "title": found.title, "url": found.url }))
        }

        "close_tab" => {
            let q = args
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let targets = list_cdp_targets()
                .await
                .ok_or_else(|| "Jarvis browser is not open yet.".to_string())?;
            let target = if q.is_empty() {
                targets.first()
            } else {
                targets.iter().find(|t| {
                    t.title.to_ascii_lowercase().contains(&q)
                        || t.url.to_ascii_lowercase().contains(&q)
                })
            }
            .ok_or_else(|| "No matching open tab found to close.".to_string())?;
            let close_url = format!("http://127.0.0.1:{CDP_PORT}/json/close/{}", target.id);
            let _ = shared_http_client().get(&close_url).send().await;
            Ok(json!({ "closed": if target.title.is_empty() { &target.url } else { &target.title } }))
        }

        "navigate" => {
            let raw = args.get("url").and_then(Value::as_str).unwrap_or("").trim();
            if raw.is_empty() {
                return Err("Navigation URL is empty.".to_string());
            }
            let url = if raw.contains("://") || raw.starts_with("about:") {
                raw.to_string()
            } else {
                format!("https://{raw}")
            };
            let was_running = cdp_connected_browser_name().await.is_some();
            if !was_running {
                ensure_cdp_browser_running(profile_dir, Some(&url)).await?;
                return Ok(json!({ "url": url }));
            }
            let targets = list_cdp_targets()
                .await
                .ok_or_else(|| "No active browser tab found.".to_string())?;
            let active = targets
                .first()
                .ok_or_else(|| "No active browser tab found.".to_string())?;
            let _ = cdp_rpc_call(&active.ws_url, "Page.navigate", json!({ "url": url })).await?;
            Ok(json!({ "url": url }))
        }

        "click" => {
            let targets = list_cdp_targets()
                .await
                .ok_or_else(|| "No Jarvis-controlled browser is open yet. Say 'Open X' or click Launch Browser first.".to_string())?;
            let active = targets
                .first()
                .ok_or_else(|| "No active browser tab found.".to_string())?;
            let target_str = args.get("target").and_then(Value::as_str).unwrap_or("");
            let index_val = args.get("index").and_then(Value::as_u64);
            let js = format!(
                "((target, index) => {{ {JS_HELPERS} \
                 const items = collectInteractiveElements(); \
                 const found = findBestElement(items, target, index); \
                 if (!found) return {{ ok: false, error: 'Could not find a visible ' + (target || index) + ' button or link on this page.' }}; \
                 found.el.scrollIntoView({{ behavior: 'smooth', block: 'center' }}); \
                 found.el.focus(); \
                 found.el.click(); \
                 return {{ ok: true, clicked: found.label, tag: found.tag }}; \
                 }})({}, {})",
                serde_json::to_string(target_str).unwrap_or_else(|_| "\"\"".to_string()),
                index_val
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "null".to_string())
            );
            let res = cdp_eval_json(&active.ws_url, &js).await?;
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(res)
            } else {
                Err(res
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Could not find element to click on this page.")
                    .to_string())
            }
        }

        "scroll" => {
            let targets = list_cdp_targets()
                .await
                .ok_or_else(|| "No Jarvis-controlled browser is open.".to_string())?;
            let active = targets
                .first()
                .ok_or_else(|| "No active browser tab found.".to_string())?;
            let dir = args.get("direction").and_then(Value::as_str).unwrap_or("down");
            let js = format!(
                "(() => {{ const d = {}; \
                 if (d === 'top') window.scrollTo({{top:0,behavior:'smooth'}}); \
                 else if (d === 'bottom') window.scrollTo({{top:document.body.scrollHeight,behavior:'smooth'}}); \
                 else if (d === 'up') window.scrollBy({{top:-Math.round(window.innerHeight*0.75),behavior:'smooth'}}); \
                 else window.scrollBy({{top:Math.round(window.innerHeight*0.75),behavior:'smooth'}}); \
                 return {{ ok: true, direction: d }}; }})()",
                serde_json::to_string(dir).unwrap_or_else(|_| "\"down\"".to_string())
            );
            cdp_eval_json(&active.ws_url, &js).await
        }

        "history" => {
            let targets = list_cdp_targets()
                .await
                .ok_or_else(|| "No Jarvis-controlled browser is open.".to_string())?;
            let active = targets
                .first()
                .ok_or_else(|| "No active browser tab found.".to_string())?;
            let dir = args.get("direction").and_then(Value::as_str).unwrap_or("back");
            let js = match dir {
                "forward" => "(() => { history.forward(); return { ok: true }; })()",
                "reload" => "(() => { location.reload(); return { ok: true }; })()",
                _ => "(() => { history.back(); return { ok: true }; })()",
            };
            cdp_eval_json(&active.ws_url, js).await
        }

        "read_page" => {
            let targets = list_cdp_targets()
                .await
                .ok_or_else(|| "No Jarvis-controlled browser is open.".to_string())?;
            let active = targets
                .first()
                .ok_or_else(|| "No active browser tab found.".to_string())?;
            let max_chars = args.get("max_chars").and_then(Value::as_u64).unwrap_or(2800);
            let js = format!(
                "(() => ({{ title: document.title, url: location.href, text: ((document.body && document.body.innerText) || '').replace(/\\s+/g, ' ').trim().slice(0, {max_chars}) }}))()"
            );
            cdp_eval_json(&active.ws_url, &js).await
        }

        "screenshot" => {
            let targets = list_cdp_targets()
                .await
                .ok_or_else(|| "No Jarvis-controlled browser is open.".to_string())?;
            let active = targets
                .first()
                .ok_or_else(|| "No active browser tab found.".to_string())?;
            let shot = cdp_rpc_call(
                &active.ws_url,
                "Page.captureScreenshot",
                json!({ "format": "jpeg", "quality": 65 }),
            )
            .await?;
            let b64 = shot
                .get("data")
                .and_then(Value::as_str)
                .ok_or_else(|| "CDP Page.captureScreenshot returned no image data.".to_string())?;
            Ok(json!({
                "title": active.title,
                "url": active.url,
                "data_url": format!("data:image/jpeg;base64,{b64}"),
            }))
        }

        "type_text" => {
            let targets = list_cdp_targets()
                .await
                .ok_or_else(|| "No Jarvis-controlled browser is open.".to_string())?;
            let active = targets
                .first()
                .ok_or_else(|| "No active browser tab found.".to_string())?;
            let text = args.get("text").and_then(Value::as_str).unwrap_or("");
            let target = args.get("target").and_then(Value::as_str).unwrap_or("");
            let submit = args.get("submit").and_then(Value::as_bool).unwrap_or(false);
            let js = format!(
                "((target, text, submit) => {{ {JS_HELPERS} \
                 const inputs = Array.from(document.querySelectorAll(\"input:not([type='password']):not([type='hidden']), textarea, [contenteditable='true']\")).filter(isVisible); \
                 let el = document.activeElement; \
                 if (target) {{ const q = target.toLowerCase(); el = inputs.find(i => extractLabel(i).toLowerCase().includes(q)) || el; }} \
                 else if (!el || el === document.body) {{ el = inputs[0] || null; }} \
                 if (!el || (el.tagName === 'INPUT' && (el.type || '').toLowerCase() === 'password')) return {{ ok: false, error: 'No editable text field found.' }}; \
                 el.focus(); \
                 if (el.isContentEditable) {{ el.textContent = text; el.dispatchEvent(new Event('input', {{bubbles:true}})); }} \
                 else {{ el.value = text; el.dispatchEvent(new Event('input', {{bubbles:true}})); el.dispatchEvent(new Event('change', {{bubbles:true}})); }} \
                 if (submit) {{ el.dispatchEvent(new KeyboardEvent('keydown', {{key:'Enter',code:'Enter',bubbles:true}})); if (el.form && el.form.requestSubmit) el.form.requestSubmit(); }} \
                 return {{ ok: true, typed: text }}; \
                 }})({}, {}, {})",
                serde_json::to_string(target).unwrap_or_else(|_| "\"\"".to_string()),
                serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string()),
                if submit { "true" } else { "false" }
            );
            let res = cdp_eval_json(&active.ws_url, &js).await?;
            if res.get("ok").and_then(Value::as_bool) == Some(true) {
                Ok(res)
            } else {
                Err(res
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Failed to type text into page.")
                    .to_string())
            }
        }

        _ => Err(format!("Unsupported CDP command: {cmd}")),
    }
}

/// Evaluates a JS expression returning a JSON-serializable object via `Runtime.evaluate`.
async fn cdp_eval_json(ws_url: &str, expression: &str) -> Result<Value, String> {
    let result = cdp_rpc_call(
        ws_url,
        "Runtime.evaluate",
        json!({
            "expression": expression,
            "returnByValue": true,
            "awaitPromise": false,
        }),
    )
    .await?;

    if let Some(exc) = result.get("exceptionDetails") {
        let desc = exc
            .pointer("/exception/description")
            .and_then(Value::as_str)
            .unwrap_or("JS evaluation error");
        return Err(desc.to_string());
    }

    Ok(result
        .pointer("/result/value")
        .cloned()
        .unwrap_or(Value::Null))
}

/// Minimal pure-Rust RFC-6455 WebSocket client executing one CDP JSON-RPC call over localhost.
async fn cdp_rpc_call(ws_url: &str, method: &str, params: Value) -> Result<Value, String> {
    let without_scheme = ws_url
        .strip_prefix("ws://")
        .ok_or_else(|| format!("Invalid CDP ws URL: {ws_url}"))?;
    let (host_port, path) = match without_scheme.find('/') {
        Some(idx) => (&without_scheme[..idx], &without_scheme[idx..]),
        None => (without_scheme, "/"),
    };

    let mut stream = tokio::time::timeout(Duration::from_secs(3), TcpStream::connect(host_port))
        .await
        .map_err(|_| "CDP WebSocket connect timed out".to_string())?
        .map_err(|e| format!("CDP WebSocket connect failed: {e}"))?;

    let req = format!(
        "GET {path} HTTP/1.1\r\n\
         Host: {host_port}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| format!("CDP handshake write failed: {e}"))?;

    // Read HTTP 101 response headers.
    let mut hdr_buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    loop {
        tokio::time::timeout(Duration::from_secs(3), stream.read_exact(&mut byte))
            .await
            .map_err(|_| "CDP handshake read timed out".to_string())?
            .map_err(|e| format!("CDP handshake read failed: {e}"))?;
        hdr_buf.push(byte[0]);
        if hdr_buf.ends_with(b"\r\n\r\n") {
            break;
        }
        if hdr_buf.len() > 8192 {
            return Err("CDP HTTP response header too large".to_string());
        }
    }

    let hdr_str = String::from_utf8_lossy(&hdr_buf);
    if !hdr_str.contains("101") {
        return Err(format!(
            "CDP WebSocket upgrade rejected: {}",
            hdr_str.lines().next().unwrap_or("")
        ));
    }

    // Send masked RFC-6455 client text frame (`id: 1`).
    let payload = json!({
        "id": 1,
        "method": method,
        "params": params,
    })
    .to_string();
    let frame = encode_masked_client_frame(payload.as_bytes());
    stream
        .write_all(&frame)
        .await
        .map_err(|e| format!("CDP frame write failed: {e}"))?;

    // Read frames until we get the response for `id: 1`.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while tokio::time::Instant::now() < deadline {
        let Some((opcode, data)) = read_server_ws_frame(&mut stream, deadline).await? else {
            break;
        };
        if opcode == 0x8 {
            break;
        }
        if opcode == 0x1 {
            let text = String::from_utf8_lossy(&data);
            if let Ok(val) = serde_json::from_str::<Value>(&text) {
                if val.get("id").and_then(Value::as_u64) == Some(1) {
                    if let Some(err) = val.get("error") {
                        let msg = err
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("CDP method error");
                        return Err(msg.to_string());
                    }
                    debug!(target: "jarvis::cdp", method, "cdp rpc succeeded");
                    return Ok(val.get("result").cloned().unwrap_or(Value::Null));
                }
            }
        }
    }

    warn!(target: "jarvis::cdp", method, "cdp rpc timed out waiting for reply");
    Err(format!("CDP call '{method}' timed out."))
}

fn encode_masked_client_frame(payload: &[u8]) -> Vec<u8> {
    let mask = [0x4Au8, 0x61, 0x72, 0x76];
    let len = payload.len();
    let mut out = Vec::with_capacity(len + 14);
    out.push(0x81); // FIN + Text
    if len <= 125 {
        out.push(0x80 | (len as u8));
    } else if len <= 65535 {
        out.push(0x80 | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    out.extend_from_slice(&mask);
    for (i, &b) in payload.iter().enumerate() {
        out.push(b ^ mask[i % 4]);
    }
    out
}

async fn read_server_ws_frame(
    stream: &mut TcpStream,
    deadline: tokio::time::Instant,
) -> Result<Option<(u8, Vec<u8>)>, String> {
    let mut hdr = [0u8; 2];
    match tokio::time::timeout_at(deadline, stream.read_exact(&mut hdr)).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Ok(Err(e)) => return Err(format!("CDP frame header error: {e}")),
        Err(_) => return Err("CDP frame read timed out".to_string()),
    }

    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = (hdr[1] & 0x7F) as usize;

    if len == 126 {
        let mut ext = [0u8; 2];
        tokio::time::timeout_at(deadline, stream.read_exact(&mut ext))
            .await
            .map_err(|_| "CDP len16 timed out".to_string())?
            .map_err(|e| format!("CDP len16 error: {e}"))?;
        len = u16::from_be_bytes(ext) as usize;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        tokio::time::timeout_at(deadline, stream.read_exact(&mut ext))
            .await
            .map_err(|_| "CDP len64 timed out".to_string())?
            .map_err(|e| format!("CDP len64 error: {e}"))?;
        len = u64::from_be_bytes(ext) as usize;
    }

    if len > 4 * 1024 * 1024 {
        return Err("CDP frame exceeded 4 MB cap".to_string());
    }

    let mask = if masked {
        let mut m = [0u8; 4];
        tokio::time::timeout_at(deadline, stream.read_exact(&mut m))
            .await
            .map_err(|_| "CDP mask timed out".to_string())?
            .map_err(|e| format!("CDP mask error: {e}"))?;
        Some(m)
    } else {
        None
    };

    let mut payload = vec![0u8; len];
    if len > 0 {
        tokio::time::timeout_at(deadline, stream.read_exact(&mut payload))
            .await
            .map_err(|_| "CDP payload timed out".to_string())?
            .map_err(|e| format!("CDP payload error: {e}"))?;
    }

    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }

    Ok(Some((opcode, payload)))
}

const JS_HELPERS: &str = r#"
function isVisible(el) {
  if (!el) return false;
  const style = window.getComputedStyle(el);
  if (!style || style.display === 'none' || style.visibility === 'hidden' || style.opacity === '0') return false;
  const rect = el.getBoundingClientRect();
  return rect.width >= 8 && rect.height >= 8 && rect.bottom >= 0 && rect.top <= window.innerHeight + 600;
}
function extractLabel(el) {
  const aria = el.getAttribute('aria-label') || '';
  const title = el.getAttribute('title') || '';
  const placeholder = el.getAttribute('placeholder') || '';
  const text = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim();
  const testId = el.getAttribute('data-testid') || '';
  let label = aria || text || title || placeholder;
  if (!label && testId) {
    label = testId.replace(/^AppTabBar_/i, '').replace(/_Link$|_Button$/i, '').replace(/[_-]+/g, ' ').trim();
  }
  return label.slice(0, 80).trim();
}
function collectInteractiveElements() {
  const sel = "a[href],button,[role='button'],[role='link'],[role='tab'],[role='menuitem'],input:not([type='password']):not([type='hidden']),textarea,select";
  const nodes = Array.from(document.querySelectorAll(sel));
  const items = [];
  const seen = new Set();
  for (const el of nodes) {
    if (el.tagName === 'INPUT' && (el.type || '').toLowerCase() === 'password') continue;
    if (!isVisible(el)) continue;
    const label = extractLabel(el);
    if (!label) continue;
    const key = el.tagName + ':' + label.toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    items.push({
      el,
      index: items.length + 1,
      tag: el.tagName.toLowerCase(),
      label,
      role: el.getAttribute('role') || el.tagName.toLowerCase(),
      testId: (el.getAttribute('data-testid') || '').toLowerCase(),
      href: (el.getAttribute('href') || '').toLowerCase()
    });
    if (items.length >= 60) break;
  }
  return items;
}
function findBestElement(items, target, index) {
  if (typeof index === 'number' && index >= 1 && index <= items.length) return items[index - 1];
  const q = String(target || '').trim().toLowerCase();
  if (!q) return null;
  let m = items.find(i => i.label.toLowerCase() === q);
  if (m) return m;
  m = items.find(i => i.testId.includes(q) && (i.testId.includes('tabbar') || i.testId.includes('nav') || i.role === 'link'));
  if (m) return m;
  const words = q.split(/\s+/).filter(Boolean);
  m = items.find(i => words.every(w => i.label.toLowerCase().includes(w)));
  if (m) return m;
  return items.find(i => i.testId.includes(q) || i.href.includes(q)) || null;
}
"#;

const JS_INSPECT_DOM: &str = r#"(() => {
function isVisible(el) {
  if (!el) return false;
  const style = window.getComputedStyle(el);
  if (!style || style.display === 'none' || style.visibility === 'hidden' || style.opacity === '0') return false;
  const rect = el.getBoundingClientRect();
  return rect.width >= 8 && rect.height >= 8 && rect.bottom >= 0 && rect.top <= window.innerHeight + 600;
}
function extractLabel(el) {
  const aria = el.getAttribute('aria-label') || '';
  const title = el.getAttribute('title') || '';
  const placeholder = el.getAttribute('placeholder') || '';
  const text = (el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim();
  const testId = el.getAttribute('data-testid') || '';
  let label = aria || text || title || placeholder;
  if (!label && testId) {
    label = testId.replace(/^AppTabBar_/i, '').replace(/_Link$|_Button$/i, '').replace(/[_-]+/g, ' ').trim();
  }
  return label.slice(0, 80).trim();
}
const sel = "a[href],button,[role='button'],[role='link'],[role='tab'],[role='menuitem'],input:not([type='password']):not([type='hidden']),textarea,select";
const nodes = Array.from(document.querySelectorAll(sel));
const elements = [];
const seen = new Set();
for (const el of nodes) {
  if (el.tagName === 'INPUT' && (el.type || '').toLowerCase() === 'password') continue;
  if (!isVisible(el)) continue;
  const label = extractLabel(el);
  if (!label) continue;
  const key = el.tagName + ':' + label.toLowerCase();
  if (seen.has(key)) continue;
  seen.add(key);
  elements.push({ index: elements.length + 1, tag: el.tagName.toLowerCase(), label, role: el.getAttribute('role') || el.tagName.toLowerCase() });
  if (elements.length >= 45) break;
}
const page_excerpt = ((document.body && document.body.innerText) || '').replace(/\s+/g, ' ').trim().slice(0, 450);
return { elements, page_excerpt };
})()"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_client_frame_sets_fin_text_and_mask_bit() {
        let frame = encode_masked_client_frame(b"hello");
        assert_eq!(frame[0], 0x81);
        assert_eq!(frame[1], 0x85); // masked + len 5
        assert_eq!(frame.len(), 2 + 4 + 5);
    }
}
