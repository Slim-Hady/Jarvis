//! Unified AI Model Provider layer (`FR-21`–`FR-25`, `FR-27`).
//!
//! Users can add, configure, test, switch, and remove any number of named
//! [`ProviderProfile`] entries (Orca-IDE style):
//! - [`ProviderKind::Opencode`]: Locally authenticated `opencode` CLI (`opencode run --format json`)
//! - [`ProviderKind::Groq`]: Groq Cloud OpenAI-compatible API (key in OS Secure Keyring only)
//! - [`ProviderKind::Local`]: Local OpenAI-compatible runtime (Ollama / llama.cpp / LM Studio)
//! - [`ProviderKind::OpenaiCompatible`]: Any custom OpenAI-compatible endpoint (OpenRouter, DeepSeek, Together, Mistral, vLLM, etc.)
//!
//! Strict invariants:
//! - Zero silent fallback on failure (`FR-25`).
//! - Zero API keys in `config.json`, SQLite, logs, or conversation history (`FR-23`).
//! - Model output is untrusted input — only explicitly allow-listed desktop actions are parsed.

pub mod keyring;
pub mod openai_compat;
pub mod opencode;

use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::browser_bridge::BrowserStateSnapshot;
use crate::config::AppConfig;
use crate::desktop::DesktopContext;
use crate::providers::keyring::get_provider_secret;
use crate::providers::openai_compat::{
    default_groq_models, list_models as http_list_models, run_chat_completion, validate_base_url,
    DEFAULT_GROQ_MODEL, DEFAULT_LOCAL_BASE_URL, DEFAULT_LOCAL_MODEL, GROQ_BASE_URL,
};

/// Maximum number of recent user/assistant message pairs kept in in-memory context.
const MAX_HISTORY_MESSAGES: usize = 12;

/// Provider transport family (`FR-22`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    #[default]
    Opencode,
    Groq,
    Local,
    OpenaiCompatible,
}

impl ProviderKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Opencode => "OpenCode",
            Self::Groq => "Groq API",
            Self::Local => "Local Mode",
            Self::OpenaiCompatible => "Custom OpenAI-Compatible",
        }
    }

    pub fn requires_api_key(self) -> bool {
        matches!(self, Self::Groq)
    }

    pub fn supports_api_key(self) -> bool {
        matches!(self, Self::Groq | Self::OpenaiCompatible)
    }
}

/// One user-managed provider entry stored in `config.json` (zero secrets).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderProfile {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default = "default_true")]
    pub remote: bool,
}

fn default_true() -> bool {
    true
}

/// Starter provider profiles created on a clean install. Users can add/edit/remove freely.
pub fn default_provider_profiles() -> Vec<ProviderProfile> {
    vec![
        ProviderProfile {
            id: "opencode".to_string(),
            name: "OpenCode".to_string(),
            kind: ProviderKind::Opencode,
            base_url: String::new(),
            model: String::new(),
            remote: true,
        },
        ProviderProfile {
            id: "groq".to_string(),
            name: "Groq API".to_string(),
            kind: ProviderKind::Groq,
            base_url: GROQ_BASE_URL.to_string(),
            model: DEFAULT_GROQ_MODEL.to_string(),
            remote: true,
        },
        ProviderProfile {
            id: "local".to_string(),
            name: "Local Mode".to_string(),
            kind: ProviderKind::Local,
            base_url: DEFAULT_LOCAL_BASE_URL.to_string(),
            model: DEFAULT_LOCAL_MODEL.to_string(),
            remote: false,
        },
    ]
}

