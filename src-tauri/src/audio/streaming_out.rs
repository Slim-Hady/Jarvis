//! Cross-OS low-latency streaming 24 kHz 16-bit LE mono PCM audio sink (`ADR-LV-05`).
//!
//! Designed specifically for real-time Gemini Live (`models/gemini-live-1`) audio output:
//! - Accepts arbitrary 24 kHz s16le PCM byte chunks continuously without per-sentence process restarts.
//! - Discards empty or `<= 4`-byte all-zero leading PCM chunks before opening the sink
//!   (per `gemini-live-api-dev` best practice #8).
//! - Instant `< 10 ms` `interrupt()` flush on user barge-in (`serverContent.interrupted`) or Stop.
//! - Works across Linux (`paplay` / `pw-play` / `aplay`), Windows (native WASAPI 24 kHz), and macOS.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::{debug, warn};

pub const LIVE_OUTPUT_SAMPLE_RATE: u32 = 24_000;
const BYTES_PER_SECOND: u64 = (LIVE_OUTPUT_SAMPLE_RATE as u64) * 2; // 16-bit mono = 48,000 B/s
/// Post-playback acoustic echo-decay tail (`ADR-LV-10`): covers speaker reverb +
/// PipeWire/WASAPI DAC drain + `parec` (40 ms) + 100 ms mic chunker so Jarvis never
/// hears its own voice tail even with open speakers or `listen_to_desktop_audio = true`.
const ECHO_TAIL_MS: u64 = 750;
/// Startup buffer pad added when opening a cold OS audio sink (`paplay`/WASAPI).
const COLD_SINK_PAD_MS: u64 = 160;

enum SinkCmd {
    Pcm(Vec<u8>),
    EndTurn,
    Interrupt,
    Shutdown,
}

/// Filters leading empty or `<= 4`-byte all-zero PCM chunks emitted by Live API streams.
pub fn filter_leading_zero_pcm<'a>(bytes: &'a [u8], seen_real_audio: &mut bool) -> &'a [u8] {
    if bytes.is_empty() {
        return &[];
    }
    if !*seen_real_audio && bytes.len() <= 4 && bytes.iter().all(|&b| b == 0) {
        return &[];
    }
    *seen_real_audio = true;
    bytes
}

/// Converts normalized `[-1.0, 1.0]` mono `f32` PCM samples to 16-bit little-endian PCM bytes.
pub fn f32_to_pcm16_le(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        let val = (clamped * 32767.0).round() as i16;
        out.extend_from_slice(&val.to_le_bytes());
    }
    out
}

/// Thread-safe handle to a persistent 24 kHz streaming PCM output worker.
pub struct StreamingPcmOutput {
    tx: SyncSender<SinkCmd>,
    active_flag: Arc<AtomicBool>,
    interrupt_gen: Arc<AtomicU64>,
    drain_until_ms: Arc<AtomicU64>,
    finished_at_ms: Arc<AtomicU64>,
    epoch: Instant,
    join: Option<JoinHandle<()>>,
}

impl StreamingPcmOutput {
    pub fn start() -> Result<Self, String> {
        let (tx, rx) = mpsc::sync_channel::<SinkCmd>(128);
        let active_flag = Arc::new(AtomicBool::new(false));
        let interrupt_gen = Arc::new(AtomicU64::new(0));
        let drain_until_ms = Arc::new(AtomicU64::new(0));
        let finished_at_ms = Arc::new(AtomicU64::new(0));
        let epoch = Instant::now();

        let worker_active = Arc::clone(&active_flag);
        let worker_gen = Arc::clone(&interrupt_gen);
        let worker_finished = Arc::clone(&finished_at_ms);

        let join = thread::Builder::new()
            .name("jarvis-live-pcm-out".to_string())
            .spawn(move || {
                run_streaming_sink_worker(rx, worker_active, worker_gen, worker_finished, epoch);
            })
            .map_err(|e| format!("Failed to spawn 24 kHz PCM output thread: {e}"))?;

        Ok(Self {
            tx,
            active_flag,
            interrupt_gen,
            drain_until_ms,
            finished_at_ms,
            epoch,
            join: Some(join),
        })
    }

    /// Queues a chunk of 24 kHz 16-bit LE mono PCM bytes for immediate playback.
    pub fn push_pcm(&self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let chunk_ms = ((bytes.len() as u64) * 1000) / BYTES_PER_SECOND;
        let now_ms = self.epoch.elapsed().as_millis() as u64;
        let prev = self.drain_until_ms.load(Ordering::SeqCst);
        let base = if prev <= now_ms {
            now_ms.saturating_add(COLD_SINK_PAD_MS)
        } else {
            prev
        };
        let next = base.saturating_add(chunk_ms.max(20));
        self.drain_until_ms.store(next, Ordering::SeqCst);
        self.finished_at_ms.store(0, Ordering::SeqCst);
        self.active_flag.store(true, Ordering::SeqCst);
        let _ = self.tx.send(SinkCmd::Pcm(bytes));
    }

