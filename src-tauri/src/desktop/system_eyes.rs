//! Real-time System Eyes telemetry (`< 25 ms`, `0 MB` resident RAM).
//!
//! Reads live grouped CPU usage, RAM usage, CPU package temperature, and battery
//! directly from OS interfaces so Jarvis can truthfully answer questions like
//! "what is taking so much usage on my laptop?" or "why is my fan loud?" in real time.

use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(not(target_os = "windows"))]
use std::process::Command;

/// Aggregated live CPU & RAM footprint for one logical desktop application.
#[derive(Clone, Debug, PartialEq)]
pub struct AppUsage {
    pub name: String,
    pub cpu_percent: f32,
    pub ram_mb: f32,
}

/// Complete live hardware & process snapshot captured in `< 25 ms`.
#[derive(Clone, Debug, Default)]
pub struct SystemEyesReport {
    pub mem_used_gb: f32,
    pub mem_total_gb: f32,
    pub swap_used_gb: f32,
    pub cpu_temp_c: Option<f32>,
    pub battery: Option<(u8, String)>,
    pub top_cpu: Vec<AppUsage>,
    pub top_ram: Vec<AppUsage>,
}

/// Maps raw OS process `comm` names into clean human-readable application groups
/// (e.g. Firefox + `Isolated Web Co` + `WebExtensions` -> `"Firefox"`).
pub fn normalize_process_group(comm: &str) -> String {
    let trimmed = comm.trim();
    let lower = trimmed.to_ascii_lowercase();

    if lower.starts_with("firefox")
        || lower.starts_with("isolated web")
        || lower.starts_with("webextensions")
        || lower == "web content"
        || lower == "rdd process"
        || lower == "privileged cont"
    {
        return "Firefox".to_string();
    }
    if lower == "code" || lower.starts_with("code-") {
        return "VS Code".to_string();
    }
    if lower.starts_with("chrome") || lower.starts_with("google-chrome") || lower.starts_with("chromium") {
        return "Chrome".to_string();
    }
    if lower == "msedge" || lower.starts_with("msedge") {
        return "Microsoft Edge".to_string();
    }
    if lower == "windowsterminal" || lower == "wt" || lower == "windows_terminal" {
        return "Terminal".to_string();
    }
    if lower == "explorer" {
        return "File Explorer".to_string();
    }
    if lower.starts_with("brave") {
        return "Brave".to_string();
    }
    if lower == "discord" {
        return "Discord".to_string();
    }
    if lower == "jarvis" || lower.starts_with("webkit") {
        return "Jarvis".to_string();
    }
    if lower.starts_with("opencode") {
        return "OpenCode".to_string();
    }
    if lower == "cosmic-comp" {
        return "COSMIC Desktop".to_string();
    }
    if lower.starts_with("cosmic-term") {
        return "Terminal".to_string();
    }
    if lower.starts_with("cosmic-files") {
        return "Files".to_string();
    }
    if lower == "agy" {
        return "Antigravity".to_string();
    }
    if lower == "spotify" {
        return "Spotify".to_string();
    }
    if lower == "obsidian" {
        return "Obsidian".to_string();
    }
    if lower == "ollama" {
        return "Ollama".to_string();
    }
    if lower == "rustc" || lower == "cargo" {
        return "Rust Compiler".to_string();
    }

    if trimmed.is_empty() {
        "System".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Captures a complete live snapshot of system CPU, RAM, temperature, battery, and top apps.
pub fn inspect_system_eyes() -> SystemEyesReport {
    let (mem_used_gb, mem_total_gb, swap_used_gb) = read_memory_stats();
    let cpu_temp_c = read_cpu_temperature_c();
    let battery = read_battery_status();
    let (top_cpu, top_ram) = read_grouped_top_apps();

    SystemEyesReport {
        mem_used_gb,
        mem_total_gb,
        swap_used_gb,
        cpu_temp_c,
        battery,
        top_cpu,
        top_ram,
    }
}

fn read_memory_stats() -> (f32, f32, f32) {
    #[cfg(target_os = "linux")]
    if let Ok(meminfo) = fs::read_to_string("/proc/meminfo") {
        let mut total_kb = 0u64;
        let mut avail_kb = 0u64;
        let mut swap_total_kb = 0u64;
        let mut swap_free_kb = 0u64;

        for line in meminfo.lines() {
            let parse_val = |rest: &str| -> u64 {
                rest.split_whitespace()
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0)
            };
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                total_kb = parse_val(rest);
            } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
                avail_kb = parse_val(rest);
            } else if let Some(rest) = line.strip_prefix("SwapTotal:") {
                swap_total_kb = parse_val(rest);
            } else if let Some(rest) = line.strip_prefix("SwapFree:") {
                swap_free_kb = parse_val(rest);
            }
        }
        let used_gb = total_kb.saturating_sub(avail_kb) as f32 / 1_048_576.0;
        let total_gb = total_kb as f32 / 1_048_576.0;
        let swap_gb = swap_total_kb.saturating_sub(swap_free_kb) as f32 / 1_048_576.0;
        return (used_gb, total_gb, swap_gb);
    }
    #[cfg(target_os = "windows")]
    {
        use std::mem::size_of;
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

        unsafe {
            let mut status: MEMORYSTATUSEX = std::mem::zeroed();
            status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut status).is_ok() {
                let total_kb = status.ullTotalPhys / 1024;
                let avail_kb = status.ullAvailPhys / 1024;
                let ram_used_kb = total_kb.saturating_sub(avail_kb);
                let commit_used_kb = status
                    .ullTotalPageFile
                    .saturating_sub(status.ullAvailPageFile)
                    / 1024;
                let swap_kb = commit_used_kb.saturating_sub(ram_used_kb);
                return (
                    ram_used_kb as f32 / 1_048_576.0,
                    total_kb as f32 / 1_048_576.0,
                    swap_kb as f32 / 1_048_576.0,
                );
            }
        }
    }
    (0.0, 0.0, 0.0)
}

