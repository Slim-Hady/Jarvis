//! Cross-platform OS helpers for process spawning and external URL handling.
//!
//! Security & production invariants:
//! - On Windows, helper console subprocesses are spawned with `CREATE_NO_WINDOW`
//!   (`0x08000000`) so background API/keyring/archive calls never flash a terminal.
//! - External URLs are restricted to `http://` and `https://` and opened via
//!   `ShellExecuteW` on Windows (never `cmd /c start`, where unquoted `&` or `^`
//!   inside a model- or user-supplied URL would execute shell commands).

use std::ffi::OsStr;
use std::process::{Command, Stdio};

/// Environment variables injected by Linux AppImage runtimes that poison host
/// binaries (`python3`, `firefox`, `xdg-open`, `cosmic-screenshot`, `pactl`, etc.)
/// by forcing them to load older bundled Ubuntu 22.04 shared libraries (`ADR-CC-07`).
#[cfg(any(target_os = "linux", test))]
const APPIMAGE_POISON_VARS: &[&str] = &[
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "PYTHONHOME",
    "PYTHONPATH",
    "GI_TYPELIB_PATH",
    "GTK_PATH",
    "GTK_DATA_PREFIX",
    "GTK_EXE_PREFIX",
    "GTK_IM_MODULE_FILE",
    "GTK_MODULES",
    "QT_PLUGIN_PATH",
    "GSETTINGS_SCHEMA_DIR",
    "GIO_MODULE_DIR",
    "GDK_PIXBUF_MODULE_FILE",
];

#[cfg(any(target_os = "linux", test))]
fn strip_appdir_entries(colon_list: &str, appdir: Option<&str>) -> String {
    let clean_appdir = appdir.map(|s| s.trim_end_matches('/')).filter(|s| !s.is_empty());
    colon_list
        .split(':')
        .filter(|entry| {
            let trimmed = entry.trim();
            if trimmed.is_empty() {
                return false;
            }
            if trimmed.starts_with("/tmp/.mount_") {
                return false;
            }
            if let Some(prefix) = clean_appdir {
                if trimmed == prefix || trimmed.starts_with(&format!("{prefix}/")) {
                    return false;
                }
            }
            true
        })
        .collect::<Vec<_>>()
        .join(":")
}

#[cfg(target_os = "linux")]
fn is_appimage_runtime() -> bool {
    std::env::var_os("APPIMAGE").is_some()
        || std::env::var("APPDIR")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
}

/// Creates a `Command` pre-configured for clean host execution across Windows & Linux.
pub fn command<S: AsRef<OsStr>>(program: S) -> Command {
    let mut cmd = Command::new(program);
    configure_command(&mut cmd);
    cmd
}

/// Creates an async `tokio::process::Command` pre-configured for clean host execution.
pub fn tokio_command<S: AsRef<OsStr>>(program: S) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    configure_tokio_command(&mut cmd);
    cmd
}

/// Applies platform process-creation flags:
/// - Windows: `CREATE_NO_WINDOW` (`0x0800_0000`) so background helpers never flash a console.
/// - Linux AppImage: strips bundled AppImage library/Python/GTK env vars (`ADR-CC-07`).
pub fn configure_command(cmd: &mut Command) -> &mut Command {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(target_os = "linux")]
    {
        if is_appimage_runtime() {
            for key in APPIMAGE_POISON_VARS {
                cmd.env_remove(key);
            }
            let appdir = std::env::var("APPDIR").ok();
            for list_var in ["PATH", "XDG_DATA_DIRS"] {
                if let Ok(raw) = std::env::var(list_var) {
                    let cleaned = strip_appdir_entries(&raw, appdir.as_deref());
                    if !cleaned.is_empty() {
                        cmd.env(list_var, cleaned);
                    }
                }
            }
        }
    }
    cmd
}

/// Applies the same Windows `CREATE_NO_WINDOW` and Linux AppImage env sanitization
/// to an async `tokio::process::Command` (`ADR-CC-07`).
pub fn configure_tokio_command(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(target_os = "linux")]
    {
        if is_appimage_runtime() {
            for key in APPIMAGE_POISON_VARS {
                cmd.env_remove(key);
            }
            let appdir = std::env::var("APPDIR").ok();
            for list_var in ["PATH", "XDG_DATA_DIRS"] {
                if let Ok(raw) = std::env::var(list_var) {
                    let cleaned = strip_appdir_entries(&raw, appdir.as_deref());
                    if !cleaned.is_empty() {
                        cmd.env(list_var, cleaned);
                    }
                }
            }
        }
    }
    cmd
}

