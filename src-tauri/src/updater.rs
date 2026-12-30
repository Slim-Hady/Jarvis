//! Signed in-app updater integration (`tauri-plugin-updater`) plus universal
//! GitHub Releases update detection & one-click installer download for Linux `.deb`
//! installs (`ADR-RP-04`, `ADR-RP-07`).
//!
//! Invariants:
//! - Never block or alarm the user on silent startup checks (offline laptops
//!   log at debug level only).
//! - Always cache the latest update check result in memory so `AppSnapshot` and
//!   any newly opened window immediately display an available update button.
//! - On Windows (`.exe`/`.msi`) and Linux (`AppImage`), download, signature-verify,
//!   stop audio threads cleanly, install, and restart automatically.
//! - On Linux `.deb` installs, check `latest.json` from GitHub Releases, surface
//!   the exact same Update button across the UI, download the `.deb` with live
//!   progress to `~/Downloads`, and launch the OS package installer (`xdg-open`).

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;
use tokio::io::AsyncWriteExt;
use tracing::{debug, info};

use crate::AppRuntime;

pub const UPDATE_AVAILABLE_EVENT: &str = "update:available";
pub const UPDATE_PROGRESS_EVENT: &str = "update:progress";

const LATEST_FEED_URL: &str =
    "https://github.com/Slim-Hady/Jarvis/releases/latest/download/latest.json";
const DEFAULT_DEB_URL: &str =
    "https://github.com/Slim-Hady/Jarvis/releases/latest/download/Jarvis-Linux-Debian-Ubuntu.deb";
const RELEASES_PAGE_URL: &str = "https://github.com/Slim-Hady/Jarvis/releases/latest";
const ALLOWED_RELEASE_PREFIX: &str = "https://github.com/Slim-Hady/Jarvis/releases/";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateStatusPayload {
    pub available: bool,
    pub version: Option<String>,
    pub current_version: String,
    pub notes: Option<String>,
    pub message: String,
    pub can_auto_install: bool,
    pub download_url: Option<String>,
}

static LAST_UPDATE_STATUS: OnceLock<Mutex<Option<UpdateStatusPayload>>> = OnceLock::new();

fn status_store() -> &'static Mutex<Option<UpdateStatusPayload>> {
    LAST_UPDATE_STATUS.get_or_init(|| Mutex::new(None))
}

fn cache_status(payload: &UpdateStatusPayload) {
    if let Ok(mut guard) = status_store().lock() {
        *guard = Some(payload.clone());
    }
}

/// Returns the most recent cached update check result (only when an update is available
/// or a check has completed during this process lifetime).
pub fn cached_status() -> Option<UpdateStatusPayload> {
    status_store().lock().ok().and_then(|g| g.clone())
}

fn is_appimage_or_windows() -> bool {
    if cfg!(target_os = "linux") {
        std::env::var_os("APPIMAGE").is_some()
    } else {
        true
    }
}

