//! OpenAI-compatible HTTP provider used by **Google Gemini**, **Groq API**,
//! **Local Mode** (Ollama / llama.cpp / LM Studio), and custom endpoints.
//!
//! Features:
//! - Native OpenAI/Gemini `tools` function calling (`ADR-AA-01`)
//! - Multimodal JPEG vision messages (`image_url` data URIs, `ADR-CC-03`)
//! - Ultra-low-latency `reasoning_effort` defaults (`ADR-AA-03`)
//! - HTTP/2 connection pooling via `shared_http_client()`
//! - Never writes or logs API keys (`FR-23`) and never silently falls back (`FR-25`).

use std::sync::OnceLock;
use std::time::Duration;

use serde_json::{json, Value};
use tracing::{debug, info, warn};

use crate::providers::ChatMessage;

pub const GROQ_BASE_URL: &str = "https://api.groq.com/openai/v1";
pub const DEFAULT_GROQ_MODEL: &str = "llama-3.3-70b-versatile";
pub const GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta/openai";
pub const DEFAULT_GEMINI_MODEL: &str = "gemini-2.5-flash";
pub const DEFAULT_LOCAL_BASE_URL: &str = "http://localhost:11434/v1";
pub const DEFAULT_LOCAL_MODEL: &str = "qwen3.5:4b";

const HTTP_TIMEOUT: Duration = Duration::from_secs(45);

/// Structured function call returned natively by OpenAI/Gemini/Groq/Ollama endpoints.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

/// Parsed chat completion turn containing text, native tool calls, and raw assistant message.
#[derive(Clone, Debug)]
pub struct ChatCompletionReply {
    pub text: String,
    pub tool_calls: Vec<NativeToolCall>,
    pub assistant_message: Value,
}

/// Process-wide HTTP/2 keep-alive client shared across Gemini, Groq, Local, Whisper STT,
/// CDP, and Web Research so every turn reuses warm TLS sockets.
pub fn shared_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(HTTP_TIMEOUT)
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(6)
            .tcp_nodelay(true)
            .user_agent("Jarvis-Desktop/0.3")
            .build()
            .expect("failed to build shared HTTP client")
    })
}

/// Fast Groq chat presets shown before or alongside live `/models` discovery.
pub fn default_groq_models() -> Vec<String> {
    vec![
        "llama-3.3-70b-versatile".to_string(),
        "llama-3.1-8b-instant".to_string(),
        "meta-llama/llama-4-scout-17b-16e-instruct".to_string(),
        "qwen/qwen3-32b".to_string(),
    ]
}

/// Fast Google Gemini OpenAI-compatible chat + vision presets.
pub fn default_gemini_models() -> Vec<String> {
    vec![
        "gemini-2.5-flash".to_string(),
        "gemini-2.5-flash-lite".to_string(),
        "gemini-2.5-pro".to_string(),
    ]
}

/// Validates and normalizes an OpenAI-compatible base URL (`http://` or `https://`).
pub fn validate_base_url(base_url: &str) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Server URL cannot be empty (e.g. http://localhost:11434/v1).".to_string());
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(format!(
            "Invalid server URL '{trimmed}'. It must start with http:// or https://."
        ));
    }
    Ok(trimmed.to_string())
}

fn is_non_chat_model(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower.contains("whisper")
        || lower.contains("tts")
        || lower.contains("playai")
        || lower.contains("guard")
        || lower.contains("embed")
        || lower.contains("orpheus")
        || lower.contains("imagen")
        || lower.contains("veo")
        || lower.contains("aqa")
}

/// Computes `reasoning_effort` honoring the user's `thinking_level` (`minimal`/`low`/`medium`/`high`)
/// for Gemini 3.x / 4.x and reasoning-capable OpenAI-compatible endpoints (`ADR-LV-09`).
fn preferred_reasoning_effort(
    base_url: &str,
    model: &str,
    has_tools: bool,
    thinking_level: Option<&str>,
) -> Option<&'static str> {
    let lower_base = base_url.to_ascii_lowercase();
    let lower_model = model.to_ascii_lowercase();
    let user_level = thinking_level
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();

    if lower_base.contains("groq.com")
        && (lower_model.contains("qwen3")
            || lower_model.contains("qwen-qwq")
            || lower_model.contains("deepseek-r1"))
    {
        return match user_level.as_str() {
            "medium" => Some("medium"),
            "high" => Some("high"),
            "low" => Some("low"),
            _ => Some("none"),
        };
    }

    if lower_base.contains("generativelanguage.googleapis.com") {
        if lower_model.contains("2.5-flash") {
            return match user_level.as_str() {
                "medium" => Some("medium"),
                "high" => Some("high"),
                "low" => Some("low"),
                _ => Some("none"),
            };
        }
        if lower_model.contains("gemini-3") || lower_model.contains("gemini-4") {
            return match user_level.as_str() {
                "minimal" => Some("low"),
                "low" => Some("low"),
                "medium" => Some("medium"),
                "high" => Some("high"),
                _ => Some(if has_tools { "medium" } else { "low" }),
            };
        }
    }

    None
}

