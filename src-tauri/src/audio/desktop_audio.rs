//! Cross-OS desktop / recording speaker-audio detector (`ADR-VP-12`).
//!
//! When `listen_to_desktop_audio` is `false` (default), Jarvis automatically
//! suppresses awake mic forwarding (both Gemini Live and STT) while another
//! desktop app (browser video, recording player, media app) is actively playing
//! audio out of the system speakers—preventing acoustic speaker pickup from
//! making Jarvis answer your recordings or videos.
//!
//! CPU budget:
//! - While `Sleeping` OR when `listen_to_desktop_audio == true`: **0% CPU** (no probes).
//! - While `Listening` with `listen_to_desktop_audio == false`: lightweight probe every 350 ms.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tracing::debug;

use crate::audio::AUDIO_GATE_LISTENING;

/// Shared lock-free gate controlling whether external speaker/recording audio
/// pauses Jarvis's awake microphone input.
pub struct DesktopAudioGate {
    allow_desktop_audio: AtomicBool,
    other_app_playing: AtomicBool,
    monitor_started: AtomicBool,
}

impl DesktopAudioGate {
    pub fn new(allow_desktop_audio: bool) -> Self {
        Self {
            allow_desktop_audio: AtomicBool::new(allow_desktop_audio),
            other_app_playing: AtomicBool::new(false),
            monitor_started: AtomicBool::new(false),
        }
    }

    /// Updates the user's setting live without restarting audio capture or Gemini Live.
    pub fn set_allow_desktop_audio(&self, allow: bool) {
        self.allow_desktop_audio.store(allow, Ordering::SeqCst);
        if allow {
            self.other_app_playing.store(false, Ordering::SeqCst);
        }
    }

    /// Returns `true` when mic input should be suppressed because external desktop
    /// audio (a video, recording, or media player) is currently playing on speakers
    /// and the user has `listen_to_desktop_audio = false`.
    #[inline]
    pub fn should_suppress_mic(&self) -> bool {
        !self.allow_desktop_audio.load(Ordering::Relaxed)
            && self.other_app_playing.load(Ordering::Relaxed)
    }

    /// Starts the single lightweight background monitor thread (idempotent).
    pub fn start_monitor(self: &Arc<Self>, audio_gate: Arc<AtomicU8>, stop_flag: Arc<AtomicBool>) {
        if self
            .monitor_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let gate_ref = Arc::clone(self);
        let mut builder = thread::Builder::new().name("jarvis-media-gate".to_string());
        // Keep the full OS default stack (1 MB) on Windows where COM (`CoInitializeEx`)
        // and audio/AV driver hooks can overflow a 256 KB stack (`D-09`).
        #[cfg(not(target_os = "windows"))]
        {
            builder = builder.stack_size(256 * 1024);
        }
        let _ = builder.spawn(move || {
                #[cfg(target_os = "windows")]
                let _com = WinComInit::init();

                let mut prev = false;
                while !stop_flag.load(Ordering::Relaxed) {
                    let allow = gate_ref.allow_desktop_audio.load(Ordering::Relaxed);
                    let state = audio_gate.load(Ordering::Relaxed);

                    // Only probe while awake in Listening mode AND user wants speaker audio ignored.
                    if allow || state != AUDIO_GATE_LISTENING {
                        if prev {
                            prev = false;
                            gate_ref.other_app_playing.store(false, Ordering::Relaxed);
                        }
                        thread::sleep(Duration::from_millis(400));
                        continue;
                    }

                    let playing = detect_other_desktop_audio_playing();
                    if playing != prev {
                        prev = playing;
                        gate_ref.other_app_playing.store(playing, Ordering::Relaxed);
                        debug!(
                            target: "jarvis::audio",
                            other_app_playing = playing,
                            "desktop speaker audio gate changed"
                        );
                    }
                    thread::sleep(Duration::from_millis(450));
                }
            });
    }
}

