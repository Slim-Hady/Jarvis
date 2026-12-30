//! Cross-platform Computer Control, Hybrid Screen Vision, Dynamic App Discovery,
//! File System, Shell Runner, and Coding Agent Delegation (`ADR-CC-01`–`ADR-CC-04`).
//!
//! Security invariants:
//! - Strictly blocks reading or writing sensitive credential paths (`.env`, `.ssh`, keys).
//! - All actions return truthful verified outcomes (`FR-13`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, Rgb, RgbImage};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

/// Live OS computer-control readiness surfaced in Settings → Desktop & Power.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ComputerControlStatus {
    pub screen_vision_ready: bool,
    pub os_input_ready: bool,
    pub screen_width: u32,
    pub screen_height: u32,
    pub detail: String,
}

/// Captured screen frame ready for multimodal vision inference.
#[derive(Clone, Debug)]
pub struct ScreenCapture {
    pub data_url: String,
    pub screen_width: u32,
    pub screen_height: u32,
    pub image_width: u32,
    pub image_height: u32,
    pub summary: String,
}

/// Result of a bounded shell command execution.
#[derive(Clone, Debug)]
pub struct ShellRunResult {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

/// Single physical/logical monitor rectangle in desktop screenshot space (`ADR-CC-04`).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub log_w: u32,
    pub log_h: u32,
    pub phys_w: u32,
    pub phys_h: u32,
}

/// Logical display bounding box + per-monitor fractional-scale layout for pixel-exact clicks.
#[derive(Clone, Debug)]
pub struct DisplayLayout {
    pub primary_x: i32,
    pub primary_y: i32,
    pub primary_w: u32,
    pub primary_h: u32,
    pub total_w: u32,
    pub total_h: u32,
    pub monitors: Vec<MonitorRect>,
}

impl Default for DisplayLayout {
    fn default() -> Self {
        Self {
            primary_x: 0,
            primary_y: 0,
            primary_w: 1920,
            primary_h: 1080,
            total_w: 1920,
            total_h: 1080,
            monitors: Vec::new(),
        }
    }
}

/// Pure coordinate math mapping a logical desktop point `(gx, gy)` inside a fractional-scaled
/// monitor `m` onto the exact Wayland portal stream buffer `(stream_w, stream_h)`.
pub fn scale_logical_to_stream(
    gx: f64,
    gy: f64,
    mon: MonitorRect,
    stream_w: u32,
    stream_h: u32,
) -> (f64, f64) {
    let rel_x = (gx - mon.x as f64) / (mon.log_w.max(1) as f64);
    let rel_y = (gy - mon.y as f64) / (mon.log_h.max(1) as f64);
    let lx = (rel_x * stream_w as f64).clamp(0.0, (stream_w.saturating_sub(1)) as f64);
    let ly = (rel_y * stream_h as f64).clamp(0.0, (stream_h.saturating_sub(1)) as f64);
    (lx, ly)
}

/// Checks OS screen vision & `/dev/uinput` / Win32 input readiness without spawning heavy work.
pub fn inspect_computer_control_status() -> ComputerControlStatus {
    let layout = detect_display_layout();

    #[cfg(target_os = "linux")]
    {
        let vision_tool = find_first_binary(&[
            "cosmic-screenshot",
            "spectacle",
            "grim",
            "gnome-screenshot",
            "scrot",
            "import",
        ]);
        let screen_vision_ready = vision_tool.is_some();
        let uinput_ready = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/uinput")
            .is_ok();
        let wayland = is_wayland_session();
        let os_input_ready = uinput_ready || wayland;
        let detail = format!(
            "Vision: {} · OS Input: {} · Display {}×{}",
            vision_tool.as_deref().unwrap_or("none"),
            if wayland {
                "Wayland Portal + /dev/uinput"
            } else if uinput_ready {
                "/dev/uinput ready"
            } else {
                "/dev/uinput no write permission"
            },
            layout.total_w,
            layout.total_h
        );
        ComputerControlStatus {
            screen_vision_ready,
            os_input_ready,
            screen_width: layout.total_w,
            screen_height: layout.total_h,
            detail,
        }
    }

    #[cfg(target_os = "windows")]
    {
        ComputerControlStatus {
            screen_vision_ready: true,
            os_input_ready: true,
            screen_width: layout.total_w,
            screen_height: layout.total_h,
            detail: format!(
                "Vision: Windows VirtualScreen · OS Input: Win32 SendInput · Display {}×{}",
                layout.total_w, layout.total_h
            ),
        }
    }

    #[cfg(target_os = "macos")]
    {
        ComputerControlStatus {
            screen_vision_ready: true,
            os_input_ready: true,
            screen_width: layout.total_w,
            screen_height: layout.total_h,
            detail: format!(
                "Vision: macOS screencapture · OS Input: macOS Accessibility · Display {}×{}",
                layout.total_w, layout.total_h
            ),
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        ComputerControlStatus {
            screen_vision_ready: false,
            os_input_ready: false,
            screen_width: layout.total_w,
            screen_height: layout.total_h,
            detail: "OS vision/input not configured for this OS".to_string(),
        }
    }
}

#[cfg(target_os = "linux")]
fn find_first_binary(names: &[&str]) -> Option<String> {
    let path_var = std::env::var_os("PATH")?;
    for name in names {
        for dir in std::env::split_paths(&path_var) {
            if dir.join(name).is_file() {
                return Some((*name).to_string());
            }
        }
    }
    None
}

/// Detects primary and total multi-monitor logical dimensions across Linux, Windows, and macOS (`ADR-CC-04`).
/// Cached for 30 seconds so screen vision never spawns `cosmic-randr`/`xrandr` on every frame (`ADR-CC-06`).
pub fn detect_display_layout() -> DisplayLayout {
    static LAYOUT_CACHE: OnceLock<Mutex<Option<(Instant, DisplayLayout)>>> = OnceLock::new();
    let cache = LAYOUT_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((at, ref cached)) = *guard {
            if at.elapsed() < Duration::from_secs(30) {
                return cached.clone();
            }
        }
    }

    let fresh = detect_display_layout_uncached();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), fresh.clone()));
    }
    fresh
}

fn detect_display_layout_uncached() -> DisplayLayout {
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = crate::os_util::command("cosmic-randr")
            .arg("list")
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(layout) = parse_cosmic_randr(&text) {
                    return layout;
                }
            }
        }
        if let Ok(out) = crate::os_util::command("wlr-randr").output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(layout) = parse_cosmic_randr(&text) {
                    return layout;
                }
            }
        }
        if let Ok(out) = crate::os_util::command("xrandr")
            .arg("--current")
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                if let Some(layout) = parse_xrandr(&text) {
                    return layout;
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
            SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
        };
        let pw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(320) as u32;
        let ph = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(240) as u32;
        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(pw as i32) as u32;
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(ph as i32) as u32;
        return DisplayLayout {
            primary_x: vx,
            primary_y: vy,
            primary_w: pw,
            primary_h: ph,
            total_w: vw,
            total_h: vh,
            monitors: Vec::new(),
        };
    }

    #[cfg(not(target_os = "windows"))]
    DisplayLayout::default()
}

#[cfg(target_os = "linux")]
fn strip_ansi_codes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(ch);
    }
    out
}

#[cfg(target_os = "linux")]
fn parse_cosmic_randr(raw: &str) -> Option<DisplayLayout> {
    let clean = strip_ansi_codes(raw);
    #[derive(Default)]
    struct OutInfo {
        enabled: bool,
        primary: bool,
        pos_x: i32,
        pos_y: i32,
        scale_pct: f64,
        phys_w: u32,
        phys_h: u32,
    }

    let mut outputs: Vec<OutInfo> = Vec::new();
    let mut current: Option<OutInfo> = None;

    for line in clean.lines() {
        let trimmed = line.trim();
        if !line.starts_with(' ') && !line.starts_with('\t') && !trimmed.is_empty() {
            if let Some(prev) = current.take() {
                if prev.enabled && prev.phys_w > 0 && prev.phys_h > 0 {
                    outputs.push(prev);
                }
            }
            let enabled = trimmed.contains("(enabled)");
            current = Some(OutInfo {
                enabled,
                scale_pct: 100.0,
                ..Default::default()
            });
            continue;
        }
        let Some(ref mut cur) = current else {
            continue;
        };
        if let Some(rest) = trimmed.strip_prefix("Position:") {
            let parts: Vec<&str> = rest.trim().split(',').collect();
            if parts.len() == 2 {
                cur.pos_x = parts[0].trim().parse().unwrap_or(0);
                cur.pos_y = parts[1].trim().parse().unwrap_or(0);
            }
        } else if let Some(rest) = trimmed.strip_prefix("Scale:") {
            let pct_str = rest.trim().trim_end_matches('%');
            if let Ok(v) = pct_str.parse::<f64>() {
                if v > 10.0 {
                    cur.scale_pct = v;
                }
            }
        } else if trimmed.starts_with("Xwayland primary:") && trimmed.contains("true") {
            cur.primary = true;
        } else if trimmed.contains("(current)") && trimmed.contains('x') {
            if let Some(res_token) = trimmed.split_whitespace().next() {
                if let Some((ws, hs)) = res_token.split_once('x') {
                    if let (Ok(w), Ok(h)) = (ws.parse::<u32>(), hs.parse::<u32>()) {
                        cur.phys_w = w;
                        cur.phys_h = h;
                    }
                }
            }
        }
    }
    if let Some(prev) = current {
        if prev.enabled && prev.phys_w > 0 && prev.phys_h > 0 {
            outputs.push(prev);
        }
    }
    if outputs.is_empty() {
        return None;
    }

    let mut max_x = 0i32;
    let mut max_y = 0i32;
    let mut primary_idx = 0usize;
    let mut monitors = Vec::with_capacity(outputs.len());

    for (idx, o) in outputs.iter().enumerate() {
        let log_w = ((o.phys_w as f64) * 100.0 / o.scale_pct).round().max(1.0) as u32;
        let log_h = ((o.phys_h as f64) * 100.0 / o.scale_pct).round().max(1.0) as u32;
        max_x = max_x.max(o.pos_x + log_w as i32);
        max_y = max_y.max(o.pos_y + log_h as i32);
        if o.primary {
            primary_idx = idx;
        }
        monitors.push(MonitorRect {
            x: o.pos_x,
            y: o.pos_y,
            log_w,
            log_h,
            phys_w: o.phys_w,
            phys_h: o.phys_h,
        });
    }

    let p = &outputs[primary_idx];
    let pw = ((p.phys_w as f64) * 100.0 / p.scale_pct).round().max(320.0) as u32;
    let ph = ((p.phys_h as f64) * 100.0 / p.scale_pct).round().max(240.0) as u32;

    Some(DisplayLayout {
        primary_x: p.pos_x,
        primary_y: p.pos_y,
        primary_w: pw,
        primary_h: ph,
        total_w: (max_x as u32).max(pw),
        total_h: (max_y as u32).max(ph),
        monitors,
    })
}

#[cfg(target_os = "linux")]
fn parse_xrandr(raw: &str) -> Option<DisplayLayout> {
    for line in raw.lines() {
        if line.contains(" connected") && line.contains("primary") {
            for tok in line.split_whitespace() {
                if let Some((wh, _rest)) = tok.split_once('+') {
                    if let Some((ws, hs)) = wh.split_once('x') {
                        if let (Ok(w), Ok(h)) = (ws.parse::<u32>(), hs.parse::<u32>()) {
                            return Some(DisplayLayout {
                                primary_x: 0,
                                primary_y: 0,
                                primary_w: w,
                                primary_h: h,
                                total_w: w,
                                total_h: h,
                                monitors: vec![MonitorRect {
                                    x: 0,
                                    y: 0,
                                    log_w: w,
                                    log_h: h,
                                    phys_w: w,
                                    phys_h: h,
                                }],
                            });
                        }
                    }
                }
            }
        }
    }
    None
}

// ============================================================================
// 1. Dynamic XDG `.desktop` App Discovery (`ADR-CC-02`)
// ============================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopAppEntry {
    pub name: String,
    pub generic_name: String,
    pub keywords: String,
    pub exec_bin: String,
    pub exec_args: Vec<String>,
}

