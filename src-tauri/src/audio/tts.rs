//! Offline Piper text-to-speech discovery, synthesis, and cancellable playback.
//!
//! Voices are discovered dynamically from `voices/<voice-id>/` (requiring both
//! an `.onnx` model and matching `.onnx.json` metadata file). Playback runs
//! through a thread-safe handle that halts audio immediately on cancellation.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
#[cfg(target_os = "linux")]
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::audio::TtsEngine;

const DEFAULT_PIPER_SAMPLE_RATE: u32 = 22_050;

/// Metadata for a discovered Piper offline voice pack.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoicePack {
    pub id: String,
    pub name: String,
    pub onnx_path: String,
    pub config_path: String,
    pub sample_rate: u32,
}

#[derive(Deserialize)]
struct PiperVoiceConfig {
    #[serde(default)]
    audio: Option<PiperAudioSection>,
}

#[derive(Deserialize)]
struct PiperAudioSection {
    #[serde(default)]
    sample_rate: Option<u32>,
}

/// Scans `voices/<voice-id>/` for valid Piper voice packs containing BOTH one
/// `.onnx` model and one `.onnx.json` config file. Incomplete folders are ignored.
pub fn discover_voices(voices_dir: &Path) -> Vec<VoicePack> {
    let Ok(entries) = fs::read_dir(voices_dir) else {
        return Vec::new();
    };

    let mut voices = Vec::new();

    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let Some(id) = dir.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
            continue;
        };

        let Ok(files) = fs::read_dir(&dir) else {
            continue;
        };

        let mut onnx_path: Option<PathBuf> = None;
        let mut config_path: Option<PathBuf> = None;

        for file in files.flatten() {
            let p = file.path();
            if !p.is_file() {
                continue;
            }
            let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if fname.ends_with(".onnx.json") {
                config_path = Some(p);
            } else if fname.ends_with(".onnx") {
                onnx_path = Some(p);
            }
        }

        let (Some(onnx), Some(cfg)) = (onnx_path, config_path) else {
            debug!(
                target: "jarvis::tts",
                folder = %id,
                "ignoring incomplete voice folder (requires both .onnx and .onnx.json)"
            );
            continue;
        };

        let sample_rate = read_sample_rate(&cfg).unwrap_or(DEFAULT_PIPER_SAMPLE_RATE);
        voices.push(VoicePack {
            name: format_voice_display_name(&id),
            id,
            onnx_path: onnx.to_string_lossy().to_string(),
            config_path: cfg.to_string_lossy().to_string(),
            sample_rate,
        });
    }

    voices.sort_by(|a, b| a.id.cmp(&b.id));
    voices
}

fn read_sample_rate(config_path: &Path) -> Option<u32> {
    let raw = fs::read_to_string(config_path).ok()?;
    let parsed: PiperVoiceConfig = serde_json::from_str(&raw).ok()?;
    parsed.audio.and_then(|a| a.sample_rate)
}

fn format_voice_display_name(id: &str) -> String {
    // e.g. "en_US-ryan-medium" -> "en_US · Ryan (medium)"
    let parts: Vec<&str> = id.split('-').collect();
    if parts.len() == 3 {
        let mut chars = parts[1].chars();
        let speaker = match chars.next() {
            Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
            None => parts[1].to_string(),
        };
        return format!("{} · {} ({})", parts[0], speaker, parts[2]);
    }
    id.to_string()
}

