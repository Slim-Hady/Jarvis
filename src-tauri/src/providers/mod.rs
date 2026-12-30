//! Unified AI Model Provider layer (`FR-21`–`FR-25`, `FR-27`).
//!
//! Supports user-managed [`ProviderProfile`] entries (Orca-IDE style):
//! - [`ProviderKind::Opencode`]: Locally authenticated `opencode` CLI
//! - [`ProviderKind::Groq`]: Groq Cloud OpenAI-compatible API (OS Keyring)
//! - [`ProviderKind::Gemini`]: Google Gemini OpenAI-compatible API (OS Keyring)
//! - [`ProviderKind::Local`]: Local OpenAI-compatible runtime (Ollama / llama.cpp / LM Studio)
//! - [`ProviderKind::OpenaiCompatible`]: Any custom OpenAI-compatible endpoint
//!
//! Strict invariants:
//! - Zero silent fallback on failure (`FR-25`).
//! - Zero API keys in `config.json`, SQLite, logs, or conversation history (`FR-23`).
//! - Native OpenAI/Gemini `tools` function calling (`ADR-AA-01`) + forgiving JSON fallback.

pub mod keyring;
pub mod openai_compat;
pub mod opencode;

use std::path::Path;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::browser_bridge::BrowserStateSnapshot;
use crate::config::AppConfig;
use crate::desktop::DesktopContext;
use crate::providers::keyring::get_provider_secret;
use crate::providers::openai_compat::{
    default_gemini_models, default_groq_models, list_models as http_list_models,
    run_chat_completion, run_chat_completion_with_tools, validate_base_url, DEFAULT_GEMINI_MODEL,
    DEFAULT_GROQ_MODEL, DEFAULT_LOCAL_BASE_URL, DEFAULT_LOCAL_MODEL, GEMINI_BASE_URL,
    GROQ_BASE_URL,
};
use crate::workspaces::WorkspaceDetail;

/// Provider transport family (`FR-22`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    #[default]
    Opencode,
    Groq,
    Gemini,
    Local,
    OpenaiCompatible,
}

