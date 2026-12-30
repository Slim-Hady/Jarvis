//! OpenAI-compatible HTTP provider used by both **Groq API** (remote) and
//! **Local Mode** (Ollama / llama.cpp / LM Studio on localhost).
//!
//! Never writes or logs API keys (`FR-23`) and never silently falls back to
//! another provider on failure (`FR-25`).

use std::time::Duration;

use serde_json::{json, Value};
use tracing::{debug, info, warn};

use crate::providers::ChatMessage;

pub const GROQ_BASE_URL: &str = "https://api.groq.com/openai/v1";
pub const DEFAULT_GROQ_MODEL: &str = "llama-3.3-70b-versatile";
pub const DEFAULT_LOCAL_BASE_URL: &str = "http://localhost:11434/v1";
pub const DEFAULT_LOCAL_MODEL: &str = "qwen3.5:4b";

const HTTP_TIMEOUT: Duration = Duration::from_secs(35);

/// Sensible fast Groq chat presets shown before or alongside live `/models` discovery.
pub fn default_groq_models() -> Vec<String> {
    vec![
        "llama-3.3-70b-versatile".to_string(),
        "llama-3.1-8b-instant".to_string(),
        "meta-llama/llama-4-scout-17b-16e-instruct".to_string(),
        "qwen/qwen3-32b".to_string(),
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

fn build_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .user_agent("Jarvis-Desktop/0.1")
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))
}

fn is_non_chat_model(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower.contains("whisper")
        || lower.contains("tts")
        || lower.contains("playai")
        || lower.contains("guard")
        || lower.contains("embed")
        || lower.contains("orpheus")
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
    let client = build_client()?;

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

    let mut models = Vec::new();
    if let Some(arr) = parsed.get("data").and_then(Value::as_array) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                let id = id.trim();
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

/// Sends a chat completion request to `{base_url}/chat/completions` and returns the assistant text.
pub async fn run_chat_completion(
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    messages: &[ChatMessage],
    provider_label: &str,
) -> Result<String, String> {
    let base = validate_base_url(base_url)?;
    let trimmed_model = model.trim();
    if trimmed_model.is_empty() {
        return Err(format!(
            "No model selected for {provider_label}. Choose a model in Settings → Models."
        ));
    }

    let url = format!("{base}/chat/completions");
    let client = build_client()?;

    let payload = json!({
        "model": trimmed_model,
        "messages": messages,
        "temperature": 0.3,
        "max_tokens": 1024,
    });
    let payload_str = serde_json::to_string(&payload)
        .map_err(|e| format!("Failed to serialize chat request: {e}"))?;

    info!(
        target: "jarvis::providers::http",
        provider = provider_label,
        model = trimmed_model,
        "sending chat completion request"
    );

    let mut req = client
        .post(&url)
        .header("Content-Type", "application/json")
        .body(payload_str);

    if let Some(key) = api_key.filter(|k| !k.trim().is_empty()) {
        req = req.header("Authorization", format!("Bearer {}", key.trim()));
    }

    let resp = req.send().await.map_err(|e| {
        warn!(
            target: "jarvis::providers::http",
            provider = provider_label,
            error = %e,
            "chat completion network error"
        );
        format!(
            "Could not reach {provider_label} at {base}: {e}."
        )
    })?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();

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

    let parsed: Value = serde_json::from_str(&body)
        .map_err(|e| format!("{provider_label} returned invalid JSON: {e}"))?;

    let content = parsed
        .pointer("/choices/0/message/content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    if content.is_empty() {
        return Err(format!("{provider_label} returned an empty response."));
    }

    Ok(content)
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