/// Ensures Piper `.onnx.json` configs remain compatible with the bundled Piper C++
/// binary, which requires every `phoneme_id_map` key to be a single Unicode codepoint.
/// Newer HuggingFace voices include diphthongs like `"aɪ"` alongside single codepoints;
/// filtering multi-codepoint keys into a sibling `.compat.json` fixes synthesis cleanly.
fn prepare_piper_config(config_path: &str) -> Result<String, String> {
    let raw = fs::read_to_string(config_path)
        .map_err(|e| format!("Failed to read Piper config {config_path}: {e}"))?;
    let mut parsed: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| format!("Failed to parse Piper config {config_path}: {e}"))?;

    let needs_sanitize = parsed
        .get("phoneme_id_map")
        .and_then(|m| m.as_object())
        .map(|map| map.keys().any(|k| k.chars().count() != 1))
        .unwrap_or(false);

    if !needs_sanitize {
        return Ok(config_path.to_string());
    }

    if let Some(map) = parsed
        .get_mut("phoneme_id_map")
        .and_then(|m| m.as_object_mut())
    {
        map.retain(|k, _| k.chars().count() == 1);
    }

    let compat_path = PathBuf::from(format!("{config_path}.compat.json"));
    let out = serde_json::to_string(&parsed)
        .map_err(|e| format!("Failed to serialize sanitized Piper config: {e}"))?;
    fs::write(&compat_path, out)
        .map_err(|e| format!("Failed to write {}: {e}", compat_path.display()))?;

    Ok(compat_path.to_string_lossy().to_string())
}

/// Offline Piper TTS engine backed by a discovered [`VoicePack`].
pub struct PiperTtsEngine {
    voice: VoicePack,
}

impl PiperTtsEngine {
    pub fn from_voice_pack(voice: VoicePack) -> Result<Self, String> {
        if !Path::new(&voice.onnx_path).is_file() || !Path::new(&voice.config_path).is_file() {
            return Err(format!(
                "Voice '{}' files are missing on disk — click Download Default Assets in Settings",
                voice.id
            ));
        }
        Ok(Self { voice })
    }

    fn find_piper_binary(&self) -> Option<PathBuf> {
        let voice_parent = Path::new(&self.voice.onnx_path)
            .parent()
            .and_then(Path::parent);

        if let Some(voices_root) = voice_parent {
            for candidate in [
                voices_root.join("piper/piper.exe"),
                voices_root.join("piper/piper"),
                voices_root.join("piper.exe"),
                voices_root.join("piper"),
            ] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }

        for bin in ["piper", "piper-tts"] {
            if crate::os_util::command(bin)
                .arg("--version")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
            {
                return Some(PathBuf::from(bin));
            }
        }

        None
    }
}

