//! Tauri IPC command handlers exposed to the frontend windows.
//!
//! Handlers remain intentionally thin: each logs its invocation, validates
//! inputs, delegates execution to [`AppRuntime`], and routes all state changes
//! through the authoritative state machine.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use tracing::{info, warn};

use crate::audio::capture::InputDevice;
use crate::audio::downloader::{
    download_asset_pack as run_pack_download, download_default_assets as run_download,
    AssetPackKind, DOWNLOAD_PROGRESS_EVENT,
};
use crate::browser_bridge::BrowserBridgeStatus;
use crate::computer_control::ComputerControlStatus;
use crate::config::{scan_assets, AppConfig, AssetsInventory, ConfigPatch};
use crate::jobs::{JobSnapshot, JOB_UPDATED_EVENT};
use crate::live_voice::LiveVoiceStatus;
use crate::providers::keyring::{delete_provider_secret, store_provider_secret};
use crate::providers::{
    list_models_for_profile, test_provider_profile, ProviderKind, ProviderProfile,
    ProviderTestResult,
};
use crate::state::{ActivationSource, AssistantState, FsmEvent};
use crate::window::{
    get_orb_geometry as read_orb_geometry, move_floating_orb_by as move_orb_by,
    open_folder_in_file_manager, save_orb_geometry as persist_orb_geometry,
    set_floating_orb_size as resize_orb, show_main_window, shutdown_app, OrbGeometry,
};
use crate::workspaces::{WorkspaceDetail, WorkspaceMode, WorkspaceSummary};
use crate::{AppRuntime, CONFIG_UPDATED_EVENT, WORKSPACE_UPDATED_EVENT};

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
    /// Friendly name of the currently active OS default input device (`ADR-VP-14`).
    pub default_input_device: Option<String>,
    /// IDs of provider profiles that currently have an API key saved in the OS Secure Keyring.
    pub configured_provider_keys: Vec<String>,
    /// Live loopback Browser Bridge extension connection status.
    pub browser_bridge: BrowserBridgeStatus,
    /// Live OS screen vision & `/dev/uinput` / Win32 input readiness.
    pub computer_control: ComputerControlStatus,
    /// Current or most recent autonomous multi-step job timeline.
    pub active_job: Option<JobSnapshot>,
    /// Live real-time Gemini Live voice & screen-vision status.
    pub live_voice: LiveVoiceStatus,
    /// Running application version (`CARGO_PKG_VERSION`, e.g. `"0.2.2"`).
    pub app_version: String,
    /// Latest cached update check result (persisted across tray/window reopens).
    pub pending_update: Option<crate::updater::UpdateStatusPayload>,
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
    runtime.cancel_active_job(&app);
    runtime.dispatch(&app, FsmEvent::Stop);
}

#[tauri::command]
pub fn get_active_job(runtime: State<'_, AppRuntime>) -> Option<JobSnapshot> {
    runtime.jobs().snapshot()
}

#[tauri::command]
pub fn approve_agent_action(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    job_id: String,
    approved: bool,
) -> Result<JobSnapshot, String> {
    info!(target: "jarvis::ipc", job_id = %job_id, approved, "command: approve_agent_action");
    let snap = runtime.jobs().resolve_approval(&job_id, approved)?;
    let _ = app.emit(JOB_UPDATED_EVENT, &snap);
    Ok(snap)
}

#[tauri::command]
pub fn cancel_active_job(app: AppHandle, runtime: State<'_, AppRuntime>) {
    info!(target: "jarvis::ipc", "command: cancel_active_job");
    runtime.cancel_active_job(&app);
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

    if runtime.config_snapshot().wake_word_enabled && !runtime.is_mic_active() {
        let _ = runtime.set_wake_word_enabled(&app, true);
    }

    Ok(scan_assets(&paths))
}