/// Parses one `.desktop` file into a clean launchable command, stripping `%u/%f/%U/%F` codes.
pub fn parse_desktop_entry(contents: &str) -> Option<DesktopAppEntry> {
    let mut in_main = false;
    let mut name = String::new();
    let mut generic_name = String::new();
    let mut keywords = String::new();
    let mut exec_raw = String::new();
    let mut no_display = false;
    let mut hidden = false;
    let mut entry_type = String::new();

    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            in_main = trimmed == "[Desktop Entry]";
            continue;
        }
        if !in_main || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "Name" => name = val.to_string(),
            "GenericName" => generic_name = val.to_string(),
            "Keywords" => keywords = val.to_string(),
            "Exec" => exec_raw = val.to_string(),
            "Type" => entry_type = val.to_string(),
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }

    if no_display || hidden || entry_type != "Application" || name.is_empty() || exec_raw.is_empty()
    {
        return None;
    }

    let tokens = split_desktop_exec(&exec_raw);
    let mut clean: Vec<String> = tokens
        .into_iter()
        .filter(|t| !matches!(t.as_str(), "%u" | "%U" | "%f" | "%F" | "%i" | "%c" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m"))
        .collect();
    if clean.is_empty() {
        return None;
    }
    let exec_bin = clean.remove(0);
    Some(DesktopAppEntry {
        name,
        generic_name,
        keywords,
        exec_bin,
        exec_args: clean,
    })
}

fn split_desktop_exec(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut quote_char = '"';
    for ch in raw.chars() {
        if in_quotes {
            if ch == quote_char {
                in_quotes = false;
            } else {
                cur.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            in_quotes = true;
            quote_char = ch;
        } else if ch.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Resolves a friendly app name (e.g. `"camera"`, `"calculator"`, `"settings"`) by scanning
/// installed XDG `.desktop` entries on Linux.
#[cfg(target_os = "linux")]
pub fn find_desktop_app_for_query(query: &str) -> Option<(String, Vec<String>, String)> {
    let q = query
        .trim()
        .to_ascii_lowercase()
        .trim_end_matches(" app")
        .trim()
        .to_string();
    if q.is_empty() {
        return None;
    }

    let mut dirs_to_scan = vec![
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
        PathBuf::from("/var/lib/flatpak/exports/share/applications"),
    ];
    if let Some(home) = dirs::home_dir() {
        dirs_to_scan.push(home.join(".local/share/applications"));
        dirs_to_scan.push(home.join(".local/share/flatpak/exports/share/applications"));
    }

    let mut best: Option<(i32, DesktopAppEntry)> = None;

    for dir in dirs_to_scan {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) != Some("desktop") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&p) else {
                continue;
            };
            let Some(app) = parse_desktop_entry(&text) else {
                continue;
            };
            let name_l = app.name.to_ascii_lowercase();
            let gen_l = app.generic_name.to_ascii_lowercase();
            let kw_l = app.keywords.to_ascii_lowercase();
            let bin_l = Path::new(&app.exec_bin)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&app.exec_bin)
                .to_ascii_lowercase();

            let score = if name_l == q || bin_l == q {
                100
            } else if gen_l == q {
                90
            } else if name_l.starts_with(&q) || name_l.contains(&q) {
                75
            } else if gen_l.contains(&q) {
                60
            } else if kw_l.split(';').any(|k| k.trim() == q) {
                55
            } else if kw_l.contains(&q) {
                40
            } else {
                0
            };

            if score > 0 {
                if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                    best = Some((score, app));
                }
            }
        }
    }

    best.map(|(_, app)| (app.exec_bin, app.exec_args, app.name))
}

#[cfg(not(target_os = "linux"))]
pub fn find_desktop_app_for_query(_query: &str) -> Option<(String, Vec<String>, String)> {
    None
}

// ============================================================================
// 2. Hybrid Screen Vision (`capture_screen`)
// ============================================================================

/// Captures the user's current screen silently with a crisp `0..1000` coordinate ruler grid,
/// downscales to `≤ 1920px` JPEG, and returns a base64 `data:image/jpeg;base64,...` URL.
pub async fn capture_desktop_screen() -> Result<ScreenCapture, String> {
    capture_desktop_screen_with_overlay(1920, 78, true, None).await
}

/// Captures a post-action verification screenshot with the `0..1000` coordinate grid AND
/// an optional bright red click crosshair at `(x_norm, y_norm)` so the model visually sees
/// the exact pixel it clicked and what opened as a result (`ADR-CC-04`).
pub async fn capture_verification_screen(
    clicked: Option<(i32, i32)>,
) -> Result<ScreenCapture, String> {
    capture_desktop_screen_with_overlay(1920, 78, true, clicked).await
}

/// Captures BOTH a post-click gridded/crosshaired verification screenshot AND its 160×60
/// grayscale luma thumbnail from a **single** pure-Rust decode (`ADR-CC-06`).
pub async fn capture_verification_screen_with_thumb(
    clicked: Option<(i32, i32)>,
) -> Result<(ScreenCapture, Option<Vec<u8>>), String> {
    let layout = detect_display_layout();
    tokio::task::spawn_blocking(move || {
        let tmp_dir = make_temp_capture_dir("jarvis_verify")?;
        let res = capture_raw_screenshot_file(&tmp_dir).and_then(|raw_path| {
            encode_downscaled_jpeg_with_thumb(&raw_path, layout, 1920, 78, true, clicked)
        });
        let _ = fs::remove_dir_all(&tmp_dir);
        res
    })
    .await
    .map_err(|e| format!("Verification screen capture task failed: {e}"))?
}

/// Captures a compact ambient JPEG frame (`≤ 960px`, quality `60`, no grid overhead) AND
/// its 160×60 luma thumbnail from a single pure-Rust decode for low-CPU adaptive Screen Eyes (`ADR-LV-08`).
pub async fn capture_live_screen_jpeg_with_thumb() -> Result<(Vec<u8>, Option<Vec<u8>>, u32, u32), String>
{
    let layout = detect_display_layout();
    tokio::task::spawn_blocking(move || {
        let tmp_dir = make_temp_capture_dir("jarvis_live_vision")?;
        let res = capture_raw_screenshot_file(&tmp_dir).and_then(|raw_path| {
            encode_downscaled_jpeg_bytes_with_thumb(&raw_path, layout, 960, 60, false, None)
        });
        let _ = fs::remove_dir_all(&tmp_dir);
        res.map(|(bytes, thumb, _mime, w, h)| (bytes, thumb, w, h))
    })
    .await
    .map_err(|e| format!("Live screen capture task failed: {e}"))?
}