    /// Signals that the current spoken turn has finished sending PCM chunks.
    pub fn end_turn(&self) {
        let _ = self.tx.try_send(SinkCmd::EndTurn);
    }

    /// Immediately kills active playback and drops all buffered audio (`< 10 ms` barge-in).
    pub fn interrupt(&self) {
        self.interrupt_gen.fetch_add(1, Ordering::SeqCst);
        self.drain_until_ms.store(0, Ordering::SeqCst);
        let now_ms = self.epoch.elapsed().as_millis() as u64;
        if self.active_flag.swap(false, Ordering::SeqCst) {
            self.finished_at_ms.store(now_ms, Ordering::SeqCst);
        }
        let _ = self.tx.try_send(SinkCmd::Interrupt);
    }

    /// Returns `true` while OS audio playback is still active/draining OR within the
    /// `750 ms` acoustic echo-decay window after speaker playback finishes (`ADR-LV-10`).
    pub fn is_playing_or_echo_tail(&self) -> bool {
        if self.active_flag.load(Ordering::SeqCst) {
            return true;
        }
        let now_ms = self.epoch.elapsed().as_millis() as u64;
        let until = self.drain_until_ms.load(Ordering::SeqCst);
        if until > 0 && now_ms < until.saturating_add(ECHO_TAIL_MS) {
            return true;
        }
        let finished = self.finished_at_ms.load(Ordering::SeqCst);
        finished > 0 && now_ms < finished.saturating_add(ECHO_TAIL_MS)
    }

    /// Returns `true` while real audio is still actively draining through the OS speaker sink.
    pub fn is_actively_draining(&self) -> bool {
        if self.active_flag.load(Ordering::SeqCst) {
            return true;
        }
        let now_ms = self.epoch.elapsed().as_millis() as u64;
        let until = self.drain_until_ms.load(Ordering::SeqCst);
        until > 0 && now_ms < until
    }