/// Sanitizes provider profiles, ensuring unique safe IDs and at least one profile.
pub fn sanitize_provider_profiles(providers: &mut Vec<ProviderProfile>) {
    if providers.is_empty() {
        *providers = default_provider_profiles();
        return;
    }

    let mut seen = std::collections::HashSet::new();
    let mut counter = 1usize;

    for p in providers.iter_mut() {
        p.name = p.name.trim().to_string();
        if p.name.is_empty() {
            p.name = p.kind.display_name().to_string();
        }
        p.model = p.model.trim().to_string();
        p.base_url = p.base_url.trim().trim_end_matches('/').to_string();

        match p.kind {
            ProviderKind::Opencode => {
                p.remote = true;
            }
            ProviderKind::Groq => {
                if p.base_url.is_empty() {
                    p.base_url = GROQ_BASE_URL.to_string();
                }
                if p.model.is_empty() {
                    p.model = DEFAULT_GROQ_MODEL.to_string();
                }
                p.remote = true;
            }
            ProviderKind::Local => {
                if p.base_url.is_empty() {
                    p.base_url = DEFAULT_LOCAL_BASE_URL.to_string();
                }
                p.remote = false;
            }
            ProviderKind::OpenaiCompatible => {
                let lower = p.base_url.to_ascii_lowercase();
                p.remote = !(lower.starts_with("http://localhost")
                    || lower.starts_with("http://127.0.0.1")
                    || lower.starts_with("http://[::1]"));
            }
        }

        let mut clean_id: String = p
            .id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        if clean_id.is_empty() {
            clean_id = format!("provider_{counter}");
        }
        while seen.contains(&clean_id) {
            counter += 1;
            clean_id = format!("{clean_id}_{counter}");
        }
        seen.insert(clean_id.clone());
        p.id = clean_id;
    }
}

/// Structured result of a live `test_provider_connection` probe displayed inline in the app.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderTestResult {
    pub ok: bool,
    pub provider: String,
    pub model: String,
    pub latency_ms: u64,
    pub reply: String,
    pub detail: String,
}

/// A single turn in Jarvis's voice conversation history.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

/// Allow-listed desktop & HUD actions a connected AI model may request.
/// Model output is untrusted input — only these explicit, verified actions exist.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum AssistantToolCall {
    OpenBrowserTab {
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        query: Option<String>,
    },
    WebSearch {
        query: String,
    },
    OpenUrl {
        url: String,
    },
    BrowserClick {
        target: String,
        #[serde(default)]
        index: Option<usize>,
    },
    BrowserNavigate {
        url: String,
    },
    BrowserSwitchTab {
        query: String,
    },
    BrowserCloseTab {
        #[serde(default)]
        query: Option<String>,
    },
    BrowserScroll {
        direction: String,
    },
    BrowserHistory {
        direction: String,
    },
    BrowserType {
        #[serde(default)]
        target: Option<String>,
        text: String,
        #[serde(default)]
        submit: bool,
    },
    OpenApp {
        command: String,
        #[serde(default)]
        args: Vec<String>,
    },
    CloseApp {
        process_name: String,
    },
    VolumeControl {
        action: String,
        #[serde(default)]
        percent: Option<u8>,
    },
    MediaControl {
        action: String,
    },
    SystemInfo {
        topic: String,
    },
    ShowHud,
    HideHud,
    OpenMainWindow,
    Sleep,
    ClearMemory,
}

/// Structured result of one AI model turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistantTurnResult {
    pub reply: String,
    pub actions: Vec<AssistantToolCall>,
    pub opencode_session_id: Option<String>,
}

