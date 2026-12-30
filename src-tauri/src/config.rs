//! Configuration persistence and folder-driven voice/model asset discovery.
//!
//! Security invariant: `config.json` stores only non-sensitive user preferences
//! and defaults. Secrets and API credentials are never written to or logged by
//! this module.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::audio::stt::{SttEngineKind, DEFAULT_STT_SILENCE_MS};
use crate::audio::tts::{discover_voices, VoicePack};
use crate::audio::wake_word::{inspect_kws_model, KwsModelStatus};
use crate::providers::{
    default_provider_profiles, sanitize_provider_profiles, ProviderKind, ProviderProfile,
};
use crate::shortcuts::{
    default_shortcuts, sanitize_shortcuts, sync_builtin_phrases_on_rename, VoiceShortcut,
    BUILTIN_SLEEP_ID,
};

pub const DEFAULT_VOICE_ID: &str = "en_US-ryan-medium";
pub const DEFAULT_LIVE_VOICE_NAME: &str = "Fola";
pub const DEFAULT_THINKING_LEVEL: &str = "low";

fn default_thinking_level() -> String {
    DEFAULT_THINKING_LEVEL.to_string()
}
pub const DEFAULT_AWAKE_REMINDER_MINUTES: u32 = 30;
pub const ORB_SIZE_DEFAULT: u32 = 220;
pub const ORB_SIZE_MIN: u32 = 120;
pub const ORB_SIZE_MAX: u32 = 420;

/// Permission boundary for multi-step autonomous runs (`ADR-AA-04`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentAccessMode {
    /// Auto-runs reads, browsing, navigation, and workspace plans; pauses once before mutating/external actions.
    #[default]
    Review,
    /// Executes all multi-step tools directly with zero confirmation pauses (secrets always protected, Stop always active).
    Full,
}

/// Output voice synthesis backend used across ALL models (`ADR-LV-05`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TtsEngineKind {
    /// 100% local offline Piper voice (e.g. `Ryan`, zero internet needed).
    #[default]
    PiperOffline,
    /// Streaming Gemini Neural TTS (`Fola`, `Puck`, `Aoede`, etc. — Arabic, English, German & 70+ languages on any model).
    GeminiTts,
}

