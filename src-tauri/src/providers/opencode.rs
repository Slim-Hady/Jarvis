//! OpenCode CLI provider (`opencode models` + `opencode run --format json --archived`).
//!
//! Uses the user's already-authenticated local OpenCode session with zero password
//! or token storage inside Jarvis (`FR-21`, `FR-22`, `FR-23`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::Value;
use tracing::{debug, info, warn};

const OPENCODE_LIST_TIMEOUT: Duration = Duration::from_secs(15);
const OPENCODE_RUN_TIMEOUT: Duration = Duration::from_secs(60);

/// Locates the `opencode` executable across `PATH` and standard user install locations.
pub fn resolve_opencode_bin() -> Option<PathBuf> {
    if let Ok(path_var) = std::env::var("PATH") {
        let bin_names: &[&str] = if cfg!(target_os = "windows") {
            &["opencode.exe", "opencode.cmd", "opencode"]
        } else {
            &["opencode"]
        };
        for dir in std::env::split_paths(&path_var) {
            for bin_name in bin_names {
                let candidate = dir.join(bin_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    if let Some(home) = dirs::home_dir() {
        let candidates = if cfg!(target_os = "windows") {
            let mut list = vec![
                home.join(".local/bin/opencode.exe"),
                home.join(".local/bin/opencode.cmd"),
                home.join(".opencode/bin/opencode.exe"),
                home.join(".bun/bin/opencode.exe"),
                home.join(".bun/bin/opencode.cmd"),
            ];
            if let Some(appdata) = dirs::data_dir() {
                list.push(appdata.join("npm/opencode.cmd"));
            }
            list
        } else {
            vec![
                home.join(".local/bin/opencode"),
                home.join(".opencode/bin/opencode"),
                PathBuf::from("/usr/local/bin/opencode"),
                PathBuf::from("/usr/bin/opencode"),
            ]
        };
        for candidate in candidates {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(found) = crate::os_util::resolve_windows_command("opencode") {
            return Some(found);
        }
    }

    None
}

/// Runs a short blocking subprocess with a hard deadline, killing the child on timeout.
fn run_command_with_timeout(
    bin: &Path,
    args: &[String],
    work_dir: Option<&Path>,
    timeout: Duration,
) -> Result<(bool, String, String), String> {
    let mut cmd = crate::os_util::command(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(dir) = work_dir {
        let _ = fs::create_dir_all(dir);
        cmd.current_dir(dir);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start OpenCode CLI ({}): {e}", bin.display()))?;

    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_status)) => {
                let output = child
                    .wait_with_output()
                    .map_err(|e| format!("Failed to read OpenCode output: {e}"))?;
                let stdout = String::from_utf8_lossy(&output.stdout).to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).to_string();
                return Ok((output.status.success(), stdout, stderr));
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "OpenCode timed out after {} seconds.",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(format!("Failed while waiting for OpenCode: {e}"));
            }
        }
    }
}

/// Parses `opencode models` plain-text output into clean, deduplicated model IDs.
pub fn parse_models_output(stdout: &str) -> Vec<String> {
    let mut models = Vec::new();
    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.contains(' ') {
            continue;
        }
        if line.contains('/') && !models.iter().any(|m| m == line) {
            models.push(line.to_string());
        }
    }
    models
}

/// Dynamically lists all authenticated models exposed by the user's local `opencode` CLI.
pub async fn list_models() -> Result<Vec<String>, String> {
    let bin = resolve_opencode_bin().ok_or_else(|| {
        "OpenCode CLI was not found on this machine. Install OpenCode or switch to Groq API / Local Mode."
            .to_string()
    })?;

    tokio::task::spawn_blocking(move || {
        let args = vec!["models".to_string()];
        let (ok, stdout, stderr) =
            run_command_with_timeout(&bin, &args, None, OPENCODE_LIST_TIMEOUT)?;
        if !ok {
            return Err(format!(
                "OpenCode failed to list models: {}",
                stderr.trim()
            ));
        }
        let models = parse_models_output(&stdout);
        if models.is_empty() {
            return Err(
                "OpenCode returned no authenticated models. Run `opencode auth login` first."
                    .to_string(),
            );
        }
        debug!(target: "jarvis::providers::opencode", count = models.len(), "listed opencode models");
        Ok(models)
    })
    .await
    .map_err(|e| format!("OpenCode model discovery task failed: {e}"))?
}

/// Parses NDJSON lines produced by `opencode run --format json`.
/// Returns `(assistant_text, discovered_session_id)`.
pub fn parse_opencode_ndjson(stdout: &str) -> Result<(String, Option<String>), String> {
    let mut text_parts: Vec<String> = Vec::new();
    let mut session_id: Option<String> = None;
    let mut last_error: Option<String> = None;

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if line.is_empty() || !line.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(line) else {
            continue;
        };

        if let Some(sid) = val
            .get("sessionID")
            .and_then(Value::as_str)
            .or_else(|| val.pointer("/part/sessionID").and_then(Value::as_str))
        {
            if !sid.is_empty() {
                session_id = Some(sid.to_string());
            }
        }

        let event_type = val.get("type").and_then(Value::as_str).unwrap_or("");
        if event_type == "text" {
            if let Some(t) = val.pointer("/part/text").and_then(Value::as_str) {
                if !t.is_empty() {
                    text_parts.push(t.to_string());
                }
            }
        } else if event_type == "error" {
            if let Some(msg) = val
                .pointer("/error/message")
                .and_then(Value::as_str)
                .or_else(|| val.pointer("/part/error").and_then(Value::as_str))
                .or_else(|| val.get("message").and_then(Value::as_str))
            {
                last_error = Some(msg.to_string());
            }
        }
    }

    if let Some(err) = last_error {
        return Err(format!("OpenCode error: {err}"));
    }

    let combined = text_parts.join("").trim().to_string();
    if combined.is_empty() {
        return Err("OpenCode returned an empty response.".to_string());
    }

    Ok((combined, session_id))
}

