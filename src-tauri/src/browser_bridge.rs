//! Embedded loopback-only (`127.0.0.1:47892`) RFC-6455 WebSocket bridge connecting
//! Jarvis directly to the user's real logged-in browser via `extensions/browser-bridge/`.
//!
//! Zero external WebSocket dependencies, `< 1 MB` RAM, and strictly excludes password
//! fields (`FR-11`, `ADR-BB-01`, `ADR-BB-03`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, Mutex};
use tracing::{debug, info, warn};

pub const BROWSER_BRIDGE_PORT: u16 = 47892;
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Live connection status surfaced in Settings → Desktop & Power and AppSnapshot.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrowserBridgeStatus {
    pub connected: bool,
    pub browser: Option<String>,
    pub port: u16,
    pub extension_dir: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BrowserTabInfo {
    pub id: i64,
    pub title: String,
    pub url: String,
    pub active: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BrowserElementInfo {
    pub index: usize,
    pub tag: String,
    pub label: String,
    #[serde(default)]
    pub role: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BrowserStateSnapshot {
    pub tabs: Vec<BrowserTabInfo>,
    pub active_url: String,
    pub active_title: String,
    pub elements: Vec<BrowserElementInfo>,
    #[serde(default)]
    pub page_excerpt: String,
}

impl BrowserStateSnapshot {
    /// Compact prompt summary of open tabs and clickable elements on the active tab.
    pub fn format_for_prompt(&self) -> String {
        let mut lines = Vec::new();
        lines.push("Browser Bridge: CONNECTED (you have LIVE EYES & HANDS inside the user's real browser!)".to_string());
        if !self.active_url.is_empty() {
            lines.push(format!(
                "Active browser tab: \"{}\" ({})",
                self.active_title, self.active_url
            ));
        }
        if !self.tabs.is_empty() {
            let tab_list: Vec<String> = self
                .tabs
                .iter()
                .take(12)
                .map(|t| {
                    let marker = if t.active { "*" } else { "" };
                    format!("{marker}\"{}\" ({})", truncate_str(&t.title, 40), truncate_str(&t.url, 55))
                })
                .collect();
            lines.push(format!("Open tabs: {}", tab_list.join(" | ")));
        }
        if !self.elements.is_empty() {
            let els: Vec<String> = self
                .elements
                .iter()
                .take(35)
                .map(|e| format!("[{}] {}", e.index, truncate_str(&e.label, 36)))
                .collect();
            lines.push(format!("Clickable controls on active tab: {}", els.join(", ")));
        }
        if !self.page_excerpt.trim().is_empty() {
            lines.push(format!(
                "Visible page text excerpt: {}",
                truncate_str(&self.page_excerpt, 350)
            ));
        }
        lines.join("\n")
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let clean: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= max_chars {
        clean
    } else {
        let prefix: String = clean.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{prefix}…")
    }
}

#[derive(Debug)]
struct ActiveClient {
    browser: String,
    tx: mpsc::UnboundedSender<String>,
}

struct BridgeInner {
    client: Option<ActiveClient>,
    pending: HashMap<String, oneshot::Sender<Result<Value, String>>>,
}

/// Shared handle to the embedded localhost Browser Bridge WebSocket server.
#[derive(Clone)]
pub struct BrowserBridge {
    inner: Arc<Mutex<BridgeInner>>,
    next_id: Arc<AtomicU64>,
    extension_dir: PathBuf,
}

impl BrowserBridge {
    pub fn new() -> Self {
        let extension_dir = resolve_extension_dir();
        Self {
            inner: Arc::new(Mutex::new(BridgeInner {
                client: None,
                pending: HashMap::new(),
            })),
            next_id: Arc::new(AtomicU64::new(1)),
            extension_dir,
        }
    }

    pub fn extension_dir(&self) -> &PathBuf {
        &self.extension_dir
    }

    /// Spawns the loopback WebSocket listener on `127.0.0.1:47892`.
    pub fn start(&self) {
        let inner = Arc::clone(&self.inner);
        tauri::async_runtime::spawn(async move {
            let addr = format!("127.0.0.1:{BROWSER_BRIDGE_PORT}");
            let listener = match TcpListener::bind(&addr).await {
                Ok(l) => {
                    info!(target: "jarvis::browser_bridge", %addr, "browser bridge WebSocket listening");
                    l
                }
                Err(err) => {
                    warn!(target: "jarvis::browser_bridge", %addr, error = %err, "failed to bind browser bridge port");
                    return;
                }
            };

            loop {
                match listener.accept().await {
                    Ok((stream, peer)) => {
                        debug!(target: "jarvis::browser_bridge", %peer, "incoming browser bridge connection");
                        let inner_conn = Arc::clone(&inner);
                        tokio::spawn(async move {
                            if let Err(err) = handle_ws_client(stream, inner_conn).await {
                                debug!(target: "jarvis::browser_bridge", error = %err, "browser bridge client disconnected");
                            }
                        });
                    }
                    Err(err) => {
                        warn!(target: "jarvis::browser_bridge", error = %err, "browser bridge accept error");
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                }
            }
        });
    }

    /// Non-blocking snapshot of whether a browser extension is currently connected.
    pub fn status_blocking(&self) -> BrowserBridgeStatus {
        let (connected, browser) = match self.inner.try_lock() {
            Ok(guard) => match &guard.client {
                Some(c) => (true, Some(c.browser.clone())),
                None => (false, None),
            },
            Err(_) => (false, None),
        };
        BrowserBridgeStatus {
            connected,
            browser,
            port: BROWSER_BRIDGE_PORT,
            extension_dir: self.extension_dir.to_string_lossy().to_string(),
        }
    }

    pub async fn is_connected(&self) -> bool {
        self.inner.lock().await.client.is_some()
    }

    /// Sends one JSON-RPC command to the connected browser extension and waits up to `timeout`.
    pub async fn send_command(
        &self,
        cmd: &str,
        args: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let req_id = format!("req_{}", self.next_id.fetch_add(1, Ordering::SeqCst));
        let (resp_tx, resp_rx) = oneshot::channel();

        let payload = json!({
            "id": req_id,
            "cmd": cmd,
            "args": args,
        })
        .to_string();

        {
            let mut guard = self.inner.lock().await;
            let Some(ref client) = guard.client else {
                return Err(
                    "Jarvis Browser Extension is not connected. Load it in Firefox from Settings → Desktop & Power."
                        .to_string(),
                );
            };
            if client.tx.send(payload).is_err() {
                guard.client = None;
                return Err("Browser Extension connection dropped.".to_string());
            }
            guard.pending.insert(req_id.clone(), resp_tx);
        }

        match tokio::time::timeout(timeout, resp_rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("Browser Extension closed before replying.".to_string()),
            Err(_) => {
                self.inner.lock().await.pending.remove(&req_id);
                Err(format!("Browser command '{cmd}' timed out."))
            }
        }
    }

    /// Fast live inspection (`< 1.5s`) of open tabs and clickable controls in the active tab.
    pub async fn get_state(&self) -> Option<BrowserStateSnapshot> {
        if !self.is_connected().await {
            return None;
        }
        let val = self
            .send_command("get_state", json!({}), Duration::from_millis(1800))
            .await
            .ok()?;
        serde_json::from_value::<BrowserStateSnapshot>(val).ok()
    }
}

impl Default for BrowserBridge {
    fn default() -> Self {
        Self::new()
    }
}

fn resolve_extension_dir() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir() {
        for candidate in [
            cwd.join("extensions/browser-bridge"),
            cwd.join("../extensions/browser-bridge"),
        ] {
            if candidate.is_dir() {
                return candidate.canonicalize().unwrap_or(candidate);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().take(5) {
            let candidate = ancestor.join("extensions/browser-bridge");
            if candidate.is_dir() {
                return candidate;
            }
        }
    }
    PathBuf::from("extensions/browser-bridge")
}

async fn handle_ws_client(
    mut stream: TcpStream,
    inner: Arc<Mutex<BridgeInner>>,
) -> Result<(), String> {
    // 1. Read HTTP Upgrade handshake headers (up to 8 KB).
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 512];
    loop {
        let n = stream
            .read(&mut tmp)
            .await
            .map_err(|e| format!("handshake read failed: {e}"))?;
        if n == 0 {
            return Err("EOF during handshake".to_string());
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if buf.len() > 8192 {
            return Err("HTTP upgrade header too large".to_string());
        }
    }

    let req_text = String::from_utf8_lossy(&buf);
    let sec_key = req_text
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("sec-websocket-key") {
                Some(v.trim().to_string())
            } else {
                None
            }
        })
        .ok_or_else(|| "Missing Sec-WebSocket-Key header".to_string())?;

    let accept = compute_ws_accept(&sec_key);
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream
        .write_all(response.as_bytes())
        .await
        .map_err(|e| format!("handshake write failed: {e}"))?;

    let (mut reader, mut writer) = stream.into_split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();

    {
        let mut guard = inner.lock().await;
        guard.client = Some(ActiveClient {
            browser: "browser".to_string(),
            tx: out_tx.clone(),
        });
    }
    info!(target: "jarvis::browser_bridge", "browser extension connected");

    let write_task = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            let frame = encode_ws_frame(0x1, msg.as_bytes());
            if writer.write_all(&frame).await.is_err() {
                break;
            }
        }
    });

    // 2. Read incoming RFC-6455 frames until disconnect.
    let mut fragmented = Vec::new();
    loop {
        let Some((opcode, fin, payload)) = read_ws_frame(&mut reader).await? else {
            break;
        };

        match opcode {
            0x8 => break, // Close
            0x9 => {
                // Ping -> reply Pong via a clean text/pong or close
                debug!(target: "jarvis::browser_bridge", "received ws ping");
            }
            0xA => {} // Pong
            0x1 | 0x0 => {
                fragmented.extend_from_slice(&payload);
                if fin {
                    let text = String::from_utf8_lossy(&fragmented).to_string();
                    fragmented.clear();
                    handle_incoming_json(&text, &inner).await;
                }
            }
            _ => {}
        }
    }

    write_task.abort();

    {
        let mut guard = inner.lock().await;
        guard.client = None;
        for (_, tx) in guard.pending.drain() {
            let _ = tx.send(Err("Browser Extension disconnected.".to_string()));
        }
    }
    info!(target: "jarvis::browser_bridge", "browser extension disconnected");
    Ok(())
}

async fn handle_incoming_json(text: &str, inner: &Arc<Mutex<BridgeInner>>) {
    let Ok(val) = serde_json::from_str::<Value>(text) else {
        return;
    };

    if val.get("type").and_then(Value::as_str) == Some("hello") {
        if let Some(browser) = val.get("browser").and_then(Value::as_str) {
            let mut guard = inner.lock().await;
            if let Some(ref mut client) = guard.client {
                client.browser = browser.to_string();
            }
            info!(target: "jarvis::browser_bridge", browser, "browser bridge handshake completed");
        }
        return;
    }

    if let Some(id) = val.get("id").and_then(Value::as_str) {
        let pending_tx = inner.lock().await.pending.remove(id);
        if let Some(tx) = pending_tx {
            let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
            if ok {
                let data = val.get("data").cloned().unwrap_or(Value::Null);
                let _ = tx.send(Ok(data));
            } else {
                let err = val
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("Browser action failed")
                    .to_string();
                let _ = tx.send(Err(err));
            }
        }
    }
}

/// Encodes an unmasked server-to-client RFC-6455 frame.
pub fn encode_ws_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let len = payload.len();
    let mut frame = Vec::with_capacity(len + 10);
    frame.push(0x80 | (opcode & 0x0F));
    if len <= 125 {
        frame.push(len as u8);
    } else if len <= 65535 {
        frame.push(126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    frame
}

async fn read_ws_frame<R: AsyncReadExt + Unpin>(
    reader: &mut R,
) -> Result<Option<(u8, bool, Vec<u8>)>, String> {
    let mut hdr = [0u8; 2];
    match reader.read_exact(&mut hdr).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(format!("ws header read failed: {e}")),
    }

    let fin = (hdr[0] & 0x80) != 0;
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = (hdr[1] & 0x7F) as usize;

    if len == 126 {
        let mut ext = [0u8; 2];
        reader
            .read_exact(&mut ext)
            .await
            .map_err(|e| format!("ws len16 read failed: {e}"))?;
        len = u16::from_be_bytes(ext) as usize;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        reader
            .read_exact(&mut ext)
            .await
            .map_err(|e| format!("ws len64 read failed: {e}"))?;
        len = u64::from_be_bytes(ext) as usize;
    }

    if len > 4 * 1024 * 1024 {
        return Err("ws frame exceeded 4 MB safety cap".to_string());
    }

    let mask_key = if masked {
        let mut m = [0u8; 4];
        reader
            .read_exact(&mut m)
            .await
            .map_err(|e| format!("ws mask read failed: {e}"))?;
        Some(m)
    } else {
        None
    };

    let mut payload = vec![0u8; len];
    if len > 0 {
        reader
            .read_exact(&mut payload)
            .await
            .map_err(|e| format!("ws payload read failed: {e}"))?;
    }

    if let Some(m) = mask_key {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }

    Ok(Some((opcode, fin, payload)))
}

/// Computes RFC-6455 `Sec-WebSocket-Accept = base64(SHA-1(key + GUID))`.
pub fn compute_ws_accept(sec_key: &str) -> String {
    let mut input = Vec::with_capacity(sec_key.len() + WS_GUID.len());
    input.extend_from_slice(sec_key.trim().as_bytes());
    input.extend_from_slice(WS_GUID.as_bytes());
    let digest = sha1_digest(&input);
    base64_encode(&digest)
}

/// Pure-Rust RFC-3174 SHA-1 used exclusively for the RFC-6455 WebSocket handshake.
fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6455_accept_key_matches_standard_test_vector() {
        assert_eq!(
            compute_ws_accept("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn ws_frame_encode_and_decode_masked_payloads() {
        let encoded = encode_ws_frame(0x1, b"hello jarvis");
        assert_eq!(encoded[0], 0x81);
        assert_eq!(encoded[1], 12);
        assert_eq!(&encoded[2..], b"hello jarvis");

        // Test decoding a masked client frame.
        let mask = [0x37u8, 0xFA, 0x21, 0x3D];
        let plain = b"{\"ok\":true}";
        let mut masked_frame = vec![0x81, 0x80 | (plain.len() as u8)];
        masked_frame.extend_from_slice(&mask);
        for (i, &b) in plain.iter().enumerate() {
            masked_frame.push(b ^ mask[i % 4]);
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (op, fin, decoded) = rt.block_on(async {
            let mut cursor = std::io::Cursor::new(masked_frame);
            read_ws_frame(&mut cursor).await.unwrap().unwrap()
        });
        assert_eq!(op, 0x1);
        assert!(fin);
        assert_eq!(decoded, plain);
    }

    #[test]
    fn browser_bridge_context_formats_active_tab_and_elements() {
        let snap = BrowserStateSnapshot {
            tabs: vec![BrowserTabInfo {
                id: 1,
                title: "Home / X".to_string(),
                url: "https://x.com/home".to_string(),
                active: true,
            }],
            active_url: "https://x.com/home".to_string(),
            active_title: "Home / X".to_string(),
            elements: vec![
                BrowserElementInfo {
                    index: 1,
                    tag: "a".to_string(),
                    label: "Home".to_string(),
                    role: "link".to_string(),
                },
                BrowserElementInfo {
                    index: 2,
                    tag: "a".to_string(),
                    label: "Profile".to_string(),
                    role: "link".to_string(),
                },
            ],
            page_excerpt: "Welcome to X".to_string(),
        };
        let formatted = snap.format_for_prompt();
        assert!(formatted.contains("https://x.com/home"));
        assert!(formatted.contains("[2] Profile"));
    }
}
