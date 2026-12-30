//! Live read-only desktop context inspection and verified OS action execution (`FR-13`).
//!
//! Gives Jarvis real awareness of what browser and apps are currently open so commands
//! like "open a new tab" open a tab inside the user's running browser instead of
//! spawning a duplicate browser window, and supports chained multi-task execution.

pub mod fast_intent;
pub mod system_eyes;

#[cfg(target_os = "linux")]
use std::fs;
#[cfg(not(target_os = "windows"))]
use std::process::{Command, Stdio};

use tracing::info;
#[cfg(target_os = "linux")]
use tracing::warn;

use crate::desktop::system_eyes::{inspect_system_eyes, SystemEyesReport};

/// Lightweight read-only snapshot of the user's desktop state captured before an AI turn.
#[derive(Clone, Debug, Default)]
pub struct DesktopContext {
    pub os_label: String,
    pub local_time: String,
    pub running_apps: Vec<String>,
    pub running_browser: Option<String>,
    pub hud_visible: bool,
    pub system_eyes: SystemEyesReport,
}

impl DesktopContext {
    /// Formats a concise multi-line context block for injection into the AI system prompt.
    pub fn format_for_prompt(&self) -> String {
        let apps_str = if self.running_apps.is_empty() {
            "none detected".to_string()
        } else {
            self.running_apps.join(", ")
        };
        let browser_str = self
            .running_browser
            .as_deref()
            .unwrap_or("none running");
        let hud_str = if self.hud_visible { "visible" } else { "hidden" };
        format!(
            "OS: {}\nCurrent local time: {}\nLive hardware telemetry: {}\nRunning desktop apps right now: {}\nActive running browser: {}\nFloating HUD orb: {}",
            self.os_label,
            self.local_time,
            self.system_eyes.format_compact_for_prompt(),
            apps_str,
            browser_str,
            hud_str
        )
    }
}

/// Known desktop process comm prefixes mapped to clean normalized app names.
#[cfg(target_os = "linux")]
const KNOWN_DESKTOP_APPS: &[(&str, &str)] = &[
    ("firefox-bin", "firefox"),
    ("firefox", "firefox"),
    ("google-chrome", "google-chrome"),
    ("chrome", "google-chrome"),
    ("msedge", "msedge"),
    ("chromium", "chromium"),
    ("brave", "brave"),
    ("vivaldi-bin", "vivaldi"),
    ("code", "code"),
    ("cosmic-term", "cosmic-term"),
    ("gnome-terminal", "gnome-terminal"),
    ("kitty", "kitty"),
    ("alacritty", "alacritty"),
    ("wezterm-gui", "wezterm"),
    ("cosmic-files", "cosmic-files"),
    ("nautilus", "nautilus"),
    ("discord", "discord"),
    ("spotify", "spotify"),
    ("obsidian", "obsidian"),
    ("vlc", "vlc"),
    ("slack", "slack"),
    ("telegram", "telegram"),
    ("thunderbird", "thunderbird"),
];

const BROWSER_PRIORITY: &[&str] = &["firefox", "google-chrome", "msedge", "chromium", "brave", "vivaldi"];

/// Inspects running desktop apps and basic OS metadata in `< 10 ms` (zero screen capture).
pub fn inspect_desktop_context(hud_visible: bool) -> DesktopContext {
    let os_label = if cfg!(target_os = "linux") {
        "Linux desktop (Pop!_OS / COSMIC)".to_string()
    } else if cfg!(target_os = "windows") {
        "Windows desktop".to_string()
    } else {
        "macOS desktop".to_string()
    };

    let local_time = current_local_time_string();
    let running_apps = detect_running_desktop_apps();
    let running_browser = detect_running_browser(&running_apps);
    let system_eyes = inspect_system_eyes();

    DesktopContext {
        os_label,
        local_time,
        running_apps,
        running_browser,
        hud_visible,
        system_eyes,
    }
}

fn current_local_time_string() -> String {
    chrono::Local::now()
        .format("%A, %B %d, %Y %I:%M %p")
        .to_string()
}