/// Non-sensitive user preferences saved in `config.json`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppConfig {
    pub assistant_name: String,
    pub wake_phrase: String,
    pub user_display_name: String,
    pub greeting_template: String,
    pub wake_word_enabled: bool,
    pub run_in_background: bool,
    pub start_on_login: bool,
    pub push_to_talk_shortcut: String,
    pub active_voice: String,
    pub input_device: String,
    /// When enabled, wakes show the floating Iron Man HUD orb on the desktop.
    /// Disabled by default so Jarvis operates cleanly as a normal desktop/tray app.
    pub floating_orb_enabled: bool,
    /// Minutes Jarvis can stay awake in `Listening` with no activity before gently
    /// reminding the user they can put it to sleep (`0` disables the reminder).
    pub awake_reminder_minutes: u32,
    /// Diameter (px) of the optional floating HUD orb window (`120..=420`).
    pub orb_size: u32,
    /// Saved logical screen X position for the floating HUD orb (`None` = auto bottom-right).
    pub orb_x: Option<i32>,
    /// Saved logical screen Y position for the floating HUD orb (`None` = auto bottom-right).
    pub orb_y: Option<i32>,
    /// Editable built-in and custom voice shortcuts recognized locally on CPU while awake.
    pub shortcuts: Vec<VoiceShortcut>,
    /// User-managed list of AI providers (OpenCode, Groq, Local, or custom OpenAI-compatible).
    /// Never holds API keys (`FR-23`).
    pub providers: Vec<ProviderProfile>,
    /// ID of the currently active provider inside `providers`.
    pub active_provider_id: String,
    /// Speech-to-text backend while awake (`offline` = local Whisper, `groq_whisper` = cloud Whisper Large v3 Turbo with 0 MB local STT RAM).
    pub stt_engine: SttEngineKind,
    /// Silence pause duration (ms) before finalizing a spoken utterance (default `850` ms).
    pub stt_silence_ms: u32,
    /// STT language (`"auto"` for English + German + multilingual auto-detect on Groq Whisper, or ISO code like `"en"`, `"de"`).
    pub stt_language: String,
    /// Currently selected workspace ID (default `"general"`).
    pub active_workspace_id: String,
    /// When enabled, replies to typed messages inside Workspaces are also spoken aloud via Piper TTS.
    pub speak_workspace_replies: bool,
    /// Autonomous execution access mode (`review` = confirm mutating actions once, `full` = zero prompts).
    pub agent_access_mode: AgentAccessMode,
    /// When enabled and active provider is Google Gemini, streams 16 kHz mic <-> 24 kHz voice directly via `gemini-live-1` (~350 ms latency, 70+ languages).
    pub live_voice_enabled: bool,
    /// Preset voice name for Gemini Live (`Fola`, `Puck`, `Charon`, `Kore`, `Fenrir`, `Aoede`, etc.).
    pub live_voice_name: String,
    /// Opt-in 1 FPS desktop vision stream while Gemini Live is awake (strictly off by default for privacy).
    pub live_screen_vision: bool,
    /// Voice synthesis engine for all non-Live models, workspaces, greetings & shortcuts (`piper_offline` | `gemini_tts`).
    pub tts_engine: TtsEngineKind,
    /// When `false` (default), Jarvis pauses awake mic listening while other apps play recordings/videos on speakers (`ADR-VP-12`).
    #[serde(default)]
    pub listen_to_desktop_audio: bool,
    /// Last app version whose post-update "What's New" modal the user dismissed (`ADR-UI-09`).
    #[serde(default)]
    pub last_seen_version: String,
    /// User-selected model thinking level (`"minimal"` | `"low"` | `"medium"` | `"high"`, default `"low"`).
    #[serde(default = "default_thinking_level")]
    pub thinking_level: String,
    /// Legacy compatibility fields (migrated into `providers` automatically if present).
    #[serde(default, skip_serializing)]
    pub active_provider: Option<ProviderKind>,
    #[serde(default, skip_serializing)]
    pub opencode_model: Option<String>,
    #[serde(default, skip_serializing)]
    pub groq_model: Option<String>,
    #[serde(default, skip_serializing)]
    pub local_base_url: Option<String>,
    #[serde(default, skip_serializing)]
    pub local_model: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let assistant_name = "Jarvis".to_string();
        Self {
            shortcuts: default_shortcuts(&assistant_name),
            assistant_name,
            wake_phrase: "HEY JARVIS".to_string(),
            user_display_name: "Sir".to_string(),
            greeting_template: "Hey, {user}, how are you doing?".to_string(),
            wake_word_enabled: true,
            run_in_background: true,
            start_on_login: false,
            push_to_talk_shortcut: "Alt+Space".to_string(),
            active_voice: DEFAULT_VOICE_ID.to_string(),
            input_device: String::new(),
            floating_orb_enabled: false,
            awake_reminder_minutes: DEFAULT_AWAKE_REMINDER_MINUTES,
            orb_size: ORB_SIZE_DEFAULT,
            orb_x: None,
            orb_y: None,
            providers: default_provider_profiles(),
            active_provider_id: "opencode".to_string(),
            stt_engine: SttEngineKind::Offline,
            stt_silence_ms: DEFAULT_STT_SILENCE_MS,
            stt_language: "auto".to_string(),
            active_workspace_id: "general".to_string(),
            speak_workspace_replies: true,
            agent_access_mode: AgentAccessMode::Review,
            live_voice_enabled: true,
            live_voice_name: DEFAULT_LIVE_VOICE_NAME.to_string(),
            live_screen_vision: false,
            tts_engine: TtsEngineKind::PiperOffline,
            listen_to_desktop_audio: false,
            last_seen_version: String::new(),
            thinking_level: DEFAULT_THINKING_LEVEL.to_string(),
            active_provider: None,
            opencode_model: None,
            groq_model: None,
            local_base_url: None,
            local_model: None,
        }
    }
}