#[tauri::command]
pub async fn download_asset_pack(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    pack: AssetPackKind,
) -> Result<AssetsInventory, String> {
    info!(target: "jarvis::ipc", ?pack, "command: download_asset_pack");
    let paths = runtime.paths().clone();
    let app_for_progress = app.clone();

    run_pack_download(&paths, pack, move |progress| {
        let _ = app_for_progress.emit(DOWNLOAD_PROGRESS_EVENT, &progress);
    })
    .await?;

    if matches!(pack, AssetPackKind::WakeLite | AssetPackKind::CustomWake)
        && runtime.config_snapshot().wake_word_enabled
        && !runtime.is_mic_active()
    {
        let _ = runtime.set_wake_word_enabled(&app, true);
    }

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
pub fn hide_floating_orb(app: AppHandle, runtime: State<'_, AppRuntime>) {
    info!(target: "jarvis::ipc", "command: hide_floating_orb");
    runtime.dismiss_floating_hud(&app);
}

#[tauri::command]
pub async fn list_provider_models(
    runtime: State<'_, AppRuntime>,
    provider_id: String,
    profile_override: Option<ProviderProfile>,
) -> Result<Vec<String>, String> {
    info!(target: "jarvis::ipc", provider_id = %provider_id, "command: list_provider_models");
    let profile = match profile_override {
        Some(p) => p,
        None => {
            let cfg = runtime.config_snapshot();
            cfg.providers
                .into_iter()
                .find(|p| p.id == provider_id)
                .ok_or_else(|| format!("Provider '{provider_id}' not found."))?
        }
    };
    list_models_for_profile(&profile).await
}

#[tauri::command]
pub fn set_provider_api_key(
    runtime: State<'_, AppRuntime>,
    provider_id: String,
    api_key: String,
) -> Result<(), String> {
    info!(target: "jarvis::ipc", provider_id = %provider_id, "command: set_provider_api_key");
    let cfg = runtime.config_snapshot();
    if let Some(p) = cfg.providers.iter().find(|p| p.id == provider_id) {
        if p.kind == ProviderKind::Opencode {
            return Err(
                "OpenCode uses its own local login (`opencode auth login`), not an API key in Jarvis."
                    .to_string(),
            );
        }
        return store_provider_secret(&p.id, &p.name, &api_key);
    }
    store_provider_secret(&provider_id, &provider_id, &api_key)
}

#[tauri::command]
pub fn clear_provider_api_key(provider_id: String) -> Result<(), String> {
    info!(target: "jarvis::ipc", provider_id = %provider_id, "command: clear_provider_api_key");
    delete_provider_secret(&provider_id)
}

#[tauri::command]
pub async fn test_provider_connection(
    runtime: State<'_, AppRuntime>,
    provider_id: Option<String>,
) -> Result<ProviderTestResult, String> {
    info!(target: "jarvis::ipc", ?provider_id, "command: test_provider_connection");
    let cfg = runtime.config_snapshot();
    let profile = match provider_id {
        Some(id) => cfg
            .providers
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| format!("Provider '{id}' not found."))?,
        None => cfg.active_provider_profile(),
    };
    let work_dir = runtime.paths().root_dir.join("sessions");
    test_provider_profile(&profile, &work_dir).await
}

#[tauri::command]
pub fn clear_conversation(runtime: State<'_, AppRuntime>) {
    info!(target: "jarvis::ipc", "command: clear_conversation");
    runtime.clear_conversation();
}

#[tauri::command]
pub fn open_browser_extension_folder(runtime: State<'_, AppRuntime>) -> Result<(), String> {
    info!(target: "jarvis::ipc", "command: open_browser_extension_folder");
    open_folder_in_file_manager(runtime.browser_bridge().extension_dir())
}

#[tauri::command]
pub async fn launch_jarvis_browser(runtime: State<'_, AppRuntime>) -> Result<String, String> {
    info!(target: "jarvis::ipc", "command: launch_jarvis_browser");
    runtime.browser_bridge().launch_cdp_browser(None).await
}

#[tauri::command]
pub fn list_workspaces(runtime: State<'_, AppRuntime>) -> Vec<WorkspaceSummary> {
    runtime.workspaces().list_workspaces()
}

#[tauri::command]
pub fn get_workspace(
    runtime: State<'_, AppRuntime>,
    id: String,
) -> Result<WorkspaceDetail, String> {
    runtime.workspaces().get_workspace(&id)
}