impl TtsEngine for PiperTtsEngine {
    fn synthesize(&self, text: &str) -> Result<(Vec<f32>, u32), String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok((Vec::new(), self.voice.sample_rate));
        }

        let piper_bin = self.find_piper_binary().ok_or_else(|| {
            format!(
                "Piper voice '{}' is downloaded, but the `piper` TTS runtime binary was not found in PATH or the voices/ folder.",
                self.voice.id
            )
        })?;

        let config_path = prepare_piper_config(&self.voice.config_path)?;

        let mut cmd = crate::os_util::command(&piper_bin);
        cmd.args([
            "--model",
            &self.voice.onnx_path,
            "--config",
            &config_path,
            "--length_scale",
            "0.90",
            "--output-raw",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        // Ensure bundled shared libraries (libespeak-ng, libonnxruntime) resolve cleanly.
        if let Some(piper_dir) = piper_bin.parent() {
            if piper_dir.is_dir() {
                #[cfg(target_os = "linux")]
                cmd.env("LD_LIBRARY_PATH", piper_dir);
                let espeak_data = piper_dir.join("espeak-ng-data");
                if espeak_data.is_dir() {
                    cmd.arg("--espeak_data").arg(espeak_data);
                }
            }
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start Piper TTS ({}): {e}", piper_bin.display()))?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(trimmed.as_bytes())
                .map_err(|e| format!("Failed to send text to Piper TTS: {e}"))?;
            let _ = stdin.write_all(b"\n");
        }

        let output = child
            .wait_with_output()
            .map_err(|e| format!("Failed waiting on Piper TTS synthesis: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("Piper TTS synthesis failed: {}", stderr.trim()));
        }

        // Piper `--output-raw` produces signed 16-bit little-endian mono PCM.
        // Add a short 40 ms clean pre-roll and 140 ms tail; Bluetooth/DAC wake-up
        // dither is injected dynamically at playback time in `PlaybackHandle`.
        let lead_silence = ((self.voice.sample_rate as usize) * 4) / 100;
        let tail_silence = ((self.voice.sample_rate as usize) * 14) / 100;
        let mut samples = Vec::with_capacity(lead_silence + output.stdout.len() / 2 + tail_silence);
        samples.resize(lead_silence, 0.0_f32);
        for pair in output.stdout.chunks_exact(2) {
            let sample = i16::from_le_bytes([pair[0], pair[1]]);
            samples.push(sample as f32 / 32768.0);
        }
        samples.resize(samples.len() + tail_silence, 0.0_f32);

        Ok((samples, self.voice.sample_rate))
    }
}

/// Splits a multi-sentence reply into natural spoken sentences so Piper TTS
/// can start speaking sentence #1 immediately (~80 ms) while synthesizing the rest.
pub fn split_sentences_for_streaming(text: &str) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = trimmed.chars().collect();
    let len = chars.len();

    for i in 0..len {
        let ch = chars[i];
        current.push(ch);
        let is_term = matches!(ch, '.' | '!' | '?');
        let next_is_space_or_end = i + 1 == len || chars[i + 1].is_whitespace();
        if is_term && next_is_space_or_end && current.trim().len() >= 12 {
            // Avoid splitting abbreviations like "Mr." or "Dr." or decimals like "7.5".
            let prev_is_digit = i > 0 && chars[i - 1].is_ascii_digit();
            let next_is_digit = i + 1 < len && chars[i + 1].is_ascii_digit();
            if !(ch == '.' && prev_is_digit && next_is_digit) {
                chunks.push(current.trim().to_string());
                current.clear();
            }
        }
    }
    if !current.trim().is_empty() {
        chunks.push(current.trim().to_string());
    }
    chunks
}

/// Control handle stored in `PlaybackHandle` so `stop()` can halt playback from any thread.
enum ActiveSinkControl {
    #[cfg(target_os = "linux")]
    Process(Child),
    #[cfg(target_os = "windows")]
    Wasapi(Arc<AtomicBool>),
}

impl ActiveSinkControl {
    fn kill(&mut self) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Process(proc) => {
                let _ = proc.kill();
                let _ = proc.wait();
            }
            #[cfg(target_os = "windows")]
            Self::Wasapi(flag) => {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }
}

/// Local per-utterance writer that feeds the active platform audio sink.
enum PlatformPlayer {
    #[cfg(target_os = "linux")]
    Process {
        stdin: std::process::ChildStdin,
        expects_i16: bool,
        byte_buf: Vec<u8>,
    },
    #[cfg(target_os = "windows")]
    Wasapi(crate::audio::win_audio::WasapiOutputHandle),
}

impl PlatformPlayer {
    fn open(sample_rate: u32) -> Result<(Self, ActiveSinkControl), String> {
        #[cfg(target_os = "windows")]
        {
            let handle = crate::audio::win_audio::start_wasapi_playback(sample_rate)?;
            let cancel = handle.cancel_flag();
            return Ok((Self::Wasapi(handle), ActiveSinkControl::Wasapi(cancel)));
        }

        #[cfg(target_os = "linux")]
        {
            let (mut child, expects_i16) = spawn_platform_player(sample_rate)?;
            let stdin = child
                .stdin
                .take()
                .ok_or_else(|| "Failed to open audio player stdin pipe".to_string())?;
            let slice_len = ((sample_rate as usize) / 25).max(256);
            Ok((
                Self::Process {
                    stdin,
                    expects_i16,
                    byte_buf: Vec::with_capacity(slice_len * 4),
                },
                ActiveSinkControl::Process(child),
            ))
        }
    }