impl AppConfig {
    /// Renders the personalized greeting using `user_display_name` and `assistant_name`.
    pub fn format_greeting(&self) -> String {
        let user = self.user_display_name.trim();
        let user = if user.is_empty() { "Sir" } else { user };
        let assistant = self.assistant_name.trim();
        let assistant = if assistant.is_empty() {
            "Jarvis"
        } else {
            assistant
        };

        self.greeting_template
            .replace("{user}", user)
            .replace("{assistant}", assistant)
    }

    /// Renders the reassurance reply spoken when the user says the wake phrase
    /// again while Jarvis is already listening (e.g., `"I am here with you, Sir."`).
    pub fn format_already_listening(&self) -> String {
        let user = self.user_display_name.trim();
        let user = if user.is_empty() { "Sir" } else { user };
        format!("I am here with you, {user}.")
    }

    /// Returns the voice shutdown phrase tied to the active assistant name
    /// (e.g., `"JARVIS TURN OFF"` or `"IVY TURN OFF"`).
    pub fn turn_off_phrase(&self) -> String {
        let assistant = self.assistant_name.trim();
        let assistant = if assistant.is_empty() {
            "Jarvis"
        } else {
            assistant
        };
        format!("{} TURN OFF", assistant.to_uppercase())
    }

    /// Formats any user/shortcut reply template (expanding `{user}` and `{assistant}`).
    pub fn format_reply(&self, template: &str) -> Option<String> {
        let trimmed = template.trim();
        if trimmed.is_empty() {
            return None;
        }
        let user = self.user_display_name.trim();
        let user = if user.is_empty() { "Sir" } else { user };
        let assistant = self.assistant_name.trim();
        let assistant = if assistant.is_empty() {
            "Jarvis"
        } else {
            assistant
        };
        Some(
            trimmed
                .replace("{user}", user)
                .replace("{assistant}", assistant),
        )
    }

    /// Returns the active voice sleep phrase (e.g. `"Jarvis, sleep"`), respecting user edits.
    pub fn sleep_phrase_display(&self) -> String {
        if let Some(sleep) = self
            .shortcuts
            .iter()
            .find(|s| s.id == BUILTIN_SLEEP_ID && !s.phrase.is_empty())
        {
            return sleep.phrase.to_lowercase();
        }
        format!("{}, sleep", self.assistant_name)
    }

    /// Renders the polite awake-idle reminder spoken after `awake_reminder_minutes` of inactivity.
    pub fn format_awake_reminder(&self) -> String {
        let user = self.user_display_name.trim();
        let user = if user.is_empty() { "Sir" } else { user };
        let sleep_cmd = self.sleep_phrase_display();
        format!(
            "I've been awake for a while, {user}. Say {sleep_cmd} whenever you'd like me to rest."
        )
    }

    /// Returns `(id, phrase)` pairs for all enabled voice shortcuts with non-empty phrases.
    pub fn enabled_shortcut_phrases(&self) -> Vec<(String, String)> {
        self.shortcuts
            .iter()
            .filter(|s| s.enabled && !s.phrase.trim().is_empty())
            .map(|s| (s.id.clone(), s.phrase.clone()))
            .collect()
    }

    /// Returns the active [`ProviderProfile`], falling back cleanly to the first configured entry.
    pub fn active_provider_profile(&self) -> ProviderProfile {
        if let Some(found) = self
            .providers
            .iter()
            .find(|p| p.id == self.active_provider_id)
        {
            return found.clone();
        }
        self.providers
            .first()
            .cloned()
            .unwrap_or_else(|| default_provider_profiles().remove(0))
    }

