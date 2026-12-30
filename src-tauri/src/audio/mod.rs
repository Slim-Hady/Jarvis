//! Local voice pipeline for opt-in wake-word spotting and offline speech playback.
//!
//! Components:
//! - Swappable [`WakeWordEngine`] and [`TtsEngine`] traits for pluggable models.
//! - [`capture`] — Opt-in 16 kHz mono f32 microphone capture that stays closed when disabled.
//! - [`wake_word`] — Sherpa-ONNX keyword spotting over raw 100 ms PCM slices with zero disk writes.
//! - [`tts`] — Folder-discovered Piper offline TTS synthesis and immediately cancellable playback.
//! - [`downloader`] — Streaming installer for default open-source voice and wake-word models.

pub mod capture;
pub mod desktop_audio;
pub mod downloader;
pub mod gemini_tts;
pub mod openwakeword;
pub mod sherpa_ffi;
pub mod streaming_out;
pub mod stt;
pub mod tts;
pub mod wake_word;
#[cfg(target_os = "windows")]
pub mod win_audio;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};

pub const AUDIO_GATE_SLEEPING: u8 = 0;
pub const AUDIO_GATE_LISTENING: u8 = 1;
pub const AUDIO_GATE_SPEAKING: u8 = 2;

use tracing::{debug, error, info, warn};

use crate::audio::capture::{MicCaptureStream, CHUNK_SAMPLES, TARGET_SAMPLE_RATE};
use crate::audio::desktop_audio::DesktopAudioGate;
use crate::audio::openwakeword::{resolve_oww_files, supports_oww_phrase, OpenWakeWordEngine};
use crate::audio::stt::{
    resolve_stt_files, resolve_vad_model, NativeMoonshineStt, SttEngineKind, SttLoadOptions,
};
use crate::audio::tts::{
    discover_voices, split_sentences_for_streaming, PiperTtsEngine, PlaybackHandle,
};
use crate::audio::wake_word::SherpaKwsEngine;
use crate::shortcuts::{match_transcript_to_shortcut, matches_phrase_fuzzy};

/// Swappable keyword-spotting engine interface.
pub trait WakeWordEngine: Send {
    fn set_phrase(&mut self, phrase: &str) -> Result<(), String>;
    /// Clears rolling audio buffers / decoder state (e.g., after TTS playback finishes).
    fn reset(&mut self);
    /// Feeds 16 kHz mono f32 PCM samples; returns `true` when the wake phrase fires.
    fn accept_samples(&mut self, samples: &[f32]) -> Result<bool, String>;
}

/// Swappable offline text-to-speech engine interface.
pub trait TtsEngine: Send + Sync {
    /// Synthesizes text into mono f32 PCM samples + sample rate (Hz).
    fn synthesize(&self, text: &str) -> Result<(Vec<f32>, u32), String>;
}

struct WakeWorkerHandle {
    stop_flag: Arc<AtomicBool>,
    capture: MicCaptureStream,
    join: Option<JoinHandle<()>>,
}

/// Cached synthesized speech keyed by `(voice_id, text)` -> `(pcm_samples, sample_rate)`.
type SpeechCache = HashMap<(String, String), (Vec<f32>, u32)>;

/// Coordinates opt-in wake-word listening and interruptible offline/neural TTS playback.
pub struct AudioService {
    mic_active: Arc<AtomicBool>,
    wake_worker: Mutex<Option<WakeWorkerHandle>>,
    playback: PlaybackHandle,
    cloud_tts_cancel: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    speech_cache: Arc<Mutex<SpeechCache>>,
}

