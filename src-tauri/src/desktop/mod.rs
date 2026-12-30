//! Live read-only desktop context inspection and verified OS action execution (`FR-13`).
//!
//! Gives Jarvis real awareness of what browser and apps are currently open so commands
//! like "open a new tab" open a tab inside the user's running browser instead of
//! spawning a duplicate browser window, and supports chained multi-task execution.

pub mod fast_intent;
pub mod system_eyes;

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
    pub default_browser: Option<String>,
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
        let default_browser_str = self
            .default_browser
            .as_deref()
            .unwrap_or("system default");
        let browser_str = self
            .running_browser
            .as_deref()
            .unwrap_or("none running");
        let hud_str = if self.hud_visible { "visible" } else { "hidden" };
        format!(
            "OS: {}\nCurrent local time: {}\nLive hardware telemetry: {}\nRunning desktop apps right now: {}\nSystem default browser: {}\nActive running browser: {}\nFloating HUD orb: {}",
            self.os_label,
            self.local_time,
            self.system_eyes.format_compact_for_prompt(),
            apps_str,
            default_browser_str,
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
    ("konsole", "konsole"),
    ("xfce4-terminal", "xfce4-terminal"),
    ("kitty", "kitty"),
    ("alacritty", "alacritty"),
    ("wezterm-gui", "wezterm"),
    ("foot", "foot"),
    ("tilix", "tilix"),
    ("cosmic-files", "cosmic-files"),
    ("nautilus", "nautilus"),
    ("dolphin", "dolphin"),
    ("thunar", "thunar"),
    ("nemo", "nemo"),
    ("discord", "discord"),
    ("spotify", "spotify"),
    ("obsidian", "obsidian"),
    ("vlc", "vlc"),
    ("slack", "slack"),
    ("telegram", "telegram"),
    ("thunderbird", "thunderbird"),
];

const BROWSER_PRIORITY: &[&str] = &["firefox", "google-chrome", "msedge", "chromium", "brave", "vivaldi"];

/// Returns the first executable present in `$PATH` on Linux (cross-distro DE helper).
#[cfg(target_os = "linux")]
pub fn find_first_linux_bin(candidates: &[&str]) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    for name in candidates {
        for dir in std::env::split_paths(&path_var) {
            if dir.join(name).is_file() {
                return Some((*name).to_string());
            }
        }
    }
    None
}

/// Inspects running desktop apps and basic OS metadata in `< 10 ms` (zero screen capture).
pub fn inspect_desktop_context(hud_visible: bool) -> DesktopContext {
    let os_label = if cfg!(target_os = "linux") {
        let de = std::env::var("XDG_CURRENT_DESKTOP")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let sess = std::env::var("XDG_SESSION_TYPE")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        match (de, sess) {
            (Some(d), Some(s)) => format!("Linux desktop ({d} / {s})"),
            (Some(d), None) => format!("Linux desktop ({d})"),
            (None, Some(s)) => format!("Linux desktop ({s})"),
            (None, None) => "Linux desktop".to_string(),
        }
    } else if cfg!(target_os = "windows") {
        "Windows desktop".to_string()
    } else {
        "macOS desktop".to_string()
    };

    let local_time = current_local_time_string();
    let running_apps = detect_running_desktop_apps();
    let default_browser = detect_system_default_browser();
    let running_browser = detect_running_browser(&running_apps);
    let system_eyes = inspect_system_eyes();

    DesktopContext {
        os_label,
        local_time,
        running_apps,
        default_browser,
        running_browser,
        hud_visible,
        system_eyes,
    }
}