    /// Normalizes whitespace and ensures required fields stay non-empty.
    pub fn sanitize(&mut self) {
        self.assistant_name = self.assistant_name.trim().to_string();
        if self.assistant_name.is_empty() {
            self.assistant_name = "Jarvis".to_string();
        }

        self.wake_phrase = self.wake_phrase.trim().to_uppercase();
        if self.wake_phrase.is_empty() {
            self.wake_phrase = format!("HEY {}", self.assistant_name.to_uppercase());
        }

        self.user_display_name = self.user_display_name.trim().to_string();
        if self.user_display_name.is_empty() {
            self.user_display_name = "Sir".to_string();
        }

        self.greeting_template = self.greeting_template.trim().to_string();
        if self.greeting_template.is_empty() {
            self.greeting_template = "Hey, {user}, how are you doing?".to_string();
        }

        self.push_to_talk_shortcut = self.push_to_talk_shortcut.trim().to_string();
        if self.push_to_talk_shortcut.is_empty() {
            self.push_to_talk_shortcut = "Alt+Space".to_string();
        }

        self.active_voice = self.active_voice.trim().to_string();
        if self.active_voice.is_empty() {
            self.active_voice = DEFAULT_VOICE_ID.to_string();
        }

        self.input_device = self.input_device.trim().to_string();
        self.orb_size = self.orb_size.clamp(ORB_SIZE_MIN, ORB_SIZE_MAX);
        self.stt_silence_ms = self.stt_silence_ms.clamp(500, 2500);
        self.stt_language = self.stt_language.trim().to_ascii_lowercase();
        if self.stt_language.is_empty() {
            self.stt_language = "auto".to_string();
        }
        self.active_workspace_id = self.active_workspace_id.trim().to_string();
        if self.active_workspace_id.is_empty() {
            self.active_workspace_id = "general".to_string();
        }
        self.live_voice_name = self.live_voice_name.trim().to_string();
        if self.live_voice_name.is_empty() {
            self.live_voice_name = DEFAULT_LIVE_VOICE_NAME.to_string();
        }
        self.thinking_level = match self.thinking_level.trim().to_ascii_lowercase().as_str() {
            "minimal" => "minimal".to_string(),
            "low" => "low".to_string(),
            "medium" => "medium".to_string(),
            "high" => "high".to_string(),
            _ => DEFAULT_THINKING_LEVEL.to_string(),
        };

        // One-time migration from legacy flat provider fields if present on disk.
        if self.providers.is_empty() {
            self.providers = default_provider_profiles();
        }
        if let Some(m) = self.opencode_model.take() {
            if let Some(p) = self.providers.iter_mut().find(|p| p.id == "opencode") {
                if !m.trim().is_empty() {
                    p.model = m;
                }
            }
        }
        if let Some(m) = self.groq_model.take() {
            if let Some(p) = self.providers.iter_mut().find(|p| p.id == "groq") {
                if !m.trim().is_empty() {
                    p.model = m;
                }
            }
        }
        if let Some(u) = self.local_base_url.take() {
            if let Some(p) = self.providers.iter_mut().find(|p| p.id == "local") {
                if !u.trim().is_empty() {
                    p.base_url = u;
                }
            }
        }
        if let Some(m) = self.local_model.take() {
            if let Some(p) = self.providers.iter_mut().find(|p| p.id == "local") {
                if !m.trim().is_empty() {
                    p.model = m;
                }
            }
        }
        if let Some(legacy_kind) = self.active_provider.take() {
            if let Some(found) = self.providers.iter().find(|p| p.kind == legacy_kind) {
                self.active_provider_id = found.id.clone();
            }
        }

        sanitize_provider_profiles(&mut self.providers);
        if !self.providers.iter().any(|p| p.id == self.active_provider_id) {
            self.active_provider_id = self.providers[0].id.clone();
        }

        sanitize_shortcuts(&mut self.shortcuts, &self.assistant_name);
    }

