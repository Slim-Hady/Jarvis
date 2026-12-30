//! Signed in-app updater integration (`tauri-plugin-updater`) with graceful
//! behavior for private GitHub repositories and non-AppImage Linux packages.
//!
//! Invariants:
//! - Never block or alarm the user on silent startup checks (offline laptops and
//!   private-repo HTTP 404 responses log at debug level only).
//! - Manual checks always return a truthful, human-readable `message`.
//! - Before installing an update, mark quitting and halt microphone capture and
//!   speech playback cleanly so no audio threads or `run_in_background` guards
//!   interfere with installer restart.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tracing::{debug, info};
use tauri_plugin_updater::UpdaterExt;

use crate::AppRuntime;

pub const UPDATE_AVAILABLE_EVENT: &str = "update:available";
pub const UPDATE_PROGRESS_EVENT: &str = "update:progress";

#[derive(Clone, Debug, Serialize)]
pub struct UpdateStatusPayload {
    pub available: bool,
    pub version: Option<String>,
    pub current_version: String,
    pub notes: Option<String>,
    pub message: String,
}

fn is_appimage_or_windows() -> bool {
    if cfg!(target_os = "linux") {
        std::env::var_os("APPIMAGE").is_some()
    } else {
        true
    }
}

fn non_appimage_linux_payload(current: String, manual: bool) -> UpdateStatusPayload {
    UpdateStatusPayload {
        available: false,
        version: None,
        current_version: current,
        notes: None,
        message: if manual {
            "Auto-update on Linux is supported on the AppImage build. Since this copy is not running from an AppImage, download the latest `.deb` (or `.AppImage`) from GitHub Releases to update."
                .to_string()
        } else {
            String::new()
        },
    }
}

/// Checks GitHub Releases for a signed update. Never throws; always returns a
/// structured status payload with a truthful `message` (empty on quiet background checks).
pub async fn check(app: &AppHandle, manual: bool) -> UpdateStatusPayload {
    let current_version = app.package_info().version.to_string();

    if !is_appimage_or_windows() {
        return non_appimage_linux_payload(current_version, manual);
    }

    let updater = match app.updater() {
        Ok(u) => u,
        Err(err) => {
            debug!(target: "jarvis::updater", error = %err, "updater builder unavailable");
            return UpdateStatusPayload {
                available: false,
                version: None,
                current_version,
                notes: None,
                message: if manual {
                    format!("In-app updater is unavailable: {err}")
                } else {
                    String::new()
                },
            };
        }
    };

    match updater.check().await {
        Ok(Some(update)) => {
            let version = update.version.clone();
            let payload = UpdateStatusPayload {
                available: true,
                version: Some(version.clone()),
                current_version: update.current_version.clone(),
                notes: update.body.clone(),
                message: format!(
                    "Jarvis {version} is available (installed: {}).",
                    update.current_version
                ),
            };
            let _ = app.emit(UPDATE_AVAILABLE_EVENT, &payload);
            payload
        }
        Ok(None) => UpdateStatusPayload {
            available: false,
            version: None,
            current_version: current_version.clone(),
            notes: None,
            message: if manual {
                format!("Jarvis {current_version} is up to date.")
            } else {
                String::new()
            },
        },
        Err(err) => {
            let raw = err.to_string();
            debug!(target: "jarvis::updater", error = %raw, manual, "update check did not find a feed");
            let message = if !manual {
                String::new()
            } else {
                let lower = raw.to_ascii_lowercase();
                if lower.contains("404")
                    || lower.contains("not found")
                    || lower.contains("release")
                {
                    "No published release feed was found on GitHub. While this repository is private, GitHub does not serve release downloads anonymously — download the latest installer from the Releases page (signed auto-updates activate automatically once the repository is public)."
                        .to_string()
                } else {
                    format!(
                        "Could not reach GitHub for updates ({raw}). You can also download the latest installer from GitHub Releases."
                    )
                }
            };
            UpdateStatusPayload {
                available: false,
                version: None,
                current_version,
                notes: None,
                message,
            }
        }
    }
}

/// Downloads, signature-verifies, and installs the pending update, then restarts Jarvis.
/// Stops microphone capture and speech playback once download finishes and before install.
pub async fn install_and_restart(app: AppHandle) -> Result<(), String> {
    if !is_appimage_or_windows() {
        return Err(non_appimage_linux_payload(app.package_info().version.to_string(), true).message);
    }

    let updater = app
        .updater()
        .map_err(|e| format!("In-app updater is unavailable: {e}"))?;
    let Some(update) = updater
        .check()
        .await
        .map_err(|e| format!("Could not check for updates: {e}"))?
    else {
        return Err("No update is available to install right now.".to_string());
    };

    info!(
        target: "jarvis::updater",
        version = %update.version,
        "downloading signed update"
    );

    let app_progress = app.clone();
    let app_done = app.clone();
    let mut received: u64 = 0;

    update
        .download_and_install(
            move |chunk_len, total| {
                received += chunk_len as u64;
                let percent = total
                    .filter(|t| *t > 0)
                    .map(|t| ((received.saturating_mul(100)) / t).min(100) as u8)
                    .unwrap_or(0);
                let _ = app_progress.emit(
                    UPDATE_PROGRESS_EVENT,
                    serde_json::json!({
                        "percent": percent,
                        "downloaded_bytes": received,
                        "total_bytes": total,
                    }),
                );
            },
            move || {
                // Download verified — stop mic and speech cleanly before replacing files.
                let runtime = app_done.state::<AppRuntime>();
                runtime.mark_quitting();
                runtime.shutdown(&app_done);
            },
        )
        .await
        .map_err(|e| format!("Failed to install update: {e}"))?;

    app.restart();
}

/// Runs a single quiet update check after startup (15 s delay) so launch stays instant.
pub fn spawn_startup_check(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(15)).await;
        let status = check(&app, false).await;
        if status.available {
            info!(
                target: "jarvis::updater",
                version = ?status.version,
                "signed update available on GitHub Releases"
            );
        }
    });
}