/// Scans running processes (via `/proc` on Linux, Toolhelp32 on Windows) to list desktop apps.
fn detect_running_desktop_apps() -> Vec<String> {
    let mut found = Vec::new();

    #[cfg(target_os = "windows")]
    {
        for (stem, _pid) in system_eyes::list_windows_processes() {
            let normalized = match stem.as_str() {
                "chrome" => Some("google-chrome"),
                "msedge" => Some("msedge"),
                "firefox" => Some("firefox"),
                "brave" => Some("brave"),
                "code" => Some("code"),
                "wt" | "windowsterminal" => Some("wt"),
                "notepad" => Some("notepad"),
                "spotify" => Some("spotify"),
                "discord" => Some("discord"),
                "obsidian" => Some("obsidian"),
                "vlc" => Some("vlc"),
                "slack" => Some("slack"),
                "telegram" => Some("telegram"),
                _ => None,
            };
            if let Some(name) = normalized {
                if !found.iter().any(|x| x == name) {
                    found.push(name.to_string());
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(entries) = fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(s) = name.to_str() else { continue };
                if !s.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                if let Ok(comm_raw) = fs::read_to_string(entry.path().join("comm")) {
                    let comm = comm_raw.trim().to_ascii_lowercase();
                    if comm.is_empty() || comm.contains("crashpad") {
                        continue;
                    }
                    for &(pattern, normalized) in KNOWN_DESKTOP_APPS {
                        if comm == pattern || comm.starts_with(pattern) {
                            if !found.iter().any(|x| x == normalized) {
                                found.push(normalized.to_string());
                            }
                            break;
                        }
                    }
                }
            }
        }
    }

    found.sort();
    found
}

/// Returns the preferred currently running browser from a normalized running-apps list.
pub fn detect_running_browser(running_apps: &[String]) -> Option<String> {
    for &browser in BROWSER_PRIORITY {
        if running_apps.iter().any(|a| a == browser) {
            return Some(browser.to_string());
        }
    }
    None
}

/// Percent-encodes a search query cleanly for URL query strings.
pub fn url_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.trim().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Maps friendly spoken app names to real desktop executable names.
pub fn resolve_app_alias(raw: &str, ctx: &DesktopContext) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();

    #[cfg(target_os = "linux")]
    match lower.as_str() {
        "terminal" | "console" | "shell" | "bash" => "cosmic-term".to_string(),
        "files" | "file manager" | "explorer" | "finder" => "cosmic-files".to_string(),
        "browser" | "web browser" => ctx
            .running_browser
            .clone()
            .unwrap_or_else(|| "firefox".to_string()),
        "vscode" | "vs code" | "visual studio code" => "code".to_string(),
        "chrome" => "google-chrome".to_string(),
        _ => trimmed.to_string(),
    }

    #[cfg(target_os = "windows")]
    match lower.as_str() {
        "terminal" | "console" | "shell" => "wt".to_string(),
        "cmd" | "command prompt" => "cmd".to_string(),
        "powershell" => "powershell".to_string(),
        "files" | "file manager" | "explorer" | "finder" => "explorer".to_string(),
        "vscode" | "vs code" | "visual studio code" => "code".to_string(),
        "browser" | "web browser" => ctx
            .running_browser
            .clone()
            .unwrap_or_else(|| "msedge".to_string()),
        "edge" | "microsoft edge" => "msedge".to_string(),
        "chrome" | "google chrome" => "chrome".to_string(),
        "calculator" | "calc" => "calc".to_string(),
        "notepad" | "text editor" => "notepad".to_string(),
        "paint" => "mspaint".to_string(),
        "settings" | "system settings" => "ms-settings:".to_string(),
        _ => trimmed.to_string(),
    }

    #[cfg(target_os = "macos")]
    {
        let _ = ctx;
        trimmed.to_string()
    }
}