    fn write_samples(&mut self, chunk: &[f32]) -> io::Result<()> {
        match self {
            #[cfg(target_os = "linux")]
            Self::Process {
                stdin,
                expects_i16,
                byte_buf,
            } => {
                byte_buf.clear();
                if *expects_i16 {
                    for &s in chunk {
                        let clamped = s.clamp(-1.0, 1.0);
                        let pcm = (clamped * 32767.0) as i16;
                        byte_buf.extend_from_slice(&pcm.to_le_bytes());
                    }
                } else {
                    for &s in chunk {
                        byte_buf.extend_from_slice(&s.to_le_bytes());
                    }
                }
                stdin.write_all(byte_buf)
            }
            #[cfg(target_os = "windows")]
            Self::Wasapi(handle) => handle
                .write_samples(chunk)
                .map_err(|e| io::Error::new(io::ErrorKind::BrokenPipe, e)),
        }
    }

    /// Gracefully closes input and waits for queued audio to finish draining.
    fn finish(self, active_sink: &Arc<Mutex<Option<ActiveSinkControl>>>) {
        match self {
            #[cfg(target_os = "linux")]
            Self::Process { stdin, .. } => {
                drop(stdin);
                let control = active_sink.lock().ok().and_then(|mut g| g.take());
                if let Some(ActiveSinkControl::Process(mut child)) = control {
                    let _ = child.wait();
                }
            }
            #[cfg(target_os = "windows")]
            Self::Wasapi(handle) => {
                if let Ok(mut g) = active_sink.lock() {
                    g.take();
                }
                handle.finish();
            }
        }
    }
}

/// Thread-safe, immediately cancellable audio playback handle.
#[derive(Clone, Default)]
pub struct PlaybackHandle {
    generation: Arc<AtomicU64>,
    cancelled: Arc<AtomicBool>,
    active_sink: Arc<Mutex<Option<ActiveSinkControl>>>,
    last_played_at: Arc<Mutex<Option<Instant>>>,
}

