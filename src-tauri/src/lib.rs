//! Jarvis desktop backend entry point and authoritative runtime coordinator.
//!
//! Architecture overview:
//! - [`state`] — Authoritative finite state machine and transition side effects.
//! - [`config`] — Non-sensitive configuration persistence and folder-driven asset discovery.
//! - [`window`] — Dual-window lifecycle, system tray, and clean shutdown orchestration.
//! - [`commands`] — Thin Tauri IPC handlers delegating into [`AppRuntime`].
//! - [`audio`] — Opt-in 16 kHz microphone capture, keyword spotting, and offline TTS playback.

pub mod audio;
pub mod commands;
pub mod config;
pub mod shortcuts;
pub mod state;
pub mod window;

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use crate::audio::capture::list_input_devices;
use crate::audio::{
    AudioService, AUDIO_GATE_LISTENING, AUDIO_GATE_SLEEPING, AUDIO_GATE_SPEAKING,
};
use crate::commands::AppSnapshot;
use crate::config::{
    load_or_init_config, save_config, scan_assets, sync_start_on_login, AppConfig, AppPaths,
    ConfigPatch,
};
use crate::shortcuts::{
    default_shortcuts, execute_external_action, BuiltinAction, ShortcutAction,
};
use crate::state::{
    ActivationSource, AssistantState, FsmEvent, StateEffect, StateMachine, ASSISTANT_STATE_EVENT,
};
use crate::window::{
    configure_floating_orb_window, handle_window_event, hide_companion, setup_system_tray,
    show_companion_only, show_main_window, shutdown_app_from_background_thread,
    sync_assistant_identity,
};

pub const CONFIG_UPDATED_EVENT: &str = "config:updated";
pub const STT_TRANSCRIPT_EVENT: &str = "stt:transcript";

#[derive(Clone, Debug, serde::Serialize)]
pub struct SttTranscriptEvent {
    pub text: String,
    pub matched: bool,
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
}

impl AppRuntime {
    pub fn bootstrap(paths: AppPaths) -> Result<Self, String> {
        let loaded = load_or_init_config(&paths)?;
        let initial_shortcuts = loaded.config.enabled_shortcut_phrases();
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
        })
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

        AppSnapshot {
            state: self.state_snapshot(),
            config,
            assets,
            config_warning,
            mic_active: self.audio.is_mic_active(),
            tts_ready,
            kws_ready,
            input_devices: list_input_devices(),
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
            AssistantState::Speaking { .. } => AUDIO_GATE_SPEAKING,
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

        let result = self.audio.start_wake_word(
            &self.paths.kws_dir,
            &phrase,
            Arc::clone(&self.live_shortcuts),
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
                    SttTranscriptEvent { text, matched },
                );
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
            commands::open_main_window,
            commands::quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Jarvis");
}