    /// Applies a partial update patch and sanitizes the result.
    pub fn apply_patch(&mut self, patch: ConfigPatch) {
        let old_assistant = self.assistant_name.clone();
        if let Some(v) = patch.assistant_name {
            self.assistant_name = v;
        }
        if let Some(v) = patch.wake_phrase {
            self.wake_phrase = v;
        }
        if let Some(v) = patch.user_display_name {
            self.user_display_name = v;
        }
        if let Some(v) = patch.greeting_template {
            self.greeting_template = v;
        }
        if let Some(v) = patch.wake_word_enabled {
            self.wake_word_enabled = v;
        }
        if let Some(v) = patch.run_in_background {
            self.run_in_background = v;
        }
        if let Some(v) = patch.start_on_login {
            self.start_on_login = v;
        }
        if let Some(v) = patch.push_to_talk_shortcut {
            self.push_to_talk_shortcut = v;
        }
        if let Some(v) = patch.active_voice {
            self.active_voice = v;
        }
        if let Some(v) = patch.input_device {
            self.input_device = v;
        }
        if let Some(v) = patch.floating_orb_enabled {
            self.floating_orb_enabled = v;
        }
        if let Some(v) = patch.awake_reminder_minutes {
            self.awake_reminder_minutes = v;
        }
        if let Some(v) = patch.orb_size {
            self.orb_size = v;
        }
        if let Some(v) = patch.orb_x {
            self.orb_x = Some(v);
        }
        if let Some(v) = patch.orb_y {
            self.orb_y = Some(v);
        }
        if let Some(v) = patch.providers {
            self.providers = v;
        }
        if let Some(v) = patch.active_provider_id {
            self.active_provider_id = v;
        }
        if let Some(v) = patch.stt_engine {
            self.stt_engine = v;
        }
        if let Some(v) = patch.stt_silence_ms {
            self.stt_silence_ms = v;
        }
        if let Some(v) = patch.stt_language {
            self.stt_language = v;
        }
        if let Some(v) = patch.active_workspace_id {
            self.active_workspace_id = v;
        }
        if let Some(v) = patch.speak_workspace_replies {
            self.speak_workspace_replies = v;
        }
        if let Some(v) = patch.agent_access_mode {
            self.agent_access_mode = v;
        }
        if let Some(v) = patch.live_voice_enabled {
            self.live_voice_enabled = v;
        }
        if let Some(v) = patch.live_voice_name {
            self.live_voice_name = v;
        }
        if let Some(v) = patch.live_screen_vision {
            self.live_screen_vision = v;
        }
        if let Some(v) = patch.tts_engine {
            self.tts_engine = v;
        }
        if let Some(v) = patch.listen_to_desktop_audio {
            self.listen_to_desktop_audio = v;
        }
        if let Some(v) = patch.last_seen_version {
            self.last_seen_version = v.trim().to_string();
        }
        if let Some(v) = patch.thinking_level {
            self.thinking_level = v;
        }
        if let Some(v) = patch.shortcuts {
            self.shortcuts = v;
        } else if self.assistant_name.trim() != old_assistant.trim() {
            sync_builtin_phrases_on_rename(
                &mut self.shortcuts,
                &old_assistant,
                &self.assistant_name,
            );
        }
        self.sanitize();
    }
}

/// Partial update payload accepted by the `update_config` IPC command.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ConfigPatch {
    pub assistant_name: Option<String>,
    pub wake_phrase: Option<String>,
    pub user_display_name: Option<String>,
    pub greeting_template: Option<String>,
    pub wake_word_enabled: Option<bool>,
    pub run_in_background: Option<bool>,
    pub start_on_login: Option<bool>,
    pub push_to_talk_shortcut: Option<String>,
    pub active_voice: Option<String>,
    pub input_device: Option<String>,
    pub floating_orb_enabled: Option<bool>,
    pub awake_reminder_minutes: Option<u32>,
    pub orb_size: Option<u32>,
    pub orb_x: Option<i32>,
    pub orb_y: Option<i32>,
    pub shortcuts: Option<Vec<VoiceShortcut>>,
    pub providers: Option<Vec<ProviderProfile>>,
    pub active_provider_id: Option<String>,
    pub stt_engine: Option<SttEngineKind>,
    pub stt_silence_ms: Option<u32>,
    pub stt_language: Option<String>,
    pub active_workspace_id: Option<String>,
    pub speak_workspace_replies: Option<bool>,
    pub agent_access_mode: Option<AgentAccessMode>,
    pub live_voice_enabled: Option<bool>,
    pub live_voice_name: Option<String>,
    pub live_screen_vision: Option<bool>,
    pub tts_engine: Option<TtsEngineKind>,
    pub listen_to_desktop_audio: Option<bool>,
    pub last_seen_version: Option<String>,
    pub thinking_level: Option<String>,
}

/// Canonical folder layout under `~/.local/share/jarvis/` (Linux) or `%APPDATA%/jarvis/` (Windows).
#[derive(Clone, Debug)]
pub struct AppPaths {
    pub root_dir: PathBuf,
    pub config_path: PathBuf,
    pub voices_dir: PathBuf,
    pub models_dir: PathBuf,
    pub kws_dir: PathBuf,
}