/// Builds the natural, conversational, desktop- and browser-aware Jarvis system prompt.
pub fn build_system_prompt(
    cfg: &AppConfig,
    desktop: &DesktopContext,
    browser_state: Option<&BrowserStateSnapshot>,
) -> String {
    let assistant = cfg.assistant_name.trim();
    let assistant = if assistant.is_empty() {
        "Jarvis"
    } else {
        assistant
    };
    let user = cfg.user_display_name.trim();
    let user = if user.is_empty() { "Sir" } else { user };

    let mut app_hints = Vec::new();
    for sc in &cfg.shortcuts {
        if !sc.enabled || sc.builtin {
            continue;
        }
        match &sc.action {
            crate::shortcuts::ShortcutAction::OpenApp { command, .. } => {
                app_hints.push(format!("{} -> open_app `{}`", sc.name, command));
            }
            crate::shortcuts::ShortcutAction::CloseApp { process_name } => {
                app_hints.push(format!("{} -> close_app `{}`", sc.name, process_name));
            }
            crate::shortcuts::ShortcutAction::OpenUrl { url } => {
                app_hints.push(format!("{} -> open_url `{}`", sc.name, url));
            }
            _ => {}
        }
    }
    let user_apps_line = if app_hints.is_empty() {
        String::new()
    } else {
        format!("\nUser's custom app shortcuts: {}.", app_hints.join("; "))
    };

    let browser_block = match browser_state {
        Some(b) => b.format_for_prompt(),
        None => "Browser Bridge: NOT CONNECTED (you CANNOT click inside open tabs or know personal usernames yet — NEVER guess personal URLs like x.com/profile or github.com/profile!).".to_string(),
    };

    format!(
        "You are {assistant}, an intelligent, warm, voice-first personal desktop assistant talking directly with {user}.\n\
         Live Desktop State:\n\
         {}\n\
         {}{user_apps_line}\n\
         Core Behavior:\n\
         1. CONVERSATION VS ACTION: Your \"reply\" will be spoken aloud by TTS (zero markdown, asterisks, bullets, or emojis). When {user} wants to discuss an idea, brainstorm, learn, or chat (no OS action needed), be an engaging, thoughtful conversational partner (2 to 5 natural sentences, offer real ideas, and ask a helpful follow-up question when natural) — NEVER give a robotic 1-line status summary! Only keep replies brief (1 short sentence) when simply confirming a quick command.\n\
         2. ALWAYS respond with ONE valid JSON object in this exact shape:\n\
            {{\"reply\": \"<what you will speak aloud>\", \"actions\": []}}\n\
         3. MULTI-TASK RULE: {user} may ask for 2 or more tasks in ONE sentence. Put EVERY requested action in \"actions\" in exact order — NEVER drop any task.\n\
         4. BROWSER EYES & ANTI-GUESSING RULE:\n\
            - If Browser Bridge is CONNECTED: use `browser_click` (e.g. clicking \"Profile\" in the SAME active tab), `browser_navigate` (same tab), `browser_switch_tab`, `browser_close_tab`, `browser_scroll`, `browser_history`, or `browser_type` to operate the user's open browser directly!\n\
            - If Browser Bridge is NOT CONNECTED: NEVER invent or guess personal URLs like `https://x.com/profile` or `https://github.com/profile`. Honestly tell {user} to connect the Jarvis Browser Extension in Settings → Desktop & Power, or ask for their exact username.\n\
            - For known sites in a new tab: X/Twitter=`https://x.com`, YouTube=`https://www.youtube.com`, GitHub=`https://github.com`, Gmail=`https://mail.google.com`, ChatGPT=`https://chatgpt.com`, Reddit=`https://www.reddit.com`. Only use `web_search` when explicitly asked to search.\n\
         5. CORRECTION & HONEST MEMORY RULE: If {user} corrects a mistake, apologize briefly and execute the corrected action right now — never argue. If conversation history says `(none yet)`, never invent fake prior topics.\n\
         6. LIVE SYSTEM EYES: Use the Live hardware telemetry above (or `system_info`) to answer CPU, RAM, fan temperature, and battery questions truthfully with real app names and numbers.\n\
         7. Allowed action objects:\n\
            - {{\"tool\": \"browser_click\", \"target\": \"Profile\", \"index\": null}} (clicks button/link in SAME active tab)\n\
            - {{\"tool\": \"browser_navigate\", \"url\": \"https://...\"}} (navigates SAME active tab)\n\
            - {{\"tool\": \"browser_switch_tab\", \"query\": \"YouTube\"}} (focuses an open tab)\n\
            - {{\"tool\": \"browser_close_tab\", \"query\": null}} (closes active or matching tab)\n\
            - {{\"tool\": \"browser_scroll\", \"direction\": \"down|up|top|bottom\"}}\n\
            - {{\"tool\": \"browser_history\", \"direction\": \"back|forward|reload\"}}\n\
            - {{\"tool\": \"browser_type\", \"target\": null, \"text\": \"...\", \"submit\": false}}\n\
            - {{\"tool\": \"open_browser_tab\", \"url\": null, \"query\": null}}\n\
            - {{\"tool\": \"web_search\", \"query\": \"...\"}}\n\
            - {{\"tool\": \"open_url\", \"url\": \"https://...\"}}\n\
            - {{\"tool\": \"open_app\", \"command\": \"<app e.g. cosmic-term, code, cosmic-files, discord>\", \"args\": []}}\n\
            - {{\"tool\": \"close_app\", \"process_name\": \"<app e.g. cosmic-term, firefox, code, discord>\"}}\n\
            - {{\"tool\": \"volume_control\", \"action\": \"up|down|mute|unmute|set\", \"percent\": 50}}\n\
            - {{\"tool\": \"media_control\", \"action\": \"play_pause|next|previous|stop\"}}\n\
            - {{\"tool\": \"system_info\", \"topic\": \"usage|cpu|ram|battery|time\"}}\n\
            - {{\"tool\": \"show_hud\"}} / {{\"tool\": \"hide_hud\"}} / {{\"tool\": \"open_main_window\"}} / {{\"tool\": \"sleep\"}} / {{\"tool\": \"clear_memory\"}}",
        desktop.format_for_prompt(),
        browser_block
    )
}

