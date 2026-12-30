//! Opt-in 16 kHz mono `f32` microphone capture and PCM preprocessing.
//!
//! Raw 100 ms (`1600`-sample) slices are delivered over a bounded channel to the
//! keyword spotter and discarded immediately after scoring—no audio is persisted
//! to disk, and the underlying capture stream remains closed unless enabled.

#[cfg(not(target_os = "windows"))]
use std::io::Read;
use std::process::Child;
#[cfg(not(target_os = "windows"))]
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
#[cfg(not(target_os = "windows"))]
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};
#[cfg(not(target_os = "windows"))]
use std::thread;
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};
#[cfg(not(target_os = "windows"))]
use tracing::{debug, info, warn};

/// Discovered OS audio input device (microphone).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct InputDevice {
    pub id: String,
    pub name: String,
}

/// Lists real audio input devices (excluding loopback `.monitor` sources).
pub fn list_input_devices() -> Vec<InputDevice> {
    #[cfg(target_os = "windows")]
    {
        return crate::audio::win_audio::list_input_devices_win();
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        Vec::new()
    }

    #[cfg(target_os = "linux")]
    {
        let Ok(output) = crate::os_util::command("pactl").args(["list", "sources"]).output() else {
            return Vec::new();
        };
        if !output.status.success() {
            return Vec::new();
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut devices = Vec::new();
        let mut current_name: Option<String> = None;

        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("Name:") {
                current_name = Some(rest.trim().to_string());
            } else if let Some(rest) = trimmed.strip_prefix("Description:") {
                if let Some(id) = current_name.take() {
                    if !id.ends_with(".monitor") {
                        let desc = rest.trim();
                        devices.push(InputDevice {
                            name: if desc.is_empty() { id.clone() } else { desc.to_string() },
                            id,
                        });
                    }
                }
            }
        }
        devices
    }
}

/// Returns the friendly name of the currently active OS default input device (`ADR-VP-14`)
/// so the UI shows e.g. `"System Default (USB-MIC Mono)"` matching the user's OS Sound Settings.
pub fn get_default_input_device_name() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        return crate::audio::win_audio::default_input_device_name_win();
    }

    #[cfg(target_os = "linux")]
    {
        let out = crate::os_util::command("pactl")
            .arg("get-default-source")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let default_id = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if default_id.is_empty() {
            return None;
        }
        let devices = list_input_devices();
        if let Some(found) = devices.into_iter().find(|d| d.id == default_id) {
            return Some(found.name);
        }
        return Some(default_id);
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

/// Target sample rate expected by Sherpa-ONNX KWS models.
pub const TARGET_SAMPLE_RATE: u32 = 16_000;
/// 100 ms slice at 16 kHz mono.
pub const CHUNK_SAMPLES: usize = 1_600;
/// Bounded queue depth (~1.6 s max RAM buffer; stale slices drop cleanly on backpressure).
const CHANNEL_CAPACITY: usize = 16;

/// Converts interleaved multi-channel PCM samples to mono by averaging channels.
pub fn downmix_to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    let frames = interleaved.len() / channels;
    let mut mono = Vec::with_capacity(frames);
    let inv = 1.0 / channels as f32;
    for frame in interleaved.chunks_exact(channels) {
        let sum: f32 = frame.iter().copied().sum();
        mono.push(sum * inv);
    }
    mono
}

/// Linearly resamples mono f32 PCM from `from_rate` to `to_rate`.
pub fn resample_linear(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == 0 || to_rate == 0 {
        return Vec::new();
    }
    if from_rate == to_rate {
        return input.to_vec();
    }

    let ratio = from_rate as f64 / to_rate as f64;
    let out_len = ((input.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);

    for i in 0..out_len {
        let src_pos = i as f64 * ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - idx as f64) as f32;
        let s0 = input[idx.min(input.len() - 1)];
        let s1 = input[(idx + 1).min(input.len() - 1)];
        out.push(s0 + (s1 - s0) * frac);
    }

    out
}

/// Accumulates arbitrary PCM buffers into fixed-size 100 ms (`CHUNK_SAMPLES`) chunks.
pub struct AudioChunker {
    chunk_size: usize,
    pending: Vec<f32>,
}

impl AudioChunker {
    pub fn new(chunk_size: usize) -> Self {
        Self {
            chunk_size: chunk_size.max(1),
            pending: Vec::with_capacity(chunk_size * 2),
        }
    }

    pub fn push(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        self.pending.extend_from_slice(samples);
        let mut ready = Vec::new();
        while self.pending.len() >= self.chunk_size {
            let chunk: Vec<f32> = self.pending.drain(..self.chunk_size).collect();
            ready.push(chunk);
        }
        ready
    }
}