fn make_temp_capture_dir(prefix: &str) -> Result<PathBuf, String> {
    let tmp_dir = std::env::temp_dir().join(format!(
        "{prefix}_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("Create temp capture dir failed: {e}"))?;
    Ok(tmp_dir)
}

/// Captures the desktop screen with configurable max width, quality, grid overlay, and click crosshair.
pub async fn capture_desktop_screen_with_overlay(
    max_width: u32,
    quality: u8,
    draw_grid: bool,
    crosshair: Option<(i32, i32)>,
) -> Result<ScreenCapture, String> {
    let layout = detect_display_layout();
    tokio::task::spawn_blocking(move || {
        capture_desktop_screen_blocking(layout, max_width, quality, draw_grid, crosshair)
    })
    .await
    .map_err(|e| format!("Screen capture task failed: {e}"))?
}

fn capture_desktop_screen_blocking(
    layout: DisplayLayout,
    max_width: u32,
    quality: u8,
    draw_grid: bool,
    crosshair: Option<(i32, i32)>,
) -> Result<ScreenCapture, String> {
    let tmp_dir = make_temp_capture_dir("jarvis_vision")?;

    let result = capture_raw_screenshot_file(&tmp_dir).and_then(|raw_path| {
        encode_downscaled_jpeg_with_thumb(&raw_path, layout, max_width, quality, draw_grid, crosshair)
            .map(|(cap, _thumb)| cap)
    });

    let _ = fs::remove_dir_all(&tmp_dir);
    result
}

/// Captures a tiny 160×60 grayscale luma thumbnail in pure Rust (zero Python spawn)
/// for ultra-fast before/after pixel-diff verification around OS clicks (`ADR-CC-06`).
pub async fn capture_screen_luma_thumb() -> Option<Vec<u8>> {
    tokio::task::spawn_blocking(|| {
        let tmp_dir = make_temp_capture_dir("jarvis_thumb").ok()?;
        let thumb = capture_raw_screenshot_file(&tmp_dir)
            .ok()
            .and_then(|raw| image::open(&raw).ok())
            .map(|img| extract_luma_thumb(&img));
        let _ = fs::remove_dir_all(&tmp_dir);
        thumb
    })
    .await
    .ok()
    .flatten()
}

fn extract_luma_thumb(img: &DynamicImage) -> Vec<u8> {
    img.resize_exact(160, 60, FilterType::Nearest)
        .to_luma8()
        .into_raw()
}

/// Computes the percentage (`0.0..=100.0`) of thumbnail pixels that changed meaningfully
/// (`|a - b| > 10`) between two consecutive screenshots.
pub fn compute_frame_diff_pct(before: &[u8], after: &[u8]) -> f32 {
    if before.is_empty() || before.len() != after.len() {
        return 100.0;
    }
    let changed = before
        .iter()
        .zip(after.iter())
        .filter(|&(a, b)| a.abs_diff(*b) > 10)
        .count();
    (changed as f32 * 100.0) / (before.len() as f32)
}

fn capture_raw_screenshot_file(tmp_dir: &Path) -> Result<PathBuf, String> {
    #[cfg(target_os = "linux")]
    {
        if find_first_binary(&["cosmic-screenshot"]).is_some() {
            let status = crate::os_util::command("cosmic-screenshot")
                .args([
                    "--interactive=false",
                    "--modal=false",
                    "--notify=false",
                    "-s",
                    &tmp_dir.to_string_lossy(),
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if matches!(status, Ok(s) if s.success()) {
                if let Some(found) = find_newest_image_in(tmp_dir) {
                    return Ok(found);
                }
            }
        }

        let target_png = tmp_dir.join("screen.png");
        let target_s = target_png.to_string_lossy().to_string();
        let fallbacks: &[(&str, Vec<String>)] = &[
            // KDE Plasma (Wayland & X11)
            ("spectacle", vec!["-b".into(), "-n".into(), "-o".into(), target_s.clone()]),
            // Hyprland / Sway / wlroots Wayland
            ("grim", vec![target_s.clone()]),
            // GNOME
            ("gnome-screenshot", vec!["-f".into(), target_s.clone()]),
            // X11 generic
            ("scrot", vec![target_s.clone()]),
            ("import", vec!["-window".into(), "root".into(), target_s.clone()]),
        ];

        for (bin, args) in fallbacks {
            if find_first_binary(&[bin]).is_none() {
                continue;
            }
            let status = crate::os_util::command(bin)
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if matches!(status, Ok(s) if s.success()) && target_png.is_file() {
                return Ok(target_png);
            }
        }

        Err("No working Linux screenshot tool succeeded (tried cosmic-screenshot, spectacle, grim, gnome-screenshot, scrot, import).".to_string())
    }

    #[cfg(target_os = "windows")]
    {
        // Native Win32 GDI `BitBlt` + `GetDIBits` screen capture (`ADR-CC-08`):
        // `< 15 ms`, zero hidden PowerShell subprocesses, zero AV PowerShell false positives,
        // and captures the exact multi-monitor VirtualScreen matching `detect_display_layout()`.
        use std::ffi::c_void;
        use windows::Win32::Graphics::Gdi::{
            BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
            GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
            DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        };

        struct GdiCleanup {
            screen_dc: HDC,
            mem_dc: HDC,
            hbmp: HBITMAP,
            old_obj: HGDIOBJ,
        }
        impl Drop for GdiCleanup {
            fn drop(&mut self) {
                unsafe {
                    if !self.mem_dc.0.is_null() {
                        if !self.old_obj.0.is_null() {
                            let _ = SelectObject(self.mem_dc, self.old_obj);
                        }
                        let _ = DeleteDC(self.mem_dc);
                    }
                    if !self.hbmp.0.is_null() {
                        let _ = DeleteObject(HGDIOBJ(self.hbmp.0));
                    }
                    if !self.screen_dc.0.is_null() {
                        let _ = ReleaseDC(None, self.screen_dc);
                    }
                }
            }
        }

        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
        if width <= 0 || height <= 0 {
            return Err("Windows VirtualScreen reported zero dimensions.".to_string());
        }

        let screen_dc = unsafe { GetDC(None) };
        if screen_dc.0.is_null() {
            return Err("Win32 GetDC(None) failed to acquire desktop device context.".to_string());
        }
        let mut guard = GdiCleanup {
            screen_dc,
            mem_dc: HDC(std::ptr::null_mut()),
            hbmp: HBITMAP(std::ptr::null_mut()),
            old_obj: HGDIOBJ(std::ptr::null_mut()),
        };

        let mem_dc = unsafe { CreateCompatibleDC(Some(screen_dc)) };
        if mem_dc.0.is_null() {
            return Err("Win32 CreateCompatibleDC failed.".to_string());
        }
        guard.mem_dc = mem_dc;

        let hbmp = unsafe { CreateCompatibleBitmap(screen_dc, width, height) };
        if hbmp.0.is_null() {
            return Err("Win32 CreateCompatibleBitmap failed.".to_string());
        }
        guard.hbmp = hbmp;

        guard.old_obj = unsafe { SelectObject(mem_dc, HGDIOBJ(hbmp.0)) };
        unsafe { BitBlt(mem_dc, 0, 0, width, height, Some(screen_dc), vx, vy, SRCCOPY | CAPTUREBLT) }
            .map_err(|e| format!("Win32 BitBlt screen capture failed: {e}"))?;

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // Top-down DIB so rows match image::RgbImage order directly.
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = unsafe {
            GetDIBits(
                mem_dc,
                hbmp,
                0,
                height as u32,
                Some(bgra.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        drop(guard);
        if lines <= 0 {
            return Err("Win32 GetDIBits failed to read captured pixels.".to_string());
        }

        let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
        for px in bgra.chunks_exact(4) {
            rgb.push(px[2]); // R
            rgb.push(px[1]); // G
            rgb.push(px[0]); // B
        }
        let img = RgbImage::from_raw(width as u32, height as u32, rgb)
            .ok_or_else(|| "Failed to construct Windows screenshot image buffer.".to_string())?;

        let target_jpg = tmp_dir.join("screen.jpg");
        let mut out_file = fs::File::create(&target_jpg)
            .map_err(|e| format!("Failed to create Windows screenshot file: {e}"))?;
        let mut enc = JpegEncoder::new_with_quality(&mut out_file, 90);
        enc.encode_image(&img)
            .map_err(|e| format!("Failed to encode Windows screenshot JPEG: {e}"))?;
        Ok(target_jpg)
    }

    #[cfg(target_os = "macos")]
    {
        let target_png = tmp_dir.join("screen.png");
        let status = std::process::Command::new("screencapture")
            .args(["-x", &target_png.to_string_lossy()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("macOS screencapture failed: {e}"))?;
        if status.success() && target_png.is_file() {
            Ok(target_png)
        } else {
            Err("macOS screen capture failed (grant Screen Recording permission in System Settings).".to_string())
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = tmp_dir;
        Err("Screen capture not supported on this OS.".to_string())
    }
}

#[cfg(target_os = "linux")]
fn find_newest_image_in(dir: &Path) -> Option<PathBuf> {
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
            continue;
        }
        let mtime = entry
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        if best.as_ref().map(|(t, _)| mtime >= *t).unwrap_or(true) {
            best = Some((mtime, p));
        }
    }
    best.map(|(_, p)| p)
}

/// Pure-Rust in-process image decode, fast bilinear resize, optional 0..1000 cyan grid &
/// red click crosshair overlay, 160×60 luma thumbnail extraction, and in-memory JPEG encoding (`ADR-CC-06`).
/// Zero Python/Pillow subprocesses; identical speed and output on Windows, Linux, and macOS.
fn encode_downscaled_jpeg_bytes_with_thumb(
    raw_path: &Path,
    layout: DisplayLayout,
    max_width: u32,
    quality: u8,
    draw_grid: bool,
    crosshair: Option<(i32, i32)>,
) -> Result<(Vec<u8>, Option<Vec<u8>>, &'static str, u32, u32), String> {
    let decoded = match image::open(raw_path) {
        Ok(im) => im,
        Err(err) => {
            warn!(target: "jarvis::vision", error = %err, "pure-Rust image decode failed; returning raw bytes");
            let mime = if raw_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.eq_ignore_ascii_case("png"))
                .unwrap_or(false)
            {
                "image/png"
            } else {
                "image/jpeg"
            };
            let bytes =
                fs::read(raw_path).map_err(|e| format!("Failed to read screenshot bytes: {e}"))?;
            return Ok((bytes, None, mime, layout.total_w, layout.total_h));
        }
    };

    let thumb = Some(extract_luma_thumb(&decoded));
    let (bytes, img_w, img_h) =
        render_and_encode_jpeg(&decoded, max_width, quality, draw_grid, crosshair)?;
    Ok((bytes, thumb, "image/jpeg", img_w, img_h))
}

fn render_and_encode_jpeg(
    decoded: &DynamicImage,
    max_width: u32,
    quality: u8,
    draw_grid: bool,
    crosshair: Option<(i32, i32)>,
) -> Result<(Vec<u8>, u32, u32), String> {
    let mut rgb: RgbImage = if decoded.width() > max_width {
        let nh = ((decoded.height() as u64 * max_width as u64) / decoded.width().max(1) as u64)
            .max(1) as u32;
        decoded.resize_exact(max_width, nh, FilterType::Triangle).to_rgb8()
    } else {
        decoded.to_rgb8()
    };

    let (w, h) = rgb.dimensions();
    if draw_grid {
        draw_coordinate_grid(&mut rgb);
    }
    if let Some((cx_n, cy_n)) = crosshair {
        draw_click_crosshair(&mut rgb, cx_n, cy_n);
    }

    let mut out_bytes = Vec::with_capacity(((w * h) / 10) as usize);
    let mut enc = JpegEncoder::new_with_quality(&mut out_bytes, quality.clamp(30, 95));
    enc.encode(&rgb, w, h, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("JPEG encoding failed: {e}"))?;

    Ok((out_bytes, w, h))
}

#[inline]
fn blend_pixel(img: &mut RgbImage, x: i32, y: i32, color: [u8; 3], alpha: u8) {
    if x < 0 || y < 0 {
        return;
    }
    let (ux, uy) = (x as u32, y as u32);
    if ux >= img.width() || uy >= img.height() {
        return;
    }
    let p = img.get_pixel_mut(ux, uy);
    let a = alpha as u16;
    let inv = 255 - a;
    p.0[0] = ((p.0[0] as u16 * inv + color[0] as u16 * a) / 255) as u8;
    p.0[1] = ((p.0[1] as u16 * inv + color[1] as u16 * a) / 255) as u8;
    p.0[2] = ((p.0[2] as u16 * inv + color[2] as u16 * a) / 255) as u8;
}

fn fill_rect_alpha(img: &mut RgbImage, x0: i32, y0: i32, x1: i32, y1: i32, color: [u8; 3], alpha: u8) {
    let min_x = x0.max(0);
    let max_x = x1.min(img.width() as i32 - 1);
    let min_y = y0.max(0);
    let max_y = y1.min(img.height() as i32 - 1);
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            blend_pixel(img, x, y, color, alpha);
        }
    }
}

/// Tiny crisp 3×5 bitmap glyphs for grid/crosshair labels (`0-9`, `C`, `L`, `I`, `K`, `(`, `)`, `,`).
fn glyph_3x5(ch: char) -> [u8; 5] {
    match ch {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        'C' => [0b111, 0b100, 0b100, 0b100, 0b111],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'I' => [0b111, 0b010, 0b010, 0b010, 0b111],
        'K' => [0b101, 0b101, 0b110, 0b101, 0b101],
        '(' => [0b010, 0b100, 0b100, 0b100, 0b010],
        ')' => [0b010, 0b001, 0b001, 0b001, 0b010],
        ',' => [0b000, 0b000, 0b000, 0b010, 0b100],
        _ => [0, 0, 0, 0, 0],
    }
}

fn draw_badge_text(
    img: &mut RgbImage,
    x: i32,
    y: i32,
    text: &str,
    scale: i32,
    fg: [u8; 3],
    bg: [u8; 3],
    bg_alpha: u8,
) {
    let char_w = 4 * scale;
    let total_w = (text.len() as i32 * char_w).saturating_sub(scale);
    let total_h = 5 * scale;
    fill_rect_alpha(img, x - 3, y - 2, x + total_w + 2, y + total_h + 1, bg, bg_alpha);
    let mut cx = x;
    for ch in text.chars() {
        let rows = glyph_3x5(ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..3 {
                if (bits >> (2 - rx)) & 1 == 1 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let px = cx + rx * scale + sx;
                            let py = y + ry as i32 * scale + sy;
                            if px >= 0 && py >= 0 && (px as u32) < img.width() && (py as u32) < img.height() {
                                img.put_pixel(px as u32, py as u32, Rgb(fg));
                            }
                        }
                    }
                }
            }
        }
        cx += char_w;
    }
}

fn draw_coordinate_grid(img: &mut RgbImage) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    if w < 100 || h < 100 {
        return;
    }
    let cyan = [0u8, 225u8, 255u8];
    let label_fg = [0u8, 245u8, 255u8];
    let label_bg = [0u8, 0u8, 0u8];

    for step in (50..1000).step_by(50) {
        let x = ((w as f64 * step as f64) / 1000.0).round() as i32;
        let y = ((h as f64 * step as f64) / 1000.0).round() as i32;
        let major = step % 100 == 0;
        let alpha = if major { 115u8 } else { 45u8 };

        for py in 0..h {
            blend_pixel(img, x, py, cyan, alpha);
        }
        for px in 0..w {
            blend_pixel(img, px, y, cyan, alpha);
        }

        if major {
            let lbl = step.to_string();
            // Top & bottom X labels
            draw_badge_text(img, x - 11, 4, &lbl, 2, label_fg, label_bg, 180);
            draw_badge_text(img, x - 11, h - 16, &lbl, 2, label_fg, label_bg, 180);
            // Left & center Y labels
            draw_badge_text(img, 5, y - 5, &lbl, 2, label_fg, label_bg, 180);
            draw_badge_text(img, w / 2 - 11, y - 5, &lbl, 2, label_fg, label_bg, 165);
        }
    }
}

fn draw_click_crosshair(img: &mut RgbImage, cx_n: i32, cy_n: i32) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    let cx = cx_n.clamp(0, 1000);
    let cy = cy_n.clamp(0, 1000);
    let px = ((w as f64 * cx as f64) / 1000.0).round() as i32;
    let py = ((h as f64 * cy as f64) / 1000.0).round() as i32;
    let red = Rgb([255u8, 40u8, 40u8]);

    // Ring (r = 15..=17)
    for dy in -18..=18 {
        for dx in -18..=18 {
            let d2 = dx * dx + dy * dy;
            if (14 * 14..=17 * 17).contains(&d2) {
                let x = px + dx;
                let y = py + dy;
                if x >= 0 && y >= 0 && x < w && y < h {
                    img.put_pixel(x as u32, y as u32, red);
                }
            }
        }
    }
    // Crosshair lines (±24 px, 2 px thick)
    for d in -24..=24 {
        for t in 0..=1 {
            let hx = px + d;
            let hy = py + t;
            if hx >= 0 && hy >= 0 && hx < w && hy < h {
                img.put_pixel(hx as u32, hy as u32, red);
            }
            let vx = px + t;
            let vy = py + d;
            if vx >= 0 && vy >= 0 && vx < w && vy < h {
                img.put_pixel(vx as u32, vy as u32, red);
            }
        }
    }
    let tag = format!("CLICK({cx},{cy})");
    let tx = (px + 20).clamp(4, (w - 130).max(4));
    let ty = (py - 22).clamp(4, (h - 20).max(4));
    draw_badge_text(img, tx, ty, &tag, 2, [255, 255, 255], [185, 0, 0], 225);
}

fn encode_downscaled_jpeg_with_thumb(
    raw_path: &Path,
    layout: DisplayLayout,
    max_width: u32,
    quality: u8,
    draw_grid: bool,
    crosshair: Option<(i32, i32)>,
) -> Result<(ScreenCapture, Option<Vec<u8>>), String> {
    let (bytes, thumb, mime, img_w, img_h) = encode_downscaled_jpeg_bytes_with_thumb(
        raw_path,
        layout.clone(),
        max_width,
        quality,
        draw_grid,
        crosshair,
    )?;
    let b64 = base64_encode(&bytes);
    let kb = bytes.len() / 1024;
    info!(
        target: "jarvis::vision",
        img_w,
        img_h,
        screen_w = layout.total_w,
        screen_h = layout.total_h,
        kb,
        "captured desktop screen frame (pure Rust)"
    );

    Ok((
        ScreenCapture {
            data_url: format!("data:{mime};base64,{b64}"),
            screen_width: layout.total_w,
            screen_height: layout.total_h,
            image_width: img_w,
            image_height: img_h,
            summary: format!(
                "Captured desktop screenshot ({img_w}×{img_h}, {kb} KB; desktop {}×{}).",
                layout.total_w, layout.total_h
            ),
        },
        thumb,
    ))
}

pub fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

// ============================================================================
// 3. Direct OS Mouse & Keyboard Input (`/dev/uinput` Linux + Win32 `SendInput`)
// ============================================================================

/// Clicks at normalized `0..1000` screen coordinates `(x, y)` directly matching the
/// `capture_screen` image (`x=0` left edge, `x=1000` right edge, `y=0` top, `y=1000` bottom).
///
/// On Linux Wayland (COSMIC/GNOME/KDE), routes through the native XDG Desktop Portal
/// `RemoteDesktop` + `ScreenCast` session (`NotifyPointerMotionAbsolute`) so clicks hit
/// the exact pixel across ALL monitors (`eDP-2` + `HDMI-A-1`).
pub fn os_click(x: i32, y: i32, button: &str, double_click: bool) -> Result<String, String> {
    let btn = button.trim().to_ascii_lowercase();
    #[cfg(target_os = "linux")]
    {
        if is_wayland_session() {
            return linux_portal::click(x, y, &btn, double_click);
        }
        linux_uinput::click(x, y, &btn, double_click)?;
        return Ok(format!(
            "{} ({btn}) at ({x}, {y}) / 1000",
            if double_click { "Double-clicked" } else { "Clicked" }
        ));
    }

    #[cfg(target_os = "windows")]
    {
        win_input::click(x, y, &btn, double_click)?;
        return Ok(format!(
            "{} ({btn}) at ({x}, {y}) / 1000",
            if double_click { "Double-clicked" } else { "Clicked" }
        ));
    }

    #[cfg(target_os = "macos")]
    {
        return mac_input::click(x, y, &btn, double_click);
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = (x, y, btn, double_click);
        Err("OS mouse click is not supported on this OS.".to_string())
    }
}