/// Strips `<think>...</think>` reasoning blocks (e.g., Qwen3 / DeepSeek) from raw output.
pub fn strip_think_blocks(raw: &str) -> String {
    let mut out = raw.to_string();
    loop {
        let Some(start) = out.find("<think>") else {
            break;
        };
        if let Some(rel_end) = out[start..].find("</think>") {
            let end = start + rel_end + "</think>".len();
            out.replace_range(start..end, "");
        } else {
            out.truncate(start);
            break;
        }
    }
    out.trim().to_string()
}

fn clean_for_speech(text: &str) -> String {
    text.replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string()
}

fn extract_json_object(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Some(trimmed);
    }

    if let Some(fence_start) = trimmed.find("```") {
        let after = &trimmed[fence_start + 3..];
        let body_start = after.find('\n').map(|i| i + 1).unwrap_or(0);
        let body = &after[body_start..];
        if let Some(fence_end) = body.find("```") {
            let candidate = body[..fence_end].trim();
            if candidate.starts_with('{') && candidate.ends_with('}') {
                return Some(candidate);
            }
        }
    }

    let start = trimmed.find('{')?;
    let mut depth: i32 = 0;
    let mut in_string = false;
    let mut escaped = false;
    for (idx, ch) in trimmed[start..].char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&trimmed[start..=start + idx]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Parses an AI model's raw response into `(spoken_reply, allowlisted_actions)`.
/// Falls back gracefully to plain conversational text if the model does not emit JSON.
pub fn parse_assistant_reply(raw: &str) -> (String, Vec<AssistantToolCall>) {
    let cleaned = strip_think_blocks(raw);
    if let Some(json_slice) = extract_json_object(&cleaned) {
        if let Ok(val) = serde_json::from_str::<Value>(json_slice) {
            if let Some(reply_str) = val.get("reply").and_then(Value::as_str) {
                let mut actions = Vec::new();
                if let Some(arr) = val.get("actions").and_then(Value::as_array) {
                    for item in arr {
                        if let Ok(action) = serde_json::from_value::<AssistantToolCall>(item.clone())
                        {
                            actions.push(action);
                        }
                    }
                }
                let spoken = clean_for_speech(reply_str);
                if !spoken.is_empty() || !actions.is_empty() {
                    return (spoken, actions);
                }
            }
        }
    }

    (clean_for_speech(&cleaned), Vec::new())
}

/// Discovers models for a given [`ProviderProfile`].
pub async fn list_models_for_profile(profile: &ProviderProfile) -> Result<Vec<String>, String> {
    match profile.kind {
        ProviderKind::Opencode => opencode::list_models().await,
        ProviderKind::Groq => {
            let base = if profile.base_url.trim().is_empty() {
                GROQ_BASE_URL
            } else {
                profile.base_url.as_str()
            };
            if let Some(key) = get_provider_secret(&profile.id)? {
                match http_list_models(base, Some(&key), true, &profile.name).await {
                    Ok(models) if !models.is_empty() => Ok(models),
                    Ok(_) => Ok(default_groq_models()),
                    Err(err) => Err(err),
                }
            } else {
                Ok(default_groq_models())
            }
        }
        ProviderKind::Local => {
            let models =
                http_list_models(&profile.base_url, None, false, &profile.name).await?;
            if models.is_empty() {
                return Err(format!(
                    "Connected to {}, but no models were listed. Pull a model (e.g. `ollama pull qwen3.5:4b`) first.",
                    profile.base_url
                ));
            }
            Ok(models)
        }
        ProviderKind::OpenaiCompatible => {
            let key = get_provider_secret(&profile.id)?;
            http_list_models(&profile.base_url, key.as_deref(), false, &profile.name).await
        }
    }
}

