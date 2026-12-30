//! Jarvis desktop backend entry point and authoritative runtime coordinator.
//!
//! Architecture overview:
//! - [`state`] — Authoritative finite state machine and transition side effects.
//! - [`config`] — Non-sensitive configuration persistence and folder-driven asset discovery.
//! - [`window`] — Dual-window lifecycle, system tray, and clean shutdown orchestration.
//! - [`commands`] — Thin Tauri IPC handlers delegating into [`AppRuntime`].
//! - [`audio`] — Opt-in 16 kHz microphone capture, keyword spotting, and offline TTS playback.

pub mod audio;
pub mod browser_bridge;
pub mod commands;
pub mod config;
pub mod desktop;
pub mod memory;
pub mod os_util;
pub mod providers;
pub mod shortcuts;
pub mod state;
pub mod updater;
pub mod window;

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use crate::audio::capture::list_input_devices;
use crate::audio::stt::SttLoadOptions;
use crate::audio::{
    AudioService, AUDIO_GATE_LISTENING, AUDIO_GATE_SLEEPING, AUDIO_GATE_SPEAKING,
};
use crate::browser_bridge::BrowserBridge;
use crate::commands::AppSnapshot;
use crate::config::{
    load_or_init_config, save_config, scan_assets, sync_start_on_login, AppConfig, AppPaths,
    ConfigPatch,
};
use crate::desktop::fast_intent::try_route_fast_intent;
use crate::desktop::{
    close_app_smart, inspect_desktop_context, media_control, open_app_smart, open_browser_tab,
    read_system_info, volume_control,
};
use crate::memory::ConversationMemory;
use crate::providers::keyring::has_provider_secret;
use crate::providers::{execute_turn, AssistantToolCall, ProviderKind};
use crate::shortcuts::{
    default_shortcuts, execute_external_action, BuiltinAction, ShortcutAction,
};
use crate::state::{
    ActivationSource, AssistantState, FsmEvent, StateEffect, StateMachine, ASSISTANT_STATE_EVENT,
};
use crate::window::{
    configure_floating_orb_window, handle_window_event, hide_companion, setup_system_tray,
    show_companion_only, show_main_window, shutdown_app_from_background_thread,
    sync_assistant_identity, COMPANION_WINDOW_LABEL,
};

pub const CONFIG_UPDATED_EVENT: &str = "config:updated";
pub const STT_TRANSCRIPT_EVENT: &str = "stt:transcript";
pub const ASSISTANT_ACTIVITY_EVENT: &str = "assistant:activity";