    pub fn shutdown(mut self) {
        self.interrupt();
        let _ = self.tx.try_send(SinkCmd::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for StreamingPcmOutput {
    fn drop(&mut self) {
        self.interrupt();
        let _ = self.tx.try_send(SinkCmd::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn run_streaming_sink_worker(
    rx: mpsc::Receiver<SinkCmd>,
    active_flag: Arc<AtomicBool>,
    interrupt_gen: Arc<AtomicU64>,
    finished_at_ms: Arc<AtomicU64>,
    epoch: Instant,
) {
    let mut sink: Option<PlatformLiveSink> = None;
    let mut seen_audio_in_turn = false;
    let mut last_gen = interrupt_gen.load(Ordering::SeqCst);

    loop {
        match rx.recv_timeout(Duration::from_secs(4)) {
            Ok(SinkCmd::Pcm(bytes)) => {
                let cur_gen = interrupt_gen.load(Ordering::SeqCst);
                if cur_gen != last_gen {
                    // Stale chunk queued before interrupt(); drop it immediately.
                    if let Some(mut s) = sink.take() {
                        s.kill();
                    }
                    seen_audio_in_turn = false;
                    last_gen = cur_gen;
                    continue;
                }

                let usable = filter_leading_zero_pcm(&bytes, &mut seen_audio_in_turn);
                if usable.is_empty() {
                    continue;
                }

                if sink.is_none() {
                    match PlatformLiveSink::open(LIVE_OUTPUT_SAMPLE_RATE) {
                        Ok(s) => sink = Some(s),
                        Err(err) => {
                            warn!(target: "jarvis::live_audio", error = %err, "failed to open 24 kHz live audio sink");
                            finished_at_ms.store(epoch.elapsed().as_millis() as u64, Ordering::SeqCst);
                            active_flag.store(false, Ordering::SeqCst);
                            continue;
                        }
                    }
                }

                if let Some(ref mut s) = sink {
                    if let Err(err) = s.write_pcm16(usable) {
                        debug!(target: "jarvis::live_audio", error = %err, "reopening 24 kHz audio sink after write error");
                        if let Some(mut old) = sink.take() {
                            old.kill();
                        }
                        if let Ok(mut reopened) = PlatformLiveSink::open(LIVE_OUTPUT_SAMPLE_RATE) {
                            let _ = reopened.write_pcm16(usable);
                            sink = Some(reopened);
                        }
                    }
                }
            }
            Ok(SinkCmd::EndTurn) => {
                seen_audio_in_turn = false;
                if let Some(s) = sink.take() {
                    // Wait for real OS hardware playback drain before opening the mic again.
                    s.finish();
                }
                finished_at_ms.store(epoch.elapsed().as_millis() as u64, Ordering::SeqCst);
                active_flag.store(false, Ordering::SeqCst);
            }
            Ok(SinkCmd::Interrupt) => {
                last_gen = interrupt_gen.load(Ordering::SeqCst);
                seen_audio_in_turn = false;
                if let Some(mut s) = sink.take() {
                    s.kill();
                }
                // Drain any pending stale Pcm commands already sitting in the queue.
                while let Ok(cmd) = rx.try_recv() {
                    if matches!(cmd, SinkCmd::Shutdown) {
                        finished_at_ms.store(epoch.elapsed().as_millis() as u64, Ordering::SeqCst);
                        active_flag.store(false, Ordering::SeqCst);
                        return;
                    }
                }
                finished_at_ms.store(epoch.elapsed().as_millis() as u64, Ordering::SeqCst);
                active_flag.store(false, Ordering::SeqCst);
            }
            Ok(SinkCmd::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(mut s) = sink.take() {
                    s.kill();
                }
                active_flag.store(false, Ordering::SeqCst);
                return;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Idle timeout: close sink cleanly so audio device isn't held while silent.
                if let Some(s) = sink.take() {
                    s.finish();
                    finished_at_ms.store(epoch.elapsed().as_millis() as u64, Ordering::SeqCst);
                }
                seen_audio_in_turn = false;
                active_flag.store(false, Ordering::SeqCst);
            }
        }
    }
}

enum PlatformLiveSink {
    #[cfg(target_os = "linux")]
    LinuxProcess {
        child: std::process::Child,
        stdin: Option<std::process::ChildStdin>,
    },
    #[cfg(target_os = "windows")]
    WindowsWasapi(crate::audio::win_audio::WasapiOutputHandle),
    #[cfg(target_os = "macos")]
    MacProcess {
        child: std::process::Child,
        stdin: Option<std::process::ChildStdin>,
    },
}

impl PlatformLiveSink {
    fn open(sample_rate: u32) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        {
            use std::io::Write;
            use std::process::Stdio;

            let rate_s = sample_rate.to_string();
            let candidates: &[(&str, Vec<String>)] = &[
                (
                    "paplay",
                    vec![
                        "--raw".into(),
                        format!("--rate={rate_s}"),
                        "--format=s16le".into(),
                        "--channels=1".into(),
                        "--latency-msec=40".into(),
                        "--client-name=Jarvis".into(),
                    ],
                ),
                (
                    "pw-play",
                    vec![
                        "--raw".into(),
                        "--rate".into(),
                        rate_s.clone(),
                        "--format".into(),
                        "s16".into(),
                        "--channels".into(),
                        "1".into(),
                        "-".into(),
                    ],
                ),
                (
                    "aplay",
                    vec![
                        "-q".into(),
                        "-f".into(),
                        "S16_LE".into(),
                        "-r".into(),
                        rate_s,
                        "-c".into(),
                        "1".into(),
                        "-t".into(),
                        "raw".into(),
                        "-".into(),
                    ],
                ),
            ];

            for (bin, args) in candidates {
                if let Ok(mut child) = crate::os_util::command(bin)
                    .args(args)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        // Write a tiny 20 ms silence wake-up pad so DAC/Bluetooth never clips word #1.
                        let pad = vec![0u8; ((sample_rate as usize) / 50) * 2];
                        let _ = stdin.write_all(&pad);
                        return Ok(Self::LinuxProcess {
                            child,
                            stdin: Some(stdin),
                        });
                    }
                    let _ = child.kill();
                }
            }
            Err("No Linux PCM audio player found (tried paplay, pw-play, aplay).".to_string())
        }

        #[cfg(target_os = "windows")]
        {
            let handle = crate::audio::win_audio::start_wasapi_playback(sample_rate)?;
            Ok(Self::WindowsWasapi(handle))
        }

        #[cfg(target_os = "macos")]
        {
            use std::process::{Command, Stdio};
            // `ffplay` or `play` (SoX) provide zero-latency raw PCM streaming on macOS.
            let rate_s = sample_rate.to_string();
            let candidates: &[(&str, Vec<String>)] = &[
                (
                    "ffplay",
                    vec![
                        "-nodisp".into(),
                        "-autoexit".into(),
                        "-loglevel".into(),
                        "quiet".into(),
                        "-f".into(),
                        "s16le".into(),
                        "-ar".into(),
                        rate_s.clone(),
                        "-ac".into(),
                        "1".into(),
                        "-i".into(),
                        "pipe:0".into(),
                    ],
                ),
                (
                    "play",
                    vec![
                        "-q".into(),
                        "-t".into(),
                        "raw".into(),
                        "-r".into(),
                        rate_s,
                        "-b".into(),
                        "16".into(),
                        "-e".into(),
                        "signed-integer".into(),
                        "-c".into(),
                        "1".into(),
                        "-".into(),
                    ],
                ),
            ];
            for (bin, args) in candidates {
                if let Ok(mut child) = crate::os_util::command(bin)
                    .args(args)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    if let Some(stdin) = child.stdin.take() {
                        return Ok(Self::MacProcess {
                            child,
                            stdin: Some(stdin),
                        });
                    }
                    let _ = child.kill();
                }
            }
            Err("macOS live PCM streaming requires `ffplay` (`brew install ffmpeg`) or `sox`.".to_string())
        }
    }

    fn write_pcm16(&mut self, bytes: &[u8]) -> Result<(), String> {
        match self {
            #[cfg(target_os = "linux")]
            Self::LinuxProcess { stdin, .. } => {
                use std::io::Write;
                let pipe = stdin.as_mut().ok_or_else(|| "audio stdin closed".to_string())?;
                pipe.write_all(bytes)
                    .map_err(|e| format!("PCM write failed: {e}"))
            }
            #[cfg(target_os = "windows")]
            Self::WindowsWasapi(handle) => {
                let mut floats = Vec::with_capacity(bytes.len() / 2);
                for pair in bytes.chunks_exact(2) {
                    let s = i16::from_le_bytes([pair[0], pair[1]]);
                    floats.push(s as f32 / 32768.0);
                }
                handle.write_samples(&floats)
            }
            #[cfg(target_os = "macos")]
            Self::MacProcess { stdin, .. } => {
                use std::io::Write;
                let pipe = stdin.as_mut().ok_or_else(|| "audio stdin closed".to_string())?;
                pipe.write_all(bytes)
                    .map_err(|e| format!("PCM write failed: {e}"))
            }
        }
    }

    fn finish(self) {
        match self {
            #[cfg(target_os = "linux")]
            Self::LinuxProcess { mut child, stdin } => {
                drop(stdin);
                let _ = child.wait();
            }
            #[cfg(target_os = "windows")]
            Self::WindowsWasapi(handle) => {
                handle.finish();
            }
            #[cfg(target_os = "macos")]
            Self::MacProcess { mut child, stdin } => {
                drop(stdin);
                let _ = child.wait();
            }
        }
    }

    fn kill(&mut self) {
        match self {
            #[cfg(target_os = "linux")]
            Self::LinuxProcess { child, stdin } => {
                stdin.take();
                let _ = child.kill();
                let _ = child.wait();
            }
            #[cfg(target_os = "windows")]
            Self::WindowsWasapi(handle) => {
                handle.cancel();
            }
            #[cfg(target_os = "macos")]
            Self::MacProcess { child, stdin } => {
                stdin.take();
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_leading_zero_pcm_discards_tiny_zero_chunks_and_keeps_real_audio() {
        let mut seen = false;
        assert!(filter_leading_zero_pcm(&[], &mut seen).is_empty());
        assert!(filter_leading_zero_pcm(&[0, 0], &mut seen).is_empty());
        assert!(filter_leading_zero_pcm(&[0, 0, 0, 0], &mut seen).is_empty());
        assert!(!seen);

        let real = [12u8, 0, 40, 1];
        assert_eq!(filter_leading_zero_pcm(&real, &mut seen), &real);
        assert!(seen);

        // Once real audio has started, silent PCM frames are preserved for natural pauses.
        assert_eq!(filter_leading_zero_pcm(&[0, 0, 0, 0], &mut seen), &[0, 0, 0, 0]);
    }

    #[test]
    fn f32_to_pcm16_le_clamps_and_encodes_accurately() {
        let bytes = f32_to_pcm16_le(&[0.0, 1.0, -1.0, 1.5]);
        assert_eq!(bytes.len(), 8);
        assert_eq!(i16::from_le_bytes([bytes[0], bytes[1]]), 0);
        assert_eq!(i16::from_le_bytes([bytes[2], bytes[3]]), 32767);
        assert_eq!(i16::from_le_bytes([bytes[4], bytes[5]]), -32767);
        assert_eq!(i16::from_le_bytes([bytes[6], bytes[7]]), 32767);
    }

    #[test]
    fn echo_tail_stays_suppressed_while_active_and_after_finish() {
        let out = StreamingPcmOutput::start().expect("start output");
        assert!(!out.is_playing_or_echo_tail());

        // Simulate hardware sink active: must suppress mic immediately.
        out.active_flag.store(true, Ordering::SeqCst);
        assert!(out.is_playing_or_echo_tail());
        assert!(out.is_actively_draining());

        // Simulate hardware sink just finished draining: echo tail must remain active for ECHO_TAIL_MS.
        let now = out.epoch.elapsed().as_millis() as u64;
        out.finished_at_ms.store(now.max(1), Ordering::SeqCst);
        out.active_flag.store(false, Ordering::SeqCst);
        assert!(out.is_playing_or_echo_tail());

        out.shutdown();
    }
}