/// Detects the user's configured OS default web browser (`"firefox"`, `"google-chrome"`,
/// `"msedge"`, `"chromium"`, `"brave"`, etc.), cached once so turns never spawn `xdg-settings` repeatedly.
pub fn detect_system_default_browser() -> Option<String> {
    static CACHED: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    CACHED
        .get_or_init(|| {
            #[cfg(target_os = "linux")]
            {
                if let Some(cfg_dir) = dirs::config_dir() {
                    if let Ok(text) = fs::read_to_string(cfg_dir.join("mimeapps.list")) {
                        for line in text.lines() {
                            let trimmed = line.trim();
                            if let Some(rhs) = trimmed
                                .strip_prefix("x-scheme-handler/https=")
                                .or_else(|| trimmed.strip_prefix("x-scheme-handler/http="))
                            {
                                if let Some(norm) = normalize_browser_id(&rhs.to_ascii_lowercase())
                                {
                                    return Some(norm);
                                }
                            }
                        }
                    }
                }
                if let Ok(out) = crate::os_util::command("xdg-settings")
                    .args(["get", "default-web-browser"])
                    .output()
                {
                    if out.status.success() {
                        let raw = String::from_utf8_lossy(&out.stdout)
                            .trim()
                            .to_ascii_lowercase();
                        if let Some(norm) = normalize_browser_id(&raw) {
                            return Some(norm);
                        }
                    }
                }
                None
            }

            #[cfg(not(target_os = "linux"))]
            {
                None
            }
        })
        .clone()
}