impl PlaybackHandle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` while Piper/Gemini REST TTS is actively playing on speakers OR within
    /// the `750 ms` post-playback acoustic echo decay window (`ADR-LV-10`).
    pub fn is_playing_or_echo_tail(&self) -> bool {
        if self
            .active_sink
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false)
        {
            return true;
        }
        self.last_played_at
            .lock()
            .ok()
            .and_then(|g| *g)
            .map(|t| t.elapsed() < Duration::from_millis(750))
            .unwrap_or(false)
    }

    /// Immediately stops any in-flight speech playback (< 50 ms halt).
    pub fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.cancelled.store(true, Ordering::SeqCst);

        if let Ok(mut guard) = self.active_sink.lock() {
            if let Some(mut sink) = guard.take() {
                sink.kill();
                info!(target: "jarvis::tts", "halted active speech playback immediately");
            }
        }
    }

    fn register_sink(&self, control: ActiveSinkControl) -> Result<(), String> {
        let mut guard = self
            .active_sink
            .lock()
            .map_err(|_| "PlaybackHandle lock poisoned".to_string())?;
        if let Some(mut previous) = guard.replace(control) {
            previous.kill();
        }
        Ok(())
    }

    /// Bluetooth headsets suspend or hardware-mute on pure zeros; inject tiny comfort dither.
    fn comfort_dither(&self, sample_rate: u32) -> Vec<f32> {
        let sink_was_idle = self
            .last_played_at
            .lock()
            .ok()
            .and_then(|g| *g)
            .map(|t| t.elapsed() > Duration::from_secs(2))
            .unwrap_or(true);
        let wakeup_ms: usize = if sink_was_idle { 300 } else { 60 };
        let wakeup_samples = (sample_rate as usize * wakeup_ms) / 1000;
        let mut out = Vec::with_capacity(wakeup_samples);
        let mut lfsr: u32 = 0x1357_9BDF;
        for _ in 0..wakeup_samples {
            lfsr ^= lfsr << 13;
            lfsr ^= lfsr >> 17;
            lfsr ^= lfsr << 5;
            out.push(((lfsr as f32 / u32::MAX as f32) * 2.0 - 1.0) * 0.0012);
        }
        out
    }

    /// Plays mono f32 PCM samples synchronously on the caller's thread.
    /// Returns `Ok(true)` if playback was cancelled mid-utterance, `Ok(false)` if finished naturally.
    pub fn play_blocking(&self, samples: &[f32], sample_rate: u32) -> Result<bool, String> {
        if samples.is_empty() {
            return Ok(false);
        }

        let ticket = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.cancelled.store(false, Ordering::SeqCst);

        let (mut player, control) = PlatformPlayer::open(sample_rate)?;
        self.register_sink(control)?;

        let dither = self.comfort_dither(sample_rate);
        let slice_len = ((sample_rate as usize) / 25).max(256);
        let mut cancelled_midway = false;

        for chunk in dither.chunks(slice_len) {
            if self.is_cancelled(ticket) {
                cancelled_midway = true;
                break;
            }
            if player.write_samples(chunk).is_err() {
                cancelled_midway = self.is_cancelled(ticket);
                break;
            }
        }
        if !cancelled_midway {
            for chunk in samples.chunks(slice_len) {
                if self.is_cancelled(ticket) {
                    cancelled_midway = true;
                    break;
                }
                if player.write_samples(chunk).is_err() {
                    cancelled_midway = self.is_cancelled(ticket);
                    break;
                }
            }
        }

        if cancelled_midway || self.is_cancelled(ticket) {
            self.kill_active_sink();
            player.finish(&self.active_sink);
            return Ok(true);
        }

        player.finish(&self.active_sink);
        if let Ok(mut guard) = self.last_played_at.lock() {
            *guard = Some(Instant::now());
        }
        Ok(self.is_cancelled(ticket))
    }

    /// Plays a stream of pre-synthesized sentence PCM slices over ONE continuous audio sink
    /// so Jarvis starts speaking sentence #1 immediately (~80 ms) with zero gaps between
    /// sentences and instant `< 50 ms` cancellation (`P-4`).
    pub fn play_streaming_sentences(
        &self,
        rx: std::sync::mpsc::Receiver<Result<(Vec<f32>, u32), String>>,
        on_start: impl FnOnce(),
    ) -> Result<bool, String> {
        let first = match rx.recv() {
            Ok(Ok(item)) => item,
            Ok(Err(err)) => return Err(err),
            Err(_) => return Ok(false),
        };
        let (first_samples, sample_rate) = first;
        if first_samples.is_empty() {
            return Ok(false);
        }

        let ticket = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.cancelled.store(false, Ordering::SeqCst);

        let (mut player, control) = PlatformPlayer::open(sample_rate)?;
        self.register_sink(control)?;

        on_start();

        let dither = self.comfort_dither(sample_rate);
        let slice_len = ((sample_rate as usize) / 25).max(256);
        let active_sink = Arc::clone(&self.active_sink);
        let mut aborted = false;

        let mut write_pcm = |pcm_samples: &[f32]| -> bool {
            for chunk in pcm_samples.chunks(slice_len) {
                if self.is_cancelled(ticket) {
                    return true;
                }
                if player.write_samples(chunk).is_err() {
                    return true;
                }
            }
            false
        };

        if write_pcm(&dither) || write_pcm(&first_samples) {
            aborted = true;
        }

        if !aborted {
            for next_item in rx {
                if self.is_cancelled(ticket) {
                    aborted = true;
                    break;
                }
                match next_item {
                    Ok((seg_samples, _)) => {
                        if !seg_samples.is_empty() && write_pcm(&seg_samples) {
                            aborted = true;
                            break;
                        }
                    }
                    Err(err) => {
                        warn!(target: "jarvis::tts", error = %err, "sentence synthesis error during stream");
                        break;
                    }
                }
            }
        }

        if aborted || self.is_cancelled(ticket) {
            self.kill_active_sink();
            player.finish(&active_sink);
            return Ok(true);
        }

        player.finish(&active_sink);
        if let Ok(mut guard) = self.last_played_at.lock() {
            *guard = Some(Instant::now());
        }

        Ok(self.is_cancelled(ticket))
    }

    fn is_cancelled(&self, ticket: u64) -> bool {
        self.cancelled.load(Ordering::SeqCst) || self.generation.load(Ordering::SeqCst) != ticket
    }

    fn kill_active_sink(&self) {
        if let Ok(mut guard) = self.active_sink.lock() {
            if let Some(mut sink) = guard.take() {
                sink.kill();
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn spawn_platform_player(sample_rate: u32) -> Result<(Child, bool), String> {
    {
        let rate_str = sample_rate.to_string();
        let rate_arg = format!("--rate={rate_str}");
        // Prefer `paplay` (PipeWire-Pulse) first because it cleanly upmixes mono
        // speech to stereo Bluetooth headsets (e.g. bluez5 sinks) and speakers.
        let candidates: &[(&str, Vec<&str>, bool)] = &[
            (
                "paplay",
                vec![
                    "--raw",
                    "--format=s16le",
                    &rate_arg,
                    "--channels=1",
                    "--latency-msec=100",
                ],
                true,
            ),
            (
                "pw-play",
                vec![
                    "--raw",
                    "--format",
                    "s16",
                    "--rate",
                    &rate_str,
                    "--channels",
                    "1",
                    "-",
                ],
                true,
            ),
            (
                "aplay",
                vec!["-q", "-t", "raw", "-f", "S16_LE", "-r", &rate_str, "-c", "1"],
                true,
            ),
        ];

        for (bin, args, expects_i16) in candidates {
            match crate::os_util::command(bin)
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(child) => {
                    debug!(target: "jarvis::tts", backend = bin, sample_rate, "opened audio playback sink");
                    return Ok((child, *expects_i16));
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => {
                    warn!(target: "jarvis::tts", backend = bin, error = %err, "audio playback backend failed");
                    continue;
                }
            }
        }

        Err("No audio playback backend found (expected `pw-play`, `paplay`, or `aplay`).".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn voice_discovery_finds_piper_onnx_pairs() {
        let tmp = TempDir::new().unwrap();
        let ryan = tmp.path().join("en_US-ryan-medium");
        fs::create_dir_all(&ryan).unwrap();
        fs::write(ryan.join("en_US-ryan-medium.onnx"), b"fake-onnx").unwrap();
        fs::write(
            ryan.join("en_US-ryan-medium.onnx.json"),
            r#"{"audio": {"sample_rate": 22050}}"#,
        )
        .unwrap();

        let voices = discover_voices(tmp.path());
        assert_eq!(voices.len(), 1);
        assert_eq!(voices[0].id, "en_US-ryan-medium");
        assert_eq!(voices[0].sample_rate, 22_050);
    }

    #[test]
    fn voice_discovery_ignores_incomplete_folders() {
        let tmp = TempDir::new().unwrap();

        // Only .onnx without .onnx.json
        let missing_json = tmp.path().join("broken-no-json");
        fs::create_dir_all(&missing_json).unwrap();
        fs::write(missing_json.join("voice.onnx"), b"onnx").unwrap();

        // Only .onnx.json without .onnx
        let missing_onnx = tmp.path().join("broken-no-onnx");
        fs::create_dir_all(&missing_onnx).unwrap();
        fs::write(missing_onnx.join("voice.onnx.json"), b"{}").unwrap();

        // Empty folder
        fs::create_dir_all(tmp.path().join("empty")).unwrap();

        let voices = discover_voices(tmp.path());
        assert!(voices.is_empty());
    }

    #[test]
    fn playback_handle_stop_is_idempotent() {
        let handle = PlaybackHandle::new();
        handle.stop();
        handle.stop();
    }
}