impl AppPaths {
    /// Resolves the platform-appropriate Jarvis data directory.
    pub fn resolve_default() -> Self {
        let base = dirs::data_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        Self::from_root(base.join("jarvis"))
    }

    /// Builds the full path layout under an arbitrary root (ideal for unit tests).
    pub fn from_root(root_dir: PathBuf) -> Self {
        let models_dir = root_dir.join("models");
        Self {
            config_path: root_dir.join("config.json"),
            voices_dir: root_dir.join("voices"),
            kws_dir: models_dir.join("kws"),
            models_dir,
            root_dir,
        }
    }

    /// Ensures all required folders exist.
    pub fn ensure_layout(&self) -> Result<(), String> {
        for dir in [
            &self.root_dir,
            &self.voices_dir,
            &self.models_dir,
            &self.kws_dir,
        ] {
            fs::create_dir_all(dir)
                .map_err(|e| format!("Failed to create directory {}: {e}", dir.display()))?;
        }
        Ok(())
    }
}

/// Result of loading `config.json` on startup.
#[derive(Clone, Debug)]
pub struct LoadedConfig {
    pub config: AppConfig,
    /// Present when a corrupted `config.json` had to be backed up and reset.
    pub warning: Option<String>,
}

/// Loads `config.json`, recovering gracefully from corruption by backing up to `config.json.bak`.
pub fn load_or_init_config(paths: &AppPaths) -> Result<LoadedConfig, String> {
    paths.ensure_layout()?;

    if !paths.config_path.exists() {
        let config = AppConfig::default();
        save_config(paths, &config)?;
        info!(
            target: "jarvis::config",
            path = %paths.config_path.display(),
            "created default config.json"
        );
        return Ok(LoadedConfig {
            config,
            warning: None,
        });
    }

    let raw = fs::read_to_string(&paths.config_path)
        .map_err(|e| format!("Failed to read {}: {e}", paths.config_path.display()))?;

    match serde_json::from_str::<AppConfig>(&raw) {
        Ok(mut config) => {
            config.sanitize();
            // Always start a fresh launch with continuous Screen Eyes OFF so Jarvis never
            // silently burns CPU, fan, or video tokens until the user explicitly toggles it on (`ADR-LV-08`).
            config.live_screen_vision = false;
            Ok(LoadedConfig {
                config,
                warning: None,
            })
        }
        Err(parse_err) => {
            let backup_path = paths.root_dir.join("config.json.bak");
            let _ = fs::copy(&paths.config_path, &backup_path);
            let config = AppConfig::default();
            save_config(paths, &config)?;

            let warning = format!(
                "config.json was corrupted ({parse_err}). Backed up to config.json.bak and restored clean defaults."
            );
            warn!(
                target: "jarvis::config",
                backup = %backup_path.display(),
                error = %parse_err,
                "recovered from corrupted config.json"
            );

            Ok(LoadedConfig {
                config,
                warning: Some(warning),
            })
        }
    }
}

/// Atomically writes `config.json` with pretty formatting.
pub fn save_config(paths: &AppPaths, config: &AppConfig) -> Result<(), String> {
    fs::create_dir_all(&paths.root_dir)
        .map_err(|e| format!("Failed to create config dir: {e}"))?;

    let json = serde_json::to_string_pretty(config)
        .map_err(|e| format!("Failed to serialize config: {e}"))?;
    let tmp_path = paths.root_dir.join("config.json.tmp");
    fs::write(&tmp_path, format!("{json}\n"))
        .map_err(|e| format!("Failed to write temporary config: {e}"))?;
    fs::rename(&tmp_path, &paths.config_path)
        .map_err(|e| format!("Failed to replace config.json: {e}"))?;

    debug!(target: "jarvis::config", path = %paths.config_path.display(), "saved config.json");
    Ok(())
}