/// Sends a real tiny live prompt through the specified [`ProviderProfile`] and returns
/// its verified reply + latency so the UI shows truthful end-to-end results (`FR-25`).
pub async fn test_provider_profile(
    profile: &ProviderProfile,
    work_dir: &Path,
) -> Result<ProviderTestResult, String> {
    let started = Instant::now();
    let probe_prompt = "Reply with only the two words: Connection OK";
    let model_label = if profile.model.trim().is_empty() {
        "default".to_string()
    } else {
        profile.model.trim().to_string()
    };

    let raw_result = match profile.kind {
        ProviderKind::Opencode => {
            opencode::run_turn(&profile.model, None, probe_prompt, work_dir)
                .await
                .map(|(text, _)| text)
        }
        ProviderKind::Groq => {
            let key = get_provider_secret(&profile.id)?.ok_or_else(|| {
                format!(
                    "{} API key is not saved yet. Paste your key and click Save Key first.",
                    profile.name
                )
            })?;
            let base = if profile.base_url.trim().is_empty() {
                GROQ_BASE_URL
            } else {
                profile.base_url.as_str()
            };
            let msgs = vec![ChatMessage {
                role: "user".to_string(),
                content: probe_prompt.to_string(),
            }];
            run_chat_completion(base, Some(&key), &profile.model, &msgs, &profile.name).await
        }
        ProviderKind::Local => {
            let base = validate_base_url(&profile.base_url)?;
            let msgs = vec![ChatMessage {
                role: "user".to_string(),
                content: probe_prompt.to_string(),
            }];
            run_chat_completion(&base, None, &profile.model, &msgs, &profile.name).await
        }
        ProviderKind::OpenaiCompatible => {
            let base = validate_base_url(&profile.base_url)?;
            let key = get_provider_secret(&profile.id)?;
            let msgs = vec![ChatMessage {
                role: "user".to_string(),
                content: probe_prompt.to_string(),
            }];
            run_chat_completion(
                &base,
                key.as_deref(),
                &profile.model,
                &msgs,
                &profile.name,
            )
            .await
        }
    };

    let latency_ms = started.elapsed().as_millis() as u64;

    match raw_result {
        Ok(raw) => {
            let (reply, _) = parse_assistant_reply(&raw);
            let shown_reply = if reply.is_empty() {
                clean_for_speech(&raw)
            } else {
                reply
            };
            Ok(ProviderTestResult {
                ok: true,
                provider: profile.name.clone(),
                model: model_label,
                latency_ms,
                reply: shown_reply.clone(),
                detail: format!(
                    "{} responded in {latency_ms} ms: \"{shown_reply}\"",
                    profile.name
                ),
            })
        }
        Err(err) => Ok(ProviderTestResult {
            ok: false,
            provider: profile.name.clone(),
            model: model_label,
            latency_ms,
            reply: String::new(),
            detail: err,
        }),
    }
}