/// Runs one voice turn through the locally installed `opencode` CLI.
pub async fn run_turn(
    model: &str,
    session_id: Option<&str>,
    prompt: &str,
    work_dir: &Path,
) -> Result<(String, Option<String>), String> {
    let bin = resolve_opencode_bin().ok_or_else(|| {
        "OpenCode CLI was not found. Install OpenCode or select Groq API / Local Mode in Settings → Models."
            .to_string()
    })?;

    let mut args = vec![
        "run".to_string(),
        "--format".to_string(),
        "json".to_string(),
        "--archived".to_string(),
    ];

    let trimmed_model = model.trim();
    if !trimmed_model.is_empty() {
        args.push("-m".to_string());
        args.push(trimmed_model.to_string());
    }

    if let Some(sid) = session_id.filter(|s| !s.trim().is_empty()) {
        args.push("--session".to_string());
        args.push(sid.trim().to_string());
    }

    args.push(prompt.to_string());

    let dir = work_dir.to_path_buf();
    let model_log = trimmed_model.to_string();

    tokio::task::spawn_blocking(move || {
        info!(
            target: "jarvis::providers::opencode",
            model = %model_log,
            "running opencode turn"
        );
        let (ok, stdout, stderr) =
            run_command_with_timeout(&bin, &args, Some(&dir), OPENCODE_RUN_TIMEOUT)?;

        match parse_opencode_ndjson(&stdout) {
            Ok(parsed) => Ok(parsed),
            Err(parse_err) => {
                if !ok {
                    let err_detail = stderr.trim();
                    warn!(
                        target: "jarvis::providers::opencode",
                        stderr = err_detail,
                        "opencode run exited with error"
                    );
                    if !err_detail.is_empty() {
                        return Err(format!("OpenCode failed: {err_detail}"));
                    }
                }
                Err(parse_err)
            }
        }
    })
    .await
    .map_err(|e| format!("OpenCode turn task failed: {e}"))?
}

/// Verifies OpenCode availability and checks that the selected model exists.
pub async fn test_connection(selected_model: &str) -> Result<String, String> {
    let models = list_models().await?;
    let trimmed = selected_model.trim();
    if !trimmed.is_empty() && !models.iter().any(|m| m == trimmed) {
        return Err(format!(
            "Model '{trimmed}' is not in your authenticated OpenCode models ({} available). Pick one from the dropdown.",
            models.len()
        ));
    }

    let active_label = if trimmed.is_empty() {
        models.first().map(String::as_str).unwrap_or("default")
    } else {
        trimmed
    };

    Ok(format!(
        "OpenCode connected ({} models available; active: {active_label}).",
        models.len()
    ))
}