/// Scrolls the OS mouse wheel (`delta > 0` scrolls up, `delta < 0` scrolls down).
pub fn os_scroll(delta: i32) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        if is_wayland_session() {
            return linux_portal::scroll(delta);
        }
        linux_uinput::scroll(delta)?;
        return Ok(format!("Scrolled OS wheel by {delta}"));
    }
    #[cfg(target_os = "windows")]
    {
        win_input::scroll(delta)?;
        return Ok(format!("Scrolled OS wheel by {delta}"));
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = delta;
        Err("OS scroll is not supported on this OS.".to_string())
    }
}

/// Types text directly into the focused OS window via keyboard events.
pub fn os_type(text: &str, press_enter: bool) -> Result<String, String> {
    if text.is_empty() && !press_enter {
        return Err("Text to type is empty.".to_string());
    }
    #[cfg(target_os = "linux")]
    {
        // Virtual keyboard via /dev/uinput works across all Wayland monitors without needing a portal prompt;
        // if /dev/uinput fails on Wayland, fall back to RemoteDesktop portal keyboard.
        if linux_uinput::type_text(text, press_enter).is_ok() {
            return Ok(format!(
                "Typed {} character(s){}",
                text.chars().count(),
                if press_enter { " + Enter" } else { "" }
            ));
        }
        if is_wayland_session() {
            return linux_portal::type_text(text, press_enter);
        }
        return Err("Failed to inject keyboard text.".to_string());
    }
    #[cfg(target_os = "windows")]
    {
        win_input::type_text(text, press_enter)?;
        return Ok(format!(
            "Typed {} character(s){}",
            text.chars().count(),
            if press_enter { " + Enter" } else { "" }
        ));
    }
    #[cfg(target_os = "macos")]
    {
        return mac_input::type_text(text, press_enter);
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = (text, press_enter);
        Err("OS typing is not supported on this OS.".to_string())
    }
}

/// Presses a keyboard shortcut such as `"ctrl+c"`, `"alt+tab"`, `"super"`, `"ctrl+l"`, `"enter"`.
pub fn os_hotkey(combo: &str) -> Result<String, String> {
    let keys = parse_hotkey_tokens(combo);
    if keys.is_empty() {
        return Err(format!("Empty or invalid hotkey combo '{combo}'."));
    }
    #[cfg(target_os = "linux")]
    {
        if linux_uinput::press_hotkey(&keys).is_ok() {
            return Ok(format!("Pressed hotkey {combo}"));
        }
        if is_wayland_session() {
            return linux_portal::press_hotkey(&keys);
        }
        return Err(format!("Failed to press hotkey {combo}."));
    }
    #[cfg(target_os = "windows")]
    {
        win_input::press_hotkey(&keys)?;
        return Ok(format!("Pressed hotkey {combo}"));
    }
    #[cfg(target_os = "macos")]
    {
        return mac_input::press_hotkey(&keys);
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = keys;
        Err("OS hotkeys are not supported on this OS.".to_string())
    }
}

#[cfg(target_os = "linux")]
fn is_wayland_session() -> bool {
    std::env::var("XDG_SESSION_TYPE")
        .map(|v| v.eq_ignore_ascii_case("wayland"))
        .unwrap_or(false)
        || std::env::var_os("WAYLAND_DISPLAY").is_some()
}

/// Native Wayland multi-monitor pointer & keyboard control via the official XDG Desktop Portal
/// (`org.freedesktop.portal.RemoteDesktop` v2 + `ScreenCast` v5).
///
/// Maps `0..1000` normalized screenshot coordinates onto the exact monitor stream (`eDP-2` or
/// `HDMI-A-1`) via `NotifyPointerMotionAbsolute`, persisting the user's one-time grant via
/// `restore_token` in `<data_dir>/jarvis/portal_restore_token`.
#[cfg(target_os = "linux")]
mod linux_portal {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Child, ChildStdin, ChildStdout, Stdio};
    use std::sync::{Mutex, OnceLock};

    use serde_json::{json, Value};
    use tracing::info;

    const PORTAL_HELPER_PY: &str = r#"
import json, os, sys, time, uuid
import gi
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib

PORTAL_BUS = "org.freedesktop.portal.Desktop"
PORTAL_PATH = "/org/freedesktop/portal/desktop"
RD_IFACE = "org.freedesktop.portal.RemoteDesktop"
SC_IFACE = "org.freedesktop.portal.ScreenCast"
REQ_IFACE = "org.freedesktop.portal.Request"

token_path = sys.argv[1]
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
sender = bus.get_unique_name().lstrip(":").replace(".", "_")

def call_portal_request(iface, method, params):
    htok = "jarvis_" + uuid.uuid4().hex[:12]
    req_path = f"/org/freedesktop/portal/desktop/request/{sender}/{htok}"
    result = {}
    loop = GLib.MainLoop()

    def on_response(_conn, _sender, _path, _iface, _sig, parameters):
        code, res = parameters.unpack()
        result["code"] = code
        result["res"] = res
        loop.quit()

    sub = bus.signal_subscribe(PORTAL_BUS, REQ_IFACE, "Response", req_path, None, Gio.DBusSignalFlags.NONE, on_response)
    try:
        opts_idx = len(params) - 1
        params[opts_idx]["handle_token"] = GLib.Variant("s", htok)
        sig = "(" + "".join(p[0] for p in params[:-1]) + "a{sv})"
        args = [p[1] for p in params[:-1]] + [params[-1]]
        bus.call_sync(PORTAL_BUS, PORTAL_PATH, iface, method, GLib.Variant(sig, tuple(args)), None, Gio.DBusCallFlags.NONE, 30000, None)
        GLib.timeout_add_seconds(60, loop.quit)
        loop.run()
    finally:
        bus.signal_unsubscribe(sub)

    if "code" not in result:
        raise RuntimeError(f"Portal {method} timed out waiting for user confirmation.")
    if result["code"] != 0:
        raise RuntimeError(f"COSMIC Remote Desktop permission was cancelled or denied (code {result['code']}).")
    return result["res"]

def open_session():
    saved_token = ""
    if os.path.isfile(token_path):
        try:
            saved_token = open(token_path, "r").read().strip()
        except Exception:
            saved_token = ""

    st = "jarvis_sess_" + uuid.uuid4().hex[:10]
    res = call_portal_request(RD_IFACE, "CreateSession", [{"session_handle_token": GLib.Variant("s", st)}])
    session = res["session_handle"]

    # Try SelectDevices with persist_mode first; cleanly retry without persist_mode
    # on portals (e.g. xdg-desktop-portal-cosmic) that reject persistent RemoteDesktop sessions.
    dev_opts = {
        "types": GLib.Variant("u", 3),        # Keyboard (1) + Pointer (2)
        "persist_mode": GLib.Variant("u", 2), # Persist across restarts when supported
    }
    if saved_token:
        dev_opts["restore_token"] = GLib.Variant("s", saved_token)
    try:
        call_portal_request(RD_IFACE, "SelectDevices", [("o", session), dev_opts])
    except Exception as dev_err:
        err_l = str(dev_err).lower()
        if "invalidargument" in err_l or "persist" in err_l or "36" in err_l:
            call_portal_request(RD_IFACE, "SelectDevices", [("o", session), {"types": GLib.Variant("u", 3)}])
        else:
            raise

    # CRITICAL: Per xdg-desktop-portal spec, ScreenCast.SelectSources inside a RemoteDesktop
    # session MUST NOT include persist_mode or restore_token (otherwise code 36 InvalidArgument!).
    sc_opts = {
        "types": GLib.Variant("u", 1),         # Monitors
        "multiple": GLib.Variant("b", True),   # All connected monitors
    }
    call_portal_request(SC_IFACE, "SelectSources", [("o", session), sc_opts])

    start_res = call_portal_request(RD_IFACE, "Start", [("o", session), ("s", ""), {}])
    new_token = start_res.get("restore_token")
    if new_token:
        try:
            os.makedirs(os.path.dirname(token_path), exist_ok=True)
            with open(token_path, "w") as f:
                f.write(str(new_token))
            os.chmod(token_path, 0o600)
        except Exception:
            pass

    streams = []
    for node_id, props in start_res.get("streams", []):
        pos = props.get("position", (0, 0))
        size = props.get("size", (1920, 1080))
        streams.append({
            "id": int(node_id),
            "x": int(pos[0]),
            "y": int(pos[1]),
            "w": max(1, int(size[0])),
            "h": max(1, int(size[1])),
        })
    if not streams:
        raise RuntimeError("No monitor streams were granted in the Wayland Remote Desktop dialog. Please select your screen(s) and click Share.")
    return session, streams

session, streams = open_session()
min_x = min(s["x"] for s in streams)
min_y = min(s["y"] for s in streams)
max_x = max(s["x"] + s["w"] for s in streams)
max_y = max(s["y"] + s["h"] for s in streams)
total_w = max(1, max_x - min_x)
total_h = max(1, max_y - min_y)

print(json.dumps({"ready": True, "streams": streams, "total_w": total_w, "total_h": total_h}), flush=True)

BTN_MAP = {"left": 0x110, "right": 0x111, "middle": 0x112}

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        req = json.loads(line)
        cmd = req.get("cmd")
        if cmd == "click":
            xn = max(0, min(1000, int(req["x"])))
            yn = max(0, min(1000, int(req["y"])))
            # Use the EXACT full-desktop logical dimensions matching the screenshot (`desktop_w x desktop_h`)
            # AND per-monitor logical rectangles so fractional scaling (e.g. 75% HDMI / 125% HiDPI)
            # scales precisely into each Wayland stream's physical buffer dimensions!
            dw = int(req.get("desktop_w") or total_w)
            dh = int(req.get("desktop_h") or total_h)
            monitors = req.get("monitors") or []
            gx = (xn * dw) / 1000.0
            gy = (yn * dh) / 1000.0

            matched_mon = None
            for m in monitors:
                mx, my, mw, mh = int(m["x"]), int(m["y"]), max(1, int(m["log_w"])), max(1, int(m["log_h"]))
                if mx <= gx <= mx + mw and my <= gy <= my + mh:
                    matched_mon = m
                    break

            target = None
            if matched_mon is not None:
                mx, my = int(matched_mon["x"]), int(matched_mon["y"])
                for s in streams:
                    if abs(s["x"] - mx) <= 8 and abs(s["y"] - my) <= 8:
                        target = s
                        break
            if target is None:
                for s in streams:
                    if s["x"] <= gx <= s["x"] + s["w"] and s["y"] <= gy <= s["y"] + s["h"]:
                        target = s
                        break
            if target is None:
                if len(streams) > 1 or abs(total_w - dw) <= 16:
                    target = min(streams, key=lambda s: abs((s["x"] + s["w"] / 2.0) - gx))
                else:
                    print(json.dumps({
                        "ok": False,
                        "error": f"Target ({int(gx)}, {int(gy)}) is on a monitor that was NOT shared in the Wayland Remote Desktop dialog (shared stream covers x={min_x}..{max_x}). Please share ALL monitors or move the window to the shared monitor."
                    }), flush=True)
                    continue

            if matched_mon is not None:
                mx, my = float(matched_mon["x"]), float(matched_mon["y"])
                mw, mh = float(max(1, int(matched_mon["log_w"]))), float(max(1, int(matched_mon["log_h"])))
                lx = max(0.0, min(float(target["w"] - 1), ((gx - mx) / mw) * float(target["w"])))
                ly = max(0.0, min(float(target["h"] - 1), ((gy - my) / mh) * float(target["h"])))
            else:
                lx = max(0.0, min(float(target["w"] - 1), gx - target["x"]))
                ly = max(0.0, min(float(target["h"] - 1), gy - target["y"]))

            bus.call_sync(
                PORTAL_BUS, PORTAL_PATH, RD_IFACE, "NotifyPointerMotionAbsolute",
                GLib.Variant("(oa{sv}udd)", (session, {}, target["id"], lx, ly)),
                None, Gio.DBusCallFlags.NONE, 5000, None
            )
            time.sleep(0.05)
            btn = BTN_MAP.get(req.get("button", "left"), 0x110)
            count = 2 if req.get("double") else 1
            for i in range(count):
                if i > 0:
                    time.sleep(0.05)
                bus.call_sync(PORTAL_BUS, PORTAL_PATH, RD_IFACE, "NotifyPointerButton",
                    GLib.Variant("(oa{sv}iu)", (session, {}, btn, 1)), None, Gio.DBusCallFlags.NONE, 5000, None)
                time.sleep(0.03)
                bus.call_sync(PORTAL_BUS, PORTAL_PATH, RD_IFACE, "NotifyPointerButton",
                    GLib.Variant("(oa{sv}iu)", (session, {}, btn, 0)), None, Gio.DBusCallFlags.NONE, 5000, None)
            time.sleep(0.35)
            print(json.dumps({
                "ok": True,
                "detail": f"Clicked ({req.get('button','left')}) at logical ({int(gx)}, {int(gy)}) -> stream {target['id']} ({int(lx)}, {int(ly)})/{target['w']}x{target['h']}"
            }), flush=True)
        elif cmd == "scroll":
            delta = int(req.get("delta", -3))
            bus.call_sync(PORTAL_BUS, PORTAL_PATH, RD_IFACE, "NotifyPointerAxisDiscrete",
                GLib.Variant("(oa{sv}ui)", (session, {}, 0, -delta)), None, Gio.DBusCallFlags.NONE, 5000, None)
            print(json.dumps({"ok": True, "detail": f"Scrolled {delta}"}), flush=True)
        elif cmd == "type":
            txt = str(req.get("text", ""))
            for ch in txt:
                ks = 0xFF0D if ch == "\n" else (0xFF09 if ch == "\t" else ord(ch))
                bus.call_sync(PORTAL_BUS, PORTAL_PATH, RD_IFACE, "NotifyKeyboardKeysym",
                    GLib.Variant("(oa{sv}iu)", (session, {}, ks, 1)), None, Gio.DBusCallFlags.NONE, 5000, None)
                bus.call_sync(PORTAL_BUS, PORTAL_PATH, RD_IFACE, "NotifyKeyboardKeysym",
                    GLib.Variant("(oa{sv}iu)", (session, {}, ks, 0)), None, Gio.DBusCallFlags.NONE, 5000, None)
            if req.get("enter"):
                bus.call_sync(PORTAL_BUS, PORTAL_PATH, RD_IFACE, "NotifyKeyboardKeysym",
                    GLib.Variant("(oa{sv}iu)", (session, {}, 0xFF0D, 1)), None, Gio.DBusCallFlags.NONE, 5000, None)
                bus.call_sync(PORTAL_BUS, PORTAL_PATH, RD_IFACE, "NotifyKeyboardKeysym",
                    GLib.Variant("(oa{sv}iu)", (session, {}, 0xFF0D, 0)), None, Gio.DBusCallFlags.NONE, 5000, None)
            print(json.dumps({"ok": True, "detail": f"Typed {len(txt)} character(s) via Wayland portal"}), flush=True)
        else:
            print(json.dumps({"ok": False, "error": f"Unknown command {cmd}"}), flush=True)
    except Exception as e:
        print(json.dumps({"ok": False, "error": str(e)}), flush=True)