/// Compares `major.minor.patch` versions cleanly (ignoring leading `v` or `-prerelease`).
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    fn parse(raw: &str) -> Option<(u64, u64, u64)> {
        let clean = raw.trim().trim_start_matches(['v', 'V']);
        let core = clean.split(['-', '+']).next()?;
        let mut parts = core.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        Some((major, minor, patch))
    }

    match (parse(current), parse(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

async fn check_via_github_feed(
    app: &AppHandle,
    current_version: String,
    manual: bool,
) -> UpdateStatusPayload {
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(format!("Jarvis/{current_version}"))
        .build()
    {
        Ok(c) => c,
        Err(err) => {
            return UpdateStatusPayload {
                available: false,
                version: None,
                current_version,
                notes: None,
                message: if manual {
                    format!("Could not initialize HTTP client for update check: {err}")
                } else {
                    String::new()
                },
                can_auto_install: false,
                download_url: Some(RELEASES_PAGE_URL.to_string()),
            };
        }
    };

    let resp = match client.get(LATEST_FEED_URL).send().await {
        Ok(r) if r.status().is_success() => r,
        Ok(r) => {
            let status = r.status();
            debug!(target: "jarvis::updater", %status, manual, "GitHub latest.json check returned non-200");
            return UpdateStatusPayload {
                available: false,
                version: None,
                current_version,
                notes: None,
                message: if manual {
                    format!(
                        "Could not read update feed from GitHub (HTTP {status}). Check GitHub Releases directly."
                    )
                } else {
                    String::new()
                },
                can_auto_install: false,
                download_url: Some(RELEASES_PAGE_URL.to_string()),
            };
        }
        Err(err) => {
            debug!(target: "jarvis::updater", error = %err, manual, "GitHub latest.json request failed");
            return UpdateStatusPayload {
                available: false,
                version: None,
                current_version,
                notes: None,
                message: if manual {
                    format!("Could not reach GitHub for updates ({err}).")
                } else {
                    String::new()
                },
                can_auto_install: false,
                download_url: Some(RELEASES_PAGE_URL.to_string()),
            };
        }
    };

    let feed: Value = match resp.json().await {
        Ok(v) => v,
        Err(err) => {
            return UpdateStatusPayload {
                available: false,
                version: None,
                current_version,
                notes: None,
                message: if manual {
                    format!("Invalid update feed JSON from GitHub: {err}")
                } else {
                    String::new()
                },
                can_auto_install: false,
                download_url: Some(RELEASES_PAGE_URL.to_string()),
            };
        }
    };

    let remote_version = feed
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let notes = feed
        .get("notes")
        .and_then(Value::as_str)
        .map(str::to_string);
    let deb_url = feed
        .pointer("/platforms/linux-x86_64-deb/url")
        .and_then(Value::as_str)
        .filter(|u| u.starts_with(ALLOWED_RELEASE_PREFIX))
        .unwrap_or(DEFAULT_DEB_URL)
        .to_string();

    if !remote_version.is_empty() && is_newer_version(&current_version, &remote_version) {
        let payload = UpdateStatusPayload {
            available: true,
            version: Some(remote_version.clone()),
            current_version: current_version.clone(),
            notes,
            message: format!(
                "Update available: v{remote_version} (installed: v{current_version})."
            ),
            can_auto_install: true,
            download_url: Some(deb_url),
        };
        cache_status(&payload);
        let _ = app.emit(UPDATE_AVAILABLE_EVENT, &payload);
        return payload;
    }

    let payload = UpdateStatusPayload {
        available: false,
        version: None,
        current_version: current_version.clone(),
        notes: None,
        message: if manual {
            format!("No update available (v{current_version} is the latest).")
        } else {
            String::new()
        },
        can_auto_install: true,
        download_url: None,
    };
    cache_status(&payload);
    payload
}

/// Checks GitHub Releases for a newer version across ALL install formats
/// (Windows NSIS/MSI, Linux AppImage, and Linux `.deb`).
pub async fn check(app: &AppHandle, manual: bool) -> UpdateStatusPayload {
    let current_version = app.package_info().version.to_string();

    if !is_appimage_or_windows() {
        return check_via_github_feed(app, current_version, manual).await;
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
                can_auto_install: false,
                download_url: Some(RELEASES_PAGE_URL.to_string()),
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
                    "Jarvis v{version} is available (installed: v{}).",
                    update.current_version
                ),
                can_auto_install: true,
                download_url: Some(RELEASES_PAGE_URL.to_string()),
            };
            cache_status(&payload);
            let _ = app.emit(UPDATE_AVAILABLE_EVENT, &payload);
            payload
        }
        Ok(None) => {
            let payload = UpdateStatusPayload {
                available: false,
                version: None,
                current_version: current_version.clone(),
                notes: None,
                message: if manual {
                    format!("No update available (v{current_version} is the latest).")
                } else {
                    String::new()
                },
                can_auto_install: true,
                download_url: None,
            };
            cache_status(&payload);
            payload
        }
        Err(err) => {
            let raw = err.to_string();
            debug!(target: "jarvis::updater", error = %raw, manual, "update check did not find a feed");
            let message = if !manual {
                String::new()
            } else {
                format!(
                    "Could not reach GitHub for updates ({raw}). You can also download the latest installer from GitHub Releases."
                )
            };
            UpdateStatusPayload {
                available: false,
                version: None,
                current_version,
                notes: None,
                message,
                can_auto_install: true,
                download_url: Some(RELEASES_PAGE_URL.to_string()),
            }
        }
    }
}