/// Discovers models from `{base_url}/models`.
pub async fn list_models(
    base_url: &str,
    api_key: Option<&str>,
    filter_chat_only: bool,
    provider_label: &str,
) -> Result<Vec<String>, String> {
    let base = validate_base_url(base_url)?;
    let url = format!("{base}/models");
    let client = shared_http_client();

    let mut req = client.get(&url);
    if let Some(key) = api_key.filter(|k| !k.trim().is_empty()) {
        req = req.header("Authorization", format!("Bearer {}", key.trim()));
    }

    let resp = req.send().await.map_err(|e| {
        format!(
            "Could not reach {provider_label} at {base}: {e}. Make sure the server is running and reachable."
        )
    })?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();

    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(format!(
            "{provider_label} rejected the API key (HTTP {}). Update your key in Settings → Models.",
            status.as_u16()
        ));
    }
    if !status.is_success() {
        return Err(format!(
            "{provider_label} model list failed (HTTP {}): {}",
            status.as_u16(),
            extract_api_error(&body)
        ));
    }

    let parsed: Value = serde_json::from_str(&body)
        .map_err(|e| format!("{provider_label} returned invalid JSON for /models: {e}"))?;

    let is_gemini = base.contains("generativelanguage.googleapis.com");
    let mut models = Vec::new();
    if let Some(arr) = parsed.get("data").and_then(Value::as_array) {
        for item in arr {
            if let Some(raw_id) = item.get("id").and_then(Value::as_str) {
                let mut id = raw_id.trim();
                if is_gemini {
                    id = id.strip_prefix("models/").unwrap_or(id);
                }
                if id.is_empty() {
                    continue;
                }
                if filter_chat_only && is_non_chat_model(id) {
                    continue;
                }
                if !models.iter().any(|m| m == id) {
                    models.push(id.to_string());
                }
            }
        }
    }

    models.sort();
    debug!(
        target: "jarvis::providers::http",
        provider = provider_label,
        count = models.len(),
        "listed OpenAI-compatible models"
    );
    Ok(models)
}

/// Simple text-only chat completion helper (used by `test_provider_connection`).
pub async fn run_chat_completion(
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    messages: &[ChatMessage],
    provider_label: &str,
) -> Result<String, String> {
    let raw_msgs: Vec<Value> = messages
        .iter()
        .map(|m| json!({ "role": m.role, "content": m.content }))
        .collect();
    let res = run_chat_completion_with_tools(
        base_url,
        api_key,
        model,
        &raw_msgs,
        None,
        None,
        provider_label,
    )
    .await?;
    Ok(res.text)
}

