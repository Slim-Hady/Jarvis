//! Streaming Gemini Neural TTS (`gemini-3.8-flash-lite-tts` via `POST /v1beta/interactions`).
//!
//! Enables `Fola` (and all Gemini preset voices: `Puck`, `Charon`, `Kore`, `Fenrir`, `Aoede`,
//! `Leda`, `Orus`, `Zephyr`) across **70+ languages** (Arabic, Egyptian Arabic, English, German)
//! for **EVERY AI model provider** (Groq, OpenCode, Local Ollama, Gemini REST, Workspaces,
//! Greetings, and Shortcuts) — streaming raw 24 kHz 16-bit LE mono PCM chunks directly into
//! [`StreamingPcmOutput`] with instant cancellation (`ADR-LV-05`).
//!
//! Security invariant (`FR-23`): API key is passed only via HTTP header and never logged.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use futures_util::StreamExt;
use serde_json::{json, Value};
use tracing::{debug, info, warn};

use crate::audio::streaming_out::StreamingPcmOutput;
use crate::providers::openai_compat::shared_http_client;

pub const GEMINI_TTS_ENDPOINT: &str =
    "https://generativelanguage.googleapis.com/v1beta/interactions";
pub const GEMINI_TTS_MODEL: &str = "gemini-3.8-flash-lite-tts";

/// Builds the official `v1beta/interactions` streaming TTS request payload.
pub fn build_gemini_tts_payload(text: &str, voice_name: &str) -> Value {
    let voice = if voice_name.trim().is_empty() {
        "Fola"
    } else {
        voice_name.trim()
    };
    json!({
        "model": GEMINI_TTS_MODEL,
        "store": false,
        "stream": true,
        "input": [{
            "type": "user_input",
            "content": [{
                "type": "text",
                "text": text,
                "annotations": [{
                    "type": "speech_metadata",
                    "style": "warm, natural, crisp personal assistant voice"
                }]
            }]
        }],
        "response_format": {
            "type": "audio"
        },
        "generation_config": {
            "speech_config": [{
                "voice": voice
            }]
        }
    })
}

/// Extracts raw 24 kHz PCM bytes from one SSE `data: {...}` JSON line emitted by `/v1beta/interactions`.
pub fn extract_sse_audio_chunk(data_json: &str) -> Option<Vec<u8>> {
    let val: Value = serde_json::from_str(data_json).ok()?;
    let event_type = val.get("event_type").and_then(Value::as_str).unwrap_or("");
    if event_type == "step.delta" {
        let delta = val.get("delta")?;
        if delta.get("type").and_then(Value::as_str) == Some("audio") {
            let b64 = delta.get("data").and_then(Value::as_str)?;
            return base64::engine::general_purpose::STANDARD.decode(b64).ok();
        }
    }
    // Fallback for unary/complete output_audio payloads if server sends one.
    if let Some(b64) = val.pointer("/output_audio/data").and_then(Value::as_str) {
        let raw = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
        // Strip 44-byte RIFF WAV header if present so raw 24 kHz PCM plays cleanly.
        if raw.len() > 44 && &raw[..4] == b"RIFF" && &raw[8..12] == b"WAVE" {
            return Some(raw[44..].to_vec());
        }
        return Some(raw);
    }
    None
}

