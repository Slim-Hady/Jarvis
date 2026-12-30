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
        let _ = thread::Builder::new()
            .name("jarvis-media-gate".to_string())
            .stack_size(256 * 1024)
            .spawn(move || {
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
                    thread::sleep(Duration::from_millis(350));
                }
            });
    }
}

#[cfg(target_os = "linux")]
fn detect_other_desktop_audio_playing() -> bool {
    use std::process::{Command, Stdio};

    let Ok(sinks_out) = Command::new("pactl")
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

    let running_sinks = parse_running_sink_ids(&String::from_utf8_lossy(&sinks_out.stdout));
    if running_sinks.is_empty() {
        return false;
    }

    let Ok(inputs_out) = Command::new("pactl")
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

    parse_running_external_sink_inputs(
        &running_sinks,
        &String::from_utf8_lossy(&inputs_out.stdout),
        std::process::id(),
    )
}

/// Parses `pactl list short sinks` and returns numeric sink IDs currently `RUNNING`.
#[cfg(any(target_os = "linux", test))]
pub fn parse_running_sink_ids(raw: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for line in raw.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 5 && cols.last().copied() == Some("RUNNING") {
            ids.push(cols[0].to_string());
        }
    }
    ids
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
    if running_sinks.is_empty() {
        return false;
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

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Sink Input #") {
            if let Some(prev) = cur.take() {
                if is_external_active(&prev, running_sinks, self_pid) {
                    return true;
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
            return true;
        }
    }
    false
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
}