"#;

    struct PortalProcess {
        child: Child,
        stdin: ChildStdin,
        stdout: BufReader<ChildStdout>,
    }

    impl Drop for PortalProcess {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    impl PortalProcess {
        fn start() -> Result<Self, String> {
            let token_path = dirs::data_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .join("jarvis")
                .join("portal_restore_token");

            info!(
                target: "jarvis::vision",
                "starting native Wayland RemoteDesktop portal session for pixel-exact multi-monitor clicks"
            );

            let mut child = crate::os_util::command("python3")
                .args(["-u", "-c", PORTAL_HELPER_PY, &token_path.to_string_lossy()])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("Failed to start Wayland RemoteDesktop helper: {e}"))?;

            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| "Failed to open portal helper stdin".to_string())?;
            let stdout_pipe = child
                .stdout
                .take()
                .ok_or_else(|| "Failed to open portal helper stdout".to_string())?;
            let mut stdout = BufReader::new(stdout_pipe);

            let mut ready_line = String::new();
            let n = stdout
                .read_line(&mut ready_line)
                .map_err(|e| format!("Wayland RemoteDesktop handshake failed: {e}"))?;
            if n == 0 {
                let mut err_buf = String::new();
                if let Some(mut se) = child.stderr.take() {
                    let _ = std::io::Read::read_to_string(&mut se, &mut err_buf);
                }
                let _ = child.kill();
                let msg = err_buf.trim();
                return Err(if msg.is_empty() {
                    "Wayland RemoteDesktop session was cancelled or closed. Please click Allow/Share on the COSMIC permission dialog to enable exact mouse control across monitors.".to_string()
                } else {
                    format!("Wayland RemoteDesktop error: {msg}")
                });
            }

            info!(target: "jarvis::vision", handshake = %ready_line.trim(), "Wayland RemoteDesktop portal connected");
            Ok(Self {
                child,
                stdin,
                stdout,
            })
        }

        fn send(&mut self, payload: &Value) -> Result<Value, String> {
            writeln!(self.stdin, "{payload}")
                .and_then(|_| self.stdin.flush())
                .map_err(|e| format!("Portal helper write failed: {e}"))?;
            let mut resp_line = String::new();
            let n = self
                .stdout
                .read_line(&mut resp_line)
                .map_err(|e| format!("Portal helper read failed: {e}"))?;
            if n == 0 {
                return Err("Wayland RemoteDesktop session closed unexpectedly.".to_string());
            }
            serde_json::from_str(&resp_line)
                .map_err(|e| format!("Invalid portal helper response: {e}"))
        }
    }

    static PORTAL: OnceLock<Mutex<Option<PortalProcess>>> = OnceLock::new();

    fn call_portal(payload: Value) -> Result<String, String> {
        let lock = PORTAL.get_or_init(|| Mutex::new(None));
        let mut guard = lock
            .lock()
            .map_err(|_| "Portal lock poisoned".to_string())?;

        if guard.is_none() {
            *guard = Some(PortalProcess::start()?);
        }

        let res = guard.as_mut().unwrap().send(&payload);
        match res {
            Ok(val) => {
                if val.get("ok").and_then(Value::as_bool) == Some(true) {
                    Ok(val
                        .get("detail")
                        .and_then(Value::as_str)
                        .unwrap_or("Done")
                        .to_string())
                } else {
                    Err(val
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("RemoteDesktop action failed")
                        .to_string())
                }
            }
            Err(err) => {
                // Reset dead helper so next call reconnects cleanly via restore_token.
                *guard = None;
                Err(err)
            }
        }
    }

    pub fn click(x: i32, y: i32, button: &str, double_click: bool) -> Result<String, String> {
        let layout = super::detect_display_layout();
        call_portal(json!({
            "cmd": "click",
            "x": x,
            "y": y,
            "button": button,
            "double": double_click,
            "desktop_w": layout.total_w,
            "desktop_h": layout.total_h,
            "monitors": layout.monitors,
        }))
    }

    pub fn scroll(delta: i32) -> Result<String, String> {
        call_portal(json!({
            "cmd": "scroll",
            "delta": delta,
        }))
    }

    pub fn type_text(text: &str, press_enter: bool) -> Result<String, String> {
        call_portal(json!({
            "cmd": "type",
            "text": text,
            "enter": press_enter,
        }))
    }

    pub fn shutdown() {
        if let Some(lock) = PORTAL.get() {
            if let Ok(mut guard) = lock.lock() {
                *guard = None;
            }
        }
    }

    pub fn press_hotkey(_keys: &[String]) -> Result<String, String> {
        Err("Wayland hotkey input requires /dev/uinput access.".to_string())
    }
}

/// Cleanly terminates any background OS portal helper process on app exit (`FR-16`).
pub fn shutdown_computer_control() {
    #[cfg(target_os = "linux")]
    linux_portal::shutdown();
}

pub fn parse_hotkey_tokens(combo: &str) -> Vec<String> {
    combo
        .split('+')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(target_os = "linux")]
mod linux_uinput {
    use std::fs::{File, OpenOptions};
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    const EV_SYN: u16 = 0x00;
    const EV_KEY: u16 = 0x01;
    const EV_REL: u16 = 0x02;
    const EV_ABS: u16 = 0x03;

    const SYN_REPORT: u16 = 0;
    const REL_WHEEL: u16 = 0x08;
    const ABS_X: u16 = 0x00;
    const ABS_Y: u16 = 0x01;

    const BTN_LEFT: u16 = 0x110;
    const BTN_RIGHT: u16 = 0x111;
    const BTN_MIDDLE: u16 = 0x112;
    const KEY_LEFTSHIFT: u16 = 42;
    const KEY_ENTER: u16 = 28;

    const INPUT_PROP_DIRECT: i32 = 0x01;

    const UI_SET_EVBIT: u64 = 0x4004_5564;
    const UI_SET_KEYBIT: u64 = 0x4004_5565;
    const UI_SET_RELBIT: u64 = 0x4004_5566;
    const UI_SET_ABSBIT: u64 = 0x4004_5567;
    const UI_SET_PROPBIT: u64 = 0x4004_556e;
    const UI_DEV_SETUP: u64 = 0x405c_5503;
    const UI_ABS_SETUP: u64 = 0x401c_5504;
    const UI_DEV_CREATE: u64 = 0x5501;

    const ABS_MAX: i32 = 65535;

    #[repr(C)]
    struct InputEvent {
        tv_sec: i64,
        tv_usec: i64,
        type_: u16,
        code: u16,
        value: i32,
    }

    #[repr(C)]
    struct InputId {
        bustype: u16,
        vendor: u16,
        product: u16,
        version: u16,
    }

    #[repr(C)]
    struct UinputSetup {
        id: InputId,
        name: [u8; 80],
        ff_effects_max: u32,
    }

    #[repr(C)]
    struct InputAbsInfo {
        value: i32,
        minimum: i32,
        maximum: i32,
        fuzz: i32,
        flat: i32,
        resolution: i32,
    }

    #[repr(C)]
    struct UinputAbsSetup {
        code: u16,
        _pad: u16,
        absinfo: InputAbsInfo,
    }

    unsafe extern "C" {
        fn ioctl(fd: i32, request: u64, ...) -> i32;
    }

    struct RawUinput {
        file: File,
    }

    impl RawUinput {
        fn open_pointer() -> Result<Self, String> {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/uinput")
                .map_err(|e| {
                    format!("Cannot open /dev/uinput ({e}). Add your user to the `input` group.")
                })?;
            let fd = file.as_raw_fd();

            unsafe {
                // Dedicated pointer-only device with INPUT_PROP_DIRECT so udev/libinput
                // classifies it as ID_INPUT_MOUSE=1 (never js0/joystick!).
                for ev in [EV_SYN as i32, EV_KEY as i32, EV_REL as i32, EV_ABS as i32] {
                    if ioctl(fd, UI_SET_EVBIT, ev) < 0 {
                        return Err("uinput pointer UI_SET_EVBIT failed".to_string());
                    }
                }
                for btn in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE] {
                    let _ = ioctl(fd, UI_SET_KEYBIT, btn as i32);
                }
                let _ = ioctl(fd, UI_SET_RELBIT, REL_WHEEL as i32);
                let _ = ioctl(fd, UI_SET_ABSBIT, ABS_X as i32);
                let _ = ioctl(fd, UI_SET_ABSBIT, ABS_Y as i32);
                let _ = ioctl(fd, UI_SET_PROPBIT, INPUT_PROP_DIRECT);

                for axis in [ABS_X, ABS_Y] {
                    let abs_setup = UinputAbsSetup {
                        code: axis,
                        _pad: 0,
                        absinfo: InputAbsInfo {
                            value: 0,
                            minimum: 0,
                            maximum: ABS_MAX,
                            fuzz: 0,
                            flat: 0,
                            resolution: 0,
                        },
                    };
                    if ioctl(fd, UI_ABS_SETUP, &abs_setup as *const UinputAbsSetup) < 0 {
                        return Err("uinput pointer UI_ABS_SETUP failed".to_string());
                    }
                }

                let mut name = [0u8; 80];
                let label = b"Jarvis Virtual Pointer";
                name[..label.len()].copy_from_slice(label);
                let setup = UinputSetup {
                    id: InputId {
                        bustype: 0x03,
                        vendor: 0x1234,
                        product: 0x5679,
                        version: 1,
                    },
                    name,
                    ff_effects_max: 0,
                };
                if ioctl(fd, UI_DEV_SETUP, &setup as *const UinputSetup) < 0 {
                    return Err("uinput pointer UI_DEV_SETUP failed".to_string());
                }
                if ioctl(fd, UI_DEV_CREATE) < 0 {
                    return Err("uinput pointer UI_DEV_CREATE failed".to_string());
                }
            }

            std::thread::sleep(Duration::from_millis(220));
            Ok(Self { file })
        }

        fn open_keyboard() -> Result<Self, String> {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/uinput")
                .map_err(|e| {
                    format!("Cannot open /dev/uinput ({e}). Add your user to the `input` group.")
                })?;
            let fd = file.as_raw_fd();

            unsafe {
                for ev in [EV_SYN as i32, EV_KEY as i32] {
                    if ioctl(fd, UI_SET_EVBIT, ev) < 0 {
                        return Err("uinput keyboard UI_SET_EVBIT failed".to_string());
                    }
                }
                for key in 1..=248 {
                    let _ = ioctl(fd, UI_SET_KEYBIT, key as i32);
                }

                let mut name = [0u8; 80];
                let label = b"Jarvis Virtual Keyboard";
                name[..label.len()].copy_from_slice(label);
                let setup = UinputSetup {
                    id: InputId {
                        bustype: 0x03,
                        vendor: 0x1234,
                        product: 0x567A,
                        version: 1,
                    },
                    name,
                    ff_effects_max: 0,
                };
                if ioctl(fd, UI_DEV_SETUP, &setup as *const UinputSetup) < 0 {
                    return Err("uinput keyboard UI_DEV_SETUP failed".to_string());
                }
                if ioctl(fd, UI_DEV_CREATE) < 0 {
                    return Err("uinput keyboard UI_DEV_CREATE failed".to_string());
                }
            }

            std::thread::sleep(Duration::from_millis(180));
            Ok(Self { file })
        }