/// Streams `text` via Gemini Neural TTS directly into [`StreamingPcmOutput`], invoking `on_start`
/// on the first audio chunk and returning `Ok(was_cancelled)` once playback finishes draining.
pub async fn stream_gemini_tts_and_play<FStart>(
    api_key: &str,
    voice_name: &str,
    text: &str,
    cancel: Arc<AtomicBool>,
    on_start: FStart,
) -> Result<bool, String>
where
    FStart: FnOnce() + Send + 'static,
{
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }
    let key = api_key.trim();
    if key.is_empty() {
        return Err(
            "Gemini Neural TTS requires a Google Gemini API key saved in Settings → Models."
                .to_string(),
        );
    }

    let payload = build_gemini_tts_payload(trimmed, voice_name);
    let body_str = serde_json::to_string(&payload)
        .map_err(|e| format!("Failed to serialize Gemini TTS request: {e}"))?;

    let client = shared_http_client();
    info!(
        target: "jarvis::gemini_tts",
        model = GEMINI_TTS_MODEL,
        voice = voice_name,
        chars = trimmed.len(),
        "streaming Gemini Neural TTS"
    );

    let resp = client
        .post(GEMINI_TTS_ENDPOINT)
        .header("x-goog-api-key", key)
        .header("Content-Type", "application/json")
        .header("Accept", "text/event-stream")
        .timeout(Duration::from_secs(45))
        .body(body_str)
        .send()
        .await
        .map_err(|e| format!("Could not reach Gemini Neural TTS: {e}"))?;

    let status = resp.status();
    if !status.is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        let detail = serde_json::from_str::<Value>(&err_body)
            .ok()
            .and_then(|v| {
                v.pointer("/error/message")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| err_body.chars().take(200).collect());
        return Err(format!(
            "Gemini Neural TTS failed (HTTP {}): {}",
            status.as_u16(),
            detail
        ));
    }

    let output = StreamingPcmOutput::start()?;
    let mut on_start_opt = Some(on_start);
    let mut stream = resp.bytes_stream();
    let mut line_buf = String::new();
    let mut total_bytes = 0usize;

    while let Some(chunk_res) = stream.next().await {
        if cancel.load(Ordering::SeqCst) {
            output.interrupt();
            output.shutdown();
            return Ok(true);
        }

        let bytes = chunk_res.map_err(|e| format!("Gemini TTS stream read failed: {e}"))?;
        let text_chunk = String::from_utf8_lossy(&bytes);
        line_buf.push_str(&text_chunk);

        while let Some(nl_idx) = line_buf.find('\n') {
            let line = line_buf[..nl_idx].trim().to_string();
            line_buf.drain(..=nl_idx);

            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            if let Some(json_str) = line.strip_prefix("data:").map(str::trim) {
                if json_str == "[DONE]" || json_str.is_empty() {
                    continue;
                }
                // Check inline SSE error event cleanly.
                if let Ok(val) = serde_json::from_str::<Value>(json_str) {
                    if val.get("event_type").and_then(Value::as_str) == Some("error") {
                        let msg = val
                            .pointer("/error/message")
                            .and_then(Value::as_str)
                            .unwrap_or("Gemini Neural TTS error");
                        output.interrupt();
                        output.shutdown();
                        return Err(msg.to_string());
                    }
                }
                if let Some(pcm) = extract_sse_audio_chunk(json_str) {
                    if !pcm.is_empty() {
                        if let Some(cb) = on_start_opt.take() {
                            cb();
                        }
                        total_bytes += pcm.len();
                        output.push_pcm(pcm);
                    }
                }
            }
        }
    }

    if total_bytes == 0 {
        // Fallback if server returned a single non-SSE JSON body in line_buf.
        if let Some(pcm) = extract_sse_audio_chunk(line_buf.trim()) {
            if !pcm.is_empty() {
                if let Some(cb) = on_start_opt.take() {
                    cb();
                }
                total_bytes += pcm.len();
                output.push_pcm(pcm);
            }
        }
    }

    if total_bytes == 0 {
        warn!(target: "jarvis::gemini_tts", "Gemini TTS returned 0 audio bytes");
        output.shutdown();
        return Err("Gemini Neural TTS returned no audio.".to_string());
    }

    output.end_turn();
    // Wait cleanly for buffered 24 kHz audio to finish draining (checking cancel every 40 ms).
    while output.is_actively_draining() {
        if cancel.load(Ordering::SeqCst) {
            output.interrupt();
            output.shutdown();
            return Ok(true);
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    debug!(target: "jarvis::gemini_tts", total_bytes, "finished Gemini Neural TTS playback");
    output.shutdown();
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemini_tts_payload_sets_streaming_audio_and_voice() {
        let p = build_gemini_tts_payload("أهلاً يا فندم", "Fola");
        assert_eq!(p.get("model").and_then(Value::as_str), Some(GEMINI_TTS_MODEL));
        assert_eq!(p.get("stream").and_then(Value::as_bool), Some(true));
        assert_eq!(p.get("store").and_then(Value::as_bool), Some(false));
        assert_eq!(
            p.pointer("/generation_config/speech_config/0/voice")
                .and_then(Value::as_str),
            Some("Fola")
        );
    }

    #[test]
    fn sse_audio_extractor_decodes_step_delta_pcm() {
        let b64 = base64::engine::general_purpose::STANDARD.encode([10u8, 20, 30, 40]);
        let line = json!({
            "event_type": "step.delta",
            "delta": { "type": "audio", "data": b64 }
        })
        .to_string();
        assert_eq!(extract_sse_audio_chunk(&line).unwrap(), vec![10, 20, 30, 40]);
    }

    #[test]
    #[ignore = "Requires live network + saved Gemini API key in OS Keyring"]
    fn live_probe_gemini_tts_fola_arabic_and_english() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let key = crate::providers::keyring::get_provider_secret("gemini")
            .expect("keyring")
            .expect("gemini key");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let payload = build_gemini_tts_payload("أهلاً يا فندم، أنا جاهز معاك.", "Fola");
            let resp = shared_http_client()
                .post(GEMINI_TTS_ENDPOINT)
                .header("x-goog-api-key", key.trim())
                .header("Content-Type", "application/json")
                .header("Accept", "text/event-stream")
                .body(payload.to_string())
                .send()
                .await
                .expect("http send");
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            assert!(
                status.is_success(),
                "Gemini TTS HTTP {}: {}",
                status.as_u16(),
                text
            );
            let mut total = 0usize;
            for line in text.lines() {
                if let Some(d) = line.trim().strip_prefix("data:").map(str::trim) {
                    if let Some(pcm) = extract_sse_audio_chunk(d) {
                        total += pcm.len();
                    }
                }
            }
            println!("Gemini TTS Fola Arabic audio bytes: {total}");
            assert!(total > 1000, "expected real PCM bytes from Fola TTS, got {total}");
        });
    }
}