fn read_cpu_temperature_c() -> Option<f32> {
    #[cfg(target_os = "linux")]
    {
        let mut preferred_temp: Option<f32> = None;
        let mut fallback_max: Option<f32> = None;

        if let Ok(entries) = fs::read_dir("/sys/class/thermal") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.starts_with("thermal_zone") {
                    continue;
                }
                let kind = fs::read_to_string(entry.path().join("type"))
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                let raw_temp = fs::read_to_string(entry.path().join("temp"))
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok());
                let Some(millideg) = raw_temp else { continue };
                let deg = millideg / 1000.0;
                if !(15.0..=115.0).contains(&deg) {
                    continue;
                }

                if kind.contains("x86_pkg") || kind.contains("tcpu") || kind.contains("coretemp") {
                    preferred_temp = Some(preferred_temp.map_or(deg, |p| p.max(deg)));
                } else {
                    fallback_max = Some(fallback_max.map_or(deg, |p| p.max(deg)));
                }
            }
        }
        return preferred_temp.or(fallback_max);
    }

    #[cfg(not(target_os = "linux"))]
    None
}

fn read_battery_status() -> Option<(u8, String)> {
    #[cfg(target_os = "linux")]
    if let Ok(entries) = fs::read_dir("/sys/class/power_supply") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("BAT") {
                continue;
            }
            let cap = fs::read_to_string(entry.path().join("capacity"))
                .ok()
                .and_then(|s| s.trim().parse::<u8>().ok())?;
            let status = fs::read_to_string(entry.path().join("status"))
                .unwrap_or_else(|_| "Unknown".to_string())
                .trim()
                .to_string();
            return Some((cap, status));
        }
    }
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

        unsafe {
            let mut sps: SYSTEM_POWER_STATUS = std::mem::zeroed();
            if GetSystemPowerStatus(&mut sps).is_ok()
                && sps.BatteryFlag != 128
                && sps.BatteryLifePercent != 255
            {
                let status = if sps.BatteryFlag & 8 != 0 {
                    "Charging"
                } else if sps.ACLineStatus == 1 {
                    "Plugged in"
                } else {
                    "Discharging"
                };
                return Some((sps.BatteryLifePercent.min(100), status.to_string()));
            }
        }
    }
    None
}

/// Returns `(lowercase_exe_stem, pid)` for all running processes on Windows via Toolhelp32.
#[cfg(target_os = "windows")]
pub fn list_windows_processes() -> Vec<(String, u32)> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut out = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe = String::from_utf16_lossy(&entry.szExeFile[..end]);
                let stem = exe
                    .strip_suffix(".exe")
                    .or_else(|| exe.strip_suffix(".EXE"))
                    .unwrap_or(&exe)
                    .to_ascii_lowercase();
                if !stem.is_empty() {
                    out.push((stem, entry.th32ProcessID));
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    out
}