/// Complete inventory of dynamically discovered local voice and wake-word assets.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AssetsInventory {
    pub voices: Vec<VoicePack>,
    pub kws: KwsModelStatus,
    pub oww_ready: bool,
    pub sherpa_kws_ready: bool,
    pub stt_ready: bool,
    pub vad_ready: bool,
    pub voices_dir: String,
    pub models_dir: String,
}

/// Performs a full scan of local voices and wake-word models.
pub fn scan_assets(paths: &AppPaths) -> AssetsInventory {
    let voices = discover_voices(&paths.voices_dir);
    let kws = inspect_kws_model(&paths.kws_dir);
    let oww_ready = crate::audio::openwakeword::is_oww_ready(&paths.models_dir);
    let sherpa_kws_ready = crate::audio::wake_word::resolve_kws_files(&paths.kws_dir).is_some()
        && crate::audio::wake_word::find_sherpa_c_api_lib(&paths.kws_dir).is_some();
    let stt_ready = crate::audio::stt::resolve_stt_files(&paths.models_dir).is_some();
    let vad_ready = crate::audio::stt::resolve_vad_model(&paths.models_dir).is_some();

    debug!(
        target: "jarvis::assets",
        voices = voices.len(),
        kws_ready = kws.ready,
        oww_ready,
        stt_ready,
        "scanned local assets"
    );

    AssetsInventory {
        voices,
        kws,
        oww_ready,
        sherpa_kws_ready,
        stt_ready,
        vad_ready,
        voices_dir: paths.voices_dir.to_string_lossy().to_string(),
        models_dir: paths.models_dir.to_string_lossy().to_string(),
    }
}