impl Default for AudioService {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioService {
    pub fn new() -> Self {
        Self {
            mic_active: Arc::new(AtomicBool::new(false)),
            wake_worker: Mutex::new(None),
            playback: PlaybackHandle::new(),
            cloud_tts_cancel: Arc::new(Mutex::new(None)),
            speech_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Returns `true` only while the microphone capture loop is genuinely running.
    pub fn is_mic_active(&self) -> bool {
        self.mic_active.load(Ordering::SeqCst)
    }

    /// Returns a thread-safe clone of the TTS playback handle so Live Voice can
    /// suppress mic forwarding during any Piper / Gemini REST TTS playback (`ADR-LV-10`).
    pub fn playback_handle(&self) -> PlaybackHandle {
        self.playback.clone()
    }

    /// Starts the raw 16 kHz mic capture + wake-word and awake-only voice-shortcuts loop.
    ///
    /// Gate behavior (`audio_gate`):
    /// - `AUDIO_GATE_SLEEPING`: ONLY wake-word listens (zero accidental shortcut triggers).
    /// - `AUDIO_GATE_LISTENING`: BOTH wake-word (for `"I am here with you, {user}."`) and all
    ///   enabled shortcuts (built-in + custom) listen on CPU.
    /// - `AUDIO_GATE_SPEAKING`: paused (+ 600 ms echo cooldown) so speaker audio never triggers commands.
    pub fn start_wake_word<FWake, FShortcut, FTranscript, FLivePcm, FErr>(
        &self,
        kws_dir: &Path,
        phrase: &str,
        live_shortcuts: Arc<RwLock<Vec<(String, String)>>>,
        stt_options: SttLoadOptions,
        input_device: Option<&str>,
        audio_gate: Arc<AtomicU8>,
        desktop_audio: Arc<DesktopAudioGate>,
        on_wake: FWake,
        on_shortcut: FShortcut,
        on_transcript: FTranscript,
        on_live_pcm: FLivePcm,
        on_error: FErr,
    ) -> Result<(), String>
    where
        FWake: Fn() + Send + 'static,
        FShortcut: Fn(String) + Send + 'static,
        FTranscript: Fn(String, bool) + Send + 'static,
        FLivePcm: Fn(&[f32]) -> bool + Send + 'static,
        FErr: Fn(String) + Send + 'static,
    {
        // Stop any previous worker cleanly first so we never open duplicate mic streams.
        self.stop_wake_word();

        let initial_shortcuts = live_shortcuts
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();

        // Prefer dedicated OpenWakeWord `hey_jarvis` engine when phrase is "HEY JARVIS"
        // and OWW models are available (much faster & far higher recall across accents).
        // Fall back to Sherpa-ONNX KWS for custom user-defined wake phrases (e.g. "HEY IVY").
        let models_dir = kws_dir.parent().unwrap_or(kws_dir);
        let mut engine: Box<dyn WakeWordEngine> =
            if supports_oww_phrase(phrase) && resolve_oww_files(models_dir).is_some() {
                match OpenWakeWordEngine::load(models_dir) {
                    Ok(oww) => {
                        info!(target: "jarvis::audio", phrase, "using OpenWakeWord hey_jarvis engine");
                        Box::new(oww)
                    }
                    Err(err) => {
                        warn!(target: "jarvis::audio", error = %err, "OpenWakeWord load failed; falling back to Sherpa-ONNX KWS");
                        let mut kws = SherpaKwsEngine::load(kws_dir, phrase)?;
                        kws.activate_runtime()?;
                        Box::new(kws)
                    }
                }
            } else {
                let mut kws = SherpaKwsEngine::load(kws_dir, phrase)?;
                kws.activate_runtime()?;
                Box::new(kws)
            };

        // Offline STT (Whisper) or VAD-only Groq Whisper STT is loaded ON-DEMAND only when Jarvis wakes,
        // and immediately unloaded on Sleeping so standby RAM stays tiny.
        let models_dir_owned = models_dir.to_path_buf();
        let stt_available = match stt_options.engine {
            SttEngineKind::GroqWhisper => resolve_vad_model(&models_dir_owned).is_some(),
            SttEngineKind::Offline => resolve_stt_files(&models_dir_owned).is_some(),
        };

        let mut shortcuts_engine: Option<SherpaKwsEngine> =
            if stt_available || initial_shortcuts.is_empty() {
                None
            } else {
                match SherpaKwsEngine::load_labeled_phrases(
                    kws_dir,
                    &initial_shortcuts,
                    "jarvis_shortcuts_keywords.txt",
                ) {
                    Ok(mut kws) => match kws.activate_runtime() {
                        Ok(()) => {
                            info!(
                                target: "jarvis::audio",
                                count = initial_shortcuts.len(),
                                "awake-only KWS fallback voice shortcuts spotter ready"
                            );
                            Some(kws)
                        }
                        Err(err) => {
                            warn!(target: "jarvis::audio", error = %err, "shortcuts KWS runtime unavailable");
                            None
                        }
                    },
                    Err(err) => {
                        warn!(target: "jarvis::audio", error = %err, "failed to encode shortcuts");
                        None
                    }
                }
            };

        let wake_phrase_owned = phrase.to_string();

        let stop_flag = Arc::new(AtomicBool::new(false));
        let (capture, rx) = MicCaptureStream::start(Arc::clone(&stop_flag), input_device)?;

        let worker_stop = Arc::clone(&stop_flag);
        let mic_active = Arc::clone(&self.mic_active);
        mic_active.store(true, Ordering::SeqCst);

        info!(
            target: "jarvis::audio",
            sample_rate = TARGET_SAMPLE_RATE,
            chunk_samples = CHUNK_SAMPLES,
            stt_on_demand = stt_available,
            "wake-word capture loop started (low-RAM standby)"
        );

        let join = thread::Builder::new()
            .name("jarvis-kws-loop".to_string())
            .spawn(move || {
                let mut prev_gate = AUDIO_GATE_SLEEPING;
                let mut post_speech_cooldown: u8 = 0;
                let mut boosted: Vec<f32> = Vec::with_capacity(CHUNK_SAMPLES);
                let mut active_stt: Option<NativeMoonshineStt> = None;
                let mut was_media_suppressed = false;

                while !worker_stop.load(Ordering::SeqCst) {
                    match rx.recv() {
                        Ok(chunk) => {
                            if worker_stop.load(Ordering::SeqCst) {
                                break;
                            }

                            let gate = audio_gate.load(Ordering::SeqCst);

                            // Desktop/recording audio suppression (`ADR-VP-12`):
                            // When `listen_to_desktop_audio == false` and another app is playing audio
                            // on system speakers, pause awake mic forwarding so Jarvis never answers
                            // a playing recording or video.
                            if gate == AUDIO_GATE_LISTENING && desktop_audio.should_suppress_mic() {
                                if !was_media_suppressed {
                                    was_media_suppressed = true;
                                    if let Some(ref mut stt) = active_stt {
                                        stt.reset();
                                    }
                                    if let Some(ref mut skws) = shortcuts_engine {
                                        skws.reset();
                                    }
                                }
                                prev_gate = gate;
                                continue;
                            }
                            if was_media_suppressed {
                                was_media_suppressed = false;
                                if let Some(ref mut stt) = active_stt {
                                    stt.reset();
                                }
                            }

                            // Real-Time Gemini Live Mode fast-path:
                            // When awake and a Live Voice session is actively consuming PCM, stream raw
                            // 16 kHz mic slices directly to `gemini-live-1` and skip loading Whisper STT!
                            if gate != AUDIO_GATE_SLEEPING && on_live_pcm(&chunk) {
                                if active_stt.take().is_some() {
                                    info!(target: "jarvis::stt", "unloaded local STT while Gemini Live voice is active");
                                }
                                prev_gate = gate;
                                continue;
                            }

                            // Siri-style RAM lifecycle:
                            // - Sleeping: immediately unload heavy STT model (~630 MB freed!)
                            // - Awake (Speaking/Listening): load STT on-demand during greeting!
                            if gate == AUDIO_GATE_SLEEPING {
                                if active_stt.take().is_some() {
                                    #[cfg(target_os = "linux")]
                                    {
                                        unsafe extern "C" {
                                            fn malloc_trim(pad: usize) -> i32;
                                        }
                                        unsafe {
                                            malloc_trim(0);
                                        }
                                    }
                                    info!(
                                        target: "jarvis::stt",
                                        "unloaded offline STT on sleep and returned RAM to OS"
                                    );
                                }
                            } else if stt_available && active_stt.is_none() {
                                let mut opts = stt_options.clone();
                                let mut hints: Vec<String> = vec![wake_phrase_owned.clone()];
                                if let Ok(sc) = live_shortcuts.read() {
                                    for (_, p) in sc.iter() {
                                        hints.push(p.clone());
                                    }
                                }
                                hints.extend([
                                    "Firefox".to_string(),
                                    "new tab".to_string(),
                                    "terminal".to_string(),
                                    "VS Code".to_string(),
                                ]);
                                opts.prompt_hints = hints.join(", ");
                                match NativeMoonshineStt::load_with_options(
                                    &models_dir_owned,
                                    opts,
                                ) {
                                    Ok(stt) => {
                                        active_stt = Some(stt);
                                        // Drain stale chunks queued while STT loaded so old audio isn't transcribed.
                                        while rx.try_recv().is_ok() {}
                                    }
                                    Err(err) => {
                                        warn!(
                                            target: "jarvis::stt",
                                            error = %err,
                                            "failed to load on-demand STT"
                                        );
                                    }
                                }
                            }

                            // Pause all voice detection while Jarvis is actively speaking
                            // (+200 ms echo cooldown after speech ends) so speakers never self-trigger.
                            if gate == AUDIO_GATE_SPEAKING {
                                prev_gate = AUDIO_GATE_SPEAKING;
                                continue;
                            }

                            if prev_gate == AUDIO_GATE_SPEAKING {
                                // Drain any buffered audio captured during TTS playback.
                                while rx.try_recv().is_ok() {}
                                engine.reset();
                                if let Some(ref mut stt) = active_stt {
                                    stt.reset();
                                }
                                if let Some(ref mut skws) = shortcuts_engine {
                                    skws.reset();
                                }
                                post_speech_cooldown = 7; // ~700 ms speaker echo decay (`ADR-LV-10`)
                                prev_gate = gate;
                            }

                            if post_speech_cooldown > 0 {
                                post_speech_cooldown -= 1;
                                continue;
                            }

                            // When freshly entering Listening from Sleeping, reset awake recognizers
                            // so trailing wake-word audio doesn't linger.
                            if gate == AUDIO_GATE_LISTENING && prev_gate != AUDIO_GATE_LISTENING {
                                if let Some(ref mut stt) = active_stt {
                                    stt.reset();
                                }
                                if let Some(ref mut skws) = shortcuts_engine {
                                    skws.reset();
                                }
                            }
                            prev_gate = gate;

                            // 1. While awake (Listening): run fast local Silero VAD + Parakeet/Moonshine STT
                            //    (or fallback KWS if STT models aren't downloaded yet).
                            if gate == AUDIO_GATE_LISTENING {
                                if let Some(ref mut stt) = active_stt {
                                    if let Ok(transcripts) = stt.accept_samples(&chunk) {
                                        let current_shortcuts = live_shortcuts
                                            .read()
                                            .map(|g| g.clone())
                                            .unwrap_or_default();
                                        let mut handled = false;
                                        for text in transcripts {
                                            info!(
                                                target: "jarvis::stt",
                                                transcript = %text,
                                                "awake speech recognized"
                                            );
                                            if let Some(matched_id) =
                                                match_transcript_to_shortcut(&text, &current_shortcuts)
                                            {
                                                info!(
                                                    target: "jarvis::audio",
                                                    shortcut_id = %matched_id,
                                                    transcript = %text,
                                                    "voice shortcut matched via Moonshine STT"
                                                );
                                                on_transcript(text.clone(), true);
                                                if matched_id == crate::shortcuts::BUILTIN_TURN_OFF_ID {
                                                    mic_active.store(false, Ordering::SeqCst);
                                                    worker_stop.store(true, Ordering::SeqCst);
                                                    on_shortcut(matched_id);
                                                    return;
                                                }
                                                engine.reset();
                                                on_shortcut(matched_id);
                                                handled = true;
                                                break;
                                            }
                                            if matches_phrase_fuzzy(&text, &wake_phrase_owned) {
                                                info!(
                                                    target: "jarvis::audio",
                                                    transcript = %text,
                                                    "repeat wake phrase matched via Moonshine STT"
                                                );
                                                on_transcript(text.clone(), true);
                                                engine.reset();
                                                on_wake();
                                                handled = true;
                                                break;
                                            }
                                            on_transcript(text, false);
                                        }
                                        if handled {
                                            continue;
                                        }
                                    }
                                    // Skip OpenWakeWord while Moonshine STT is handling awake speech
                                    // so both don't double-fire on repeat "Hey Jarvis".
                                    continue;
                                }

                                if let Some(ref mut skws) = shortcuts_engine {
                                    boosted.clear();
                                    boosted.extend(
                                        chunk.iter().map(|&s| (s * 2.5).clamp(-1.0, 1.0)),
                                    );
                                    if let Ok(Some(matched_id)) = skws.accept_samples_labeled(&boosted) {
                                        info!(
                                            target: "jarvis::audio",
                                            shortcut_id = %matched_id,
                                            "voice shortcut detected"
                                        );
                                        if matched_id == crate::shortcuts::BUILTIN_TURN_OFF_ID {
                                            mic_active.store(false, Ordering::SeqCst);
                                            worker_stop.store(true, Ordering::SeqCst);
                                            on_shortcut(matched_id);
                                            break;
                                        }
                                        engine.reset();
                                        on_shortcut(matched_id);
                                        continue;
                                    }
                                }
                            }

                            // 2. While Sleeping (or awake without Moonshine STT), score wake phrase.
                            match engine.accept_samples(&chunk) {
                                Ok(true) => {
                                    info!(target: "jarvis::audio", "wake phrase detected");
                                    on_wake();
                                }
                                Ok(false) => {}
                                Err(err) => {
                                    error!(target: "jarvis::audio", error = %err, "wake-word engine error");
                                    mic_active.store(false, Ordering::SeqCst);
                                    worker_stop.store(true, Ordering::SeqCst);
                                    on_error(err);
                                    break;
                                }
                            }
                        }
                        Err(_) => {
                            if !worker_stop.load(Ordering::SeqCst) {
                                let msg = "Microphone stream disconnected unexpectedly".to_string();
                                warn!(target: "jarvis::audio", "{msg}");
                                mic_active.store(false, Ordering::SeqCst);
                                on_error(msg);
                            }
                            break;
                        }
                    }
                }
                mic_active.store(false, Ordering::SeqCst);
                debug!(target: "jarvis::audio", "wake-word capture loop exited cleanly");
            })
            .map_err(|e| format!("Failed to spawn wake-word thread: {e}"))?;

        let mut guard = self
            .wake_worker
            .lock()
            .map_err(|_| "AudioService wake_worker lock poisoned".to_string())?;
        *guard = Some(WakeWorkerHandle {
            stop_flag,
            capture,
            join: Some(join),
        });

        Ok(())
    }

    /// Immediately stops microphone capture and releases all KWS worker threads.
    pub fn stop_wake_word(&self) {
        let maybe_worker = match self.wake_worker.lock() {
            Ok(mut guard) => guard.take(),
            Err(_) => None,
        };

        if let Some(mut worker) = maybe_worker {
            worker.stop_flag.store(true, Ordering::SeqCst);
            worker.capture.stop();
            if let Some(join) = worker.join.take() {
                let _ = join.join();
            }
            info!(target: "jarvis::audio", "wake-word capture stopped cleanly");
        }

        self.mic_active.store(false, Ordering::SeqCst);
    }

    /// Synthesizes text with the active Piper voice and plays it through the
    /// interruptible playback handle on a background thread.
    pub fn speak_async<FStart, FDone, FErr>(
        &self,
        voices_dir: &Path,
        voice_id: &str,
        text: String,
        on_start: FStart,
        on_done: FDone,
        on_error: FErr,
    ) -> Result<(), String>
    where
        FStart: FnOnce() + Send + 'static,
        FDone: FnOnce(bool) + Send + 'static,
        FErr: FnOnce(String) + Send + 'static,
    {
        let voices = discover_voices(voices_dir);
        let voice = voices
            .into_iter()
            .find(|v| v.id == voice_id)
            .ok_or_else(|| {
                format!(
                    "Voice '{voice_id}' is not downloaded yet — click Download Default Assets in Settings"
                )
            })?;

        let engine = PiperTtsEngine::from_voice_pack(voice)?;
        let playback = self.playback.clone();
        let speech_cache = Arc::clone(&self.speech_cache);
        let voice_key = voice_id.to_string();

        // Interrupt any prior speech immediately before starting the new utterance.
        playback.stop();

        thread::Builder::new()
            .name("jarvis-tts-speak".to_string())
            .spawn(move || {
                // Fast path: reuse cached short phrase PCM in RAM (0 ms synthesis latency).
                let cache_key = (voice_key, text.clone());
                let cached = speech_cache
                    .lock()
                    .ok()
                    .and_then(|guard| guard.get(&cache_key).cloned());

                if let Some((samples, sample_rate)) = cached {
                    debug!(target: "jarvis::audio", "playing cached speech from RAM");
                    on_start();
                    match playback.play_blocking(&samples, sample_rate) {
                        Ok(was_cancelled) => on_done(was_cancelled),
                        Err(err) => {
                            warn!(target: "jarvis::audio", error = %err, "audio playback failed");
                            on_error(err);
                        }
                    }
                    return;
                }

                // Multi-sentence streaming path (`P-4`): synthesize sentence #1 and start
                // speaking immediately while Piper synthesizes remaining sentences in parallel.
                let sentences = split_sentences_for_streaming(&text);
                if sentences.len() > 1 {
                    let (tx, rx) = std::sync::mpsc::sync_channel(2);
                    let synth_engine = engine;
                    let _ = thread::Builder::new()
                        .name("jarvis-tts-synth".to_string())
                        .spawn(move || {
                            for sentence in sentences {
                                let res = synth_engine.synthesize(&sentence);
                                if tx.send(res).is_err() {
                                    break;
                                }
                            }
                        });

                    match playback.play_streaming_sentences(rx, on_start) {
                        Ok(was_cancelled) => on_done(was_cancelled),
                        Err(err) => {
                            warn!(target: "jarvis::audio", error = %err, "streaming speech playback failed");
                            on_error(err);
                        }
                    }
                    return;
                }

                debug!(target: "jarvis::audio", chars = text.len(), "synthesizing speech");
                let audio_result = engine.synthesize(&text);
                if let Ok((ref samples, sr)) = audio_result {
                    if let Ok(mut guard) = speech_cache.lock() {
                        if guard.len() >= 24 {
                            guard.clear();
                        }
                        guard.insert(cache_key, (samples.clone(), sr));
                    }
                }

                match audio_result {
                    Ok((samples, sample_rate)) => {
                        on_start();
                        match playback.play_blocking(&samples, sample_rate) {
                            Ok(was_cancelled) => on_done(was_cancelled),
                            Err(err) => {
                                warn!(target: "jarvis::audio", error = %err, "audio playback failed");
                                on_error(err);
                            }
                        }
                    }
                    Err(err) => {
                        warn!(target: "jarvis::audio", error = %err, "tts synthesis failed");
                        on_error(err);
                    }
                }
            })
            .map_err(|e| format!("Failed to spawn TTS playback thread: {e}"))?;

        Ok(())
    }

    /// Pre-synthesizes the active wake greeting in the background so even the
    /// very first `"Hey Jarvis"` plays instantly from RAM (0 ms Piper reload delay).
    pub fn prewarm_greeting(&self, voices_dir: &Path, voice_id: &str, text: String) {
        let voices = discover_voices(voices_dir);
        let Some(voice) = voices.into_iter().find(|v| v.id == voice_id) else {
            return;
        };
        let Ok(engine) = PiperTtsEngine::from_voice_pack(voice) else {
            return;
        };

        let voice_key = voice_id.to_string();
        let cache_key = (voice_key, text.clone());
        let speech_cache = Arc::clone(&self.speech_cache);

        // Skip if already cached for this exact voice + text.
        let already_cached = speech_cache
            .lock()
            .ok()
            .map(|g| g.contains_key(&cache_key))
            .unwrap_or(false);
        if already_cached {
            return;
        }

        let _ = thread::Builder::new()
            .name("jarvis-tts-prewarm".to_string())
            .spawn(move || match engine.synthesize(&text) {
                Ok((samples, sr)) => {
                    if let Ok(mut guard) = speech_cache.lock() {
                        if guard.len() >= 24 {
                            guard.clear();
                        }
                        guard.insert(cache_key, (samples, sr));
                    }
                    info!(target: "jarvis::audio", "pre-warmed phrase audio in RAM");
                }
                Err(err) => {
                    debug!(target: "jarvis::audio", error = %err, "skipped phrase pre-warm");
                }
            });
    }

    /// Streams natural multilingual speech via Gemini Neural TTS (`Fola`, etc.) for ANY AI model.
    pub fn speak_gemini_tts_async<FStart, FDone, FErr>(
        &self,
        api_key: String,
        voice_name: String,
        text: String,
        on_start: FStart,
        on_done: FDone,
        on_error: FErr,
    ) where
        FStart: FnOnce() + Send + 'static,
        FDone: FnOnce(bool) + Send + 'static,
        FErr: FnOnce(String) + Send + 'static,
    {
        self.stop_speaking();
        let cancel = Arc::new(AtomicBool::new(false));
        if let Ok(mut g) = self.cloud_tts_cancel.lock() {
            *g = Some(Arc::clone(&cancel));
        }
        tauri::async_runtime::spawn(async move {
            match crate::audio::gemini_tts::stream_gemini_tts_and_play(
                &api_key,
                &voice_name,
                &text,
                cancel,
                on_start,
            )
            .await
            {
                Ok(was_cancelled) => on_done(was_cancelled),
                Err(err) => {
                    warn!(target: "jarvis::gemini_tts", error = %err, "Gemini Neural TTS failed");
                    on_error(err);
                }
            }
        });
    }

    /// Immediately halts active TTS playback (< 50 ms) for both Piper and Gemini Neural TTS.
    pub fn stop_speaking(&self) {
        if let Ok(mut g) = self.cloud_tts_cancel.lock() {
            if let Some(flag) = g.take() {
                flag.store(true, Ordering::SeqCst);
            }
        }
        self.playback.stop();
    }

    /// Stops all active audio capture and playback resources prior to process exit.
    pub fn shutdown(&self) {
        info!(target: "jarvis::audio", "shutting down audio service");
        self.stop_speaking();
        self.stop_wake_word();
    }
}