/// Active microphone capture handle that guarantees clean termination on [`Self::stop`].
pub struct MicCaptureStream {
    stop_flag: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    reader_thread: Option<JoinHandle<()>>,
}

impl MicCaptureStream {
    /// Opens the selected (or default) system microphone and returns a handle plus a bounded
    /// receiver of 16 kHz mono `f32` PCM chunks (`1600` samples = 100 ms each).
    pub fn start(
        stop_flag: Arc<AtomicBool>,
        input_device: Option<&str>,
    ) -> Result<(Self, Receiver<Vec<f32>>), String> {
        let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(CHANNEL_CAPACITY);

        #[cfg(target_os = "windows")]
        {
            let device = input_device
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let handle = crate::audio::win_audio::start_wasapi_capture(
                device,
                Arc::clone(&stop_flag),
                tx,
            )?;
            return Ok((
                Self {
                    stop_flag,
                    child: Arc::new(Mutex::new(None)),
                    reader_thread: Some(handle.join),
                },
                rx,
            ));
        }

        #[cfg(not(target_os = "windows"))]
        {
        let (mut child, format_kind) = spawn_platform_capture_process(input_device)?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Failed to attach stdout pipe to microphone capture process".to_string())?;

        let child_arc = Arc::new(Mutex::new(Some(child)));
        let thread_stop = Arc::clone(&stop_flag);
        let thread_child = Arc::clone(&child_arc);

        let reader_thread = thread::Builder::new()
            .name("jarvis-mic-capture".to_string())
            .spawn(move || {
                read_capture_loop(stdout, format_kind, tx, thread_stop, thread_child);
            })
            .map_err(|e| format!("Failed to spawn microphone reader thread: {e}"))?;

        Ok((
            Self {
                stop_flag,
                child: child_arc,
                reader_thread: Some(reader_thread),
            },
            rx,
        ))
        }
    }

    /// Stops microphone capture and kills the underlying stream handle immediately.
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut proc) = guard.take() {
                let _ = proc.kill();
                let _ = proc.wait();
            }
        }
        if let Some(join) = self.reader_thread.take() {
            let _ = join.join();
        }
    }
}

impl Drop for MicCaptureStream {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(not(target_os = "windows"))]
#[derive(Clone, Copy, Debug)]
enum CaptureSampleFormat {
    F32Le,
    I16Le,
}

#[cfg(not(target_os = "windows"))]
fn spawn_platform_capture_process(
    input_device: Option<&str>,
) -> Result<(Child, CaptureSampleFormat), String> {
    #[cfg(target_os = "linux")]
    {
        // If a previously pinned device ID is no longer connected (e.g., unplugged USB mic
        // or headset), fall back cleanly to the active OS default source (`ADR-VP-14`).
        let requested = input_device.map(str::trim).filter(|s| !s.is_empty());
        let device = match requested {
            Some(id) => {
                let available = list_input_devices();
                if available.is_empty() || available.iter().any(|d| d.id == id) {
                    Some(id)
                } else {
                    warn!(
                        target: "jarvis::capture",
                        device = id,
                        "pinned input device not found; following system default input instead"
                    );
                    None
                }
            }
            None => None,
        };

        let mut pw_args: Vec<String> = vec![
            "--raw".into(),
            "--format".into(),
            "f32".into(),
            "--rate".into(),
            "16000".into(),
            "--channels".into(),
            "1".into(),
            "--latency".into(),
            "40ms".into(),
        ];
        if let Some(dev) = device {
            pw_args.push("--target".into());
            pw_args.push(dev.to_string());
        }
        pw_args.push("-".into());

        let mut parec_args: Vec<String> = vec![
            "--raw".into(),
            "--format=float32le".into(),
            "--rate=16000".into(),
            "--channels=1".into(),
            "--latency-msec=40".into(),
        ];
        if let Some(dev) = device {
            parec_args.push(format!("--device={dev}"));
        }

        let arecord_args: Vec<String> = vec![
            "-q".into(),
            "-t".into(),
            "raw".into(),
            "-f".into(),
            "S16_LE".into(),
            "-r".into(),
            "16000".into(),
            "-c".into(),
            "1".into(),
            "-".into(),
        ];

        // Prefer `parec` FIRST for both System Default (follows PipeWire/PulseAudio `@DEFAULT_SOURCE@`
        // live whenever the user switches mic/headset in OS Sound Settings!) and explicit `pactl` sources.
        let candidates: Vec<(&str, Vec<String>, CaptureSampleFormat)> = vec![
            ("parec", parec_args, CaptureSampleFormat::F32Le),
            ("pw-record", pw_args, CaptureSampleFormat::F32Le),
            ("arecord", arecord_args, CaptureSampleFormat::I16Le),
        ];

        for (bin, args, fmt) in candidates {
            match crate::os_util::command(bin)
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(child) => {
                    info!(
                        target: "jarvis::capture",
                        backend = bin,
                        device = device.unwrap_or("system-default"),
                        "opened microphone capture stream"
                    );
                    return Ok((child, fmt));
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(err) => {
                    warn!(target: "jarvis::capture", backend = bin, error = %err, "capture backend failed to start");
                    continue;
                }
            }
        }

        Err(
            "No microphone capture backend found (expected PipeWire `pw-record`, PulseAudio `parec`, or ALSA `arecord`)."
                .to_string(),
        )
    }

    #[cfg(not(target_os = "linux"))]
    {
        Err(
            "Native microphone capture on this OS requires enabling the platform audio backend."
                .to_string(),
        )
    }
}