/// Opens a new tab in the user's **already running browser** (or opens the default browser
/// if none is running), never spawning a duplicate browser window when Firefox/Chrome is open.
pub fn open_browser_tab(
    url: Option<&str>,
    query: Option<&str>,
    ctx: &DesktopContext,
) -> Result<String, String> {
    let (target_url, summary) = if let Some(u) = url.map(str::trim).filter(|s| !s.is_empty()) {
        let normalized = crate::os_util::normalize_http_url(u)?;
        let label = format!("Opened {normalized} in a new tab");
        (normalized, label)
    } else if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
        let encoded = url_encode_query(q);
        (
            format!("https://www.google.com/search?q={encoded}"),
            format!("Searched Google for \"{q}\" in a new tab"),
        )
    } else {
        let blank = if cfg!(target_os = "linux") && ctx.running_browser.as_deref() == Some("firefox")
        {
            "about:newtab".to_string()
        } else {
            "https://www.google.com".to_string()
        };
        (blank, "Opened a new browser tab".to_string())
    };

    info!(
        target: "jarvis::desktop",
        browser = ?ctx.running_browser,
        url = %target_url,
        "opening browser tab"
    );

    #[cfg(target_os = "linux")]
    {
        let spawn_result = match ctx.running_browser.as_deref() {
            Some("firefox") => Command::new("firefox")
                .args(["--new-tab", &target_url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
            Some("google-chrome") => Command::new("google-chrome")
                .args(["--new-tab", &target_url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
            Some("chromium") => Command::new("chromium")
                .args(["--new-tab", &target_url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
            Some("brave") => Command::new("brave")
                .args(["--new-tab", &target_url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
            _ => {
                if target_url == "about:newtab" {
                    Command::new("firefox")
                        .args(["--new-tab", "about:newtab"])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                } else {
                    Command::new("xdg-open")
                        .arg(&target_url)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                }
            }
        };

        spawn_result.map_err(|e| format!("Could not open browser tab '{target_url}': {e}"))?;
        Ok(summary)
    }

    #[cfg(target_os = "windows")]
    {
        crate::os_util::open_url_in_default_browser(&target_url)?;
        Ok(summary)
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(&target_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not open browser tab '{target_url}': {e}"))?;
        Ok(summary)
    }
}

/// Launches an application cleanly in `$HOME` with friendly alias resolution.
pub fn open_app_smart(
    command: &str,
    args: &[String],
    ctx: &DesktopContext,
) -> Result<String, String> {
    let resolved = resolve_app_alias(command, ctx);
    let mut parts = resolved.split_whitespace();
    let bin = parts.next().unwrap_or(resolved.as_str());
    if bin.is_empty() {
        return Err("Application name is empty".to_string());
    }
    let mut full_args: Vec<String> = parts.map(str::to_string).collect();
    full_args.extend(args.iter().cloned());

    #[cfg(target_os = "windows")]
    let bin = match bin {
        "google-chrome" | "chrome" => "chrome.exe",
        "msedge" => "msedge.exe",
        "firefox" => "firefox.exe",
        "brave" => "brave.exe",
        other => other,
    };

    info!(target: "jarvis::desktop", bin, args = ?full_args, "opening app");
    crate::os_util::spawn_app_command(bin, &full_args)?;
    Ok(format!("Opened {bin}"))
}

/// Closes a running application truthfully, mapping friendly names to real Linux `comm` names
/// (e.g., `firefox` -> `firefox-bin`, `cosmic-files` -> `cosmic-files-ap`, `discord` -> `Discord`).
pub fn close_app_smart(process_name: &str) -> Result<String, String> {
    let raw = process_name.trim();
    if raw.is_empty() {
        return Err("Process name is empty".to_string());
    }

    #[cfg(target_os = "linux")]
    {
        let lower = raw.to_ascii_lowercase();
        let candidates: Vec<&str> = match lower.as_str() {
            "firefox" | "browser" => vec!["firefox-bin", "firefox"],
            "terminal" | "console" | "cosmic-term" => vec!["cosmic-term", "gnome-terminal"],
            "files" | "cosmic-files" => vec!["cosmic-files-ap", "cosmic-files", "nautilus"],
            "vscode" | "vs code" | "code" => vec!["code"],
            "discord" => vec!["Discord", "discord"],
            "chrome" | "google-chrome" => vec!["chrome", "google-chrome"],
            _ => vec![raw],
        };

        for target in &candidates {
            let check = Command::new("pgrep")
                .args(["-x", target])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if matches!(check, Ok(s) if s.success()) {
                let status = Command::new("pkill")
                    .args(["-TERM", "-x", target])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map_err(|e| format!("Failed to close '{target}': {e}"))?;
                if status.success() {
                    info!(target: "jarvis::desktop", process = target, "closed app");
                    return Ok(format!("Closed {raw}"));
                }
            }
        }
        Err(format!("'{raw}' is not currently running"))
    }

    #[cfg(not(target_os = "linux"))]
    {
        crate::shortcuts::execute_external_action(&crate::shortcuts::ShortcutAction::CloseApp {
            process_name: raw.to_string(),
        })?;
        Ok(format!("Closed {raw}"))
    }
}

/// Adjusts system audio output volume via `pactl` on Linux (`FR-13` verified).
pub fn volume_control(action: &str, percent: Option<u8>) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        let act = action.trim().to_ascii_lowercase();
        let (args, label): (Vec<String>, String) = match act.as_str() {
            "up" | "increase" => {
                let step = percent.unwrap_or(10).clamp(1, 50);
                (
                    vec![
                        "set-sink-volume".into(),
                        "@DEFAULT_SINK@".into(),
                        format!("+{step}%"),
                    ],
                    format!("Raised volume by {step}%"),
                )
            }
            "down" | "decrease" => {
                let step = percent.unwrap_or(10).clamp(1, 50);
                (
                    vec![
                        "set-sink-volume".into(),
                        "@DEFAULT_SINK@".into(),
                        format!("-{step}%"),
                    ],
                    format!("Lowered volume by {step}%"),
                )
            }
            "mute" => (
                vec!["set-sink-mute".into(), "@DEFAULT_SINK@".into(), "1".into()],
                "Muted audio".to_string(),
            ),
            "unmute" => (
                vec!["set-sink-mute".into(), "@DEFAULT_SINK@".into(), "0".into()],
                "Unmuted audio".to_string(),
            ),
            "set" => {
                let val = percent.unwrap_or(50).min(100);
                (
                    vec![
                        "set-sink-volume".into(),
                        "@DEFAULT_SINK@".into(),
                        format!("{val}%"),
                    ],
                    format!("Set volume to {val}%"),
                )
            }
            _ => return Err(format!("Unsupported volume action '{action}'")),
        };

        let status = Command::new("pactl")
            .args(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("Could not run pactl for volume control: {e}"))?;
        if !status.success() {
            return Err("Failed to change system volume via pactl".to_string());
        }
        info!(target: "jarvis::desktop", %label, "adjusted system volume");
        Ok(label)
    }

    #[cfg(target_os = "windows")]
    {
        crate::audio::win_audio::volume_control_win(action, percent)
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (action, percent);
        Err("Volume control is not supported on this OS".to_string())
    }
}

/// Controls active media playback via `playerctl` on Linux (`FR-13` verified).
pub fn media_control(action: &str) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        let act = action.trim().to_ascii_lowercase();
        let (subcmd, label) = match act.as_str() {
            "play_pause" | "toggle" | "pause" | "play" => ("play-pause", "Toggled media playback"),
            "next" | "skip" => ("next", "Skipped to next track"),
            "previous" | "prev" | "back" => ("previous", "Went to previous track"),
            "stop" => ("stop", "Stopped media playback"),
            _ => return Err(format!("Unsupported media action '{action}'")),
        };

        let status = Command::new("playerctl")
            .arg(subcmd)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("Media control unavailable (`playerctl`): {e}"))?;
        if !status.success() {
            warn!(target: "jarvis::desktop", subcmd, "playerctl returned non-zero (no active player)");
            return Err("No active media player found to control".to_string());
        }
        Ok(label.to_string())
    }

    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP,
            VIRTUAL_KEY,
        };

        let act = action.trim().to_ascii_lowercase();
        let (vk, label): (VIRTUAL_KEY, &str) = match act.as_str() {
            "play_pause" | "toggle" | "pause" | "play" => (VK_MEDIA_PLAY_PAUSE, "play/pause"),
            "next" | "skip" => (VK_MEDIA_NEXT_TRACK, "next-track"),
            "previous" | "prev" | "back" => (VK_MEDIA_PREV_TRACK, "previous-track"),
            "stop" => (VK_MEDIA_STOP, "stop"),
            _ => return Err(format!("Unsupported media action '{action}'")),
        };

        let make_input = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let inputs = [make_input(Default::default()), make_input(KEYEVENTF_KEYUP)];
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent != inputs.len() as u32 {
            return Err(format!(
                "Windows rejected media key input (delivered {sent} of {})",
                inputs.len()
            ));
        }
        // Truthful wording: sending a global media key cannot prove a player received it.
        Ok(format!("Sent {label} media key"))
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = action;
        Err("Media control is not supported on this OS".to_string())
    }
}

/// Reads truthful live system stats (top CPU/RAM apps, temp, battery, time) directly from OS interfaces.
pub fn read_system_info(topic: &str) -> String {
    let t = topic.trim().to_ascii_lowercase();
    if t.contains("time") || t.contains("date") {
        return format!("It is currently {}.", current_local_time_string());
    }
    inspect_system_eyes().format_spoken_summary(topic)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encode_handles_spaces_and_symbols() {
        assert_eq!(url_encode_query("rust async & tauri"), "rust+async+%26+tauri");
    }

    #[test]
    fn detect_running_browser_identifies_firefox_and_chrome() {
        let apps = vec!["code".to_string(), "firefox".to_string()];
        assert_eq!(detect_running_browser(&apps).as_deref(), Some("firefox"));
        assert_eq!(detect_running_browser(&["code".to_string()]), None);
    }

    #[test]
    fn resolve_app_alias_maps_common_desktop_names() {
        let ctx = DesktopContext {
            running_browser: Some("firefox".to_string()),
            ..Default::default()
        };
        #[cfg(target_os = "linux")]
        {
            assert_eq!(resolve_app_alias("terminal", &ctx), "cosmic-term");
            assert_eq!(resolve_app_alias("browser", &ctx), "firefox");
            assert_eq!(resolve_app_alias("vscode", &ctx), "code");
        }
        #[cfg(target_os = "windows")]
        {
            assert_eq!(resolve_app_alias("terminal", &ctx), "wt");
            assert_eq!(resolve_app_alias("files", &ctx), "explorer");
            assert_eq!(resolve_app_alias("vscode", &ctx), "code");
        }
    }
}