/// Executes one voice turn against the **user-selected** provider profile only,
/// injecting live desktop context and authoritative Jarvis conversation history.
/// Never falls back silently to a different provider (`FR-25`).
pub async fn execute_turn(
    cfg: &AppConfig,
    history: &[ChatMessage],
    history_transcript: &str,
    user_text: &str,
    desktop: &DesktopContext,
    browser_state: Option<&BrowserStateSnapshot>,
    work_dir: &Path,
) -> Result<AssistantTurnResult, String> {
    let profile = cfg.active_provider_profile();
    let system_prompt = build_system_prompt(cfg, desktop, browser_state);

    match profile.kind {
        ProviderKind::Opencode => {
            let history_block = if history_transcript.trim().is_empty() {
                "\n\nRecent conversation history: (none yet — this is the first message of the session)".to_string()
            } else {
                format!(
                    "\n\nRecent conversation history (most recent last):\n{history_transcript}"
                )
            };
            let prompt = format!(
                "{system_prompt}{history_block}\n\nLatest user voice request: \"{user_text}\"\nReply ONLY with the JSON object {{\"reply\":\"...\",\"actions\":[...]}}."
            );

            // Always pass explicit Jarvis conversation memory instead of fragile CLI --session/--archived flags.
            let (raw, next_sid) =
                opencode::run_turn(&profile.model, None, &prompt, work_dir).await?;
            let (reply, actions) = parse_assistant_reply(&raw);
            Ok(AssistantTurnResult {
                reply,
                actions,
                opencode_session_id: next_sid,
            })
        }

        ProviderKind::Groq => {
            let key = get_provider_secret(&profile.id)?.ok_or_else(|| {
                format!(
                    "{} API key is not configured. Add it in Settings → Models.",
                    profile.name
                )
            })?;
            let base = if profile.base_url.trim().is_empty() {
                GROQ_BASE_URL
            } else {
                profile.base_url.as_str()
            };
            let messages = build_chat_messages(&system_prompt, history, user_text);
            let raw =
                run_chat_completion(base, Some(&key), &profile.model, &messages, &profile.name)
                    .await?;
            let (reply, actions) = parse_assistant_reply(&raw);
            Ok(AssistantTurnResult {
                reply,
                actions,
                opencode_session_id: None,
            })
        }

        ProviderKind::Local => {
            let base = validate_base_url(&profile.base_url)?;
            let messages = build_chat_messages(&system_prompt, history, user_text);
            let raw =
                run_chat_completion(&base, None, &profile.model, &messages, &profile.name).await?;
            let (reply, actions) = parse_assistant_reply(&raw);
            Ok(AssistantTurnResult {
                reply,
                actions,
                opencode_session_id: None,
            })
        }

        ProviderKind::OpenaiCompatible => {
            let base = validate_base_url(&profile.base_url)?;
            let key = get_provider_secret(&profile.id)?;
            let messages = build_chat_messages(&system_prompt, history, user_text);
            let raw = run_chat_completion(
                &base,
                key.as_deref(),
                &profile.model,
                &messages,
                &profile.name,
            )
            .await?;
            let (reply, actions) = parse_assistant_reply(&raw);
            Ok(AssistantTurnResult {
                reply,
                actions,
                opencode_session_id: None,
            })
        }
    }
}