async fn download_and_open_linux_deb(app: &AppHandle) -> Result<String, String> {
    let status = match cached_status() {
        Some(s) if s.available => s,
        _ => check(app, true).await,
    };
    if !status.available {
        return Err("Jarvis is already up to date.".to_string());
    }
    let version = status
        .version
        .unwrap_or_else(|| "latest".to_string());
    let deb_url = status
        .download_url
        .filter(|u| u.starts_with(ALLOWED_RELEASE_PREFIX))
        .unwrap_or_else(|| DEFAULT_DEB_URL.to_string());

    let downloads_dir: PathBuf = dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(std::env::temp_dir);
    tokio::fs::create_dir_all(&downloads_dir)
        .await
        .map_err(|e| format!("Could not access Downloads folder: {e}"))?;

    let safe_ver: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    let final_path = downloads_dir.join(format!("Jarvis-v{safe_ver}-Linux-Debian-Ubuntu.deb"));
    let part_path = downloads_dir.join(format!("Jarvis-v{safe_ver}-Linux-Debian-Ubuntu.deb.part"));

    info!(target: "jarvis::updater", url = %deb_url, dest = %final_path.display(), "downloading Linux .deb update");

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .user_agent(format!("Jarvis/{}", app.package_info().version))
        .build()
        .map_err(|e| format!("Failed to create download client: {e}"))?;

    let resp = client
        .get(&deb_url)
        .send()
        .await
        .map_err(|e| format!("Failed to download update: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!(
            "GitHub download returned HTTP {}",
            resp.status()
        ));
    }

    let total = resp.content_length();
    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| format!("Failed to create installer file: {e}"))?;
    let mut stream = resp.bytes_stream();
    let mut received: u64 = 0;

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| format!("Download interrupted: {e}"))?;
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("Failed writing installer file: {e}"))?;
        received += chunk.len() as u64;
        let percent = total
            .filter(|t| *t > 0)
            .map(|t| ((received.saturating_mul(100)) / t).min(100) as u8)
            .unwrap_or(0);
        let _ = app.emit(
            UPDATE_PROGRESS_EVENT,
            serde_json::json!({
                "percent": percent,
                "downloaded_bytes": received,
                "total_bytes": total,
            }),
        );
    }

    file.flush()
        .await
        .map_err(|e| format!("Failed flushing installer file: {e}"))?;
    drop(file);

    tokio::fs::rename(&part_path, &final_path)
        .await
        .map_err(|e| format!("Failed finalizing installer file: {e}"))?;

    // On Linux `.deb` installs, upgrade cleanly via native PolicyKit (`pkexec apt-get install -y`)
    // and restart Jarvis automatically; fall back to `xdg-open` if `pkexec` is unavailable (`ADR-RP-07`).
    #[cfg(target_os = "linux")]
    {
        let pkexec_res = tokio::process::Command::new("pkexec")
            .args(["apt-get", "install", "-y"])
            .arg(&final_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await;

        match pkexec_res {
            Ok(status) if status.success() => {
                info!(
                    target: "jarvis::updater",
                    version = %version,
                    "Linux .deb upgrade succeeded via pkexec; restarting Jarvis"
                );
                let runtime = app.state::<AppRuntime>();
                runtime.mark_quitting();
                runtime.shutdown(app);
                app.restart();
            }
            Ok(status) if matches!(status.code(), Some(126) | Some(127)) => {
                return Ok(format!(
                    "Update cancelled. Installer saved at {} if you want to install later.",
                    final_path.display()
                ));
            }
            _ => {
                if let Ok(child) = std::process::Command::new("xdg-open")
                    .arg(&final_path)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                {
                    crate::os_util::reap_child_in_background(child);
                }
            }
        }
    }

    Ok(format!(
        "Downloaded Jarvis v{version} to {} and opened your system package installer.",
        final_path.display()
    ))
}

/// Downloads and installs the pending update:
/// - On Windows & Linux AppImage: signed in-app update + automatic restart.
/// - On Linux `.deb`: downloads the latest `.deb` into `~/Downloads` with live progress
///   and opens it in the system package installer.
pub async fn install_and_restart(app: AppHandle) -> Result<String, String> {
    if !is_appimage_or_windows() {
        return download_and_open_linux_deb(&app).await;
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

/// Runs a single quiet update check 5 s after startup so launch stays instant
/// while older builds quickly surface an Update button.
pub fn spawn_startup_check(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let status = check(&app, false).await;
        if status.available {
            info!(
                target: "jarvis::updater",
                version = ?status.version,
                can_auto_install = status.can_auto_install,
                "update available on GitHub Releases"
            );
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_detects_newer_versions_accurately() {
        assert!(is_newer_version("0.2.0", "0.2.1"));
        assert!(is_newer_version("0.2.0", "v0.2.2"));
        assert!(is_newer_version("0.2.9", "0.10.0"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(!is_newer_version("0.2.1", "0.2.1"));
        assert!(!is_newer_version("0.2.2", "0.2.1"));
        assert!(!is_newer_version("0.2.1", ""));
    }
}