/// Groups live process CPU & RAM totals by application.
fn read_grouped_top_apps() -> (Vec<AppUsage>, Vec<AppUsage>) {
    #[allow(unused_mut)]
    let mut grouped: HashMap<String, (f32, f32)> = HashMap::new();

    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
        };

        for (stem, pid) in list_windows_processes() {
            if pid <= 4
                || matches!(
                    stem.as_str(),
                    "system" | "registry" | "idle" | "memory compression" | "secure system"
                )
            {
                continue;
            }
            unsafe {
                let handle = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
                    false,
                    pid,
                )
                .or_else(|_| OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid));
                let Ok(h) = handle else { continue };
                let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
                counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
                if GetProcessMemoryInfo(h, &mut counters, counters.cb).is_ok() {
                    let ram_mb = counters.WorkingSetSize as f32 / (1024.0 * 1024.0);
                    if ram_mb >= 1.0 {
                        let group = normalize_process_group(&stem);
                        let entry = grouped.entry(group).or_insert((0.0, 0.0));
                        entry.1 += ram_mb;
                    }
                }
                let _ = CloseHandle(h);
            }
        }
        // CPU per-process deltas are not sampled on Windows; keep top_cpu empty so spoken
        // summaries never claim idle CPU usage (`FR-13` truthful reporting).
        let mut top_ram: Vec<AppUsage> = grouped
            .into_iter()
            .map(|(name, (_, ram_mb))| AppUsage {
                name,
                cpu_percent: 0.0,
                ram_mb,
            })
            .collect();
        top_ram.sort_by(|a, b| {
            b.ram_mb
                .partial_cmp(&a.ram_mb)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        top_ram.truncate(4);
        return (Vec::new(), top_ram);
    }

    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(out) = Command::new("ps")
            .args(["-eo", "pcpu=,rss=,comm="])
            .output()
        {
            if out.status.success() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                for line in stdout.lines() {
                    let mut parts = line.split_whitespace();
                    let Some(cpu_s) = parts.next() else { continue };
                    let Some(rss_s) = parts.next() else { continue };
                    let comm_parts: Vec<&str> = parts.collect();
                    if comm_parts.is_empty() {
                        continue;
                    }
                    let comm = comm_parts.join(" ");
                    let cpu: f32 = cpu_s.parse().unwrap_or(0.0);
                    let rss_kb: f32 = rss_s.parse().unwrap_or(0.0);
                    let group = normalize_process_group(&comm);
                    let entry = grouped.entry(group).or_insert((0.0, 0.0));
                    entry.0 += cpu;
                    entry.1 += rss_kb / 1024.0;
                }
            }
        }

        let all: Vec<AppUsage> = grouped
            .into_iter()
            .map(|(name, (cpu_percent, ram_mb))| AppUsage {
                name,
                cpu_percent,
                ram_mb,
            })
            .collect();

        let mut top_cpu = all.clone();
        top_cpu.sort_by(|a, b| {
            b.cpu_percent
                .partial_cmp(&a.cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        top_cpu.truncate(4);

        let mut top_ram = all;
        top_ram.sort_by(|a, b| {
            b.ram_mb
                .partial_cmp(&a.ram_mb)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        top_ram.truncate(4);

        (top_cpu, top_ram)
    }
}

fn format_ram_human(mb: f32) -> String {
    if mb >= 1024.0 {
        format!("{:.1} gigabytes", mb / 1024.0)
    } else {
        format!("{} megabytes", mb.round() as u32)
    }
}

fn format_ram_short(mb: f32) -> String {
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{} MB", mb.round() as u32)
    }
}

impl SystemEyesReport {
    /// Formats a rich, natural spoken answer for live usage/fan/RAM/CPU/battery questions.
    pub fn format_spoken_summary(&self, topic: &str) -> String {
        let t = topic.trim().to_ascii_lowercase();

        if t.contains("battery") {
            return match &self.battery {
                Some((cap, status)) => format!("Your battery is at {cap} percent and {status}."),
                None => "No battery sensor is detected on this machine.".to_string(),
            };
        }

        let mut sentences = Vec::new();

        if t.contains("ram") || t.contains("memory") {
            if self.mem_total_gb > 0.0 {
                sentences.push(format!(
                    "You are using {:.1} out of {:.1} gigabytes of RAM.",
                    self.mem_used_gb, self.mem_total_gb
                ));
            }
            let top: Vec<String> = self
                .top_ram
                .iter()
                .take(3)
                .map(|a| format!("{} at {}", a.name, format_ram_human(a.ram_mb)))
                .collect();
            if !top.is_empty() {
                sentences.push(format!("The biggest memory users are {}.", top.join(", ")));
            }
            return sentences.join(" ");
        }

        // Full usage / CPU / fan diagnostic summary
        let top_cpu_parts: Vec<String> = self
            .top_cpu
            .iter()
            .take(3)
            .filter(|a| a.cpu_percent >= 1.0)
            .map(|a| {
                format!(
                    "{} using {:.0} percent CPU and {}",
                    a.name,
                    a.cpu_percent,
                    format_ram_human(a.ram_mb)
                )
            })
            .collect();

        if !top_cpu_parts.is_empty() {
            sentences.push(format!(
                "Right now the heaviest apps on your laptop are {}.",
                top_cpu_parts.join(", ")
            ));
        } else if !self.top_ram.is_empty() && cfg!(target_os = "linux") {
            let top_ram_parts: Vec<String> = self
                .top_ram
                .iter()
                .take(3)
                .map(|a| format!("{} using {}", a.name, format_ram_human(a.ram_mb)))
                .collect();
            sentences.push(format!(
                "CPU is mostly idle, and the biggest memory users are {}.",
                top_ram_parts.join(", ")
            ));
        } else if !self.top_ram.is_empty() {
            let top_ram_parts: Vec<String> = self
                .top_ram
                .iter()
                .take(3)
                .map(|a| format!("{} using {}", a.name, format_ram_human(a.ram_mb)))
                .collect();
            sentences.push(format!(
                "The biggest memory users right now are {}.",
                top_ram_parts.join(", ")
            ));
        }

        if self.mem_total_gb > 0.0 {
            let temp_note = match self.cpu_temp_c {
                Some(c) => format!(", and your CPU temperature is {:.0} degrees Celsius", c),
                None => String::new(),
            };
            sentences.push(format!(
                "Total memory is {:.1} out of {:.1} gigabytes{temp_note}.",
                self.mem_used_gb, self.mem_total_gb
            ));
        } else if let Some(c) = self.cpu_temp_c {
            sentences.push(format!("Your CPU temperature is {:.0} degrees Celsius.", c));
        }

        if sentences.is_empty() {
            "Your system looks calm and healthy right now.".to_string()
        } else {
            sentences.join(" ")
        }
    }

    /// Compact 1-line summary injected into the AI system prompt on every turn.
    pub fn format_compact_for_prompt(&self) -> String {
        let top_list: Vec<String> = if self.top_cpu.is_empty() {
            self.top_ram
                .iter()
                .take(3)
                .map(|a| format!("{} ({})", a.name, format_ram_short(a.ram_mb)))
                .collect()
        } else {
            self.top_cpu
                .iter()
                .take(3)
                .map(|a| format!("{} ({:.0}% CPU, {})", a.name, a.cpu_percent, format_ram_short(a.ram_mb)))
                .collect()
        };
        let temp = self
            .cpu_temp_c
            .map(|c| format!(", CPU temp {:.0}C", c))
            .unwrap_or_default();
        let batt = self
            .battery
            .as_ref()
            .map(|(c, s)| format!(", Battery {c}% ({s})"))
            .unwrap_or_default();
        format!(
            "RAM {:.1}/{:.1} GB{temp}{batt}; Top apps: {}",
            self.mem_used_gb,
            self.mem_total_gb,
            if top_list.is_empty() {
                "none".to_string()
            } else {
                top_list.join(", ")
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_grouping_merges_firefox_tabs_and_vscode() {
        assert_eq!(normalize_process_group("firefox-bin"), "Firefox");
        assert_eq!(normalize_process_group("Isolated Web Co"), "Firefox");
        assert_eq!(normalize_process_group("WebExtensions"), "Firefox");
        assert_eq!(normalize_process_group("code"), "VS Code");
        assert_eq!(normalize_process_group("WebKitWebProces"), "Jarvis");
    }

    #[test]
    fn system_eyes_live_report_includes_real_memory_and_top_apps() {
        let report = inspect_system_eyes();
        let spoken = report.format_spoken_summary("usage");
        assert!(!spoken.is_empty());
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            assert!(report.mem_total_gb > 0.5);
            assert!(!report.top_ram.is_empty());
        }
    }
}