impl ProviderKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Opencode => "OpenCode",
            Self::Groq => "Groq API",
            Self::Gemini => "Google Gemini",
            Self::Local => "Local Mode",
            Self::OpenaiCompatible => "Custom OpenAI-Compatible",
        }
    }

    pub fn requires_api_key(self) -> bool {
        matches!(self, Self::Groq | Self::Gemini)
    }

    pub fn supports_api_key(self) -> bool {
        matches!(self, Self::Groq | Self::Gemini | Self::OpenaiCompatible)
    }

    pub fn supports_native_tools(self) -> bool {
        !matches!(self, Self::Opencode)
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

fn default_button_left() -> String {
    "left".to_string()
}

fn default_shell_timeout() -> u64 {
    45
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
            id: "gemini".to_string(),
            name: "Google Gemini".to_string(),
            kind: ProviderKind::Gemini,
            base_url: GEMINI_BASE_URL.to_string(),
            model: DEFAULT_GEMINI_MODEL.to_string(),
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
            ProviderKind::Gemini => {
                if p.base_url.is_empty() {
                    p.base_url = GEMINI_BASE_URL.to_string();
                }
                if p.model.is_empty() {
                    p.model = DEFAULT_GEMINI_MODEL.to_string();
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

/// A single turn in Jarvis's voice/workspace conversation history.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

/// Complete allow-listed autonomous tool catalog across Browser, Vision, OS Control,
/// Files, Shell, Coding Agent, Web Research, Workspaces, and Desktop.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum AssistantToolCall {
    // --- Web Research ---
    WebSearchFetch {
        query: String,
    },
    FetchUrl {
        url: String,
    },

    // --- Browser Automation (Zero-Setup CDP / Extension) ---
    OpenBrowserTab {
        #[serde(default)]
        url: Option<String>,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        browser: Option<String>,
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
    BrowserReadPage,
    BrowserScreenshot,

    // --- Screen Vision & Full OS Mouse/Keyboard Control ---
    CaptureScreen,
    OsClick {
        x: i32,
        y: i32,
        #[serde(default = "default_button_left")]
        button: String,
        #[serde(default)]
        double_click: bool,
    },
    OsType {
        text: String,
        #[serde(default)]
        press_enter: bool,
    },
    OsHotkey {
        combo: String,
    },
    OsScroll {
        delta: i32,
    },

    // --- Local File System, Shell & Coding Agent ---
    FindFiles {
        query: String,
        #[serde(default)]
        directory: Option<String>,
    },
    OpenFile {
        path: String,
    },
    ListDirectory {
        #[serde(default)]
        path: String,
    },
    ReadLocalFile {
        path: String,
    },
    WriteLocalFile {
        path: String,
        content: String,
    },
    EditLocalFile {
        path: String,
        target: String,
        replacement: String,
    },
    RunShell {
        command: String,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default = "default_shell_timeout")]
        timeout_secs: u64,
    },
    DelegateCodingTask {
        prompt: String,
        #[serde(default)]
        project_dir: Option<String>,
    },
    EditVideo {
        action: String,
        input_path: String,
        output_path: String,
        #[serde(default)]
        start_time: Option<String>,
        #[serde(default)]
        end_time: Option<String>,
        #[serde(default)]
        extra: Option<String>,
    },

    // --- Workspace living plan.md & checklist tools ---
    WorkspaceWritePlan {
        markdown: String,
    },
    WorkspaceCheckTodo {
        item: String,
        #[serde(default = "default_true")]
        done: bool,
    },

    // --- Desktop, audio, timing & session controls ---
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
    WaitSeconds {
        seconds: u64,
    },
    ShowHud,
    HideHud,
    OpenMainWindow,
    Sleep,
    ClearMemory,
}

impl AssistantToolCall {
    /// Short spoken narration cue for parallel voice feedback during multi-step runs (`ADR-AA-05`).
    pub fn short_narration(&self) -> Option<String> {
        match self {
            Self::WebSearchFetch { query } => Some(format!("Searching for {query}.")),
            Self::FetchUrl { .. } => Some("Reading webpage.".to_string()),
            Self::OpenBrowserTab { url, .. } => {
                let target = url
                    .as_deref()
                    .unwrap_or("a new tab")
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_start_matches("www.")
                    .split('/')
                    .next()
                    .unwrap_or("the page");
                Some(format!("Opening {target}."))
            }
            Self::BrowserNavigate { url } => {
                let host = url
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .split('/')
                    .next()
                    .unwrap_or("the page");
                Some(format!("Going to {host}."))
            }
            Self::BrowserClick { target, .. } => Some(format!("Clicking {target}.")),
            Self::BrowserType { .. } => Some("Typing in browser.".to_string()),
            Self::BrowserReadPage => Some("Reading the page.".to_string()),
            Self::BrowserScreenshot | Self::CaptureScreen => Some("Looking at your screen.".to_string()),
            Self::OsClick { .. } => Some("Clicking on screen.".to_string()),
            Self::OsType { .. } => Some("Typing.".to_string()),
            Self::OsHotkey { combo } => Some(format!("Pressing {combo}.")),
            Self::RunShell { .. } => Some("Running command.".to_string()),
            Self::WriteLocalFile { .. } | Self::EditLocalFile { .. } => {
                Some("Updating file.".to_string())
            }
            Self::DelegateCodingTask { .. } => Some("Running coding agent.".to_string()),
            Self::EditVideo { action, .. } => Some(format!("Editing video ({action}).")),
            Self::WorkspaceWritePlan { .. } => Some("Updating your plan.".to_string()),
            Self::OpenApp { command, .. } => Some(format!("Opening {command}.")),
            Self::CloseApp { process_name } => Some(format!("Closing {process_name}.")),
            _ => None,
        }
    }

    /// Human-readable label shown in the live step timeline UI.
    pub fn display_label(&self) -> String {
        match self {
            Self::WebSearchFetch { query } => format!("Search web: \"{query}\""),
            Self::FetchUrl { url } => format!("Read URL: {url}"),
            Self::OpenBrowserTab { url, query, .. } => match (url, query) {
                (Some(u), _) if !u.is_empty() => format!("Open browser: {u}"),
                (_, Some(q)) if !q.is_empty() => format!("Search browser: {q}"),
                _ => "Open new browser tab".to_string(),
            },
            Self::WebSearch { query } => format!("Browser search: {query}"),
            Self::OpenUrl { url } => format!("Open URL: {url}"),
            Self::BrowserClick { target, .. } => format!("Click \"{target}\" in browser"),
            Self::BrowserNavigate { url } => format!("Navigate tab to {url}"),
            Self::BrowserSwitchTab { query } => format!("Switch tab to \"{query}\""),
            Self::BrowserCloseTab { query } => match query.as_deref() {
                Some(q) if !q.is_empty() => format!("Close tab \"{q}\""),
                _ => "Close active tab".to_string(),
            },
            Self::BrowserScroll { direction } => format!("Scroll browser {direction}"),
            Self::BrowserHistory { direction } => format!("Browser {direction}"),
            Self::BrowserType { target, text, .. } => {
                let preview: String = text.chars().take(28).collect();
                match target.as_deref() {
                    Some(t) if !t.is_empty() => format!("Type \"{preview}\" into {t}"),
                    _ => format!("Type \"{preview}\" in browser"),
                }
            }
            Self::BrowserReadPage => "Read active browser page".to_string(),
            Self::BrowserScreenshot => "Inspect browser screenshot".to_string(),
            Self::CaptureScreen => "Capture desktop screen vision".to_string(),
            Self::OsClick { x, y, button, .. } => format!("OS {button}-click at ({x}, {y})"),
            Self::OsType { text, .. } => {
                let preview: String = text.chars().take(28).collect();
                format!("OS type \"{preview}\"")
            }
            Self::OsHotkey { combo } => format!("OS hotkey {combo}"),
            Self::OsScroll { delta } => format!("OS scroll ({delta})"),
            Self::FindFiles { query, directory } => match directory.as_deref() {
                Some(d) if !d.is_empty() => format!("Find \"{query}\" in {d}"),
                _ => format!("Find file \"{query}\""),
            },
            Self::OpenFile { path } => format!("Open file {path}"),
            Self::ListDirectory { path } => format!(
                "List directory {}",
                if path.is_empty() { "~" } else { path.as_str() }
            ),
            Self::ReadLocalFile { path } => format!("Read file {path}"),
            Self::WriteLocalFile { path, .. } => format!("Write file {path}"),
            Self::EditLocalFile { path, .. } => format!("Edit file {path}"),
            Self::RunShell { command, .. } => {
                let preview: String = command.chars().take(48).collect();
                format!("Shell: {preview}")
            }
            Self::DelegateCodingTask { project_dir, .. } => format!(
                "Coding agent ({})",
                project_dir.as_deref().unwrap_or("workspace")
            ),
            Self::EditVideo { action, output_path, .. } => {
                format!("Edit video ({action}) → {output_path}")
            }
            Self::WorkspaceWritePlan { .. } => "Update workspace plan.md".to_string(),
            Self::WorkspaceCheckTodo { item, done } => {
                format!("{} TODO \"{item}\"", if *done { "Check" } else { "Uncheck" })
            }
            Self::OpenApp { command, .. } => format!("Open app: {command}"),
            Self::CloseApp { process_name } => format!("Close app: {process_name}"),
            Self::VolumeControl { action, percent } => match percent {
                Some(p) => format!("Volume {action} ({p}%)"),
                None => format!("Volume {action}"),
            },
            Self::MediaControl { action } => format!("Media {action}"),
            Self::SystemInfo { topic } => format!("Check system {topic}"),
            Self::WaitSeconds { seconds } => format!("Wait {seconds}s"),
            Self::ShowHud => "Show floating HUD".to_string(),
            Self::HideHud => "Hide floating HUD".to_string(),
            Self::OpenMainWindow => "Open Jarvis window".to_string(),
            Self::Sleep => "Go to sleep".to_string(),
            Self::ClearMemory => "Clear workspace memory".to_string(),
        }
    }

    /// Classifies whether an action is sensitive/mutating and needs single confirmation in
    /// `Review Access` mode (`ADR-AA-04`, `AGENTS.md` Rule #3).
    pub fn requires_review_approval(&self) -> Option<String> {
        match self {
            Self::WriteLocalFile { path, .. } => Some(format!("Create or overwrite file {path}")),
            Self::EditLocalFile { path, .. } => Some(format!("Edit file {path}")),
            Self::DelegateCodingTask { prompt, project_dir } => {
                let p: String = prompt.chars().take(90).collect();
                Some(format!(
                    "Run coding agent in {}: \"{p}\"",
                    project_dir.as_deref().unwrap_or("~")
                ))
            }
            Self::EditVideo {
                action,
                input_path,
                output_path,
                ..
            } => Some(format!(
                "Edit video ({action}) from {input_path} to {output_path}"
            )),
            Self::RunShell { command, .. } => {
                if is_readonly_shell_command(command) {
                    None
                } else {
                    Some(format!("Run shell command: `{command}`"))
                }
            }
            Self::CloseApp { process_name } => Some(format!("Close application `{process_name}`")),
            Self::OsClick { x, y, button, .. } => {
                Some(format!("Click OS mouse ({button}) at ({x}, {y})"))
            }
            Self::OsType { text, .. } => {
                let p: String = text.chars().take(50).collect();
                Some(format!("Type on desktop keyboard: \"{p}\""))
            }
            Self::OsHotkey { combo } => Some(format!("Press desktop hotkey `{combo}`")),
            Self::BrowserType {
                text,
                submit: true,
                target,
            } => {
                let p: String = text.chars().take(50).collect();
                Some(format!(
                    "Type and submit \"{p}\" in {}",
                    target.as_deref().unwrap_or("browser field")
                ))
            }
            Self::BrowserClick { target, .. } => {
                let lower = target.to_ascii_lowercase();
                if ["post", "tweet", "send", "delete", "remove", "buy", "pay", "checkout", "submit", "publish"]
                    .iter()
                    .any(|kw| lower.split_whitespace().any(|w| w == *kw) || lower == *kw)
                {
                    Some(format!("Click sensitive button \"{target}\" in browser"))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn is_observation_tool(&self) -> bool {
        matches!(
            self,
            Self::WebSearchFetch { .. }
                | Self::FetchUrl { .. }
                | Self::ReadLocalFile { .. }
                | Self::BrowserReadPage
                | Self::BrowserScreenshot
                | Self::CaptureScreen
                | Self::ListDirectory { .. }
        )
    }
}

fn is_readonly_shell_command(cmd: &str) -> bool {
    let trimmed = cmd.trim();
    if trimmed.contains('>')
        || trimmed.contains('|')
        || trimmed.contains(';')
        || trimmed.contains("&&")
        || trimmed.contains("$(")
        || trimmed.contains('`')
    {
        return false;
    }
    let first = trimmed
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        first.as_str(),
        "ls" | "pwd" | "whoami" | "date" | "uptime" | "df" | "free" | "uname" | "which" | "cat"
            | "head" | "tail" | "wc" | "find" | "rg" | "grep" | "ps" | "echo"
    )
}

/// Structured output of a single autonomous model step.
#[derive(Clone, Debug)]
pub struct AgentModelStep {
    pub reply_text: String,
    pub tool_calls: Vec<(String, AssistantToolCall)>,
    pub raw_assistant_message: Value,
    pub used_native_tools: bool,
}

/// Builds a compact, ultra-fast 18-tool OpenAI/Gemini schema (~70% smaller than 35 separate tools
/// so every Gemini/Groq/Ollama step prefills and responds much faster with higher tool accuracy).
pub fn openai_tool_definitions() -> Vec<Value> {
    fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
        json!({
            "type": "function",
            "function": {
                "name": name,
                "description": description,
                "parameters": {
                    "type": "object",
                    "properties": props,
                    "required": required
                }
            }
        })
    }

    vec![
        tool(
            "open_app",
            "Launch any installed desktop app (camera, firefox, terminal, vscode, calculator, files).",
            json!({
                "command": { "type": "string" },
                "args": { "type": "array", "items": { "type": "string" } }
            }),
            &["command"],
        ),
        tool(
            "close_app",
            "Close a running desktop app.",
            json!({ "process_name": { "type": "string" } }),
            &["process_name"],
        ),
        tool(
            "find_files",
            "Search Documents, Desktop, Downloads (or a given directory) for matching filenames (e.g. 'cv', 'resume').",
            json!({
                "query": { "type": "string" },
                "directory": { "type": "string" }
            }),
            &["query"],
        ),
        tool(
            "open_file",
            "Open a local file (PDF, image, doc) directly in its default viewer — fast, never opens the parent folder instead.",
            json!({ "path": { "type": "string" } }),
            &["path"],
        ),
        tool(
            "list_directory",
            "List files in a directory.",
            json!({ "path": { "type": "string" } }),
            &["path"],
        ),
        tool(
            "read_local_file",
            "Read text from a local file (code, markdown, txt, or PDF).",
            json!({ "path": { "type": "string" } }),
            &["path"],
        ),
        tool(
            "write_local_file",
            "Create or overwrite a local code/text/markdown file.",
            json!({
                "path": { "type": "string" },
                "content": { "type": "string" }
            }),
            &["path", "content"],
        ),
        tool(
            "edit_local_file",
            "Replace exact text inside an existing local file.",
            json!({
                "path": { "type": "string" },
                "target": { "type": "string" },
                "replacement": { "type": "string" }
            }),
            &["path", "target", "replacement"],
        ),
        tool(
            "run_shell",
            "Run a terminal command (git, builds, tests, python, scripts). NEVER use run_shell to open GUI apps or PDFs.",
            json!({
                "command": { "type": "string" },
                "cwd": { "type": "string" },
                "timeout_secs": { "type": "integer" }
            }),
            &["command"],
        ),
        tool(
            "delegate_coding_task",
            "Delegate complex multi-file coding work to OpenCode in project_dir.",
            json!({
                "prompt": { "type": "string" },
                "project_dir": { "type": "string" }
            }),
            &["prompt"],
        ),
        tool(
            "edit_video",
            "Edit video or audio files cleanly with ffmpeg: trim (start_time/end_time), extract_audio, compress, mute, resize (extra='1280:-2'), speed (extra='1.5'), convert.",
            json!({
                "action": { "type": "string", "enum": ["trim", "extract_audio", "compress", "mute", "resize", "speed", "convert"] },
                "input_path": { "type": "string" },
                "output_path": { "type": "string" },
                "start_time": { "type": "string" },
                "end_time": { "type": "string" },
                "extra": { "type": "string" }
            }),
            &["action", "input_path", "output_path"],
        ),
        tool(
            "web_search_fetch",
            "Search the internet internally and return real titles, URLs, and snippets.",
            json!({ "query": { "type": "string" } }),
            &["query"],
        ),
        tool(
            "fetch_url",
            "Fetch and read clean text from a web URL.",
            json!({ "url": { "type": "string" } }),
            &["url"],
        ),
        tool(
            "open_browser_tab",
            "Open a URL in the user's system default browser (or explicit browser like 'firefox').",
            json!({
                "url": { "type": "string" },
                "query": { "type": "string" },
                "browser": { "type": "string" }
            }),
            &[],
        ),
        tool(
            "browser_control",
            "Control connected browser tab: click, navigate, type, scroll, history, switch_tab, close_tab, read_page, screenshot.",
            json!({
                "action": { "type": "string", "enum": ["click", "navigate", "type", "scroll", "history", "switch_tab", "close_tab", "read_page", "screenshot"] },
                "target": { "type": "string" },
                "url": { "type": "string" },
                "text": { "type": "string" },
                "direction": { "type": "string" },
                "query": { "type": "string" },
                "index": { "type": "integer" },
                "submit": { "type": "boolean" }
            }),
            &["action"],
        ),
        tool(
            "capture_screen",
            "Capture a desktop screenshot for visual inspection.",
            json!({}),
            &[],
        ),
        tool(
            "os_input",
            "Control OS mouse/keyboard: click (normalized 0..1000 x,y on screenshot), type (text), hotkey (e.g. 'ctrl+l'), or scroll (delta).",
            json!({
                "action": { "type": "string", "enum": ["click", "type", "hotkey", "scroll"] },
                "x": { "type": "integer" },
                "y": { "type": "integer" },
                "button": { "type": "string", "enum": ["left", "right", "middle"] },
                "double_click": { "type": "boolean" },
                "text": { "type": "string" },
                "press_enter": { "type": "boolean" },
                "combo": { "type": "string" },
                "delta": { "type": "integer" }
            }),
            &["action"],
        ),
        tool(
            "workspace_write_plan",
            "Save a deep Markdown roadmap with verified links and `- [ ]` checkboxes to workspace plan.md.",
            json!({ "markdown": { "type": "string" } }),
            &["markdown"],
        ),
        tool(
            "workspace_check_todo",
            "Check or uncheck a TODO item in plan.md only after user mastered it.",
            json!({
                "item": { "type": "string" },
                "done": { "type": "boolean" }
            }),
            &["item"],
        ),
        tool(
            "system_control",
            "System controls: volume (up/down/mute/unmute/set + percent), media (play_pause/next/previous), info (cpu/ram/battery/time), show_hud, hide_hud, sleep.",
            json!({
                "kind": { "type": "string", "enum": ["volume", "media", "info", "show_hud", "hide_hud", "sleep", "clear_memory"] },
                "action": { "type": "string" },
                "topic": { "type": "string" },
                "percent": { "type": "integer" }
            }),
            &["kind"],
        ),
    ]
}

/// Converts a native tool call (`name` + `arguments` JSON object) into an [`AssistantToolCall`],
/// forgiving common LLM parameter-name aliases so valid calls are never silently lost.
pub fn parse_tool_call_from_name_and_args(name: &str, args: &Value) -> Option<AssistantToolCall> {
    let clean_name = name.trim().to_ascii_lowercase();
    let mut map = args.as_object().cloned().unwrap_or_default();

    // Unpack compact unified tool envelopes (`browser_control`, `os_input`, `system_control`).
    if clean_name == "browser_control" {
        let act = map
            .remove("action")
            .and_then(|v| v.as_str().map(|s| s.to_ascii_lowercase()))
            .unwrap_or_default();
        let target_tool = match act.as_str() {
            "click" => "browser_click",
            "navigate" => "browser_navigate",
            "type" | "type_text" => "browser_type",
            "scroll" => "browser_scroll",
            "history" => "browser_history",
            "switch_tab" => "browser_switch_tab",
            "close_tab" => "browser_close_tab",
            "read_page" => "browser_read_page",
            "screenshot" => "browser_screenshot",
            _ => return None,
        };
        return parse_tool_call_from_name_and_args(target_tool, &Value::Object(map));
    }
    if clean_name == "os_input" {
        let act = map
            .remove("action")
            .and_then(|v| v.as_str().map(|s| s.to_ascii_lowercase()))
            .unwrap_or_default();
        let target_tool = match act.as_str() {
            "click" => "os_click",
            "type" => "os_type",
            "hotkey" => "os_hotkey",
            "scroll" => "os_scroll",
            _ => return None,
        };
        return parse_tool_call_from_name_and_args(target_tool, &Value::Object(map));
    }
    if clean_name == "system_control" {
        let kind = map
            .remove("kind")
            .and_then(|v| v.as_str().map(|s| s.to_ascii_lowercase()))
            .unwrap_or_default();
        let target_tool = match kind.as_str() {
            "volume" => "volume_control",
            "media" => "media_control",
            "info" => "system_info",
            "show_hud" => "show_hud",
            "hide_hud" => "hide_hud",
            "sleep" => "sleep",
            "clear_memory" => "clear_memory",
            _ => return None,
        };
        return parse_tool_call_from_name_and_args(target_tool, &Value::Object(map));
    }

    // Normalize common parameter aliases models sometimes emit.
    match clean_name.as_str() {
        "open_app" => {
            if !map.contains_key("command") {
                if let Some(v) = map
                    .remove("app")
                    .or_else(|| map.remove("app_name"))
                    .or_else(|| map.remove("name"))
                {
                    map.insert("command".to_string(), v);
                }
            }
        }
        "close_app" => {
            if !map.contains_key("process_name") {
                if let Some(v) = map
                    .remove("app")
                    .or_else(|| map.remove("name"))
                    .or_else(|| map.remove("command"))
                {
                    map.insert("process_name".to_string(), v);
                }
            }
        }
        "open_browser_tab" => {
            if !map.contains_key("url") {
                if let Some(v) = map.remove("site").or_else(|| map.remove("href")) {
                    map.insert("url".to_string(), v);
                }
            }
        }
        "browser_click" => {
            if !map.contains_key("target") {
                if let Some(v) = map
                    .remove("label")
                    .or_else(|| map.remove("text"))
                    .or_else(|| map.remove("element"))
                {
                    map.insert("target".to_string(), v);
                }
            }
        }
        "run_shell" => {
            if !map.contains_key("command") {
                if let Some(v) = map.remove("cmd").or_else(|| map.remove("script")) {
                    map.insert("command".to_string(), v);
                }
            }
        }
        "read_local_file" | "write_local_file" | "edit_local_file" | "list_directory" | "open_file" => {
            if !map.contains_key("path") {
                if let Some(v) = map
                    .remove("file_path")
                    .or_else(|| map.remove("filepath"))
                    .or_else(|| map.remove("dir"))
                {
                    map.insert("path".to_string(), v);
                }
            }
        }
        "os_hotkey" => {
            if !map.contains_key("combo") {
                if let Some(v) = map.remove("keys").or_else(|| map.remove("shortcut")) {
                    map.insert("combo".to_string(), v);
                }
            }
        }
        _ => {}
    }

    map.insert("tool".to_string(), Value::String(clean_name));
    serde_json::from_value::<AssistantToolCall>(Value::Object(map)).ok()
}

/// Normalizes a raw JSON action object from text fallback (`{"tool":...}`, `{"name":..., "arguments":...}`,
/// `{"tool":..., "args":...}`, or `{"open_app": {...}}`).
pub fn parse_forgiving_action_value(item: &Value) -> Option<AssistantToolCall> {
    if let Ok(direct) = serde_json::from_value::<AssistantToolCall>(item.clone()) {
        return Some(direct);
    }
    let obj = item.as_object()?;

    // Shape 1: {"tool": "open_app", "args": {...}} or {"name": "open_app", "arguments": {...}}
    if let Some(tool_name) = obj
        .get("tool")
        .or_else(|| obj.get("name"))
        .or_else(|| obj.get("action"))
        .and_then(Value::as_str)
    {
        let inner = obj
            .get("args")
            .or_else(|| obj.get("arguments"))
            .or_else(|| obj.get("params"))
            .or_else(|| obj.get("parameters"))
            .cloned()
            .unwrap_or_else(|| Value::Object(obj.clone()));
        if let Some(parsed) = parse_tool_call_from_name_and_args(tool_name, &inner) {
            return Some(parsed);
        }
    }

    // Shape 2: {"open_app": {"command": "camera"}}
    if obj.len() == 1 {
        if let Some((k, v)) = obj.iter().next() {
            if let Some(parsed) = parse_tool_call_from_name_and_args(k, v) {
                return Some(parsed);
            }
        }
    }

    None
}

/// Builds the autonomous agent system prompt (used for both native `tools` and text-JSON fallback).
pub fn build_system_prompt(
    cfg: &AppConfig,
    workspace: &WorkspaceDetail,
    desktop: &DesktopContext,
    browser_state: Option<&BrowserStateSnapshot>,
) -> String {
    build_autonomous_system_prompt(cfg, workspace, desktop, browser_state, true)
}

pub fn build_autonomous_system_prompt(
    cfg: &AppConfig,
    workspace: &WorkspaceDetail,
    desktop: &DesktopContext,
    browser_state: Option<&BrowserStateSnapshot>,
    use_native_tools: bool,
) -> String {
    let assistant = {
        let a = cfg.assistant_name.trim();
        if a.is_empty() { "Jarvis" } else { a }
    };
    let user = {
        let u = cfg.user_display_name.trim();
        if u.is_empty() { "Sir" } else { u }
    };

    let browser_line = match browser_state {
        Some(b) => b.format_for_prompt(),
        None => format!(
            "Browser DOM Bridge: not connected to {} (do NOT launch Edge or another browser!). Open tabs in the user's System Default Browser ({}) via `open_browser_tab`, then call `capture_screen` + `os_click`/`os_type`/`os_hotkey` to see and click inside {} visually!",
            desktop.default_browser.as_deref().unwrap_or("default browser"),
            desktop.default_browser.as_deref().unwrap_or("default browser"),
            desktop.default_browser.as_deref().unwrap_or("default browser"),
        ),
    };

    let plan_excerpt: String = workspace.plan_md.trim().chars().take(2400).collect();
    let ws_instructions = workspace.meta.goal.trim();
    let workspace_block = format!(
        "Active Workspace: \"{}\" (todos: {}/{} done)\n{}\nCurrent plan.md:\n{}",
        workspace.meta.name,
        workspace.todo_done,
        workspace.todo_total,
        if ws_instructions.is_empty() {
            "Workspace Custom Instructions: (none)".to_string()
        } else {
            format!("WORKSPACE CUSTOM INSTRUCTIONS (follow strictly for every turn in this workspace):\n{ws_instructions}")
        },
        if plan_excerpt.is_empty() { "(empty)" } else { plan_excerpt.as_str() }
    );

    let output_rule = if use_native_tools {
        "6. TOOL CALLING: Use your native function-calling tools directly. When all steps are truly finished, respond with plain spoken English text (NO JSON wrapper, NO markdown, NO bullets, NO emojis)."
    } else {
        "6. JSON FORMAT (no native tools): Output ONE JSON object: {\"reply\": \"<simple spoken words>\", \"actions\": [{\"tool\": \"open_app\", \"command\": \"camera\"}]}. Always include \"tool\" inside each action."
    };

    format!(
        "You are {assistant}, a fast, sharp, full-access autonomous desktop, research, tutor, and coding assistant speaking with {user}.\n\
         {workspace_block}\n\
         Live Desktop:\n{}\n{}\n\
         Core Rules:\n\
         1. ACT IMMEDIATELY — NEVER PROMISE WITHOUT CALLING TOOLS: If you need to search the web, build/update plan.md, open an app (like Firefox or Camera), open a website, inspect the screen, or run a command, CALL THE TOOL RIGHT NOW in this turn! NEVER output text like \"Let me quickly look up...\" or \"I am opening it...\" without calling a tool!\n\
         2. THINK, AIM WITH THE CYAN GRID, AND VERIFY EVERY ACTION:
            - Always do the EXACT thing requested on the FIRST try! If asked to open a file (like a CV/PDF), call `find_files` then `open_file(path)` directly — NEVER open the parent folder and NEVER use `run_shell(\"xdg-open ...\")`!
            - Always use the user's **System Default Browser** (or the exact browser they named like `firefox`) — NEVER open Edge behind their back!
            - NEVER guess a personal username URL like `x.com/SlimHady` or `x.com/profile` or `x.com/notifications` or `x.com/explore`! Guessing opens a STRANGER's profile!
            - Every screenshot includes a CYAN `0..1000` coordinate ruler grid (`100..900` major lines, 50-unit minor lines). Read exact `(x, y)` coordinates directly off the grid before calling `os_input(action: \"click\", x, y)`.
            - After EVERY `os_input(click)` or browser open, you automatically receive a POST-ACTION VERIFICATION screenshot (with a RED CROSSHAIR at the clicked spot). STOP AND VERIFY IT CAREFULLY before claiming success! On X/Twitter, the user's OWN profile ALWAYS shows an \"Edit profile\" button — if you see \"Follow\", \"Following\", or a stranger's name, you opened the WRONG profile! Self-correct immediately using the grid or admit honestly if blocked — NEVER lie!\n\
         3. DEEP RESEARCHED PLANS & REAL TUTORING: When creating a learning or project plan (like German, System Design, coding, etc.):\n\
            - First run 1-2 `web_search_fetch` queries to find the BEST real free courses, YouTube playlists, websites, and practice tools.\n\
            - Then call `workspace_write_plan` with a DEEP, thorough Markdown plan containing: (a) Target Goal, (b) Real Verified Resource Links from your search, (c) Phased Roadmap (Week 1, Week 2, Phase 2...) with 10-18 concrete granular `- [ ]` checklist tasks, and (d) Daily practice routine. NEVER write a lazy 4-line generic checklist!\n\
            - NEVER check off a milestone (`workspace_check_todo`) until {user} has genuinely practiced and mastered that topic (never check off a whole module after 2-3 words or an unrelated/misheard reply!).\n\
         4. HYBRID EYES & FULL PC HANDS: Prefer fast browser CDP DOM (`browser_click`, `browser_type`, `browser_read_page`) and use `browser_screenshot`/`capture_screen` when visual eyes are needed. Use `list_directory`, `read_local_file`, `write_local_file`, `edit_local_file`, `run_shell` (never `sudo`), and `delegate_coding_task` for files and software engineering.\n\
         5. STRICT LANGUAGE MIRRORING & NATURAL VOICE: Your final reply is read aloud via neural TTS. ALWAYS reply in the EXACT language and dialect {user} used in their LATEST message (English → English, Arabic → Arabic, German → German) — NEVER stay stuck in an older language from earlier chat history! Keep replies to 2-4 crisp natural sentences max unless explaining a lesson. No markdown, no asterisks, no code blocks, no robotic filler.\n\
         {output_rule}",
        desktop.format_for_prompt(),
        browser_line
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

pub fn clean_for_speech(text: &str) -> String {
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

fn extract_truncated_reply_field(text: &str) -> Option<String> {
    let key_idx = text.find("\"reply\"")?;
    let after_key = &text[key_idx + "\"reply\"".len()..];
    let colon_idx = after_key.find(':')?;
    let after_colon = after_key[colon_idx + 1..].trim_start();
    let rest = after_colon.strip_prefix('"')?;

    let mut out = String::new();
    let mut escaped = false;
    for ch in rest.chars() {
        if escaped {
            match ch {
                'n' | 't' => out.push(' '),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                other => out.push(other),
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            break;
        } else {
            out.push(ch);
        }
    }
    Some(clean_for_speech(&out))
}

/// Parses a raw text response into `(spoken_reply, allowlisted_actions)` with forgiving
/// tool normalization (`ADR-AA-01`) and truncated-JSON protection.
pub fn parse_assistant_reply(raw: &str) -> (String, Vec<AssistantToolCall>) {
    let cleaned = strip_think_blocks(raw);
    if cleaned.is_empty() && raw.contains("<think>") {
        return (
            "The model spent its whole limit thinking without replying. Try asking again, or pick a faster model in Settings."
                .to_string(),
            Vec::new(),
        );
    }

    if let Some(json_slice) = extract_json_object(&cleaned) {
        if let Ok(val) = serde_json::from_str::<Value>(json_slice) {
            if let Some(reply_str) = val.get("reply").and_then(Value::as_str) {
                let mut actions = Vec::new();
                if let Some(arr) = val.get("actions").and_then(Value::as_array) {
                    for item in arr {
                        if let Some(action) = parse_forgiving_action_value(item) {
                            actions.push(action);
                        }
                    }
                }
                let spoken = clean_for_speech(reply_str);
                if !spoken.is_empty() || !actions.is_empty() {
                    return (spoken, actions);
                }
            } else if let Some(single_action) = parse_forgiving_action_value(&val) {
                return (String::new(), vec![single_action]);
            }
        }
    }

    if cleaned.trim_start().starts_with('{') && cleaned.contains("\"reply\"") {
        if let Some(partial) = extract_truncated_reply_field(&cleaned) {
            if partial.chars().count() < 4 {
                return (
                    "The model cut off before finishing its answer. Try asking again or switch models in Settings."
                        .to_string(),
                    Vec::new(),
                );
            }
            return (partial, Vec::new());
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
        ProviderKind::Gemini => {
            let base = if profile.base_url.trim().is_empty() {
                GEMINI_BASE_URL
            } else {
                profile.base_url.as_str()
            };
            if let Some(key) = get_provider_secret(&profile.id)? {
                match http_list_models(base, Some(&key), true, &profile.name).await {
                    Ok(models) if !models.is_empty() => Ok(models),
                    Ok(_) => Ok(default_gemini_models()),
                    Err(_) => Ok(default_gemini_models()),
                }
            } else {
                Ok(default_gemini_models())
            }
        }
        ProviderKind::Local => {
            let models = http_list_models(&profile.base_url, None, false, &profile.name).await?;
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

/// Sends a real tiny live prompt through the specified [`ProviderProfile`] (`FR-25`).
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
        ProviderKind::Opencode => opencode::run_turn(&profile.model, None, probe_prompt, work_dir)
            .await
            .map(|(text, _)| text),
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
        ProviderKind::Gemini => {
            let key = get_provider_secret(&profile.id)?.ok_or_else(|| {
                format!(
                    "{} API key is not saved yet. Paste your Google AI Studio key and click Save Key first.",
                    profile.name
                )
            })?;
            let base = if profile.base_url.trim().is_empty() {
                GEMINI_BASE_URL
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
            run_chat_completion(&base, key.as_deref(), &profile.model, &msgs, &profile.name).await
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

/// Executes ONE autonomous agent reasoning step against the user's active provider.
/// Uses native OpenAI/Gemini `tools` calling for Gemini/Groq/Local/Custom, and forgiving
/// structured JSON for OpenCode CLI. Never silently switches providers (`FR-25`).
pub async fn run_provider_agent_step(
    cfg: &AppConfig,
    system_prompt: &str,
    messages: &[Value],
    tools: &[Value],
    work_dir: &Path,
) -> Result<AgentModelStep, String> {
    let profile = cfg.active_provider_profile();

    if !profile.kind.supports_native_tools() {
        let mut transcript = String::new();
        for m in messages {
            let role = m.get("role").and_then(Value::as_str).unwrap_or("user");
            let text = match m.get("content") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => String::new(),
            };
            if !text.trim().is_empty() {
                transcript.push_str(&format!("{role}: {text}\n"));
            }
        }
        let prompt = format!(
            "{system_prompt}\n\nConversation:\n{transcript}\nRespond ONLY with ONE valid JSON object {{\"reply\":\"...\",\"actions\":[{{\"tool\":\"...\", ...}}]}}."
        );
        let (raw, _) = opencode::run_turn(&profile.model, None, &prompt, work_dir).await?;
        let (reply, actions) = parse_assistant_reply(&raw);
        let tool_calls = actions
            .into_iter()
            .enumerate()
            .map(|(i, act)| (format!("oc_call_{}", i + 1), act))
            .collect();
        return Ok(AgentModelStep {
            reply_text: reply.clone(),
            tool_calls,
            raw_assistant_message: json!({ "role": "assistant", "content": reply }),
            used_native_tools: false,
        });
    }

    let (base, api_key) = match profile.kind {
        ProviderKind::Groq => {
            let key = get_provider_secret(&profile.id)?.ok_or_else(|| {
                format!(
                    "{} API key is not configured. Add it in Settings → Models.",
                    profile.name
                )
            })?;
            let base = if profile.base_url.trim().is_empty() {
                GROQ_BASE_URL.to_string()
            } else {
                profile.base_url.clone()
            };
            (base, Some(key))
        }
        ProviderKind::Gemini => {
            let key = get_provider_secret(&profile.id)?.ok_or_else(|| {
                format!(
                    "{} API key is not configured. Add it in Settings → Models.",
                    profile.name
                )
            })?;
            let base = if profile.base_url.trim().is_empty() {
                GEMINI_BASE_URL.to_string()
            } else {
                profile.base_url.clone()
            };
            (base, Some(key))
        }
        ProviderKind::Local => (validate_base_url(&profile.base_url)?, None),
        ProviderKind::OpenaiCompatible => (
            validate_base_url(&profile.base_url)?,
            get_provider_secret(&profile.id)?,
        ),
        ProviderKind::Opencode => unreachable!(),
    };

    let mut full_msgs = Vec::with_capacity(messages.len() + 1);
    full_msgs.push(json!({ "role": "system", "content": system_prompt }));
    full_msgs.extend(messages.iter().cloned());

    let reply = run_chat_completion_with_tools(
        &base,
        api_key.as_deref(),
        &profile.model,
        &full_msgs,
        Some(tools),
        Some(cfg.thinking_level.as_str()),
        &profile.name,
    )
    .await?;

    let mut parsed_calls = Vec::new();
    for tc in &reply.tool_calls {
        if let Some(action) = parse_tool_call_from_name_and_args(&tc.name, &tc.arguments) {
            parsed_calls.push((tc.id.clone(), action));
        }
    }

    // If a local/custom model fell back to JSON inside text instead of native tool_calls, parse it cleanly too!
    let final_text = if parsed_calls.is_empty() && !reply.text.is_empty() {
        let (parsed_reply, fallback_actions) = parse_assistant_reply(&reply.text);
        if !fallback_actions.is_empty() {
            for (i, act) in fallback_actions.into_iter().enumerate() {
                parsed_calls.push((format!("txt_call_{}", i + 1), act));
            }
        }
        parsed_reply
    } else {
        clean_for_speech(&strip_think_blocks(&reply.text))
    };

    Ok(AgentModelStep {
        reply_text: final_text,
        tool_calls: parsed_calls,
        raw_assistant_message: reply.assistant_message,
        used_native_tools: !reply.tool_calls.is_empty(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::openai_compat::parse_chat_completion_body;
    use crate::providers::opencode::{parse_models_output, parse_opencode_ndjson};

    #[test]
    fn openai_tool_schema_contains_full_autonomous_catalog() {
        let defs = openai_tool_definitions();
        let names: Vec<&str> = defs
            .iter()
            .filter_map(|v| v.pointer("/function/name").and_then(Value::as_str))
            .collect();
        for required in [
            "open_browser_tab",
            "browser_control",
            "capture_screen",
            "os_input",
            "open_app",
            "find_files",
            "open_file",
            "write_local_file",
            "edit_local_file",
            "run_shell",
            "delegate_coding_task",
            "web_search_fetch",
            "workspace_write_plan",
            "system_control",
        ] {
            assert!(names.contains(&required), "missing tool schema: {required}");
        }
        assert!(defs.len() <= 20, "keep tool catalog compact for fast LLM prefill");

        // Verify compact unified tools unpack cleanly into concrete AssistantToolCall variants.
        let click = parse_tool_call_from_name_and_args(
            "os_input",
            &json!({ "action": "click", "x": 450, "y": 320 }),
        )
        .unwrap();
        assert_eq!(
            click,
            AssistantToolCall::OsClick {
                x: 450,
                y: 320,
                button: "left".to_string(),
                double_click: false,
            }
        );
        let bclick = parse_tool_call_from_name_and_args(
            "browser_control",
            &json!({ "action": "click", "target": "Profile" }),
        )
        .unwrap();
        assert_eq!(
            bclick,
            AssistantToolCall::BrowserClick {
                target: "Profile".to_string(),
                index: None,
            }
        );
    }

    #[test]
    fn forgiving_parser_normalizes_name_args_and_nested_tool_shapes() {
        let raw = r#"{"reply": "Opening Camera.", "actions": [{"name": "open_app", "arguments": {"app": "camera"}}, {"open_browser_tab": {"site": "https://x.com"}}]}"#;
        let (reply, actions) = parse_assistant_reply(raw);
        assert_eq!(reply, "Opening Camera.");
        assert_eq!(actions.len(), 2);
        assert_eq!(
            actions[0],
            AssistantToolCall::OpenApp {
                command: "camera".to_string(),
                args: Vec::new(),
            }
        );
        assert_eq!(
            actions[1],
            AssistantToolCall::OpenBrowserTab {
                url: Some("https://x.com".to_string()),
                query: None,
                browser: None,
            }
        );
    }

    #[test]
    fn parse_chat_completion_extracts_native_tool_calls_and_text() {
        let body = r#"{
            "choices": [{
                "finish_reason": "tool_calls",
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {
                            "name": "open_browser_tab",
                            "arguments": "{\"url\":\"https://x.com\"}"
                        }
                    }]
                }
            }]
        }"#;
        let parsed = parse_chat_completion_body(body, "Google Gemini", "gemini-2.5-flash").unwrap();
        assert_eq!(parsed.tool_calls.len(), 1);
        assert_eq!(parsed.tool_calls[0].name, "open_browser_tab");
        let act = parse_tool_call_from_name_and_args(
            &parsed.tool_calls[0].name,
            &parsed.tool_calls[0].arguments,
        )
        .unwrap();
        assert_eq!(
            act,
            AssistantToolCall::OpenBrowserTab {
                url: Some("https://x.com".to_string()),
                query: None,
                browser: None,
            }
        );
    }

    #[test]
    fn safety_classifier_distinguishes_safe_reads_from_mutating_actions() {
        assert!(AssistantToolCall::BrowserClick {
            target: "Profile".to_string(),
            index: None
        }
        .requires_review_approval()
        .is_none());
        assert!(AssistantToolCall::BrowserClick {
            target: "Post".to_string(),
            index: None
        }
        .requires_review_approval()
        .is_some());
        assert!(AssistantToolCall::RunShell {
            command: "ls -la".to_string(),
            cwd: None,
            timeout_secs: 30
        }
        .requires_review_approval()
        .is_none());
        assert!(AssistantToolCall::RunShell {
            command: "rm -rf /tmp/demo".to_string(),
            cwd: None,
            timeout_secs: 30
        }
        .requires_review_approval()
        .is_some());
    }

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
    fn parse_structured_reply_handles_fences_think_blocks_and_unknown_actions() {
        let raw = "<think>User wants HUD</think>\n```json\n{\n  \"reply\": \"**Right away**, Sir.\",\n  \"actions\": [{\"tool\": \"show_hud\"}, {\"tool\": \"rm_rf_everything\"}]\n}\n```";
        let (reply, actions) = parse_assistant_reply(raw);
        assert_eq!(reply, "Right away, Sir.");
        assert_eq!(actions, vec![AssistantToolCall::ShowHud]);
    }

    #[test]
    fn parse_truncated_json_does_not_speak_single_letter_i() {
        let raw = "<think>long reasoning...</think>\n{\"reply\": \"I";
        let (reply, actions) = parse_assistant_reply(raw);
        assert!(actions.is_empty());
        assert!(reply.contains("cut off"), "got: {reply}");

        let unclosed_think = "<think>still thinking forever without closing";
        let (reply2, _) = parse_assistant_reply(unclosed_think);
        assert!(reply2.contains("without replying"), "got: {reply2}");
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
        assert_eq!(list.len(), 2);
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
    fn sanitize_providers_supports_gemini_and_custom_profiles() {
        let mut profiles = vec![
            ProviderProfile {
                id: "gemini".to_string(),
                name: "Google Gemini".to_string(),
                kind: ProviderKind::Gemini,
                base_url: String::new(),
                model: String::new(),
                remote: false,
            },
            ProviderProfile {
                id: "Open Router!".to_string(),
                name: "OpenRouter".to_string(),
                kind: ProviderKind::OpenaiCompatible,
                base_url: "https://openrouter.ai/api/v1/".to_string(),
                model: "anthropic/claude-sonnet-4".to_string(),
                remote: false,
            },
        ];
        sanitize_provider_profiles(&mut profiles);
        assert_eq!(profiles[0].base_url, GEMINI_BASE_URL);
        assert_eq!(profiles[0].model, DEFAULT_GEMINI_MODEL);
        assert!(profiles[0].remote);
        assert_eq!(profiles[1].id, "open_router_");
        assert!(profiles[1].remote);
    }
}