/// Computes `(peak, rms)` in normalized `[0.0, 1.0]` from raw mono 16-bit little-endian PCM bytes.
#[cfg(any(target_os = "linux", test))]
pub fn pcm16_audio_level(bytes: &[u8]) -> (f32, f32) {
    let mut peak: f32 = 0.0;
    let mut sum_sq: f64 = 0.0;
    let mut count: usize = 0;
    for pair in bytes.chunks_exact(2) {
        let s = i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.0;
        let abs = s.abs();
        if abs > peak {
            peak = abs;
        }
        sum_sq += (s as f64) * (s as f64);
        count += 1;
    }
    if count == 0 {
        return (0.0, 0.0);
    }
    let rms = (sum_sq / count as f64).sqrt() as f32;
    (peak, rms)
}

#[cfg(any(target_os = "linux", test))]
const LINUX_MONITOR_PEAK_THRESHOLD: f32 = 0.015;
#[cfg(any(target_os = "linux", test))]
const LINUX_MONITOR_RMS_THRESHOLD: f32 = 0.005;

#[cfg(target_os = "linux")]
fn monitor_has_audible_audio(monitor_source: &str) -> bool {
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::mpsc;

    // Sample ~80 ms of 8 kHz mono s16le (1,280 bytes) from the speaker sink monitor (`ADR-VP-15`).
    const SAMPLE_BYTES: usize = 1_280;

    let Ok(mut child) = crate::os_util::command("parec")
        .args([
            "--raw",
            "--format=s16le",
            "--rate=8000",
            "--channels=1",
            "--latency-msec=40",
            &format!("--device={monitor_source}"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };

    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return false;
    };

    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
    let _ = thread::Builder::new()
        .name("jarvis-monitor-probe".to_string())
        .stack_size(128 * 1024)
        .spawn(move || {
            let mut buf = vec![0u8; SAMPLE_BYTES];
            let mut filled = 0;
            while filled < SAMPLE_BYTES {
                match stdout.read(&mut buf[filled..]) {
                    Ok(0) => break,
                    Ok(n) => filled += n,
                    Err(_) => break,
                }
            }
            buf.truncate(filled);
            let _ = tx.send(buf);
        });

    let captured = rx.recv_timeout(Duration::from_millis(320)).ok();
    let _ = child.kill();
    let _ = child.wait();

    let Some(bytes) = captured else {
        return false;
    };
    let (peak, rms) = pcm16_audio_level(&bytes);
    peak >= LINUX_MONITOR_PEAK_THRESHOLD || rms >= LINUX_MONITOR_RMS_THRESHOLD
}

#[cfg(target_os = "linux")]
fn detect_other_desktop_audio_playing() -> bool {
    use std::process::Stdio;

    let Ok(sinks_out) = crate::os_util::command("pactl")
        .args(["list", "short", "sinks"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    if !sinks_out.status.success() {
        return false;
    }

    let running_sinks = parse_running_sinks(&String::from_utf8_lossy(&sinks_out.stdout));
    if running_sinks.is_empty() {
        return false;
    }

    let Ok(inputs_out) = crate::os_util::command("pactl")
        .args(["list", "sink-inputs"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    if !inputs_out.status.success() {
        return false;
    }

    let active_sink_names = find_active_external_sink_names(
        &running_sinks,
        &String::from_utf8_lossy(&inputs_out.stdout),
        std::process::id(),
    );
    if active_sink_names.is_empty() {
        return false;
    }

    // Verify real audible audio is actually playing on the speaker monitor (`ADR-VP-15`),
    // so silent always-open streams like `opencode` (`miniaudio:0`) never mute the mic.
    for sink_name in active_sink_names {
        if monitor_has_audible_audio(&format!("{sink_name}.monitor")) {
            return true;
        }
    }
    false
}

/// Parses `pactl list short sinks` and returns `(sink_id, sink_name)` pairs currently `RUNNING`.
#[cfg(any(target_os = "linux", test))]
pub fn parse_running_sinks(raw: &str) -> Vec<(String, String)> {
    let mut sinks = Vec::new();
    for line in raw.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 5 && cols.last().copied() == Some("RUNNING") {
            sinks.push((cols[0].to_string(), cols[1].to_string()));
        }
    }
    sinks
}

/// Parses `pactl list short sinks` and returns numeric sink IDs currently `RUNNING`.
#[cfg(any(target_os = "linux", test))]
pub fn parse_running_sink_ids(raw: &str) -> Vec<String> {
    parse_running_sinks(raw)
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

/// Returns the unique `sink_name`s for `RUNNING` sinks that have at least one uncorked,
/// unmuted external playback stream (excluding Jarvis TTS and dummy speech-dispatcher).
#[cfg(any(target_os = "linux", test))]
pub fn find_active_external_sink_names(
    running_sinks: &[(String, String)],
    raw: &str,
    self_pid: u32,
) -> Vec<String> {
    let sink_ids: Vec<String> = running_sinks.iter().map(|(id, _)| id.clone()).collect();
    let matched_ids = collect_active_external_sink_ids(&sink_ids, raw, self_pid);
    let mut names = Vec::new();
    for (id, name) in running_sinks {
        if matched_ids.iter().any(|m| m == id) && !names.iter().any(|n| n == name) {
            names.push(name.clone());
        }
    }
    names
}

/// Parses `pactl list sink-inputs` and returns `true` if ANY uncorked, unmuted playback stream
/// from an external app (excluding Jarvis's own TTS and system dummy speech-dispatcher) is active
/// on a `RUNNING` output sink.
#[cfg(any(target_os = "linux", test))]
pub fn parse_running_external_sink_inputs(
    running_sinks: &[String],
    raw: &str,
    self_pid: u32,
) -> bool {
    !collect_active_external_sink_ids(running_sinks, raw, self_pid).is_empty()
}

#[cfg(any(target_os = "linux", test))]
fn collect_active_external_sink_ids(
    running_sinks: &[String],
    raw: &str,
    self_pid: u32,
) -> Vec<String> {
    if running_sinks.is_empty() {
        return Vec::new();
    }

    #[derive(Default)]
    struct InputBlock {
        sink: String,
        corked: bool,
        muted: bool,
        app_name: String,
        binary: String,
        pid: Option<u32>,
    }

    fn is_external_active(b: &InputBlock, running_sinks: &[String], self_pid: u32) -> bool {
        if b.sink.is_empty() || b.corked || b.muted {
            return false;
        }
        if !running_sinks.iter().any(|s| s == &b.sink) {
            return false;
        }
        if b.pid == Some(self_pid) {
            return false;
        }
        let bin = b.binary.to_ascii_lowercase();
        let name = b.app_name.to_ascii_lowercase();
        const IGNORED_BINS: &[&str] = &[
            "sd_dummy",
            "speech-dispatcher",
            "paplay",
            "ffplay",
            "pw-cat",
            "pw-play",
            "jarvis",
        ];
        if IGNORED_BINS.iter().any(|ig| bin == *ig || bin.ends_with(&format!("/{ig}"))) {
            return false;
        }
        if name.contains("speech-dispatcher")
            || name.contains("jarvis")
            || name == "paplay"
            || name == "pulseaudio playback"
        {
            return false;
        }
        true
    }

    let mut cur: Option<InputBlock> = None;
    let mut matched = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Sink Input #") {
            if let Some(prev) = cur.take() {
                if is_external_active(&prev, running_sinks, self_pid) {
                    matched.push(prev.sink);
                }
            }
            cur = Some(InputBlock::default());
            continue;
        }
        let Some(ref mut blk) = cur else {
            continue;
        };
        if let Some(rest) = trimmed.strip_prefix("Sink:") {
            blk.sink = rest.trim().to_string();
        } else if let Some(rest) = trimmed.strip_prefix("Corked:") {
            blk.corked = rest.trim().eq_ignore_ascii_case("yes");
        } else if let Some(rest) = trimmed.strip_prefix("Mute:") {
            blk.muted = rest.trim().eq_ignore_ascii_case("yes");
        } else if let Some(rest) = trimmed.strip_prefix("application.name =") {
            blk.app_name = rest.trim().trim_matches('"').to_string();
        } else if let Some(rest) = trimmed.strip_prefix("application.process.binary =") {
            blk.binary = rest.trim().trim_matches('"').to_string();
        } else if let Some(rest) = trimmed.strip_prefix("application.process.id =") {
            blk.pid = rest.trim().trim_matches('"').parse::<u32>().ok();
        }
    }

    if let Some(last) = cur {
        if is_external_active(&last, running_sinks, self_pid) {
            matched.push(last.sink);
        }
    }
    matched
}

#[cfg(target_os = "windows")]
struct WinComInit(bool);

#[cfg(target_os = "windows")]
impl WinComInit {
    fn init() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.0 == 0 || hr.0 == 1)
    }
}

#[cfg(target_os = "windows")]
impl Drop for WinComInit {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

/// Native Windows 10/11 WASAPI render endpoint peak meter (`< 0.1 ms`, zero subprocesses).
#[cfg(target_os = "windows")]
fn detect_other_desktop_audio_playing() -> bool {
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

    unsafe {
        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return false;
        };
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) else {
            return false;
        };
        let Ok(meter): Result<IAudioMeterInformation, _> = device.Activate(CLSCTX_ALL, None)
        else {
            return false;
        };
        let Ok(peak) = meter.GetPeakValue() else {
            return false;
        };
        peak > 0.008
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn detect_other_desktop_audio_playing() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_audio_parser_ignores_suspended_sinks_dummy_and_jarvis_tts() {
        let suspended = "57\talsa_output.analog\tPipeWire\ts32le 2ch 48000Hz\tSUSPENDED\n";
        assert!(parse_running_sink_ids(suspended).is_empty());

        let running_str = "57\talsa_output.analog\tPipeWire\ts32le 2ch 48000Hz\tRUNNING\n";
        let running = parse_running_sink_ids(running_str);
        assert_eq!(running, vec!["57".to_string()]);

        let only_dummy_and_tts = r#"
Sink Input #192
	Sink: 57
	Corked: no
	Mute: no
	Properties:
		application.name = "speech-dispatcher-dummy"
		application.process.binary = "sd_dummy"
		application.process.id = "110596"
Sink Input #205
	Sink: 57
	Corked: no
	Mute: no
	Properties:
		application.name = "paplay"
		application.process.binary = "paplay"
		application.process.id = "5555"
"#;
        assert!(!parse_running_external_sink_inputs(
            &running,
            only_dummy_and_tts,
            9999
        ));
    }

    #[test]
    fn desktop_audio_parser_detects_active_browser_or_recording_and_ignores_paused() {
        let running = vec!["57".to_string()];

        let firefox_playing = r#"
Sink Input #210
	Sink: 57
	Corked: no
	Mute: no
	Properties:
		application.name = "Firefox"
		application.process.binary = "firefox-bin"
		application.process.id = "8903"
"#;
        assert!(parse_running_external_sink_inputs(
            &running,
            firefox_playing,
            9999
        ));

        let firefox_paused = r#"
Sink Input #210
	Sink: 57
	Corked: yes
	Mute: no
	Properties:
		application.name = "Firefox"
		application.process.binary = "firefox-bin"
		application.process.id = "8903"
"#;
        assert!(!parse_running_external_sink_inputs(
            &running,
            firefox_paused,
            9999
        ));
    }

    #[test]
    fn pcm16_audio_level_distinguishes_silent_open_streams_from_audible_media() {
        let silence = vec![0u8; 1_280];
        let (peak, rms) = pcm16_audio_level(&silence);
        assert!(peak < LINUX_MONITOR_PEAK_THRESHOLD);
        assert!(rms < LINUX_MONITOR_RMS_THRESHOLD);

        let mut speech = Vec::with_capacity(1_280);
        for i in 0..640 {
            let sample = ((i as f32 * 0.25).sin() * 3500.0) as i16;
            speech.extend_from_slice(&sample.to_le_bytes());
        }
        let (peak2, rms2) = pcm16_audio_level(&speech);
        assert!(peak2 >= LINUX_MONITOR_PEAK_THRESHOLD);
        assert!(rms2 >= LINUX_MONITOR_RMS_THRESHOLD);
    }
}