/// Normalizes user/model-supplied URLs to a safe `http://` or `https://` string.
///
/// - Bare hosts like `example.com` become `https://example.com`.
/// - Local dev hosts like `localhost:11434` become `http://localhost:11434`.
/// - Any explicit non-HTTP scheme (`file:`, `javascript:`, `data:`, `vbscript:`,
///   `about:`), UNC path, leading flag (`-`), or control character is rejected.
pub fn normalize_http_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("URL is empty".to_string());
    }
    if trimmed.starts_with('-')
        || trimmed.starts_with("\\\\")
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err("URL contains disallowed characters or flags".to_string());
    }

    let lower = trimmed.to_ascii_lowercase();
    let normalized = if lower.starts_with("http://") || lower.starts_with("https://") {
        trimmed.to_string()
    } else if lower.starts_with("localhost:") || lower.starts_with("127.0.0.1:") {
        format!("http://{trimmed}")
    } else {
        // Detect any explicit scheme (`scheme:` before the first `/` or `?`).
        let head_end = trimmed
            .find(|c| c == '/' || c == '?' || c == '#')
            .unwrap_or(trimmed.len());
        let head = &trimmed[..head_end];
        if head.contains(':') {
            return Err("Only http:// and https:// URLs are supported".to_string());
        }
        format!("https://{trimmed}")
    };

    let after_scheme = normalized
        .split_once("://")
        .map(|(_, rest)| rest)
        .ok_or_else(|| "Malformed URL".to_string())?;
    let host = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("URL host is empty or invalid".to_string());
    }

    Ok(normalized)
}

/// Opens a file, URI scheme, or App Paths target via Windows ShellExecuteW.
#[cfg(target_os = "windows")]
pub fn shell_open_file_or_uri(target: &str, parameters: Option<&str>) -> Result<(), String> {
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let file_w = wide(target);
    let params_w = parameters.map(wide);
    let params_ptr = params_w
        .as_ref()
        .map(|v| PCWSTR(v.as_ptr()))
        .unwrap_or_else(PCWSTR::null);

    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(file_w.as_ptr()),
            params_ptr,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result.0 as isize) <= 32 {
        return Err(format!(
            "ShellExecuteW could not open '{target}' (code {})",
            result.0 as isize
        ));
    }
    Ok(())
}

/// Opens a validated `http(s)` URL in the system default browser without a shell.
pub fn open_url_in_default_browser(raw: &str) -> Result<(), String> {
    let normalized = normalize_http_url(raw)?;

    #[cfg(target_os = "windows")]
    {
        shell_open_file_or_uri(&normalized, None)
            .map_err(|e| format!("Could not open URL '{normalized}': {e}"))
    }

    #[cfg(not(target_os = "windows"))]
    {
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        let child = command(opener)
            .arg(&normalized)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not open URL '{normalized}': {e}"))?;
        reap_child_in_background(child);
        Ok(())
    }
}

/// Launches an application command with arguments, verifying truthful failure (`FR-13`).
pub fn spawn_app_command(bin: &str, full_args: &[String]) -> Result<(), String> {
    let trimmed = bin.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err("Application command is empty or invalid".to_string());
    }

    #[cfg(not(target_os = "windows"))]
    {
        let mut cmd = command(trimmed);
        cmd.args(full_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(home) = dirs::home_dir() {
            cmd.current_dir(home);
        }
        let child = cmd
            .spawn()
            .map_err(|e| format!("Could not open '{trimmed}': {e}"))?;
        reap_child_in_background(child);
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        // Shell URI namespaces (e.g. `ms-settings:`) go straight to ShellExecuteW.
        if trimmed.contains(':') {
            return shell_open_file_or_uri(trimmed, None)
                .map_err(|e| format!("Could not open '{trimmed}': {e}"));
        }

        let home = dirs::home_dir();
        // 1. Direct CreateProcess (GUI apps never flash a console).
        let mut direct = Command::new(trimmed);
        direct
            .args(full_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(h) = &home {
            direct.current_dir(h);
        }
        if direct.spawn().is_ok() {
            return Ok(());
        }

        // 2. Resolve `.cmd` / `.bat` / PATH shims via `where.exe` (hidden console).
        if let Some(resolved) = resolve_windows_command(trimmed) {
            let is_script = resolved
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
                .unwrap_or(false);
            if is_script {
                let mut c = command("cmd.exe");
                c.arg("/C").arg(&resolved).args(full_args);
                if let Some(h) = &home {
                    c.current_dir(h);
                }
                if c.spawn().is_ok() {
                    return Ok(());
                }
            } else {
                let mut c = Command::new(&resolved);
                c.args(full_args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                if let Some(h) = &home {
                    c.current_dir(h);
                }
                if c.spawn().is_ok() {
                    return Ok(());
                }
            }
        }

        // 3. Windows App Paths registry lookup (`chrome.exe`, `msedge.exe`, etc.).
        let exe_candidate = if trimmed.to_ascii_lowercase().ends_with(".exe") {
            trimmed.to_string()
        } else {
            format!("{trimmed}.exe")
        };
        if shell_open_file_or_uri(&exe_candidate, None).is_ok()
            || shell_open_file_or_uri(trimmed, None).is_ok()
        {
            return Ok(());
        }

        Err(format!(
            "Could not open '{trimmed}': application not found on this PC"
        ))
    }
}

/// Reaps a detached child process on a tiny background thread so launched browsers
/// and apps never linger as `<defunct>` zombie processes on Linux/macOS (`ADR-CC-06`).
pub fn reap_child_in_background(#[allow(unused_mut)] mut child: std::process::Child) {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::thread::Builder::new()
            .name("jarvis-reaper".to_string())
            .stack_size(128 * 1024)
            .spawn(move || {
                let _ = child.wait();
            });
    }
    #[cfg(target_os = "windows")]
    {
        let _ = child;
    }
}

/// Returns unused glibc heap pages back to the OS immediately on Linux (`ADR-UI-08`).
pub fn trim_process_heap() {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        unsafe {
            malloc_trim(0);
        }
    }
}

