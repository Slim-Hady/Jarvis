//! Tauri IPC command handlers exposed to the frontend windows.
//!
//! Handlers remain intentionally thin: each logs its invocation, validates
//! inputs, delegates execution to [`AppRuntime`], and routes all state changes
//! through the authoritative state machine.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tracing::{info, warn};

use crate::audio::capture::InputDevice;
use crate::audio::downloader::{download_default_assets as run_download, DOWNLOAD_PROGRESS_EVENT};
use crate::config::{scan_assets, AppConfig, AssetsInventory, ConfigPatch};
use crate::state::{ActivationSource, AssistantState, FsmEvent};
use crate::window::{
    get_orb_geometry as read_orb_geometry, move_floating_orb_by as move_orb_by,
    open_folder_in_file_manager, save_orb_geometry as persist_orb_geometry,
    set_floating_orb_size as resize_orb, show_main_window, shutdown_app, OrbGeometry,
};
use crate::{AppRuntime, CONFIG_UPDATED_EVENT};

/// Complete state + config + discovered assets snapshot returned by `get_snapshot`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppSnapshot {
    pub state: AssistantState,
    pub config: AppConfig,
    pub assets: AssetsInventory,
    pub config_warning: Option<String>,
    pub mic_active: bool,
    pub tts_ready: bool,
    pub kws_ready: bool,
    pub input_devices: Vec<InputDevice>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetFolderKind {
    Voices,
    Models,
}

#[tauri::command]
pub fn get_snapshot(runtime: State<'_, AppRuntime>) -> AppSnapshot {
    runtime.snapshot()
}

#[tauri::command]
pub fn update_config(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    patch: ConfigPatch,
) -> Result<AppConfig, String> {
    info!(target: "jarvis::ipc", "command: update_config");
    let updated = runtime.update_config(&app, patch)?;
    let _ = app.emit(CONFIG_UPDATED_EVENT, &updated);
    Ok(updated)
}

#[tauri::command]
pub fn set_wake_word_enabled(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    enabled: bool,
) -> Result<bool, String> {
    info!(target: "jarvis::ipc", enabled, "command: set_wake_word_enabled");
    let actual = runtime.set_wake_word_enabled(&app, enabled)?;
    let config = runtime.config_snapshot();
    let _ = app.emit(CONFIG_UPDATED_EVENT, &config);
    Ok(actual)
}

#[tauri::command]
pub fn trigger_push_to_talk(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
) -> Result<(), String> {
    info!(target: "jarvis::ipc", "command: trigger_push_to_talk");
    let cfg = runtime.config_snapshot();
    runtime.dispatch(
        &app,
        FsmEvent::Wake {
            source: ActivationSource::PushToTalk,
            greeting: cfg.format_greeting(),
            already_listening_reply: Some(cfg.format_already_listening()),
        },
    );
    Ok(())
}

#[tauri::command]
pub fn stop_assistant(app: AppHandle, runtime: State<'_, AppRuntime>) {
    info!(target: "jarvis::ipc", "command: stop_assistant");
    runtime.dispatch(&app, FsmEvent::Stop);
}

#[tauri::command]
pub fn preview_state(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    target: AssistantState,
) {
    info!(
        target: "jarvis::ipc",
        target = target.kind_name(),
        "command: preview_state"
    );
    runtime.dispatch(&app, FsmEvent::Preview(target));
}

#[tauri::command]
pub fn refresh_assets(runtime: State<'_, AppRuntime>) -> AssetsInventory {
    info!(target: "jarvis::ipc", "command: refresh_assets");
    scan_assets(runtime.paths())
}

#[tauri::command]
pub fn open_assets_folder(
    runtime: State<'_, AppRuntime>,
    kind: AssetFolderKind,
) -> Result<(), String> {
    info!(target: "jarvis::ipc", ?kind, "command: open_assets_folder");
    let dir = match kind {
        AssetFolderKind::Voices => &runtime.paths().voices_dir,
        AssetFolderKind::Models => &runtime.paths().models_dir,
    };
    open_folder_in_file_manager(dir)
}

#[tauri::command]
pub async fn download_default_assets(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
) -> Result<AssetsInventory, String> {
    info!(target: "jarvis::ipc", "command: download_default_assets");
    let paths = runtime.paths().clone();
    let app_for_progress = app.clone();

    run_download(&paths, move |progress| {
        let _ = app_for_progress.emit(DOWNLOAD_PROGRESS_EVENT, &progress);
    })
    .await?;

    Ok(scan_assets(&paths))
}

#[tauri::command]
pub fn test_greeting(app: AppHandle, runtime: State<'_, AppRuntime>) -> Result<(), String> {
    info!(target: "jarvis::ipc", "command: test_greeting");
    let config = runtime.config_snapshot();
    let greeting = config.format_greeting();

    // Show companion listening first, then trigger offline TTS synchronously checked for voice readiness.
    runtime.dispatch(
        &app,
        FsmEvent::Preview(AssistantState::Listening {
            source: ActivationSource::Preview,
            greeting: greeting.clone(),
        }),
    );

    if let Err(err) = runtime.speak_greeting(&app, greeting) {
        warn!(target: "jarvis::ipc", error = %err, "test_greeting TTS unavailable");
        return Err(err);
    }

    Ok(())
}

#[tauri::command]
pub fn test_shortcut(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    id: String,
) -> Result<(), String> {
    info!(target: "jarvis::ipc", id = %id, "command: test_shortcut");
    runtime.execute_shortcut_by_id(&app, &id)
}

#[tauri::command]
pub fn reset_default_shortcuts(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
) -> Result<AppConfig, String> {
    info!(target: "jarvis::ipc", "command: reset_default_shortcuts");
    let updated = runtime.reset_default_shortcuts(&app)?;
    let _ = app.emit(CONFIG_UPDATED_EVENT, &updated);
    Ok(updated)
}

#[tauri::command]
pub fn open_main_window(app: AppHandle) {
    info!(target: "jarvis::ipc", "command: open_main_window");
    show_main_window(&app);
}

#[tauri::command]
pub fn get_orb_geometry() -> OrbGeometry {
    read_orb_geometry()
}

#[tauri::command]
pub fn move_floating_orb_by(app: AppHandle, dx: i32, dy: i32) -> OrbGeometry {
    move_orb_by(&app, dx, dy)
}

#[tauri::command]
pub fn set_floating_orb_size(app: AppHandle, size: u32) -> OrbGeometry {
    resize_orb(&app, size)
}

#[tauri::command]
pub fn save_orb_geometry(app: AppHandle) -> Result<OrbGeometry, String> {
    persist_orb_geometry(&app)
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    info!(target: "jarvis::ipc", "command: quit_app");
    shutdown_app(&app);
}