fn build_chat_messages(
    system_prompt: &str,
    history: &[ChatMessage],
    user_text: &str,
) -> Vec<ChatMessage> {
    let mut messages = Vec::with_capacity(MAX_HISTORY_MESSAGES + 2);
    messages.push(ChatMessage {
        role: "system".to_string(),
        content: system_prompt.to_string(),
    });

    let skip = history.len().saturating_sub(MAX_HISTORY_MESSAGES);
    for msg in history.iter().skip(skip) {
        messages.push(msg.clone());
    }

    messages.push(ChatMessage {
        role: "user".to_string(),
        content: user_text.to_string(),
    });
    messages
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::opencode::{parse_models_output, parse_opencode_ndjson};

    #[test]
    fn parse_structured_reply_extracts_reply_and_actions() {
        let raw = r#"{"reply": "I'm doing great, Sir! Opening the terminal now.", "actions": [{"tool": "open_app", "command": "cosmic-term"}]}"#;
        let (reply, actions) = parse_assistant_reply(raw);
        assert_eq!(reply, "I'm doing great, Sir! Opening the terminal now.");
        assert_eq!(
            actions,
            vec![AssistantToolCall::OpenApp {
                command: "cosmic-term".to_string(),
                args: Vec::new(),
            }]
        );
    }

    #[test]
    fn multi_task_reply_parses_multiple_ordered_actions() {
        let raw = r#"{"reply": "Opening a new Firefox tab, launching the terminal, and muting audio, Sir.", "actions": [{"tool": "open_browser_tab", "url": "https://github.com"}, {"tool": "open_app", "command": "cosmic-term"}, {"tool": "volume_control", "action": "mute"}]}"#;
        let (reply, actions) = parse_assistant_reply(raw);
        assert!(reply.contains("Firefox"));
        assert_eq!(actions.len(), 3);
        assert_eq!(
            actions[0],
            AssistantToolCall::OpenBrowserTab {
                url: Some("https://github.com".to_string()),
                query: None,
            }
        );
        assert_eq!(
            actions[1],
            AssistantToolCall::OpenApp {
                command: "cosmic-term".to_string(),
                args: Vec::new(),
            }
        );
        assert_eq!(
            actions[2],
            AssistantToolCall::VolumeControl {
                action: "mute".to_string(),
                percent: None,
            }
        );
    }

    #[test]
    fn parse_structured_reply_handles_fences_think_blocks_and_unknown_actions() {
        let raw = "<think>User wants terminal and HUD</think>\n```json\n{\n  \"reply\": \"**Right away**, Sir.\",\n  \"actions\": [{\"tool\": \"show_hud\"}, {\"tool\": \"rm_rf_everything\"}]\n}\n```";
        let (reply, actions) = parse_assistant_reply(raw);
        assert_eq!(reply, "Right away, Sir.");
        assert_eq!(actions, vec![AssistantToolCall::ShowHud]);
    }

    #[test]
    fn parse_plain_text_reply_falls_back_gracefully() {
        let raw = "I am doing great today, Sir! Ready whenever you are.";
        let (reply, actions) = parse_assistant_reply(raw);
        assert_eq!(reply, raw);
        assert!(actions.is_empty());
    }

    #[test]
    fn parse_opencode_ndjson_extracts_text_and_session() {
        let ndjson = concat!(
            "{\"type\":\"step_start\",\"sessionID\":\"ses_abc123\",\"part\":{\"type\":\"step-start\"}}\n",
            "{\"type\":\"text\",\"sessionID\":\"ses_abc123\",\"part\":{\"type\":\"text\",\"text\":\"{\\\"reply\\\":\\\"All good, Sir.\\\",\\\"actions\\\":[]}\"}}\n",
            "{\"type\":\"step_finish\",\"sessionID\":\"ses_abc123\",\"part\":{\"type\":\"step-finish\"}}\n"
        );
        let (text, sid) = parse_opencode_ndjson(ndjson).unwrap();
        assert_eq!(sid.as_deref(), Some("ses_abc123"));
        let (reply, actions) = parse_assistant_reply(&text);
        assert_eq!(reply, "All good, Sir.");
        assert!(actions.is_empty());
    }

    #[test]
    fn parse_opencode_models_handles_crlf_and_deduplicates() {
        let raw = "github-copilot/auto\r\ngoogle/antigravity-gemini-3.5-flash-lite\r\ngoogle/antigravity-gemini-3.5-flash-lite\r\n\r\n";
        let list = parse_models_output(raw);
        assert_eq!(
            list,
            vec![
                "github-copilot/auto".to_string(),
                "google/antigravity-gemini-3.5-flash-lite".to_string(),
            ]
        );
    }

    #[test]
    fn local_invalid_url_returns_actionable_error() {
        let err = validate_base_url("localhost:11434/v1").unwrap_err();
        assert!(err.contains("http://") && err.contains("https://"));
    }

    #[test]
    fn config_never_serializes_api_keys() {
        let cfg = AppConfig::default();
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(!json.contains("api_key"));
        assert!(!json.contains("secret"));
        assert!(!json.contains("token"));
    }

    #[test]
    fn sanitize_providers_supports_custom_openai_compatible_profiles() {
        let mut profiles = vec![ProviderProfile {
            id: "Open Router!".to_string(),
            name: "OpenRouter".to_string(),
            kind: ProviderKind::OpenaiCompatible,
            base_url: "https://openrouter.ai/api/v1/".to_string(),
            model: "anthropic/claude-sonnet-4".to_string(),
            remote: false,
        }];
        sanitize_provider_profiles(&mut profiles);
        assert_eq!(profiles[0].id, "open_router_");
        assert_eq!(profiles[0].base_url, "https://openrouter.ai/api/v1");
        assert!(profiles[0].remote);
    }
}