/// Registers a DLL search directory on Windows so sibling DLL dependencies resolve
/// (`ADR-VP-16`). Enables `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)`
/// once first so standard `LoadLibraryW` calls (`ort` / `libloading`) honor
/// `AddDllDirectory` directories (no-op on non-Windows platforms).
pub fn add_dll_search_dir(dir: &std::path::Path) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use std::sync::OnceLock;
        use windows::core::PCWSTR;
        use windows::Win32::System::LibraryLoader::{
            AddDllDirectory, SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        };

        static INIT_DLL_DIRS: OnceLock<()> = OnceLock::new();
        INIT_DLL_DIRS.get_or_init(|| unsafe {
            let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
        });

        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let _ = AddDllDirectory(PCWSTR(wide.as_ptr()));
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = dir;
}

/// Shows a native Windows error dialog on fatal startup errors so `windows_subsystem = "windows"`
/// releases never exit silently without telling the user why (`D-09`). No-op outside Windows.
pub fn show_windows_error_dialog(title: &str, message: &str) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::core::PCWSTR;
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

        // Never block headless CI runners with a modal GUI popup.
        if std::env::var_os("CI").is_some() || std::env::var_os("JARVIS_NO_DIALOGS").is_some() {
            return;
        }
        let to_wide = |s: &str| -> Vec<u16> {
            std::ffi::OsStr::new(s)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        };
        let caption_w = to_wide(title);
        let body_w = to_wide(message);
        unsafe {
            let _ = MessageBoxW(
                None,
                PCWSTR(body_w.as_ptr()),
                PCWSTR(caption_w.as_ptr()),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (title, message);
}

/// Resolves an executable or `.cmd` / `.bat` shim on Windows `PATH` via `where.exe`.
#[cfg(target_os = "windows")]
pub fn resolve_windows_command(bin: &str) -> Option<std::path::PathBuf> {
    if bin.contains('\\') || bin.contains('/') {
        let p = std::path::PathBuf::from(bin);
        return p.is_file().then_some(p);
    }
    let out = command("where.exe")
        .arg(bin)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let first = stdout.lines().map(str::trim).find(|l| !l.is_empty())?;
    let path = std::path::PathBuf::from(first);
    path.is_file().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_url_adds_https_for_bare_domains() {
        assert_eq!(
            normalize_http_url("youtube.com").unwrap(),
            "https://youtube.com"
        );
        assert_eq!(
            normalize_http_url("https://example.com/?a=1&b=2").unwrap(),
            "https://example.com/?a=1&b=2"
        );
        assert_eq!(
            normalize_http_url("localhost:11434/v1").unwrap(),
            "http://localhost:11434/v1"
        );
    }

    #[test]
    fn normalize_url_rejects_dangerous_schemes_and_flags() {
        for bad in [
            "file:///C:/Windows/System32/cmd.exe",
            "javascript:alert(1)",
            "data:text/html,hello",
            "mailto:evil@example.com",
            "about:config",
            "-some-flag://evil",
            "https://good.com\r\n& calc",
            "\\\\server\\share",
        ] {
            assert!(normalize_http_url(bad).is_err(), "must reject {bad}");
        }
    }

    #[test]
    fn normalize_url_rejects_shell_metachar_scheme_breakout() {
        // Bare strings with a colon in host position (except localhost/IP ports) are not schemes.
        assert!(normalize_http_url("cmd: /c calc").is_err());
        assert!(normalize_http_url("not a url").is_err());
    }

    #[test]
    fn strip_appdir_entries_removes_appimage_mount_paths_and_keeps_host_paths() {
        let raw_path = "/tmp/.mount_JarvisiCEFgg/usr/bin/:/tmp/.mount_JarvisiCEFgg/bin/:/usr/local/bin:/usr/bin:/bin";
        let cleaned = strip_appdir_entries(raw_path, Some("/tmp/.mount_JarvisiCEFgg"));
        assert_eq!(cleaned, "/usr/local/bin:/usr/bin:/bin");

        let raw_xdg = "/tmp/.mount_JarvisiCEFgg/usr/share/:/usr/share:/usr/local/share";
        let cleaned_xdg = strip_appdir_entries(raw_xdg, Some("/tmp/.mount_JarvisiCEFgg"));
        assert_eq!(cleaned_xdg, "/usr/share:/usr/local/share");
    }
}