/// Full multimodal + native function-calling chat completion request (`ADR-AA-01`, `ADR-AA-03`).
pub async fn run_chat_completion_with_tools(
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    messages: &[Value],
    tools: Option<&[Value]>,
    thinking_level: Option<&str>,
    provider_label: &str,
) -> Result<ChatCompletionReply, String> {
    let base = validate_base_url(base_url)?;
    let trimmed_model = model.trim();
    if trimmed_model.is_empty() {
        return Err(format!(
            "No model selected for {provider_label}. Choose a model in Settings → Models."
        ));
    }

    let url = format!("{base}/chat/completions");
    let client = shared_http_client();
    let sent_tools = tools.map(|t| !t.is_empty()).unwrap_or(false);
    let effort = preferred_reasoning_effort(&base, trimmed_model, sent_tools, thinking_level);

    let mut payload_obj = json!({
        "model": trimmed_model,
        "messages": messages,
        "temperature": 0.25,
        "max_tokens": 2048,
    });

    if let Some(eff) = effort {
        if let Some(map) = payload_obj.as_object_mut() {
            map.insert("reasoning_effort".to_string(), json!(eff));
        }
    }

    if let Some(t) = tools.filter(|t| !t.is_empty()) {
        if let Some(map) = payload_obj.as_object_mut() {
            map.insert("tools".to_string(), Value::Array(t.to_vec()));
            map.insert("tool_choice".to_string(), json!("auto"));
        }
    }

    let send_once = |body_val: &Value| {
        let body_str = serde_json::to_string(body_val).unwrap_or_default();
        let mut req = client
            .post(&url)
            .header("Content-Type", "application/json")
            .body(body_str);
        if let Some(key) = api_key.filter(|k| !k.trim().is_empty()) {
            req = req.header("Authorization", format!("Bearer {}", key.trim()));
        }
        req.send()
    };

    let started = std::time::Instant::now();
    info!(
        target: "jarvis::providers::http",
        provider = provider_label,
        model = trimmed_model,
        tools = sent_tools,
        tool_count = tools.map(|t| t.len()).unwrap_or(0),
        effort = ?effort,
        "sending chat completion request"
    );

    let mut resp = send_once(&payload_obj).await.map_err(|e| {
        warn!(
            target: "jarvis::providers::http",
            provider = provider_label,
            error = %e,
            "chat completion network error"
        );
        format!("Could not reach {provider_label} at {base}: {e}.")
    })?;

    // Retry cleanly once without `reasoning_effort` if a model rejects that optional field.
    if effort.is_some() && resp.status().as_u16() == 400 {
        warn!(
            target: "jarvis::providers::http",
            provider = provider_label,
            model = trimmed_model,
            "provider rejected reasoning_effort; retrying once without it"
        );
        if let Some(map) = payload_obj.as_object_mut() {
            map.remove("reasoning_effort");
        }
        resp = send_once(&payload_obj)
            .await
            .map_err(|e| format!("Could not reach {provider_label} at {base}: {e}."))?;
    }

    // Retry cleanly once without `tools` if a tiny local model doesn't support tool calling.
    if sent_tools && resp.status().as_u16() == 400 {
        warn!(
            target: "jarvis::providers::http",
            provider = provider_label,
            model = trimmed_model,
            "provider rejected native tools schema; retrying once without tools"
        );
        if let Some(map) = payload_obj.as_object_mut() {
            map.remove("tools");
            map.remove("tool_choice");
        }
        resp = send_once(&payload_obj)
            .await
            .map_err(|e| format!("Could not reach {provider_label} at {base}: {e}."))?;
    }

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    info!(
        target: "jarvis::providers::http",
        provider = provider_label,
        model = trimmed_model,
        status = status.as_u16(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "chat completion received"
    );

    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(format!(
            "{provider_label} authentication failed (HTTP {}). Check your API key in Settings → Models.",
            status.as_u16()
        ));
    }
    if status.as_u16() == 429 {
        return Err(format!(
            "{provider_label} rate limit reached (HTTP 429). Wait a moment or switch providers manually."
        ));
    }
    if !status.is_success() {
        return Err(format!(
            "{provider_label} request failed (HTTP {}): {}",
            status.as_u16(),
            extract_api_error(&body)
        ));
    }

    parse_chat_completion_body(&body, provider_label, trimmed_model)
}

/// Parses an OpenAI-compatible JSON response body into text + native `tool_calls`.
pub fn parse_chat_completion_body(
    body: &str,
    provider_label: &str,
    model: &str,
) -> Result<ChatCompletionReply, String> {
    let parsed: Value = serde_json::from_str(body)
        .map_err(|e| format!("{provider_label} returned invalid JSON: {e}"))?;

    let msg_val = parsed
        .pointer("/choices/0/message")
        .cloned()
        .unwrap_or_else(|| json!({ "role": "assistant", "content": "" }));

    let text = match msg_val.get("content") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .to_string(),
        _ => String::new(),
    };

    let mut tool_calls = Vec::new();
    if let Some(arr) = msg_val.get("tool_calls").and_then(Value::as_array) {
        for (idx, item) in arr.iter().enumerate() {
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("call_{}", idx + 1));
            let Some(func) = item.get("function") else {
                continue;
            };
            let Some(name) = func.get("name").and_then(Value::as_str) else {
                continue;
            };
            let arguments = match func.get("arguments") {
                Some(Value::String(s)) => {
                    serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({}))
                }
                Some(obj @ Value::Object(_)) => obj.clone(),
                _ => json!({}),
            };
            tool_calls.push(NativeToolCall {
                id,
                name: name.trim().to_string(),
                arguments,
            });
        }
    }

    let finish_reason = parsed
        .pointer("/choices/0/finish_reason")
        .and_then(Value::as_str)
        .unwrap_or("");

    if text.is_empty() && tool_calls.is_empty() {
        if finish_reason == "length" {
            return Err(format!(
                "{provider_label} ({model}) spent all tokens thinking without producing an answer. Try gemini-2.5-flash or llama-3.3-70b-versatile."
            ));
        }
        return Err(format!("{provider_label} returned an empty response."));
    }

    Ok(ChatCompletionReply {
        text,
        tool_calls,
        assistant_message: msg_val,
    })
}

fn extract_api_error(body: &str) -> String {
    if let Ok(val) = serde_json::from_str::<Value>(body) {
        if let Some(msg) = val
            .pointer("/error/message")
            .and_then(Value::as_str)
            .or_else(|| val.get("message").and_then(Value::as_str))
        {
            return msg.trim().to_string();
        }
    }
    let snippet: String = body.trim().chars().take(180).collect();
    if snippet.is_empty() {
        "Unknown server error".to_string()
    } else {
        snippet
    }
}