/// Configures OS autostart when the user toggles `start_on_login`.
pub fn sync_start_on_login(enabled: bool, assistant_name: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let autostart_dir = dirs::config_dir()
            .ok_or_else(|| "Could not determine XDG config directory".to_string())?
            .join("autostart");
        let desktop_file = autostart_dir.join("jarvis.desktop");

        if !enabled {
            if desktop_file.exists() {
                fs::remove_file(&desktop_file)
                    .map_err(|e| format!("Failed to remove autostart entry: {e}"))?;
                info!(target: "jarvis::config", "removed Linux autostart entry");
            }
            return Ok(());
        }

        fs::create_dir_all(&autostart_dir)
            .map_err(|e| format!("Failed to create autostart directory: {e}"))?;
        let exe = std::env::current_exe()
            .map_err(|e| format!("Failed to resolve current executable: {e}"))?;
        let desktop_entry = format!(
            "[Desktop Entry]\nType=Application\nName={assistant_name}\nExec=\"{}\"\nX-GNOME-Autostart-enabled=true\n",
            exe.display()
        );
        fs::write(&desktop_file, desktop_entry)
            .map_err(|e| format!("Failed to write autostart entry: {e}"))?;
        info!(
            target: "jarvis::config",
            path = %desktop_file.display(),
            "enabled Linux autostart entry"
        );
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;
        use windows::core::w;
        use windows::Win32::System::Registry::{
            RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
            RRF_RT_REG_SZ,
        };

        let _ = assistant_name;
        let run_subkey = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let value_name = w!("Jarvis");

        if !enabled {
            let err = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, run_subkey, value_name) };
            // 0 = ERROR_SUCCESS, 2 = ERROR_FILE_NOT_FOUND (already absent).
            if err.0 == 0 || err.0 == 2 {
                info!(target: "jarvis::config", "removed Windows startup Run entry");
                return Ok(());
            }
            return Err(format!(
                "Failed to remove Windows startup entry (Registry error {})",
                err.0
            ));
        }

        let exe = std::env::current_exe()
            .map_err(|e| format!("Failed to resolve current executable: {e}"))?;
        let cmd_line = format!("\"{}\"", exe.display());
        let wide: Vec<u16> = cmd_line.encode_utf16().chain(std::iter::once(0)).collect();
        let set_err = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                run_subkey,
                value_name,
                REG_SZ.0,
                Some(wide.as_ptr() as *const c_void),
                (wide.len() * 2) as u32,
            )
        };
        if set_err.0 != 0 {
            return Err(format!(
                "Failed to write Windows startup Run entry (Registry error {})",
                set_err.0
            ));
        }

        // Read back to truthfully verify persistence (`FR-13`).
        let mut byte_len: u32 = 0;
        let q_err = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                run_subkey,
                value_name,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut byte_len),
            )
        };
        if q_err.0 != 0 || byte_len == 0 {
            return Err("Windows startup entry did not persist in Registry".to_string());
        }
        let mut buf = vec![0u16; (byte_len as usize) / 2 + 2];
        let read_err = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                run_subkey,
                value_name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut c_void),
                Some(&mut byte_len),
            )
        };
        if read_err.0 != 0 {
            return Err("Failed to verify Windows startup entry in Registry".to_string());
        }
        let stored = String::from_utf16_lossy(&buf[..(byte_len as usize / 2).min(buf.len())]);
        let stored_clean = stored.trim_end_matches('\0');
        if stored_clean != cmd_line {
            return Err(format!(
                "Windows startup entry mismatch after write ('{stored_clean}')"
            ));
        }

        info!(
            target: "jarvis::config",
            path = %exe.display(),
            "enabled Windows startup Run entry (HKCU\\...\\Run)"
        );
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (enabled, assistant_name);
        Err("Start on login is not supported on this OS".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn config_roundtrip_and_greeting_formatting() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf());

        let loaded = load_or_init_config(&paths).unwrap();
        assert!(loaded.warning.is_none());
        assert_eq!(
            loaded.config.format_greeting(),
            "Hey, Sir, how are you doing?"
        );
        assert_eq!(
            loaded.config.format_already_listening(),
            "I am here with you, Sir."
        );
        assert_eq!(loaded.config.turn_off_phrase(), "JARVIS TURN OFF");
        assert!(loaded.config.wake_word_enabled);
        assert_eq!(loaded.config.thinking_level, "low");
        assert!(!loaded.config.floating_orb_enabled);

        let mut updated = loaded.config.clone();
        updated.apply_patch(ConfigPatch {
            assistant_name: Some("Ivy".to_string()),
            wake_phrase: Some("hey ivy".to_string()),
            user_display_name: Some("Hady".to_string()),
            floating_orb_enabled: Some(true),
            ..Default::default()
        });
        save_config(&paths, &updated).unwrap();

        let reloaded = load_or_init_config(&paths).unwrap();
        assert_eq!(reloaded.config.assistant_name, "Ivy");
        assert_eq!(reloaded.config.wake_phrase, "HEY IVY");
        assert!(reloaded.config.floating_orb_enabled);
        assert_eq!(
            reloaded.config.format_greeting(),
            "Hey, Hady, how are you doing?"
        );
        assert_eq!(
            reloaded.config.format_already_listening(),
            "I am here with you, Hady."
        );
        assert_eq!(reloaded.config.turn_off_phrase(), "IVY TURN OFF");
    }

    #[test]
    fn corrupted_config_backs_up_and_restores_defaults() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf());
        paths.ensure_layout().unwrap();
        fs::write(&paths.config_path, "{ not valid json !!!").unwrap();

        let loaded = load_or_init_config(&paths).unwrap();
        assert!(loaded.warning.is_some());
        assert!(paths.root_dir.join("config.json.bak").exists());
        assert_eq!(loaded.config, AppConfig::default());
    }

    #[test]
    fn asset_discovery_finds_custom_voice_folders() {
        let tmp = TempDir::new().unwrap();
        let paths = AppPaths::from_root(tmp.path().to_path_buf());
        paths.ensure_layout().unwrap();

        let custom_voice = paths.voices_dir.join("en_US-ryan-medium");
        fs::create_dir_all(&custom_voice).unwrap();
        fs::write(custom_voice.join("en_US-ryan-medium.onnx"), b"onnx").unwrap();
        fs::write(
            custom_voice.join("en_US-ryan-medium.onnx.json"),
            r#"{"audio": {"sample_rate": 22050}}"#,
        )
        .unwrap();

        let inventory = scan_assets(&paths);
        assert_eq!(inventory.voices.len(), 1);
        assert_eq!(inventory.voices[0].id, "en_US-ryan-medium");
        assert_eq!(inventory.voices[0].sample_rate, 22_050);
    }
}