        fn emit(&mut self, type_: u16, code: u16, value: i32) -> Result<(), String> {
            let ev = InputEvent {
                tv_sec: 0,
                tv_usec: 0,
                type_,
                code,
                value,
            };
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    (&ev as *const InputEvent) as *const u8,
                    std::mem::size_of::<InputEvent>(),
                )
            };
            self.file
                .write_all(bytes)
                .map_err(|e| format!("uinput write failed: {e}"))
        }

        fn syn(&mut self) -> Result<(), String> {
            self.emit(EV_SYN, SYN_REPORT, 0)
        }
    }

    fn with_pointer<F, T>(f: F) -> Result<T, String>
    where
        F: FnOnce(&mut RawUinput) -> Result<T, String>,
    {
        static PTR_DEV: OnceLock<Mutex<Option<RawUinput>>> = OnceLock::new();
        let lock = PTR_DEV.get_or_init(|| Mutex::new(None));
        let mut guard = lock
            .lock()
            .map_err(|_| "uinput pointer lock poisoned".to_string())?;
        if guard.is_none() {
            *guard = Some(RawUinput::open_pointer()?);
        }
        f(guard.as_mut().unwrap())
    }

    fn with_keyboard<F, T>(f: F) -> Result<T, String>
    where
        F: FnOnce(&mut RawUinput) -> Result<T, String>,
    {
        static KBD_DEV: OnceLock<Mutex<Option<RawUinput>>> = OnceLock::new();
        let lock = KBD_DEV.get_or_init(|| Mutex::new(None));
        let mut guard = lock
            .lock()
            .map_err(|_| "uinput keyboard lock poisoned".to_string())?;
        if guard.is_none() {
            *guard = Some(RawUinput::open_keyboard()?);
        }
        f(guard.as_mut().unwrap())
    }

    pub fn click(x_norm: i32, y_norm: i32, button: &str, double_click: bool) -> Result<(), String> {
        // Direct 0..1000 -> 0..65535 virtual desktop mapping matching cosmic-screenshot 1:1!
        let abs_x = ((x_norm.clamp(0, 1000) as i64 * ABS_MAX as i64) / 1000) as i32;
        let abs_y = ((y_norm.clamp(0, 1000) as i64 * ABS_MAX as i64) / 1000) as i32;

        let btn_code = match button {
            "right" => BTN_RIGHT,
            "middle" => BTN_MIDDLE,
            _ => BTN_LEFT,
        };

        with_pointer(|dev| {
            dev.emit(EV_ABS, ABS_X, abs_x)?;
            dev.emit(EV_ABS, ABS_Y, abs_y)?;
            dev.syn()?;
            std::thread::sleep(Duration::from_millis(35));

            let count = if double_click { 2 } else { 1 };
            for i in 0..count {
                if i > 0 {
                    std::thread::sleep(Duration::from_millis(45));
                }
                dev.emit(EV_KEY, btn_code, 1)?;
                dev.syn()?;
                std::thread::sleep(Duration::from_millis(25));
                dev.emit(EV_KEY, btn_code, 0)?;
                dev.syn()?;
            }
            std::thread::sleep(Duration::from_millis(320));
            Ok(())
        })
    }

    pub fn scroll(delta: i32) -> Result<(), String> {
        with_pointer(|dev| {
            dev.emit(EV_REL, REL_WHEEL, delta.clamp(-15, 15))?;
            dev.syn()
        })
    }

    pub fn type_text(text: &str, press_enter: bool) -> Result<(), String> {
        with_keyboard(|dev| {
            for ch in text.chars() {
                if let Some((code, shift)) = ascii_to_keycode(ch) {
                    if shift {
                        dev.emit(EV_KEY, KEY_LEFTSHIFT, 1)?;
                        dev.syn()?;
                    }
                    dev.emit(EV_KEY, code, 1)?;
                    dev.syn()?;
                    std::thread::sleep(Duration::from_millis(8));
                    dev.emit(EV_KEY, code, 0)?;
                    dev.syn()?;
                    if shift {
                        dev.emit(EV_KEY, KEY_LEFTSHIFT, 0)?;
                        dev.syn()?;
                    }
                    std::thread::sleep(Duration::from_millis(6));
                }
            }
            if press_enter {
                dev.emit(EV_KEY, KEY_ENTER, 1)?;
                dev.syn()?;
                std::thread::sleep(Duration::from_millis(12));
                dev.emit(EV_KEY, KEY_ENTER, 0)?;
                dev.syn()?;
            }
            Ok(())
        })
    }

    pub fn press_hotkey(tokens: &[String]) -> Result<(), String> {
        let mut codes = Vec::with_capacity(tokens.len());
        for t in tokens {
            let code = named_key_to_keycode(t)
                .ok_or_else(|| format!("Unknown key name '{t}' in hotkey."))?;
            codes.push(code);
        }
        with_keyboard(|dev| {
            for &c in &codes {
                dev.emit(EV_KEY, c, 1)?;
                dev.syn()?;
                std::thread::sleep(Duration::from_millis(12));
            }
            std::thread::sleep(Duration::from_millis(25));
            for &c in codes.iter().rev() {
                dev.emit(EV_KEY, c, 0)?;
                dev.syn()?;
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(())
        })
    }

    fn named_key_to_keycode(name: &str) -> Option<u16> {
        match name {
            "ctrl" | "control" | "lctrl" => Some(29),
            "shift" | "lshift" => Some(42),
            "alt" | "lalt" => Some(56),
            "super" | "meta" | "win" | "cmd" => Some(125),
            "esc" | "escape" => Some(1),
            "tab" => Some(15),
            "enter" | "return" => Some(28),
            "space" => Some(57),
            "backspace" => Some(14),
            "delete" | "del" => Some(111),
            "home" => Some(102),
            "end" => Some(107),
            "pageup" => Some(104),
            "pagedown" => Some(109),
            "up" => Some(103),
            "down" => Some(108),
            "left" => Some(105),
            "right" => Some(106),
            "f1" => Some(59),
            "f2" => Some(60),
            "f3" => Some(61),
            "f4" => Some(62),
            "f5" => Some(63),
            "f6" => Some(64),
            "f7" => Some(65),
            "f8" => Some(66),
            "f9" => Some(67),
            "f10" => Some(68),
            "f11" => Some(87),
            "f12" => Some(88),
            other if other.len() == 1 => {
                ascii_to_keycode(other.chars().next()?).map(|(c, _)| c)
            }
            _ => None,
        }
    }

    fn ascii_to_keycode(ch: char) -> Option<(u16, bool)> {
        match ch {
            'a' => Some((30, false)),
            'b' => Some((48, false)),
            'c' => Some((46, false)),
            'd' => Some((32, false)),
            'e' => Some((18, false)),
            'f' => Some((33, false)),
            'g' => Some((34, false)),
            'h' => Some((35, false)),
            'i' => Some((23, false)),
            'j' => Some((36, false)),
            'k' => Some((37, false)),
            'l' => Some((38, false)),
            'm' => Some((50, false)),
            'n' => Some((49, false)),
            'o' => Some((24, false)),
            'p' => Some((25, false)),
            'q' => Some((16, false)),
            'r' => Some((19, false)),
            's' => Some((31, false)),
            't' => Some((20, false)),
            'u' => Some((22, false)),
            'v' => Some((47, false)),
            'w' => Some((17, false)),
            'x' => Some((45, false)),
            'y' => Some((21, false)),
            'z' => Some((44, false)),
            'A'..='Z' => ascii_to_keycode(ch.to_ascii_lowercase()).map(|(c, _)| (c, true)),
            '1' => Some((2, false)),
            '2' => Some((3, false)),
            '3' => Some((4, false)),
            '4' => Some((5, false)),
            '5' => Some((6, false)),
            '6' => Some((7, false)),
            '7' => Some((8, false)),
            '8' => Some((9, false)),
            '9' => Some((10, false)),
            '0' => Some((11, false)),
            '!' => Some((2, true)),
            '@' => Some((3, true)),
            '#' => Some((4, true)),
            '$' => Some((5, true)),
            '%' => Some((6, true)),
            '^' => Some((7, true)),
            '&' => Some((8, true)),
            '*' => Some((9, true)),
            '(' => Some((10, true)),
            ')' => Some((11, true)),
            '-' => Some((12, false)),
            '_' => Some((12, true)),
            '=' => Some((13, false)),
            '+' => Some((13, true)),
            '[' => Some((26, false)),
            '{' => Some((26, true)),
            ']' => Some((27, false)),
            '}' => Some((27, true)),
            ';' => Some((39, false)),
            ':' => Some((39, true)),
            '\'' => Some((40, false)),
            '"' => Some((40, true)),
            '`' => Some((41, false)),
            '~' => Some((41, true)),
            '\\' => Some((43, false)),
            '|' => Some((43, true)),
            ',' => Some((51, false)),
            '<' => Some((51, true)),
            '.' => Some((52, false)),
            '>' => Some((52, true)),
            '/' => Some((53, false)),
            '?' => Some((53, true)),
            ' ' => Some((57, false)),
            '\n' => Some((28, false)),
            '\t' => Some((15, false)),
            _ => None,
        }
    }
}