#[cfg(not(target_os = "windows"))]
fn read_capture_loop<R: Read>(
    mut reader: R,
    format: CaptureSampleFormat,
    tx: SyncSender<Vec<f32>>,
    stop_flag: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
) {
    let bytes_per_sample = match format {
        CaptureSampleFormat::F32Le => 4,
        CaptureSampleFormat::I16Le => 2,
    };
    let mut raw_buf = vec![0u8; CHUNK_SAMPLES * bytes_per_sample];
    let mut pending_bytes: Vec<u8> = Vec::with_capacity(CHUNK_SAMPLES * bytes_per_sample + 8);
    let mut chunker = AudioChunker::new(CHUNK_SAMPLES);
    let mut decoded = Vec::with_capacity(CHUNK_SAMPLES);
    let mut hpf = HighPassFilter::new(80.0, TARGET_SAMPLE_RATE as f32);

    while !stop_flag.load(Ordering::SeqCst) {
        match reader.read(&mut raw_buf) {
            Ok(0) => {
                debug!(target: "jarvis::capture", "microphone stream reached EOF");
                break;
            }
            Ok(n) => {
                pending_bytes.extend_from_slice(&raw_buf[..n]);
                let usable = (pending_bytes.len() / bytes_per_sample) * bytes_per_sample;
                if usable == 0 {
                    continue;
                }

                decoded.clear();
                match format {
                    CaptureSampleFormat::F32Le => {
                        for chunk in pending_bytes[..usable].chunks_exact(4) {
                            let sample = f32::from_le_bytes([
                                chunk[0], chunk[1], chunk[2], chunk[3],
                            ]);
                            decoded.push(if sample.is_finite() { sample } else { 0.0 });
                        }
                    }
                    CaptureSampleFormat::I16Le => {
                        for chunk in pending_bytes[..usable].chunks_exact(2) {
                            let sample = i16::from_le_bytes([chunk[0], chunk[1]]);
                            decoded.push(sample as f32 / 32768.0);
                        }
                    }
                }
                pending_bytes.drain(..usable);

                for mut frame in chunker.push(&decoded) {
                    hpf.process_in_place(&mut frame);
                    // Drop oldest/overflow slices cleanly under backpressure rather than accumulating RAM.
                    let _ = tx.try_send(frame);
                }
            }
            Err(err) => {
                if !stop_flag.load(Ordering::SeqCst) {
                    warn!(target: "jarvis::capture", error = %err, "microphone read failed");
                }
                break;
            }
        }
    }

    if let Ok(mut guard) = child.lock() {
        if let Some(mut proc) = guard.take() {
            let _ = proc.kill();
            let _ = proc.wait();
        }
    }
}

/// Continuous 1st-order high-pass filter (~80 Hz cutoff @ 16 kHz).
///
/// Removes USB microphone DC offsets (e.g. `-0.022`) and low-frequency laptop fan
/// rumble smoothly across 100 ms chunk boundaries with zero clicks or syllable distortion.
pub struct HighPassFilter {
    alpha: f32,
    prev_x: f32,
    prev_y: f32,
}

impl HighPassFilter {
    pub fn new(cutoff_hz: f32, sample_rate_hz: f32) -> Self {
        let rc = 1.0 / (2.0 * std::f32::consts::PI * cutoff_hz.max(1.0));
        let dt = 1.0 / sample_rate_hz.max(1.0);
        let alpha = rc / (rc + dt);
        Self {
            alpha,
            prev_x: 0.0,
            prev_y: 0.0,
        }
    }

    pub fn process_in_place(&mut self, samples: &mut [f32]) {
        for s in samples.iter_mut() {
            let x = *s;
            let y = self.alpha * (self.prev_y + x - self.prev_x);
            self.prev_x = x;
            self.prev_y = y;
            *s = y.clamp(-1.0, 1.0);
        }
    }
}

/// Stateful streaming linear resampler that preserves phase across arbitrary chunk sizes.
///
/// Used by WASAPI capture/playback where device mix formats arrive in driver-chosen
/// packet sizes (typically 48 kHz -> 16 kHz or 22.05 kHz -> 48 kHz).
pub struct LinearResampler {
    from_rate: u32,
    to_rate: u32,
    step: f64,
    pos: f64,
    pending: Vec<f32>,
}