#[tauri::command]
pub fn create_workspace(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    name: String,
    goal: String,
    mode: WorkspaceMode,
    language: String,
) -> Result<WorkspaceDetail, String> {
    info!(target: "jarvis::ipc", name = %name, ?mode, "command: create_workspace");
    let detail = runtime
        .workspaces()
        .create_workspace(&name, &goal, mode, &language)?;
    let updated_cfg = runtime.update_config(
        &app,
        ConfigPatch {
            active_workspace_id: Some(detail.meta.id.clone()),
            ..Default::default()
        },
    )?;
    let _ = app.emit(CONFIG_UPDATED_EVENT, &updated_cfg);
    let _ = app.emit(WORKSPACE_UPDATED_EVENT, &detail.meta.id);
    Ok(detail)
}

#[tauri::command]
pub fn set_active_workspace(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    id: String,
) -> Result<WorkspaceDetail, String> {
    info!(target: "jarvis::ipc", id = %id, "command: set_active_workspace");
    let detail = runtime.workspaces().get_workspace(&id)?;
    let updated_cfg = runtime.update_config(
        &app,
        ConfigPatch {
            active_workspace_id: Some(detail.meta.id.clone()),
            ..Default::default()
        },
    )?;
    let _ = app.emit(CONFIG_UPDATED_EVENT, &updated_cfg);
    let _ = app.emit(WORKSPACE_UPDATED_EVENT, &detail.meta.id);
    Ok(detail)
}

#[tauri::command]
pub fn update_workspace_plan(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    id: String,
    plan_md: String,
) -> Result<WorkspaceDetail, String> {
    info!(target: "jarvis::ipc", id = %id, "command: update_workspace_plan");
    let detail = runtime.workspaces().update_plan(&id, &plan_md)?;
    let _ = app.emit(WORKSPACE_UPDATED_EVENT, &id);
    Ok(detail)
}

#[tauri::command]
pub fn toggle_workspace_todo(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    id: String,
    line_index: usize,
) -> Result<WorkspaceDetail, String> {
    let detail = runtime.workspaces().toggle_todo_line(&id, line_index)?;
    let _ = app.emit(WORKSPACE_UPDATED_EVENT, &id);
    Ok(detail)
}

#[tauri::command]
pub fn delete_workspace(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    id: String,
) -> Result<(), String> {
    info!(target: "jarvis::ipc", id = %id, "command: delete_workspace");
    runtime.workspaces().delete_workspace(&id)?;
    if runtime.config_snapshot().active_workspace_id == id {
        let updated_cfg = runtime.update_config(
            &app,
            ConfigPatch {
                active_workspace_id: Some(crate::workspaces::DEFAULT_WORKSPACE_ID.to_string()),
                ..Default::default()
            },
        )?;
        let _ = app.emit(CONFIG_UPDATED_EVENT, &updated_cfg);
    }
    let _ = app.emit(WORKSPACE_UPDATED_EVENT, "general");
    Ok(())
}

#[tauri::command]
pub fn clear_workspace_history(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    id: String,
) {
    info!(target: "jarvis::ipc", id = %id, "command: clear_workspace_history");
    runtime.workspaces().clear_history(&id);
    let _ = app.emit(WORKSPACE_UPDATED_EVENT, &id);
}

#[tauri::command]
pub fn send_user_message(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    text: String,
    speak_reply: Option<bool>,
) {
    info!(target: "jarvis::ipc", "command: send_user_message");
    let speak = speak_reply.unwrap_or_else(|| runtime.config_snapshot().speak_workspace_replies);
    runtime.handle_user_turn(&app, text, speak);
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    info!(target: "jarvis::ipc", "command: quit_app");
    shutdown_app(&app);
}

#[tauri::command]
pub async fn check_for_update(
    app: AppHandle,
    manual: bool,
) -> crate::updater::UpdateStatusPayload {
    info!(target: "jarvis::ipc", manual, "command: check_for_update");
    crate::updater::check(&app, manual).await
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<String, String> {
    info!(target: "jarvis::ipc", "command: install_update");
    crate::updater::install_and_restart(app).await
}