#[derive(Clone, Debug, serde::Serialize)]
pub struct SttTranscriptEvent {
    pub text: String,
    pub matched: bool,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct AssistantActivityEvent {
    pub heard: String,
    pub reply: String,
    pub actions: Vec<String>,
    pub errors: Vec<String>,
}

/// Shared application state managed by Tauri.
///
/// All mutations to [`AssistantState`] pass through [`AppRuntime::dispatch`],
/// guaranteeing a single traceable source of truth.
pub struct AppRuntime {
    fsm: Mutex<StateMachine>,
    config: RwLock<AppConfig>,
    paths: AppPaths,
    audio: AudioService,
    config_warning: RwLock<Option<String>>,
    audio_gate: Arc<AtomicU8>,
    live_shortcuts: Arc<RwLock<Vec<(String, String)>>>,
    last_activity_at: Arc<Mutex<Instant>>,
    reminder_stop: Arc<AtomicBool>,
    memory: Arc<Mutex<ConversationMemory>>,
    browser_bridge: BrowserBridge,
    ai_busy: Arc<AtomicBool>,
    is_quitting: Arc<AtomicBool>,
}

impl AppRuntime {
    pub fn bootstrap(paths: AppPaths) -> Result<Self, String> {
        let loaded = load_or_init_config(&paths)?;
        let initial_shortcuts = loaded.config.enabled_shortcut_phrases();
        let memory_path = paths.root_dir.join("conversation.json");
        let memory = ConversationMemory::load(memory_path);
        let extension_root = paths.root_dir.join("browser-bridge");
        Ok(Self {
            fsm: Mutex::new(StateMachine::new()),
            config: RwLock::new(loaded.config),
            paths,
            audio: AudioService::new(),
            config_warning: RwLock::new(loaded.warning),
            audio_gate: Arc::new(AtomicU8::new(AUDIO_GATE_SLEEPING)),
            live_shortcuts: Arc::new(RwLock::new(initial_shortcuts)),
            last_activity_at: Arc::new(Mutex::new(Instant::now())),
            reminder_stop: Arc::new(AtomicBool::new(false)),
            memory: Arc::new(Mutex::new(memory)),
            browser_bridge: BrowserBridge::new(extension_root),
            ai_busy: Arc::new(AtomicBool::new(false)),
            is_quitting: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn browser_bridge(&self) -> &BrowserBridge {
        &self.browser_bridge
    }

    pub fn mark_quitting(&self) {
        self.is_quitting.store(true, Ordering::SeqCst);
    }

    pub fn is_quitting(&self) -> bool {
        self.is_quitting.load(Ordering::SeqCst)
    }

    /// Resets authoritative persistent voice conversation memory (`FR-06`).
    pub fn clear_conversation(&self) {
        if let Ok(mut mem) = self.memory.lock() {
            mem.clear();
        }
        info!(target: "jarvis::memory", "cleared persistent voice conversation memory");
    }

    pub fn touch_activity(&self) {
        if let Ok(mut guard) = self.last_activity_at.lock() {
            *guard = Instant::now();
        }
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn config_snapshot(&self) -> AppConfig {
        self.config
            .read()
            .map(|c| c.clone())
            .unwrap_or_default()
    }

    pub fn state_snapshot(&self) -> AssistantState {
        self.fsm
            .lock()
            .map(|m| m.current())
            .unwrap_or(AssistantState::Sleeping)
    }

    pub fn snapshot(&self) -> AppSnapshot {
        let config = self.config_snapshot();
        let assets = scan_assets(&self.paths);
        let tts_ready = assets.voices.iter().any(|v| v.id == config.active_voice);
        let kws_ready = assets.kws.ready;
        let config_warning = self
            .config_warning
            .read()
            .ok()
            .and_then(|w| w.clone());

        let configured_provider_keys: Vec<String> = config
            .providers
            .iter()
            .filter(|p| has_provider_secret(&p.id))
            .map(|p| p.id.clone())
            .collect();

        AppSnapshot {
            state: self.state_snapshot(),
            config,
            assets,
            config_warning,
            mic_active: self.audio.is_mic_active(),
            tts_ready,
            kws_ready,
            input_devices: list_input_devices(),
            configured_provider_keys,
            browser_bridge: self.browser_bridge.status_blocking(),
        }
    }

    /// Single entry point for every FSM event in the backend.
    pub fn dispatch(&self, app: &AppHandle, event: FsmEvent) -> AssistantState {
        let outcome = {
            let mut fsm = match self.fsm.lock() {
                Ok(guard) => guard,
                Err(_) => {
                    error!(target: "jarvis::runtime", "FSM mutex poisoned");
                    return AssistantState::Sleeping;
                }
            };
            fsm.apply(event)
        };

        let gate = match outcome.state {
            AssistantState::Sleeping => AUDIO_GATE_SLEEPING,
            AssistantState::Speaking { .. } | AssistantState::Thinking { .. } => {
                AUDIO_GATE_SPEAKING
            }
            _ => AUDIO_GATE_LISTENING,
        };
        self.audio_gate.store(gate, Ordering::SeqCst);

        if outcome.changed {
            self.touch_activity();
        }

        for effect in outcome.effects {
            self.execute_effect(app, effect);
        }

        outcome.state
    }

    fn execute_effect(&self, app: &AppHandle, effect: StateEffect) {
        match effect {
            StateEffect::ShowCompanionOnly => {
                if self.config_snapshot().floating_orb_enabled {
                    show_companion_only(app);
                }
            }
            StateEffect::HideCompanion => hide_companion(app),
            StateEffect::StopAudio => self.audio.stop_speaking(),
            StateEffect::EmitState(state) => {
                if let Err(err) = app.emit(ASSISTANT_STATE_EVENT, &state) {
                    warn!(target: "jarvis::runtime", error = %err, "failed to emit assistant:state");
                }
            }
            StateEffect::SpeakGreeting(greeting) => {
                if let Err(err) = self.speak_greeting(app, greeting) {
                    // Truthful non-fatal behavior: companion still shows greeting bubble in Listening
                    // while logging why audio did not play (e.g. voice not downloaded yet).
                    warn!(target: "jarvis::runtime", error = %err, "greeting audio skipped");
                }
            }
        }
    }

    /// Speaks a phrase asynchronously using the active Piper voice and drives
    /// `Listening -> Speaking -> Listening` (or `Sleeping` when `dismiss_to_sleep == true`).
    pub fn speak_greeting(&self, app: &AppHandle, greeting: String) -> Result<(), String> {
        self.speak_with_dismiss(app, greeting, false)
    }

    pub fn speak_with_dismiss(
        &self,
        app: &AppHandle,
        text: String,
        dismiss_to_sleep: bool,
    ) -> Result<(), String> {
        let voice_id = self.config_snapshot().active_voice;
        let app_start = app.clone();
        let app_done = app.clone();
        let app_err = app.clone();
        let spoken_text = text.clone();

        self.audio.speak_async(
            &self.paths.voices_dir,
            &voice_id,
            text,
            move || {
                let runtime = app_start.state::<AppRuntime>();
                runtime.dispatch(&app_start, FsmEvent::SpeechStarted { text: spoken_text });
            },
            move |was_cancelled| {
                if !was_cancelled {
                    let runtime = app_done.state::<AppRuntime>();
                    runtime.dispatch(&app_done, FsmEvent::SpeechFinished { dismiss_to_sleep });
                }
            },
            move |err_msg| {
                let runtime = app_err.state::<AppRuntime>();
                runtime.dispatch(&app_err, FsmEvent::Fault(err_msg));
            },
        )
    }

    /// Executes a configured built-in or custom voice shortcut by its ID.
    ///
    /// Truthfulness guarantee (`FR-13`): external apps/URLs/commands are verified
    /// before speaking the success reply; failures report the real error instead.
    pub fn execute_shortcut_by_id(&self, app: &AppHandle, shortcut_id: &str) -> Result<(), String> {
        let cfg = self.config_snapshot();
        let Some(shortcut) = cfg.shortcuts.iter().find(|s| s.id == shortcut_id).cloned() else {
            return Err(format!("Shortcut '{shortcut_id}' not found"));
        };

        self.touch_activity();
        info!(
            target: "jarvis::shortcuts",
            id = %shortcut.id,
            name = %shortcut.name,
            "executing voice shortcut"
        );

        match &shortcut.action {
            ShortcutAction::Builtin { action } => match action {
                BuiltinAction::ShowHud => {
                    show_companion_only(app);
                    if let Some(reply) = cfg.format_reply(&shortcut.reply_template) {
                        let _ = self.speak_greeting(app, reply);
                    }
                    Ok(())
                }
                BuiltinAction::HideHud => {
                    hide_companion(app);
                    if let Some(reply) = cfg.format_reply(&shortcut.reply_template) {
                        let _ = self.speak_greeting(app, reply);
                    }
                    Ok(())
                }
                BuiltinAction::OpenMainWindow => {
                    show_main_window(app);
                    if let Some(reply) = cfg.format_reply(&shortcut.reply_template) {
                        let _ = self.speak_greeting(app, reply);
                    }
                    Ok(())
                }
                BuiltinAction::Sleep => {
                    if let Some(reply) = cfg.format_reply(&shortcut.reply_template) {
                        if self.speak_with_dismiss(app, reply, true).is_err() {
                            self.dispatch(app, FsmEvent::Stop);
                        }
                    } else {
                        self.dispatch(app, FsmEvent::Stop);
                    }
                    Ok(())
                }
                BuiltinAction::TurnOff => {
                    shutdown_app_from_background_thread(app.clone());
                    Ok(())
                }
            },
            external => match execute_external_action(external) {
                Ok(()) => {
                    if let Some(reply) = cfg.format_reply(&shortcut.reply_template) {
                        let _ = self.speak_greeting(app, reply);
                    }
                    Ok(())
                }
                Err(err) => {
                    warn!(target: "jarvis::shortcuts", id = %shortcut.id, error = %err, "shortcut action failed");
                    let spoken_err = format!("Sorry, I could not run {}.", shortcut.name);
                    let _ = self.speak_greeting(app, spoken_err);
                    Err(err)
                }
            },
        }
    }

    /// Resets built-in shortcuts (`Appear`, `Hide`, `Sleep`, `Turn Off`) back to defaults
    /// while preserving any user-added custom shortcuts.
    pub fn reset_default_shortcuts(&self, app: &AppHandle) -> Result<AppConfig, String> {
        let cfg = self.config_snapshot();
        let mut next_list = default_shortcuts(&cfg.assistant_name);
        for custom in cfg.shortcuts.into_iter().filter(|s| !s.builtin) {
            next_list.push(custom);
        }
        self.update_config(
            app,
            ConfigPatch {
                shortcuts: Some(next_list),
                ..Default::default()
            },
        )
    }

    /// Starts the lightweight background timer that gently reminds the user if Jarvis
    /// stays awake in `Listening` with no activity longer than `awake_reminder_minutes`.
    pub fn start_awake_reminder_loop(&self, app: AppHandle) {
        let stop_flag = Arc::clone(&self.reminder_stop);
        let audio_gate = Arc::clone(&self.audio_gate);
        let last_activity = Arc::clone(&self.last_activity_at);

        let _ = std::thread::Builder::new()
            .name("jarvis-awake-reminder".to_string())
            .spawn(move || {
                while !stop_flag.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_secs(10));
                    if stop_flag.load(Ordering::SeqCst) {
                        break;
                    }
                    if audio_gate.load(Ordering::SeqCst) != AUDIO_GATE_LISTENING {
                        continue;
                    }

                    let runtime = app.state::<AppRuntime>();
                    let cfg = runtime.config_snapshot();
                    if cfg.awake_reminder_minutes == 0 {
                        continue;
                    }

                    let threshold = Duration::from_secs(u64::from(cfg.awake_reminder_minutes) * 60);
                    let elapsed = last_activity
                        .lock()
                        .map(|t| t.elapsed())
                        .unwrap_or_default();

                    if elapsed >= threshold {
                        runtime.touch_activity();
                        let reminder = cfg.format_awake_reminder();
                        info!(
                            target: "jarvis::runtime",
                            minutes = cfg.awake_reminder_minutes,
                            "speaking awake-idle sleep reminder"
                        );
                        let _ = runtime.speak_greeting(&app, reminder);
                    }
                }
            });
    }

    /// Validates, persists, and applies a configuration patch.
    pub fn update_config(
        &self,
        app: &AppHandle,
        patch: ConfigPatch,
    ) -> Result<AppConfig, String> {
        let previous = self.config_snapshot();
        let mut next = previous.clone();
        next.apply_patch(patch);

        // If the user explicitly toggled wake_word_enabled inside update_config,
        // route through the truthful wake-word controller so mic state stays accurate.
        if next.wake_word_enabled != previous.wake_word_enabled {
            let desired = next.wake_word_enabled;
            // Save non-wake fields first, then activate/deactivate wake-word cleanly.
            next.wake_word_enabled = previous.wake_word_enabled;
            self.persist_config(app, &previous, &next)?;
            let actual = self.set_wake_word_enabled(app, desired)?;
            next = self.config_snapshot();
            next.wake_word_enabled = actual;
            return Ok(next);
        }

        self.persist_config(app, &previous, &next)?;

        // Always sync live shortcuts in RAM immediately (0 ms update for Moonshine STT!).
        // Only restart the capture/model thread when wake phrase or microphone changes
        // (or when Moonshine STT isn't installed and the KWS fallback must re-encode keywords).
        let stt_installed = crate::audio::stt::resolve_stt_files(&self.paths.models_dir).is_some();
        if next.wake_word_enabled
            && (next.wake_phrase != previous.wake_phrase
                || next.input_device != previous.input_device
                || next.stt_engine != previous.stt_engine
                || next.stt_silence_ms != previous.stt_silence_ms
                || (!stt_installed
                    && (next.assistant_name != previous.assistant_name
                        || next.shortcuts != previous.shortcuts)))
        {
            if let Err(err) = self.set_wake_word_enabled(app, true) {
                warn!(target: "jarvis::runtime", error = %err, "failed to reload wake-word stream");
            }
        }

        Ok(self.config_snapshot())
    }

    fn persist_config(
        &self,
        app: &AppHandle,
        previous: &AppConfig,
        next: &AppConfig,
    ) -> Result<(), String> {
        save_config(&self.paths, next)?;

        if let Ok(mut guard) = self.config.write() {
            *guard = next.clone();
        }
        if let Ok(mut live) = self.live_shortcuts.write() {
            *live = next.enabled_shortcut_phrases();
        }

        if next.floating_orb_enabled != previous.floating_orb_enabled && !next.floating_orb_enabled {
            hide_companion(app);
        }

        if next.assistant_name != previous.assistant_name {
            sync_assistant_identity(app, &next.assistant_name);
        }

        if next.start_on_login != previous.start_on_login {
            if let Err(err) = sync_start_on_login(next.start_on_login, &next.assistant_name) {
                warn!(target: "jarvis::runtime", error = %err, "failed to update OS autostart");
            }
        }

        if next.active_voice != previous.active_voice
            || next.user_display_name != previous.user_display_name
            || next.greeting_template != previous.greeting_template
            || next.assistant_name != previous.assistant_name
            || next.shortcuts != previous.shortcuts
        {
            self.prewarm_voice_phrases(next);
        }

        Ok(())
    }

    fn prewarm_voice_phrases(&self, cfg: &AppConfig) {
        self.audio.prewarm_greeting(
            &self.paths.voices_dir,
            &cfg.active_voice,
            cfg.format_greeting(),
        );
        self.audio.prewarm_greeting(
            &self.paths.voices_dir,
            &cfg.active_voice,
            cfg.format_already_listening(),
        );
        for shortcut in &cfg.shortcuts {
            if shortcut.enabled {
                if let Some(reply) = cfg.format_reply(&shortcut.reply_template) {
                    self.audio.prewarm_greeting(
                        &self.paths.voices_dir,
                        &cfg.active_voice,
                        reply,
                    );
                }
            }
        }
    }

    /// Routes any non-shortcut awake utterance to the user's selected AI provider,
    /// executes verified allow-listed actions (`FR-13`), and speaks the reply aloud.
    /// Never silently falls back to another provider (`FR-25`).
    pub fn handle_unmatched_speech(&self, app: &AppHandle, transcript: String) {
        let trimmed = transcript.trim().to_string();
        let words = crate::shortcuts::normalize_words(&trimmed);
        // Ignore empty clips, Whisper marker tags ([BLANK_AUDIO]), and 1-word short noise
        // fragments (e.g. "Sine", "you", "uh") so room blips never spam the AI provider.
        if words.is_empty()
            || (trimmed.starts_with('[') && trimmed.ends_with(']'))
            || (trimmed.starts_with('(') && trimmed.ends_with(')'))
            || (words.len() == 1 && words[0].len() < 6)
        {
            info!(
                target: "jarvis::providers",
                transcript = %trimmed,
                "ignoring short noise fragment"
            );
            return;
        }

        if self
            .ai_busy
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            info!(
                target: "jarvis::providers",
                transcript = %trimmed,
                "ignoring utterance while AI provider turn is already running"
            );
            return;
        }

        let cfg = self.config_snapshot();
        let hud_visible = app.get_webview_window(COMPANION_WINDOW_LABEL).is_some();
        let desktop_ctx = inspect_desktop_context(hud_visible);

        // FAST LOCAL INTENT PATH (`< 1 ms`, zero AI round-trip):
        // Handles "open x", "open a new tab", "open youtube", "open terminal", "search for ...",
        // "mute", "volume up", "pause", "what time is it", AND chained fast commands instantly!
        if let Some(fast_plan) =
            try_route_fast_intent(&trimmed, &cfg.assistant_name, &cfg.user_display_name)
        {
            info!(
                target: "jarvis::desktop",
                transcript = %trimmed,
                actions = fast_plan.actions.len(),
                "matched fast local intent (<20 ms, skipped AI round-trip)"
            );
            self.touch_activity();
            let app_handle = app.clone();
            let memory_ref = Arc::clone(&self.memory);
            let bridge_ref = self.browser_bridge.clone();
            let busy_ref = Arc::clone(&self.ai_busy);

            tauri::async_runtime::spawn(async move {
                busy_ref.store(false, Ordering::SeqCst);
                execute_verified_turn_actions(
                    app_handle,
                    memory_ref,
                    bridge_ref,
                    trimmed,
                    fast_plan.reply,
                    fast_plan.actions,
                    desktop_ctx,
                )
                .await;
            });
            return;
        }

        let (history_messages, history_transcript) = self
            .memory
            .lock()
            .map(|m| (m.as_chat_messages(), m.format_transcript(12)))
            .unwrap_or_default();
        let work_dir = self.paths.root_dir.join("sessions");

        self.touch_activity();
        self.dispatch(
            app,
            FsmEvent::StartThinking {
                note: Some(trimmed.clone()),
            },
        );

        let app_handle = app.clone();
        let memory_ref = Arc::clone(&self.memory);
        let bridge_ref = self.browser_bridge.clone();
        let busy_ref = Arc::clone(&self.ai_busy);

        tauri::async_runtime::spawn(async move {
            let browser_state = bridge_ref.get_state().await;
            let result = execute_turn(
                &cfg,
                &history_messages,
                &history_transcript,
                &trimmed,
                &desktop_ctx,
                browser_state.as_ref(),
                &work_dir,
            )
            .await;

            // Release busy flag before speaking or reporting error so user stays in control.
            busy_ref.store(false, Ordering::SeqCst);

            let runtime = app_handle.state::<AppRuntime>();
            if !runtime.state_snapshot().is_active() {
                return;
            }

            match result {
                Ok(turn) => {
                    execute_verified_turn_actions(
                        app_handle,
                        memory_ref,
                        bridge_ref,
                        trimmed,
                        turn.reply,
                        turn.actions,
                        desktop_ctx,
                    )
                    .await;
                }
                Err(err) => {
                    let active = cfg.active_provider_profile();
                    warn!(
                        target: "jarvis::providers",
                        provider = %active.name,
                        error = %err,
                        "AI provider turn failed (no silent fallback)"
                    );
                    runtime.dispatch(&app_handle, FsmEvent::Fault(err));
                }
            }
        });
    }

    /// Starts or stops opt-in wake-word microphone capture.
    ///
    /// Keeps `wake_word_enabled` disabled and closes the microphone if model
    /// assets, runtime dependencies, or input hardware are unavailable.
    pub fn set_wake_word_enabled(
        &self,
        app: &AppHandle,
        enabled: bool,
    ) -> Result<bool, String> {
        if !enabled {
            self.audio.stop_wake_word();
            self.set_wake_word_flag_in_config(false)?;
            return Ok(false);
        }

        let cfg = self.config_snapshot();
        let phrase = cfg.wake_phrase.clone();
        if let Ok(mut live) = self.live_shortcuts.write() {
            *live = cfg.enabled_shortcut_phrases();
        }
        let input_device = if cfg.input_device.is_empty() {
            None
        } else {
            Some(cfg.input_device)
        };
        let app_wake = app.clone();
        let app_shortcut = app.clone();
        let app_transcript = app.clone();
        let app_err = app.clone();

        let groq_profile_id = cfg
            .providers
            .iter()
            .find(|p| p.kind == ProviderKind::Groq)
            .map(|p| p.id.clone());
        let stt_options = SttLoadOptions {
            engine: cfg.stt_engine,
            silence_ms: cfg.stt_silence_ms,
            groq_profile_id,
            prompt_hints: String::new(),
        };

        let result = self.audio.start_wake_word(
            &self.paths.kws_dir,
            &phrase,
            Arc::clone(&self.live_shortcuts),
            stt_options,
            input_device.as_deref(),
            Arc::clone(&self.audio_gate),
            move || {
                let runtime = app_wake.state::<AppRuntime>();
                let cfg = runtime.config_snapshot();
                runtime.dispatch(
                    &app_wake,
                    FsmEvent::Wake {
                        source: ActivationSource::WakeWord,
                        greeting: cfg.format_greeting(),
                        already_listening_reply: Some(cfg.format_already_listening()),
                    },
                );
            },
            move |shortcut_id| {
                let runtime = app_shortcut.state::<AppRuntime>();
                let _ = runtime.execute_shortcut_by_id(&app_shortcut, &shortcut_id);
            },
            move |text, matched| {
                let _ = app_transcript.emit(
                    STT_TRANSCRIPT_EVENT,
                    SttTranscriptEvent {
                        text: text.clone(),
                        matched,
                    },
                );
                if !matched {
                    let runtime = app_transcript.state::<AppRuntime>();
                    runtime.handle_unmatched_speech(&app_transcript, text);
                }
            },
            move |err_msg| {
                let runtime = app_err.state::<AppRuntime>();
                let _ = runtime.set_wake_word_flag_in_config(false);
                let _ = app_err.emit(CONFIG_UPDATED_EVENT, &runtime.config_snapshot());
                runtime.dispatch(&app_err, FsmEvent::Fault(err_msg));
            },
        );

        match result {
            Ok(()) => {
                self.set_wake_word_flag_in_config(true)?;
                Ok(true)
            }
            Err(err) => {
                self.audio.stop_wake_word();
                let _ = self.set_wake_word_flag_in_config(false);
                Err(err)
            }
        }
    }

    fn set_wake_word_flag_in_config(&self, enabled: bool) -> Result<(), String> {
        let mut cfg = self.config_snapshot();
        cfg.wake_word_enabled = enabled;
        save_config(&self.paths, &cfg)?;
        if let Ok(mut guard) = self.config.write() {
            *guard = cfg;
        }
        Ok(())
    }

    /// Cleanly halts all background threads and returns state to `Sleeping`.
    pub fn shutdown(&self, app: &AppHandle) {
        self.reminder_stop.store(true, Ordering::SeqCst);
        self.audio.shutdown();
        let _ = self.dispatch(app, FsmEvent::Stop);
    }
}

/// Executes a list of allow-listed desktop actions sequentially with truthful verification (`FR-13`),
/// records the turn in persistent conversation memory, emits Home HUD activity badges, and speaks
/// the verified reply via Piper TTS. Shared by both the `<1 ms` fast local intent router and AI turns.
async fn execute_verified_turn_actions(
    app_handle: AppHandle,
    memory_ref: Arc<Mutex<ConversationMemory>>,
    browser_bridge: BrowserBridge,
    heard: String,
    initial_reply: String,
    actions: Vec<AssistantToolCall>,
    desktop_ctx: crate::desktop::DesktopContext,
) {
    let runtime = app_handle.state::<AppRuntime>();
    let mut dismiss_to_sleep = false;
    let mut should_clear_memory = false;
    let mut executed_summaries = Vec::new();
    let mut action_errors = Vec::new();
    let mut info_readouts = Vec::new();
    let bridge_timeout = Duration::from_secs(4);

    for (idx, action) in actions.iter().enumerate() {
        if idx > 0 {
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        match action {
            AssistantToolCall::BrowserClick { target, index } => {
                match browser_bridge
                    .send_command(
                        "click",
                        serde_json::json!({ "target": target, "index": index }),
                        bridge_timeout,
                    )
                    .await
                {
                    Ok(data) => {
                        let clicked = data
                            .get("clicked")
                            .and_then(|v| v.as_str())
                            .unwrap_or(target.as_str());
                        executed_summaries.push(format!("Clicked \"{clicked}\" in active tab"));
                    }
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::BrowserNavigate { url } => {
                match browser_bridge
                    .send_command("navigate", serde_json::json!({ "url": url }), bridge_timeout)
                    .await
                {
                    Ok(_) => executed_summaries.push(format!("Navigated current tab to {url}")),
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::BrowserSwitchTab { query } => {
                match browser_bridge
                    .send_command(
                        "switch_tab",
                        serde_json::json!({ "query": query }),
                        bridge_timeout,
                    )
                    .await
                {
                    Ok(data) => {
                        let title = data
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or(query.as_str());
                        executed_summaries.push(format!("Switched to tab \"{title}\""));
                    }
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::BrowserCloseTab { query } => {
                match browser_bridge
                    .send_command(
                        "close_tab",
                        serde_json::json!({ "query": query.as_deref().unwrap_or("") }),
                        bridge_timeout,
                    )
                    .await
                {
                    Ok(data) => {
                        let closed = data
                            .get("closed")
                            .and_then(|v| v.as_str())
                            .unwrap_or("active tab");
                        executed_summaries.push(format!("Closed tab \"{closed}\""));
                    }
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::BrowserScroll { direction } => {
                match browser_bridge
                    .send_command(
                        "scroll",
                        serde_json::json!({ "direction": direction }),
                        bridge_timeout,
                    )
                    .await
                {
                    Ok(_) => executed_summaries.push(format!("Scrolled {direction}")),
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::BrowserHistory { direction } => {
                match browser_bridge
                    .send_command(
                        "history",
                        serde_json::json!({ "direction": direction }),
                        bridge_timeout,
                    )
                    .await
                {
                    Ok(_) => executed_summaries.push(format!("Browser {direction}")),
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::BrowserType {
                target,
                text,
                submit,
            } => {
                match browser_bridge
                    .send_command(
                        "type_text",
                        serde_json::json!({
                            "target": target.as_deref().unwrap_or(""),
                            "text": text,
                            "submit": submit,
                        }),
                        bridge_timeout,
                    )
                    .await
                {
                    Ok(_) => executed_summaries.push(format!("Typed into active tab")),
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::OpenBrowserTab { url, query } => {
                if browser_bridge.is_connected().await && query.is_none() {
                    let target_url = url.as_deref().unwrap_or("");
                    match browser_bridge
                        .send_command(
                            "new_tab",
                            serde_json::json!({ "url": target_url }),
                            bridge_timeout,
                        )
                        .await
                    {
                        Ok(_) => {
                            let label = if target_url.is_empty() {
                                "Opened a new browser tab".to_string()
                            } else {
                                format!("Opened {target_url} in a new tab")
                            };
                            executed_summaries.push(label);
                            continue;
                        }
                        Err(_) => {}
                    }
                }
                match open_browser_tab(url.as_deref(), query.as_deref(), &desktop_ctx) {
                    Ok(summary) => executed_summaries.push(summary),
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::WebSearch { query } => {
                match open_browser_tab(None, Some(query), &desktop_ctx) {
                    Ok(summary) => executed_summaries.push(summary),
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::OpenUrl { url } => {
                match open_browser_tab(Some(url), None, &desktop_ctx) {
                    Ok(summary) => executed_summaries.push(summary),
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::OpenApp { command, args } => {
                match open_app_smart(command, args, &desktop_ctx) {
                    Ok(summary) => executed_summaries.push(summary),
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::CloseApp { process_name } => {
                match close_app_smart(process_name) {
                    Ok(summary) => executed_summaries.push(summary),
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::VolumeControl { action, percent } => {
                match volume_control(action, *percent) {
                    Ok(summary) => executed_summaries.push(summary),
                    Err(err) => action_errors.push(err),
                }
            }
            AssistantToolCall::MediaControl { action } => match media_control(action) {
                Ok(summary) => executed_summaries.push(summary),
                Err(err) => action_errors.push(err),
            },
            AssistantToolCall::SystemInfo { topic } => {
                let info = read_system_info(topic);
                executed_summaries.push(info.clone());
                info_readouts.push(info);
            }
            AssistantToolCall::ShowHud => {
                show_companion_only(&app_handle);
                executed_summaries.push("Shown floating HUD orb".to_string());
            }
            AssistantToolCall::HideHud => {
                hide_companion(&app_handle);
                executed_summaries.push("Hidden floating HUD orb".to_string());
            }
            AssistantToolCall::OpenMainWindow => {
                show_main_window(&app_handle);
                executed_summaries.push("Opened Jarvis window".to_string());
            }
            AssistantToolCall::Sleep => {
                dismiss_to_sleep = true;
                executed_summaries.push("Going to sleep".to_string());
            }
            AssistantToolCall::ClearMemory => {
                should_clear_memory = true;
                executed_summaries.push("Cleared conversation memory".to_string());
            }
        }
    }

    let mut spoken = initial_reply;
    if !info_readouts.is_empty() {
        let extra = info_readouts.join(" ");
        if spoken.is_empty() {
            spoken = extra;
        } else if !spoken.contains(&extra) {
            spoken = format!("{spoken} {extra}");
        }
    }
    if !action_errors.is_empty() {
        let summary = action_errors.join(". ");
        warn!(
            target: "jarvis::providers",
            errors = %summary,
            "one or more requested actions failed"
        );
        if executed_summaries.is_empty() {
            // Never claim we started/completed an action when every action failed (`FR-13`).
            spoken = summary;
        } else if spoken.is_empty() {
            spoken = format!("I ran into an issue: {summary}.");
        } else {
            spoken = format!("{spoken} However, {summary}.");
        }
    }

    if let Ok(mut mem) = memory_ref.lock() {
        if should_clear_memory {
            mem.clear();
        } else {
            mem.push_turn(&heard, &spoken, executed_summaries.clone());
        }
    }

    let _ = app_handle.emit(
        ASSISTANT_ACTIVITY_EVENT,
        AssistantActivityEvent {
            heard,
            reply: spoken.clone(),
            actions: executed_summaries,
            errors: action_errors,
        },
    );

    if spoken.is_empty() {
        if dismiss_to_sleep {
            runtime.dispatch(&app_handle, FsmEvent::Stop);
        } else {
            runtime.dispatch(
                &app_handle,
                FsmEvent::Preview(AssistantState::Listening {
                    source: ActivationSource::WakeWord,
                    greeting: String::new(),
                }),
            );
        }
        return;
    }

    if let Err(tts_err) = runtime.speak_with_dismiss(&app_handle, spoken, dismiss_to_sleep) {
        warn!(
            target: "jarvis::providers",
            error = %tts_err,
            "failed to speak reply via Piper TTS"
        );
        if dismiss_to_sleep {
            runtime.dispatch(&app_handle, FsmEvent::Stop);
        } else {
            runtime.dispatch(&app_handle, FsmEvent::Fault(tts_err));
        }
    }
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("jarvis_lib=debug,info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .compact()
        .try_init();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();

    let paths = AppPaths::resolve_default();
    let runtime = AppRuntime::bootstrap(paths.clone())
        .expect("failed to initialize Jarvis configuration and asset directories");

    info!(
        target: "jarvis::lifecycle",
        data_dir = %paths.root_dir.display(),
        assistant = %runtime.config_snapshot().assistant_name,
        "starting Jarvis runtime"
    );

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(runtime)
        .setup(|app| {
            let handle = app.handle();
            let runtime = handle.state::<AppRuntime>();
            let cfg = runtime.config_snapshot();

            configure_floating_orb_window(handle);
            sync_assistant_identity(handle, &cfg.assistant_name);
            setup_system_tray(handle, &cfg.assistant_name)?;

            // Pre-warm the wake greeting and already-listening reply in RAM so both speak immediately.
            runtime.prewarm_voice_phrases(&cfg);
            runtime.start_awake_reminder_loop(handle.clone());
            let resource_dir = handle.path().resource_dir().ok();
            runtime
                .browser_bridge()
                .sync_bundled_extensions(resource_dir.as_deref());
            runtime.browser_bridge().start();
            updater::spawn_startup_check(handle.clone());

            // Honor persisted opt-in wake_word_enabled only if models/runtime are genuinely ready.
            if cfg.wake_word_enabled {
                if let Err(err) = runtime.set_wake_word_enabled(handle, true) {
                    warn!(
                        target: "jarvis::lifecycle",
                        error = %err,
                        "saved wake_word_enabled could not start on boot; auto-disabled cleanly"
                    );
                }
            }

            Ok(())
        })
        .on_window_event(handle_window_event)
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::update_config,
            commands::set_wake_word_enabled,
            commands::trigger_push_to_talk,
            commands::stop_assistant,
            commands::preview_state,
            commands::refresh_assets,
            commands::open_assets_folder,
            commands::download_default_assets,
            commands::test_greeting,
            commands::test_shortcut,
            commands::reset_default_shortcuts,
            commands::get_orb_geometry,
            commands::move_floating_orb_by,
            commands::set_floating_orb_size,
            commands::save_orb_geometry,
            commands::hide_floating_orb,
            commands::list_provider_models,
            commands::set_provider_api_key,
            commands::clear_provider_api_key,
            commands::test_provider_connection,
            commands::clear_conversation,
            commands::open_browser_extension_folder,
            commands::open_main_window,
            commands::quit_app,
            commands::check_for_update,
            commands::install_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Jarvis")
        .run(|app_handle, event| {
            // Keep the lightweight Rust tray & voice service running with ZERO WebView
            // windows open when the user closes the main window in background mode (`ADR-UI-06`).
            if let tauri::RunEvent::ExitRequested { api, .. } = event {
                let runtime = app_handle.state::<AppRuntime>();
                if !runtime.is_quitting() && runtime.config_snapshot().run_in_background {
                    api.prevent_exit();
                }
            }
        });
}