#[cfg(target_os = "windows")]
mod win_input {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP,
        KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
        MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, VIRTUAL_KEY,
    };

    pub fn click(x_norm: i32, y_norm: i32, button: &str, double_click: bool) -> Result<(), String> {
        let ax = ((x_norm.clamp(0, 1000) as i64 * 65535) / 1000) as i32;
        let ay = ((y_norm.clamp(0, 1000) as i64 * 65535) / 1000) as i32;

        let (down, up) = match button {
            "right" => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            "middle" => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
            _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        };

        let make_mouse = |flags, dx, dy| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };

        let mut inputs = vec![make_mouse(
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            ax,
            ay,
        )];
        let count = if double_click { 2 } else { 1 };
        for _ in 0..count {
            inputs.push(make_mouse(down, 0, 0));
            inputs.push(make_mouse(up, 0, 0));
        }
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent == 0 {
            return Err("Win32 SendInput mouse click failed.".to_string());
        }
        Ok(())
    }

    pub fn scroll(delta: i32) -> Result<(), String> {
        let input = [INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: (delta * 120) as u32,
                    dwFlags: MOUSEEVENTF_WHEEL,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }];
        let sent = unsafe { SendInput(&input, std::mem::size_of::<INPUT>() as i32) };
        if sent == 0 {
            return Err("Win32 SendInput scroll failed.".to_string());
        }
        Ok(())
    }

    pub fn type_text(text: &str, press_enter: bool) -> Result<(), String> {
        let mut inputs = Vec::new();
        for u in text.encode_utf16() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: u,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        if press_enter {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0x0D),
                        wScan: 0,
                        dwFlags: Default::default(),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0x0D),
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent == 0 {
            return Err("Win32 SendInput typing failed.".to_string());
        }
        Ok(())
    }

    pub fn press_hotkey(tokens: &[String]) -> Result<(), String> {
        let mut vks = Vec::new();
        for t in tokens {
            let vk: u16 = match t.as_str() {
                "ctrl" | "control" => 0x11,
                "shift" => 0x10,
                "alt" => 0x12,
                "super" | "win" | "meta" => 0x5B,
                "enter" | "return" => 0x0D,
                "tab" => 0x09,
                "esc" | "escape" => 0x1B,
                "space" => 0x20,
                "backspace" => 0x08,
                "delete" | "del" => 0x2E,
                s if s.len() == 1 => s.as_bytes()[0].to_ascii_uppercase() as u16,
                _ => return Err(format!("Unsupported Windows hotkey token '{t}'")),
            };
            vks.push(VIRTUAL_KEY(vk));
        }
        let mut inputs = Vec::new();
        for &vk in &vks {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: Default::default(),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        for &vk in vks.iter().rev() {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent == 0 {
            return Err("Win32 SendInput hotkey failed.".to_string());
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod mac_input {
    use std::process::Command;

    pub fn click(x_norm: i32, y_norm: i32, button: &str, double_click: bool) -> Result<String, String> {
        let layout = super::detect_display_layout();
        let px = ((x_norm.clamp(0, 1000) as f64 / 1000.0) * layout.total_w as f64).round() as i32;
        let py = ((y_norm.clamp(0, 1000) as f64 / 1000.0) * layout.total_h as f64).round() as i32;
        let action = match (button, double_click) {
            ("right", _) => format!("rc:{px},{py}"),
            (_, true) => format!("dc:{px},{py}"),
            _ => format!("c:{px},{py}"),
        };
        let status = Command::new("cliclick")
            .arg(&action)
            .status()
            .map_err(|_| "macOS mouse clicking requires `cliclick` (`brew install cliclick`) + Accessibility permission.".to_string())?;
        if status.success() {
            Ok(format!("Clicked ({button}) at ({px}, {py})"))
        } else {
            Err("macOS cliclick returned an error (check Accessibility permission).".to_string())
        }
    }

    pub fn type_text(text: &str, press_enter: bool) -> Result<String, String> {
        let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
        let mut script = format!("tell application \"System Events\" to keystroke \"{escaped}\"");
        if press_enter {
            script.push_str("\ntell application \"System Events\" to key code 36");
        }
        let status = Command::new("osascript")
            .args(["-e", &script])
            .status()
            .map_err(|e| format!("macOS typing failed: {e}"))?;
        if status.success() {
            Ok(format!("Typed {} character(s)", text.chars().count()))
        } else {
            Err("macOS System Events typing failed (grant Accessibility permission).".to_string())
        }
    }

    pub fn press_hotkey(keys: &[String]) -> Result<String, String> {
        let mut mods = Vec::new();
        let mut key_char = None;
        for k in keys {
            match k.as_str() {
                "cmd" | "super" | "meta" | "command" => mods.push("command down"),
                "ctrl" | "control" => mods.push("control down"),
                "alt" | "option" => mods.push("option down"),
                "shift" => mods.push("shift down"),
                other => key_char = Some(other),
            }
        }
        let key = key_char.ok_or_else(|| "Hotkey missing primary key".to_string())?;
        let using = if mods.is_empty() {
            String::new()
        } else {
            format!(" using {{{}}}", mods.join(", "))
        };
        let script = format!("tell application \"System Events\" to keystroke \"{key}\"{using}");
        let status = Command::new("osascript")
            .args(["-e", &script])
            .status()
            .map_err(|e| format!("macOS hotkey failed: {e}"))?;
        if status.success() {
            Ok(format!("Pressed hotkey {}", keys.join("+")))
        } else {
            Err("macOS hotkey failed (grant Accessibility permission).".to_string())
        }
    }
}

// ============================================================================
// 4. File System, Shell Runner & Coding Agent Tools
// ============================================================================

/// Resolves `~/` paths cleanly and checks our permanent secret-path protection (`FR-11`).
pub fn resolve_safe_user_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Path is empty.".to_string());
    }
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        dirs::home_dir()
            .map(|h| h.join(rest))
            .unwrap_or_else(|| PathBuf::from(trimmed))
    } else if trimmed == "~" {
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
    } else {
        PathBuf::from(trimmed)
    };

    let lower = expanded.to_string_lossy().to_ascii_lowercase();
    for forbidden in [
        "/.ssh/",
        "\\.ssh\\",
        "/.gnupg/",
        "/.env",
        "\\.env",
        ".env.",
        "id_rsa",
        "id_ed25519",
        "credentials",
        "/etc/shadow",
        "keyring",
    ] {
        if lower.contains(forbidden) {
            return Err("Refused to access a sensitive credential or private key path.".to_string());
        }
    }
    Ok(expanded)
}

/// Searches user folders (`~/Documents`, `~/Downloads`, `~/Desktop`, or an explicit `dir`)
/// up to depth 3 for files matching `query` (case-insensitive substring/word match).
/// Returns ranked matching paths in `< 10 ms`.
pub fn find_files_matching(query: &str, directory: Option<&str>) -> Result<Vec<PathBuf>, String> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Err("Search query is empty.".to_string());
    }
    let words: Vec<&str> = q
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() {
        return Err("Search query has no searchable terms.".to_string());
    }

    let roots: Vec<PathBuf> = if let Some(d) = directory.map(str::trim).filter(|s| !s.is_empty()) {
        vec![resolve_safe_user_path(d)?]
    } else if let Some(home) = dirs::home_dir() {
        vec![
            home.join("Documents"),
            home.join("Desktop"),
            home.join("Downloads"),
            home,
        ]
    } else {
        vec![PathBuf::from(".")]
    };

    let mut scored: Vec<(i32, PathBuf)> = Vec::new();
    let mut visited = std::collections::HashSet::new();

    for (root_idx, root) in roots.into_iter().enumerate() {
        if !root.is_dir() {
            continue;
        }
        // Only recurse depth 1 on $HOME itself so we never traverse gigabytes of caches/repos.
        let max_depth = if root_idx == 3 { 1 } else { 3 };
        walk_find_files(&root, 0, max_depth, &q, &words, &mut visited, &mut scored);
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    Ok(scored.into_iter().take(20).map(|(_, p)| p).collect())
}

fn walk_find_files(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    q: &str,
    words: &[&str],
    visited: &mut std::collections::HashSet<PathBuf>,
    scored: &mut Vec<(i32, PathBuf)>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if depth < max_depth {
                walk_find_files(&path, depth + 1, max_depth, q, words, visited, scored);
            }
            continue;
        }
        if !meta.is_file() || !visited.insert(path.clone()) {
            continue;
        }
        if resolve_safe_user_path(&path.to_string_lossy()).is_err() {
            continue;
        }

        let lower = name.to_ascii_lowercase();
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&name)
            .to_ascii_lowercase();

        let all_words = words.iter().all(|w| {
            lower
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| tok == *w || tok.contains(*w))
        });
        if !all_words && !lower.contains(q) {
            continue;
        }

        let mut score = 0i32;
        if stem == q || lower == q {
            score += 100;
        } else if lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok == q)
        {
            score += 75;
        } else if all_words {
            score += 50;
        } else {
            score += 30;
        }
        if lower.ends_with(".pdf") || lower.ends_with(".docx") || lower.ends_with(".md") {
            score += 15;
        }
        scored.push((score, path));
    }
}

/// Opens a local file (PDF, image, document, media, etc.) cleanly in the OS default viewer
/// using detached stdio (`< 5 ms`, NEVER blocks or hangs like `run_shell("xdg-open ...")`).
pub fn open_local_file_in_viewer(raw_path: &str) -> Result<String, String> {
    let path = resolve_safe_user_path(raw_path)?;
    if !path.exists() {
        return Err(format!("File or folder not found: {}", path.display()));
    }
    let display_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| path.display().to_string());

    info!(target: "jarvis::files", path = %path.display(), "opening local file in default viewer");

    #[cfg(target_os = "linux")]
    {
        let child = crate::os_util::command("xdg-open")
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
        crate::os_util::reap_child_in_background(child);
        return Ok(format!("Opened {display_name} ({})", path.display()));
    }

    #[cfg(target_os = "windows")]
    {
        crate::os_util::shell_open_file_or_uri(&path.to_string_lossy(), None)?;
        return Ok(format!("Opened {display_name} ({})", path.display()));
    }

    #[cfg(target_os = "macos")]
    {
        let child = std::process::Command::new("open")
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
        crate::os_util::reap_child_in_background(child);
        return Ok(format!("Opened {display_name} ({})", path.display()));
    }
}

/// Lists up to 80 entries inside a local directory.
pub fn list_directory(raw_path: &str) -> Result<String, String> {
    let path = if raw_path.trim().is_empty() {
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
    } else {
        resolve_safe_user_path(raw_path)?
    };
    if !path.is_dir() {
        return Err(format!("Directory not found: {}", path.display()));
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(&path)
        .map_err(|e| format!("Failed to read {}: {e}", path.display()))?
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().to_string();
        let meta = entry.metadata().ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        if is_dir {
            entries.push(format!("{name}/"));
        } else {
            entries.push(format!("{name} ({size} B)"));
        }
    }
    entries.sort();
    let total = entries.len();
    let shown: Vec<String> = entries.into_iter().take(80).collect();
    Ok(format!(
        "Directory {} ({total} items):\n{}",
        path.display(),
        shown.join("\n")
    ))
}

/// Creates or overwrites a local UTF-8 file cleanly (creating parent folders automatically).
pub fn write_local_file(raw_path: &str, content: &str) -> Result<String, String> {
    let path = resolve_safe_user_path(raw_path)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create parent directory: {e}"))?;
        }
    }
    fs::write(&path, content).map_err(|e| format!("Failed to write {}: {e}", path.display()))?;
    info!(target: "jarvis::files", path = %path.display(), bytes = content.len(), "wrote local file");
    Ok(format!(
        "Wrote {} ({} bytes).",
        path.display(),
        content.len()
    ))
}

/// Performs an exact find-and-replace edit on an existing local UTF-8 text/code file.
pub fn edit_local_file(
    raw_path: &str,
    target: &str,
    replacement: &str,
) -> Result<String, String> {
    let path = resolve_safe_user_path(raw_path)?;
    if target.is_empty() {
        return Err("Edit target text cannot be empty.".to_string());
    }
    let existing =
        fs::read_to_string(&path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    if !existing.contains(target) {
        return Err(format!(
            "Target text was not found in {}. Read the file first to get the exact text.",
            path.display()
        ));
    }
    let updated = existing.replacen(target, replacement, 1);
    fs::write(&path, &updated).map_err(|e| format!("Failed to save {}: {e}", path.display()))?;
    info!(target: "jarvis::files", path = %path.display(), "edited local file");
    Ok(format!("Edited {} cleanly.", path.display()))
}

/// Runs a bounded shell command asynchronously and returns real exit code + stdout/stderr (`FR-13`).
pub async fn run_shell_command(
    command: &str,
    cwd: Option<&str>,
    timeout_secs: u64,
) -> Result<ShellRunResult, String> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Err("Shell command is empty.".to_string());
    }
    let lower_cmd = trimmed.to_ascii_lowercase();
    if lower_cmd.starts_with("sudo ")
        || lower_cmd.contains(" sudo ")
        || lower_cmd.starts_with("pkexec ")
        || lower_cmd.contains(" pkexec ")
    {
        return Err(
            "Interactive sudo/pkexec password commands cannot run inside background shell. Use user-level commands or built-in app/browser tools instead."
                .to_string(),
        );
    }

    let work_dir = match cwd.map(str::trim).filter(|s| !s.is_empty()) {
        Some(dir) => resolve_safe_user_path(dir)?,
        None => dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")),
    };
    if !work_dir.is_dir() {
        return Err(format!("Working directory not found: {}", work_dir.display()));
    }

    let secs = timeout_secs.clamp(5, 180);
    info!(target: "jarvis::shell", cwd = %work_dir.display(), cmd = %trimmed, secs, "running shell command");

    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = crate::os_util::tokio_command("cmd");
        c.args(["/C", trimmed]);
        c
    };
    #[cfg(not(target_os = "windows"))]
    let mut cmd = {
        let mut c = crate::os_util::tokio_command("sh");
        c.args(["-lc", trimmed]);
        c
    };

    cmd.current_dir(&work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start shell command: {e}"))?;

    match tokio::time::timeout(Duration::from_secs(secs), child.wait_with_output()).await {
        Ok(Ok(output)) => {
            let exit_code = output.status.code().unwrap_or(-1);
            let stdout = truncate_output(&String::from_utf8_lossy(&output.stdout), 4500);
            let stderr = truncate_output(&String::from_utf8_lossy(&output.stderr), 2000);
            debug!(target: "jarvis::shell", exit_code, "shell command finished");
            Ok(ShellRunResult {
                exit_code,
                stdout,
                stderr,
                timed_out: false,
            })
        }
        Ok(Err(e)) => Err(format!("Shell command error: {e}")),
        Err(_) => {
            warn!(target: "jarvis::shell", cmd = %trimmed, "shell command timed out");
            Ok(ShellRunResult {
                exit_code: -1,
                stdout: String::new(),
                stderr: format!("Command timed out after {secs} seconds."),
                timed_out: true,
            })
        }
    }
}