/// Normalizes a browser name, desktop ID, or spoken alias into a canonical browser identifier.
pub fn normalize_browser_id(raw: &str) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower.contains("firefox") || lower.contains("librewolf") || lower.contains("zen") {
        Some("firefox".to_string())
    } else if lower.contains("edge") || lower.contains("msedge") {
        Some("msedge".to_string())
    } else if lower.contains("google-chrome") || lower == "chrome" || lower.contains("chrome.desktop") {
        Some("google-chrome".to_string())
    } else if lower.contains("chromium") {
        Some("chromium".to_string())
    } else if lower.contains("brave") {
        Some("brave".to_string())
    } else if lower.contains("vivaldi") {
        Some("vivaldi".to_string())
    } else {
        None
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

/// Maps friendly spoken app names to real desktop executable names across
/// ALL Linux DEs (GNOME, KDE, COSMIC, XFCE, Hyprland, X11), Windows 10/11, and macOS.
pub fn resolve_app_alias(raw: &str, ctx: &DesktopContext) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();

    #[cfg(target_os = "linux")]
    match lower.as_str() {
        "terminal" | "console" | "shell" | "bash" | "command prompt" => find_first_linux_bin(&[
            "xdg-terminal-exec",
            "cosmic-term",
            "gnome-terminal",
            "konsole",
            "xfce4-terminal",
            "kitty",
            "alacritty",
            "wezterm",
            "foot",
            "tilix",
            "xterm",
        ])
        .unwrap_or_else(|| "xterm".to_string()),
        "files" | "file manager" | "explorer" | "finder" => find_first_linux_bin(&[
            "cosmic-files",
            "nautilus",
            "dolphin",
            "thunar",
            "nemo",
            "pcmanfm",
            "xdg-open",
        ])
        .unwrap_or_else(|| "xdg-open".to_string()),
        "settings" | "system settings" => find_first_linux_bin(&[
            "cosmic-settings",
            "gnome-control-center",
            "systemsettings",
            "xfce4-settings-manager",
        ])
        .unwrap_or_else(|| "settings".to_string()),
        "calculator" | "calc" => find_first_linux_bin(&[
            "gnome-calculator",
            "kcalc",
            "galculator",
            "qalculate-gtk",
            "xcalc",
        ])
        .unwrap_or_else(|| "calculator".to_string()),
        "browser" | "web browser" => ctx
            .default_browser
            .clone()
            .or_else(|| ctx.running_browser.clone())
            .or_else(|| {
                find_first_linux_bin(&[
                    "firefox",
                    "google-chrome",
                    "chromium",
                    "microsoft-edge",
                    "brave-browser",
                ])
            })
            .unwrap_or_else(|| "xdg-open".to_string()),
        "vscode" | "vs code" | "visual studio code" => "code".to_string(),
        "chrome" | "google chrome" => find_first_linux_bin(&["google-chrome", "google-chrome-stable", "chromium"])
            .unwrap_or_else(|| "google-chrome".to_string()),
        "edge" | "microsoft edge" => "microsoft-edge".to_string(),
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
            .default_browser
            .clone()
            .or_else(|| ctx.running_browser.clone())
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
    match lower.as_str() {
        "terminal" | "console" | "shell" | "bash" => "Terminal".to_string(),
        "files" | "file manager" | "explorer" | "finder" => "Finder".to_string(),
        "browser" | "web browser" => ctx
            .running_browser
            .clone()
            .unwrap_or_else(|| "Safari".to_string()),
        "firefox" => "Firefox".to_string(),
        "chrome" | "google chrome" => "Google Chrome".to_string(),
        "edge" | "microsoft edge" => "Microsoft Edge".to_string(),
        "vscode" | "vs code" | "visual studio code" | "code" => "Visual Studio Code".to_string(),
        "calculator" | "calc" => "Calculator".to_string(),
        "settings" | "system settings" => "System Settings".to_string(),
        "camera" | "webcam" => "Photo Booth".to_string(),
        _ => trimmed.to_string(),
    }
}

/// Opens a new tab in the explicitly requested browser OR the user's **system default browser**
/// (respecting their running default browser without ever hijacking Firefox users into Edge).
pub fn open_browser_tab(
    url: Option<&str>,
    query: Option<&str>,
    preferred_browser: Option<&str>,
    ctx: &DesktopContext,
) -> Result<String, String> {
    let chosen_browser = preferred_browser
        .and_then(normalize_browser_id)
        .or_else(|| ctx.default_browser.clone())
        .or_else(|| ctx.running_browser.clone());

    let browser_label = match chosen_browser.as_deref() {
        Some("firefox") => "Firefox",
        Some("msedge") => "Microsoft Edge",
        Some("google-chrome") => "Google Chrome",
        Some("chromium") => "Chromium",
        Some("brave") => "Brave",
        _ => "default browser",
    };

    let (target_url, summary) = if let Some(u) = url.map(str::trim).filter(|s| !s.is_empty()) {
        let normalized = crate::os_util::normalize_http_url(u)?;
        let label = format!("Opened {normalized} in {browser_label}");
        (normalized, label)
    } else if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
        let encoded = url_encode_query(q);
        (
            format!("https://www.google.com/search?q={encoded}"),
            format!("Searched Google for \"{q}\" in {browser_label}"),
        )
    } else {
        let blank = if cfg!(target_os = "linux") && chosen_browser.as_deref() == Some("firefox") {
            "about:newtab".to_string()
        } else {
            "https://www.google.com".to_string()
        };
        (blank, format!("Opened a new tab in {browser_label}"))
    };

    info!(
        target: "jarvis::desktop",
        browser = ?chosen_browser,
        url = %target_url,
        "opening browser tab"
    );

    #[cfg(target_os = "linux")]
    {
        let spawn_result = match chosen_browser.as_deref() {
            Some("firefox") => crate::os_util::command("firefox")
                .args(["--new-tab", &target_url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
            Some("msedge") => crate::os_util::command("microsoft-edge")
                .args(["--new-tab", &target_url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
            Some("google-chrome") => crate::os_util::command("google-chrome")
                .args(["--new-tab", &target_url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
            Some("chromium") => crate::os_util::command("chromium")
                .args(["--new-tab", &target_url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
            Some("brave") => crate::os_util::command("brave")
                .args(["--new-tab", &target_url])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
            _ => crate::os_util::command("xdg-open")
                .arg(&target_url)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn(),
        };

        let child = spawn_result
            .map_err(|e| format!("Could not open browser tab '{target_url}': {e}"))?;
        crate::os_util::reap_child_in_background(child);
        Ok(summary)
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(ref b) = chosen_browser {
            let exe = match b.as_str() {
                "firefox" => Some("firefox.exe"),
                "google-chrome" => Some("chrome.exe"),
                "msedge" => Some("msedge.exe"),
                "brave" => Some("brave.exe"),
                _ => None,
            };
            if let Some(bin) = exe {
                if crate::os_util::spawn_app_command(bin, &[target_url.clone()]).is_ok() {
                    return Ok(summary);
                }
            }
        }
        crate::os_util::open_url_in_default_browser(&target_url)?;
        Ok(summary)
    }

    #[cfg(target_os = "macos")]
    {
        let child = Command::new("open")
            .arg(&target_url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not open browser tab '{target_url}': {e}"))?;
        crate::os_util::reap_child_in_background(child);
        Ok(summary)
    }
}

/// Launches an application cleanly in `$HOME` with friendly alias + dynamic `.desktop` discovery.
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
        "camera" | "webcam" => "microsoft.windows.camera:",
        other => other,
    };

    #[cfg(target_os = "macos")]
    {
        let status = Command::new("open")
            .args(["-a", bin])
            .args(&full_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if matches!(status, Ok(s) if s.success()) {
            return Ok(format!("Opened {bin}"));
        }
    }

    info!(target: "jarvis::desktop", bin, args = ?full_args, "opening app");
    match crate::os_util::spawn_app_command(bin, &full_args) {
        Ok(()) => Ok(format!("Opened {bin}")),
        Err(direct_err) => {
            // Dynamic XDG `.desktop` discovery fallback (works on all Linux DEs: GNOME, KDE, COSMIC, XFCE).
            if let Some((desk_bin, mut desk_args, friendly_name)) =
                crate::computer_control::find_desktop_app_for_query(command)
            {
                desk_args.extend(args.iter().cloned());
                info!(
                    target: "jarvis::desktop",
                    query = command,
                    resolved = %desk_bin,
                    friendly = %friendly_name,
                    "opening discovered desktop application"
                );
                crate::os_util::spawn_app_command(&desk_bin, &desk_args)?;
                return Ok(format!("Opened {friendly_name}"));
            }
            Err(direct_err)
        }
    }
}

/// Closes a running application truthfully across Linux (all DEs), Windows, and macOS.
pub fn close_app_smart(process_name: &str) -> Result<String, String> {
    let raw = process_name.trim();
    if raw.is_empty() {
        return Err("Process name is empty".to_string());
    }

    #[cfg(target_os = "linux")]
    {
        let lower = raw.to_ascii_lowercase();
        let candidates: Vec<&str> = match lower.as_str() {
            "firefox" | "browser" => vec!["firefox-bin", "firefox", "chrome", "msedge", "chromium", "brave"],
            "terminal" | "console" | "cosmic-term" => vec![
                "cosmic-term",
                "gnome-terminal",
                "gnome-terminal-",
                "konsole",
                "xfce4-terminal",
                "kitty",
                "alacritty",
                "wezterm-gui",
                "foot",
                "tilix",
                "xterm",
            ],
            "files" | "file manager" | "cosmic-files" => {
                vec!["cosmic-files-ap", "cosmic-files", "nautilus", "dolphin", "thunar", "nemo", "pcmanfm"]
            }
            "settings" | "cosmic-settings" => {
                vec!["cosmic-settings", "gnome-control-ce", "systemsettings", "xfce4-settings-"]
            }
            "vscode" | "vs code" | "code" => vec!["code"],
            "discord" => vec!["Discord", "discord"],
            "chrome" | "google-chrome" => vec!["chrome", "google-chrome"],
            "edge" | "msedge" | "microsoft edge" => vec!["msedge"],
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

        let status = crate::os_util::command("pactl")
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

    #[cfg(target_os = "macos")]
    {
        let act = action.trim().to_ascii_lowercase();
        let (script, label) = match act.as_str() {
            "up" | "increase" => {
                let step = percent.unwrap_or(10).clamp(1, 50);
                (
                    format!("set volume output volume ((output volume of (get volume settings)) + {step})"),
                    format!("Raised volume by {step}%"),
                )
            }
            "down" | "decrease" => {
                let step = percent.unwrap_or(10).clamp(1, 50);
                (
                    format!("set volume output volume ((output volume of (get volume settings)) - {step})"),
                    format!("Lowered volume by {step}%"),
                )
            }
            "mute" => ("set volume with output muted".to_string(), "Muted audio".to_string()),
            "unmute" => ("set volume without output muted".to_string(), "Unmuted audio".to_string()),
            "set" => {
                let val = percent.unwrap_or(50).min(100);
                (format!("set volume output volume {val}"), format!("Set volume to {val}%"))
            }
            _ => return Err(format!("Unsupported volume action '{action}'")),
        };
        let status = Command::new("osascript")
            .args(["-e", &script])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("macOS volume control failed: {e}"))?;
        if !status.success() {
            return Err("macOS osascript volume control failed".to_string());
        }
        Ok(label)
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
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

        let status = crate::os_util::command("playerctl")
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

/// Reads a local PDF (via `pdftotext`) or plain UTF-8 text/code/Markdown file (`FR-28`),
/// refusing sensitive secret files (`.env`, `.ssh`, private keys, credentials).
pub fn read_local_file(path_or_url: &str) -> Result<String, String> {
    let raw = path_or_url.trim();
    if raw.is_empty() {
        return Err("File path is empty.".to_string());
    }

    let cleaned = if let Some(rest) = raw.strip_prefix("file://") {
        let no_fragment = rest.split('#').next().unwrap_or(rest);
        let no_query = no_fragment.split('?').next().unwrap_or(no_fragment);
        crate::web_research::percent_decode(no_query)
    } else if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            home.join(rest).to_string_lossy().to_string()
        } else {
            raw.to_string()
        }
    } else {
        raw.to_string()
    };

    let lower = cleaned.to_ascii_lowercase();
    for forbidden in [
        "/.ssh/",
        "/.gnupg/",
        "/.env",
        ".env.",
        "id_rsa",
        "id_ed25519",
        "credentials",
        "/etc/shadow",
        "keyring",
    ] {
        if lower.contains(forbidden) {
            return Err("Refused to read a sensitive credential or private key file.".to_string());
        }
    }

    let path = std::path::Path::new(&cleaned);
    if !path.is_file() {
        return Err(format!("File not found: {cleaned}"));
    }

    let max_chars = 7500usize;
    if lower.ends_with(".pdf") {
        let output = crate::os_util::command("pdftotext")
            .args(["-layout", &cleaned, "-"])
            .output()
            .map_err(|e| format!("Could not extract PDF text (`pdftotext`): {e}"))?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(format!("Failed to read PDF '{cleaned}': {}", err.trim()));
        }
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if text.is_empty() {
            return Err(format!("PDF '{cleaned}' appears to have no selectable text."));
        }
        info!(target: "jarvis::desktop", path = %cleaned, chars = text.len(), "read local PDF file");
        return Ok(text.chars().take(max_chars).collect());
    }

    let raw_bytes = fs::read(path).map_err(|e| format!("Failed to read '{cleaned}': {e}"))?;
    let text = String::from_utf8(raw_bytes)
        .map_err(|_| format!("File '{cleaned}' is not readable UTF-8 text."))?;
    info!(target: "jarvis::desktop", path = %cleaned, chars = text.len(), "read local text file");
    Ok(text.chars().take(max_chars).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_local_file_blocks_sensitive_secret_paths() {
        let err = read_local_file("/home/user/.ssh/id_rsa").unwrap_err();
        assert!(err.contains("sensitive"));
        let err2 = read_local_file("/tmp/app/.env").unwrap_err();
        assert!(err2.contains("sensitive"));
    }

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
    fn resolve_app_alias_is_cross_os_without_single_de_hardcodes() {
        let ctx = DesktopContext {
            running_browser: Some("firefox".to_string()),
            ..Default::default()
        };
        #[cfg(target_os = "linux")]
        {
            let term = resolve_app_alias("terminal", &ctx);
            assert!(!term.is_empty());
            assert_eq!(resolve_app_alias("browser", &ctx), "firefox");
            assert_eq!(resolve_app_alias("vscode", &ctx), "code");
        }
        #[cfg(target_os = "windows")]
        {
            assert_eq!(resolve_app_alias("terminal", &ctx), "wt");
            assert_eq!(resolve_app_alias("files", &ctx), "explorer");
            assert_eq!(resolve_app_alias("vscode", &ctx), "code");
        }
        #[cfg(target_os = "macos")]
        {
            assert_eq!(resolve_app_alias("terminal", &ctx), "Terminal");
            assert_eq!(resolve_app_alias("files", &ctx), "Finder");
            assert_eq!(resolve_app_alias("vscode", &ctx), "Visual Studio Code");
        }
    }
}