impl LinearResampler {
    pub fn new(from_rate: u32, to_rate: u32) -> Self {
        let to = to_rate.max(1);
        Self {
            from_rate,
            to_rate,
            step: from_rate as f64 / to as f64,
            pos: 0.0,
            pending: Vec::new(),
        }
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if input.is_empty() || self.from_rate == 0 || self.to_rate == 0 {
            return Vec::new();
        }
        if self.from_rate == self.to_rate {
            return input.to_vec();
        }
        self.pending.extend_from_slice(input);
        let mut out = Vec::with_capacity((input.len() as f64 / self.step + 2.0) as usize);
        while self.pos + 1.0 < self.pending.len() as f64 {
            let i = self.pos.floor() as usize;
            let frac = (self.pos - i as f64) as f32;
            out.push(self.pending[i] * (1.0 - frac) + self.pending[i + 1] * frac);
            self.pos += self.step;
        }
        // Keep at least one anchor sample at index 0 so phase interpolation stays continuous.
        let consumed = (self.pos.floor() as usize).min(self.pending.len().saturating_sub(1));
        if consumed > 0 {
            self.pending.drain(..consumed);
            self.pos -= consumed as f64;
        }
        out
    }

    /// Emits any trailing fractional-step samples at end of stream and resets state.
    pub fn flush(&mut self) -> Vec<f32> {
        if self.pending.is_empty() || self.from_rate == self.to_rate {
            self.pending.clear();
            self.pos = 0.0;
            return Vec::new();
        }
        let last = self.pending.len() - 1;
        let mut out = Vec::new();
        while self.pos <= last as f64 {
            let i = (self.pos.floor() as usize).min(last);
            let next = (i + 1).min(last);
            let frac = (self.pos - i as f64) as f32;
            out.push(self.pending[i] * (1.0 - frac) + self.pending[next] * frac);
            self.pos += self.step;
        }
        self.pending.clear();
        self.pos = 0.0;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmix_stereo_averages_channels() {
        let stereo = [1.0_f32, -1.0, 0.5, 0.5, 0.2, 0.8];
        let mono = downmix_to_mono(&stereo, 2);
        assert_eq!(mono.len(), 3);
        assert!((mono[0] - 0.0).abs() < 1e-6);
        assert!((mono[1] - 0.5).abs() < 1e-6);
        assert!((mono[2] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn resample_48k_to_16k_produces_expected_length() {
        let input = vec![0.25_f32; 4_800];
        let output = resample_linear(&input, 48_000, 16_000);
        assert_eq!(output.len(), 1_600);
        assert!((output[0] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn high_pass_filter_removes_dc_offset_and_preserves_speech() {
        let mut hpf = HighPassFilter::new(80.0, 16_000.0);
        // Constant -0.025 DC bias (like real USB-MIC hardware) should decay near 0 cleanly.
        let mut dc = vec![-0.025_f32; 3200];
        hpf.process_in_place(&mut dc);
        assert!(dc.last().unwrap().abs() < 0.001);

        // 400 Hz speech tone riding on top of DC bias should pass through strongly.
        let mut tone: Vec<f32> = (0..1600)
            .map(|i| -0.025 + 0.10 * (2.0 * std::f32::consts::PI * 400.0 * i as f32 / 16_000.0).sin())
            .collect();
        hpf.process_in_place(&mut tone);
        let peak = tone[800..].iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(peak > 0.085, "expected 400 Hz speech tone to pass through, got peak={peak}");
    }

    #[test]
    fn chunker_emits_exact_100ms_slices() {
        let mut chunker = AudioChunker::new(CHUNK_SAMPLES);
        assert!(chunker.push(&vec![0.0; 1_000]).is_empty());
        let emitted = chunker.push(&vec![1.0; 2_200]);
        assert_eq!(emitted.len(), 2);
        assert_eq!(emitted[0].len(), CHUNK_SAMPLES);
        assert_eq!(emitted[1].len(), CHUNK_SAMPLES);
    }

    #[test]
    fn streaming_resampler_preserves_dc_and_length_across_irregular_chunks() {
        let mut rs = LinearResampler::new(48_000, 16_000);
        let mut total_out = 0usize;
        let total_in = 791usize * 137;
        for _ in 0..137 {
            let out = rs.process(&vec![0.5_f32; 791]);
            total_out += out.len();
            for v in &out {
                assert!((v - 0.5).abs() < 1e-4, "DC signal distorted by chunk boundary: {v}");
            }
        }
        total_out += rs.flush().len();
        let expected = (total_in as f64 * 16_000.0 / 48_000.0).round() as usize;
        assert!((total_out as isize - expected as isize).abs() <= 2);
    }
}