/// Builds safe direct `ffmpeg` argument vectors (ZERO shell interpolation, `ADR-CC-05`).
pub fn build_ffmpeg_args(
    action: &str,
    input: &Path,
    output: &Path,
    start_time: Option<&str>,
    end_time: Option<&str>,
    extra: Option<&str>,
) -> Result<Vec<String>, String> {
    let act = action.trim().to_ascii_lowercase();
    let in_s = input.to_string_lossy().to_string();
    let out_s = output.to_string_lossy().to_string();

    let mut args = vec![
        "-y".to_string(),
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
    ];

    match act.as_str() {
        "trim" | "cut" => {
            if let Some(st) = start_time.map(str::trim).filter(|s| !s.is_empty()) {
                args.extend(["-ss".to_string(), st.to_string()]);
            }
            args.extend(["-i".to_string(), in_s]);
            if let Some(et) = end_time.map(str::trim).filter(|s| !s.is_empty()) {
                args.extend(["-to".to_string(), et.to_string()]);
            }
            args.extend(["-c".to_string(), "copy".to_string(), out_s]);
        }
        "extract_audio" | "audio" => {
            args.extend(["-i".to_string(), in_s, "-vn".to_string()]);
            if out_s.to_ascii_lowercase().ends_with(".mp3") {
                args.extend(["-codec:a".to_string(), "libmp3lame".to_string(), "-q:a".to_string(), "2".to_string()]);
            } else {
                args.extend(["-codec:a".to_string(), "aac".to_string(), "-b:a".to_string(), "192k".to_string()]);
            }
            args.push(out_s);
        }
        "compress" => {
            args.extend([
                "-i".to_string(),
                in_s,
                "-vcodec".to_string(),
                "libx264".to_string(),
                "-crf".to_string(),
                "28".to_string(),
                "-preset".to_string(),
                "fast".to_string(),
                "-acodec".to_string(),
                "aac".to_string(),
                "-b:a".to_string(),
                "128k".to_string(),
                out_s,
            ]);
        }
        "mute" | "remove_audio" => {
            args.extend([
                "-i".to_string(),
                in_s,
                "-c:v".to_string(),
                "copy".to_string(),
                "-an".to_string(),
                out_s,
            ]);
        }
        "resize" | "scale" => {
            let dim = extra
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == ':' || c == '-' || c == 'x'))
                .unwrap_or("1280:-2")
                .replace('x', ":");
            args.extend([
                "-i".to_string(),
                in_s,
                "-vf".to_string(),
                format!("scale={dim}"),
                "-c:a".to_string(),
                "copy".to_string(),
                out_s,
            ]);
        }
        "speed" => {
            let factor: f64 = extra
                .and_then(|s| s.trim().parse::<f64>().ok())
                .unwrap_or(2.0)
                .clamp(0.5, 4.0);
            let pts = format!("{:.3}*PTS", 1.0 / factor);
            let atempo = format!("{:.2}", factor.clamp(0.5, 2.0));
            args.extend([
                "-i".to_string(),
                in_s,
                "-filter_complex".to_string(),
                format!("[0:v]setpts={pts}[v];[0:a]atempo={atempo}[a]"),
                "-map".to_string(),
                "[v]".to_string(),
                "-map".to_string(),
                "[a]".to_string(),
                out_s,
            ]);
        }
        "convert" => {
            args.extend(["-i".to_string(), in_s, out_s]);
        }
        _ => {
            return Err(format!(
                "Unsupported video edit action '{action}'. Supported: trim, extract_audio, compress, mute, resize, speed, convert."
            ));
        }
    }

    Ok(args)
}

/// Runs a verified asynchronous `ffmpeg` media edit across Windows, macOS, and Linux (`FR-13`).
pub async fn edit_video_with_ffmpeg(
    action: &str,
    input_path: &str,
    output_path: &str,
    start_time: Option<&str>,
    end_time: Option<&str>,
    extra: Option<&str>,
) -> Result<String, String> {
    let input = resolve_safe_user_path(input_path)?;
    if !input.is_file() {
        return Err(format!("Input media file not found: {}", input.display()));
    }
    let output = resolve_safe_user_path(output_path)?;
    if let Some(parent) = output.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create output folder: {e}"))?;
        }
    }

    let args = build_ffmpeg_args(action, &input, &output, start_time, end_time, extra)?;
    info!(target: "jarvis::media", action, input = %input.display(), output = %output.display(), "running ffmpeg edit_video");

    let mut cmd = crate::os_util::tokio_command("ffmpeg");
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "ffmpeg is not installed on this machine. Install ffmpeg (e.g. `sudo apt install ffmpeg`, `brew install ffmpeg`, or `winget install Gyan.FFmpeg`) to enable video editing.".to_string()
        } else {
            format!("Failed to start ffmpeg: {e}")
        }
    })?;

    match tokio::time::timeout(Duration::from_secs(300), child.wait_with_output()).await {
        Ok(Ok(out)) => {
            if !out.status.success() {
                let err = truncate_output(&String::from_utf8_lossy(&out.stderr), 1200);
                return Err(format!(
                    "ffmpeg failed (exit {}): {}",
                    out.status.code().unwrap_or(-1),
                    if err.is_empty() { "unknown error" } else { &err }
                ));
            }
            let meta = fs::metadata(&output).map_err(|_| {
                format!(
                    "ffmpeg exited 0 but output file was not created at {}",
                    output.display()
                )
            })?;
            if meta.len() == 0 {
                return Err(format!(
                    "ffmpeg created an empty output file at {}",
                    output.display()
                ));
            }
            let kb = meta.len() / 1024;
            Ok(format!(
                "Video edit ({action}) finished cleanly: {} ({kb} KB).",
                output.display()
            ))
        }
        Ok(Err(e)) => Err(format!("ffmpeg execution error: {e}")),
        Err(_) => Err("Video edit timed out after 5 minutes.".to_string()),
    }
}

/// Delegates a heavy multi-file coding task to the local OpenCode CLI inside `project_dir`.
pub async fn delegate_coding_task(
    prompt: &str,
    project_dir: Option<&str>,
    model: &str,
) -> Result<String, String> {
    let work_dir = match project_dir.map(str::trim).filter(|s| !s.is_empty()) {
        Some(dir) => resolve_safe_user_path(dir)?,
        None => dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")),
    };
    if !work_dir.is_dir() {
        fs::create_dir_all(&work_dir)
            .map_err(|e| format!("Could not create project directory {}: {e}", work_dir.display()))?;
    }
    info!(target: "jarvis::coding", dir = %work_dir.display(), "delegating coding task to OpenCode");
    let (reply, _sid) = crate::providers::opencode::run_turn(model, None, prompt, &work_dir).await?;
    Ok(truncate_output(&reply, 5000))
}

fn truncate_output(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let kept: String = trimmed.chars().take(max_chars).collect();
        format!("{kept}\n...(truncated)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn desktop_entry_parser_resolves_camera_and_strips_exec_placeholders() {
        let sample = "[Desktop Entry]\nType=Application\nName=Camera\nGenericName=Webcam\nKeywords=photo;video;camera;\nExec=snapshot %U\n";
        let entry = parse_desktop_entry(sample).unwrap();
        assert_eq!(entry.name, "Camera");
        assert_eq!(entry.exec_bin, "snapshot");
        assert!(entry.exec_args.is_empty());
    }

    #[test]
    fn secret_path_guard_blocks_ssh_and_env_writes() {
        assert!(resolve_safe_user_path("/home/u/.ssh/id_rsa").is_err());
        assert!(resolve_safe_user_path("/tmp/project/.env").is_err());
        assert!(resolve_safe_user_path("/tmp/safe_notes.md").is_ok());
    }

    #[test]
    fn hotkey_parser_maps_modifiers_and_keys_cleanly() {
        assert_eq!(parse_hotkey_tokens("Ctrl + Shift + T"), vec!["ctrl", "shift", "t"]);
    }

    #[test]
    fn write_and_edit_local_file_roundtrip_and_verification() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("sub/Mohamed_CV.pdf");
        let path_str = file.to_string_lossy().to_string();

        write_local_file(&path_str, "hello world").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "hello world");

        edit_local_file(&path_str, "world", "jarvis").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "hello jarvis");

        let listing = list_directory(&tmp.path().join("sub").to_string_lossy()).unwrap();
        assert!(listing.contains("Mohamed_CV.pdf"));

        let matches =
            find_files_matching("cv", Some(&tmp.path().to_string_lossy())).unwrap();
        assert_eq!(matches.len(), 1);
        assert!(matches[0].ends_with("Mohamed_CV.pdf"));
    }

    #[test]
    fn shell_runner_captures_stdout_and_exit_status() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let res = rt
            .block_on(run_shell_command("echo jarvis_ok", None, 10))
            .unwrap();
        assert_eq!(res.exit_code, 0);
        assert!(res.stdout.contains("jarvis_ok"));
        assert!(!res.timed_out);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cosmic_randr_parser_strips_ansi_and_computes_exact_dual_monitor_layout() {
        let sample = "\x1b[1mHDMI-A-1\x1b[0m \x1b[1;32m(enabled)\x1b[0m\n  Position: \x1b[0m2048,0\n  Scale: \x1b[0m75%\n  Xwayland primary: \x1b[0mfalse\n  Modes:\n    \x1b[35m1360x768\x1b[0m @ 60.015 Hz \x1b[1;35m(current)\x1b[0m\n\x1b[1meDP-2\x1b[0m \x1b[1;32m(enabled)\x1b[0m\n  Position: \x1b[0m0,0\n  Scale: \x1b[0m125%\n  Xwayland primary: \x1b[0mtrue\n  Modes:\n    \x1b[35m2560x1440\x1b[0m @ 165.003 Hz \x1b[1;35m(current)\x1b[0m\n";
        let layout = parse_cosmic_randr(sample).expect("should parse ANSI cosmic-randr");
        assert_eq!(layout.primary_w, 2048);
        assert_eq!(layout.primary_h, 1152);
        assert_eq!(layout.total_w, 3861);
        assert_eq!(layout.total_h, 1152);
        assert_eq!(layout.monitors.len(), 2);

        // Verify exact fractional-scale mapping for HDMI-A-1 (75% scale: 1813x1024 logical -> 1360x768 stream)
        let hdmi = layout.monitors.iter().find(|m| m.x == 2048).unwrap();
        let (lx, ly) = scale_logical_to_stream(2220.0, 619.0, *hdmi, 1360, 768);
        assert!((lx - 129.0).abs() < 1.0, "expected ~129.0, got {lx}");
        assert!((ly - 464.25).abs() < 1.0, "expected ~464.25, got {ly}");

        // Verify exact fractional-scale mapping for eDP-2 (125% scale: 2048x1152 logical -> 2560x1440 stream)
        let edp = layout.monitors.iter().find(|m| m.x == 0).unwrap();
        let (elx, ely) = scale_logical_to_stream(1024.0, 576.0, *edp, 2560, 1440);
        assert!((elx - 1280.0).abs() < 1.0);
        assert!((ely - 720.0).abs() < 1.0);

        // Verify pixel-diff helper
        assert_eq!(compute_frame_diff_pct(&[10, 10, 10, 10], &[10, 10, 10, 10]), 0.0);
        assert_eq!(compute_frame_diff_pct(&[10, 10, 10, 10], &[200, 10, 10, 10]), 25.0);
    }

    #[test]
    fn gridded_screenshot_overlay_draws_valid_jpeg_with_crosshair_in_pure_rust() {
        let tmp = TempDir::new().unwrap();
        let src_png = tmp.path().join("sample.png");
        RgbImage::from_pixel(1600, 800, Rgb([20, 24, 30]))
            .save(&src_png)
            .expect("pure-Rust synthetic PNG save");
        let layout = DisplayLayout {
            primary_x: 0,
            primary_y: 0,
            primary_w: 1600,
            primary_h: 800,
            total_w: 1600,
            total_h: 800,
            monitors: Vec::new(),
        };
        let (bytes, thumb, mime, w, h) = encode_downscaled_jpeg_bytes_with_thumb(
            &src_png,
            layout,
            800,
            78,
            true,
            Some((520, 480)),
        )
        .unwrap();
        assert_eq!(mime, "image/jpeg");
        assert_eq!((w, h), (800, 400));
        assert!(bytes.len() > 2000 && bytes.starts_with(&[0xFF, 0xD8]));
        let thumb = thumb.expect("luma thumb must be produced in same pure-Rust pass");
        assert_eq!(thumb.len(), 160 * 60);
    }

    #[test]
    fn edit_video_builds_safe_ffmpeg_arguments_for_trim_audio_and_compress() {
        let trim = build_ffmpeg_args(
            "trim",
            Path::new("/tmp/in.mp4"),
            Path::new("/tmp/out.mp4"),
            Some("00:00:05"),
            Some("00:00:20"),
            None,
        )
        .unwrap();
        assert!(trim.contains(&"-ss".to_string()));
        assert!(trim.contains(&"00:00:05".to_string()));
        assert!(trim.contains(&"-to".to_string()));
        assert!(trim.contains(&"00:00:20".to_string()));

        let audio = build_ffmpeg_args(
            "extract_audio",
            Path::new("/tmp/in.mp4"),
            Path::new("/tmp/out.mp3"),
            None,
            None,
            None,
        )
        .unwrap();
        assert!(audio.contains(&"-vn".to_string()));
        assert!(audio.contains(&"libmp3lame".to_string()));

        let comp = build_ffmpeg_args(
            "compress",
            Path::new("/tmp/in.mp4"),
            Path::new("/tmp/small.mp4"),
            None,
            None,
            None,
        )
        .unwrap();
        assert!(comp.contains(&"libx264".to_string()));

        assert!(build_ffmpeg_args(
            "bogus_action",
            Path::new("/tmp/in.mp4"),
            Path::new("/tmp/out.mp4"),
            None,
            None,
            None,
        )
        .is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dynamic_desktop_discovery_finds_camera_when_installed() {
        if Path::new("/usr/share/applications/org.gnome.Snapshot.desktop").is_file() {
            let found = find_desktop_app_for_query("camera").expect("should discover Camera app");
            assert_eq!(found.0, "snapshot");
            assert_eq!(found.2, "Camera");
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_native_gdi_capture_and_dll_search_path_work() {
        let tmp = tempfile::tempdir().expect("tempdir");
        crate::os_util::add_dll_search_dir(tmp.path());
        let jpg_path =
            capture_raw_screenshot_file(tmp.path()).expect("Win32 GDI BitBlt capture must succeed");
        let img = image::open(&jpg_path).expect("captured Windows JPEG must decode cleanly");
        assert!(img.width() >= 320 && img.height() >= 240);
    }
}
