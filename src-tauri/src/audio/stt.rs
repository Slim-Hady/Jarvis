//! Fast offline speech-to-text (Silero VAD + Moonshine Base `int8`) via our
//! bundled `libsherpa-onnx-c-api` v1.12.23 dynamic library.
//!
//! Runs strictly while Jarvis is awake (`Listening`):
//! 1. Silero VAD (`silero_vad.onnx`, 643 KB) detects the exact start and end of
//!    each spoken utterance (`min_silence_duration = 0.30s`).
//! 2. Moonshine (`int8`, 4 CPU threads) transcribes the short utterance in
//!    ~80-160 ms on desktop CPUs with high accuracy across diverse accents.

use std::collections::VecDeque;
use std::ffi::{CStr, CString};
use std::fs;
use std::os::raw::{c_char, c_float, c_int};
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::{Duration, Instant};

use libloading::{Library, Symbol};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::audio::wake_word::find_sherpa_c_api_lib;
use crate::providers::keyring::{get_provider_secret, GROQ_API_KEY_ACCOUNT};
use crate::providers::openai_compat::{shared_http_client, GROQ_BASE_URL};

const VAD_WINDOW_SAMPLES: usize = 512; // 32 ms @ 16 kHz
/// Real captured mic audio prepended before Silero VAD's detected onset (400 ms @ 16 kHz)
/// so soft leading consonants like "J" in "Jarvis" or "H" in "hide" are never clipped.
const PRE_ROLL_SAMPLES: usize = 6400;
const RAW_RING_MAX_SAMPLES: usize = 16_000 * 30; // 30 seconds rolling capture history
pub const DEFAULT_STT_SILENCE_MS: u32 = 850;

/// User-selectable speech-to-text backend while Jarvis is awake (`FR-22`, `ADR-VP-10`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SttEngineKind {
    /// 100% offline local Whisper/STT via Sherpa-ONNX (loaded on wake, unloaded on sleep).
    #[default]
    Offline,
    /// Opt-in cloud Whisper Large v3 Turbo via Groq API (0 MB local STT RAM, ~250 ms, high accuracy).
    GroqWhisper,
}

/// Runtime options passed when loading the awake VAD + STT engine.
#[derive(Clone, Debug)]
pub struct SttLoadOptions {
    pub engine: SttEngineKind,
    pub silence_ms: u32,
    /// `"auto"` for automatic multilingual detection (English + German + 99 languages on Groq Whisper),
    /// or ISO code like `"en"` / `"de"`.
    pub language: String,
    pub groq_profile_id: Option<String>,
    pub prompt_hints: String,
}

impl Default for SttLoadOptions {
    fn default() -> Self {
        Self {
            engine: SttEngineKind::Offline,
            silence_ms: DEFAULT_STT_SILENCE_MS,
            language: "auto".to_string(),
            groq_profile_id: None,
            prompt_hints: String::new(),
        }
    }
}

/// SNR-gated speech-adaptive gain controller for quiet USB microphones (e.g. `-24 dB`).
///
/// Tracks the ambient noise floor separately from sustained speech so quiet mics are
/// smoothly boosted into Silero VAD's optimal range WITHOUT ever amplifying keyboard
/// clicks, desk knocks, or laptop fan hum into phantom transcripts.
struct AdaptiveMicGain {
    noise_rms: f32,
    current_gain: f32,
}

impl AdaptiveMicGain {
    fn new() -> Self {
        Self {
            noise_rms: 0.002,
            current_gain: 2.5,
        }
    }

    fn reset(&mut self) {
        self.current_gain = self.current_gain.clamp(1.5, 4.0);
    }

    fn apply_chunk(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        if samples.is_empty() {
            return;
        }
        let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
        let rms = (sum_sq / samples.len() as f32).sqrt();
        let peak = samples.iter().fold(0.0_f32, |a, &s| a.max(s.abs()));

        // Reject sharp impulsive clicks (keyboard taps/desk knocks have huge peak/RMS crest factor).
        let is_impulsive_click = peak > 0.02 && (peak / rms.max(1e-5)) > 12.0;

        if rms < self.noise_rms * 2.0 || rms < 0.0035 || is_impulsive_click {
            if !is_impulsive_click {
                self.noise_rms = (self.noise_rms * 0.92 + rms * 0.08).clamp(0.0005, 0.015);
            }
            // Keep idle gain conservative (<= 3.0x) so ambient noise never triggers phantom speech.
            let idle_cap = (0.018 / self.noise_rms).clamp(1.0, 3.0);
            if self.current_gain > idle_cap {
                self.current_gain = self.current_gain * 0.80 + idle_cap * 0.20;
            }
        } else if rms > self.noise_rms * 3.0 {
            // Sustained voice above noise floor: lift cleanly into Silero VAD's sweet spot (~0.16 RMS).
            let desired_by_rms = 0.16 / rms.max(0.004);
            let desired_by_peak = 0.82 / peak.max(0.012);
            let target_gain = desired_by_rms.min(desired_by_peak).clamp(1.0, 9.0);
            let alpha = if target_gain > self.current_gain { 0.55 } else { 0.45 };
            self.current_gain = self.current_gain * (1.0 - alpha) + target_gain * alpha;
        }

        let gain = self.current_gain;
        for &s in samples {
            out.push((s * gain).clamp(-0.98, 0.98));
        }
    }
}

/// Filters out well-known Whisper blank-audio / sound-effect hallucinations so non-speech
/// tags like `(speaks in foreign language)` or `[BLANK_AUDIO]` never trigger actions.
pub fn is_stt_hallucination(text: &str, speech_duration_secs: f32) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if (trimmed.starts_with('(') && trimmed.ends_with(')'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
        || (trimmed.starts_with('*') && trimmed.ends_with('*'))
    {
        return true;
    }

    let lower = trimmed
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .trim()
        .to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }

    // Whisper commonly hallucinates subtitle boilerplate on brief mic bumps/noise.
    let known_boilerplate = matches!(
        lower.as_str(),
        "blankaudio"
            | "music"
            | "applause"
            | "silence"
            | "laughter"
            | "foreign"
            | "subtitles by"
            | "thanks for watching"
            | "thank you for watching"
            | "please subscribe"
    );
    if known_boilerplate {
        return true;
    }

    if speech_duration_secs < 0.65 && matches!(lower.as_str(), "thank you" | "you" | "bye" | "hmm" | "uh") {
        return true;
    }

    // Detect Whisper greedy-decoder repetition loops (e.g. "it's a good game, good, and good, and good...")
    let words: Vec<&str> = lower.split_whitespace().collect();
    if words.len() >= 10 {
        let mut counts = std::collections::HashMap::new();
        for w in &words {
            *counts.entry(*w).or_insert(0usize) += 1;
        }
        let max_freq = counts.values().copied().max().unwrap_or(0);
        let unique_ratio = counts.len() as f32 / words.len() as f32;
        if unique_ratio < 0.32 || (max_freq >= 5 && (max_freq as f32 / words.len() as f32) > 0.35) {
            return true;
        }
    }

    false
}

/// Supported offline STT model backends discovered under `models/stt/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SttBackendFiles {
    /// OpenAI Whisper (`base.en` / `tiny.en` `int8`, ~85 MB RAM, trained on 680k hrs accented English).
    Whisper {
        encoder: PathBuf,
        decoder: PathBuf,
        tokens: PathBuf,
    },
    /// Optional NVIDIA Parakeet TDT (`int8`) if user manually drops it into `models/stt/`.
    ParakeetTdt {
        encoder: PathBuf,
        decoder: PathBuf,
        joiner: PathBuf,
        tokens: PathBuf,
    },
    /// Optional Moonshine (`int8`) if user manually drops it into `models/stt/`.
    Moonshine {
        preprocessor: PathBuf,
        encoder: PathBuf,
        uncached_decoder: PathBuf,
        cached_decoder: PathBuf,
        tokens: PathBuf,
    },
}

/// Discovered file paths for Silero VAD + offline STT under `models/stt/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SttModelFiles {
    pub vad_model: PathBuf,
    pub backend: SttBackendFiles,
}

/// Inspects `models/stt/` for `silero_vad.onnx` (required for both offline and Groq Whisper VAD).
pub fn resolve_vad_model(models_dir: &Path) -> Option<PathBuf> {
    let vad_model = models_dir.join("stt").join("silero_vad.onnx");
    vad_model.is_file().then_some(vad_model)
}

/// Inspects `models/stt/` for `silero_vad.onnx` and an offline STT model folder,
/// preferring lightweight Whisper (`int8`) first, with folder-driven support for
/// Parakeet or Moonshine if dropped in manually.
pub fn resolve_stt_files(models_dir: &Path) -> Option<SttModelFiles> {
    let stt_dir = models_dir.join("stt");
    let vad_model = stt_dir.join("silero_vad.onnx");
    if !vad_model.is_file() {
        return None;
    }

    let mut dirs_to_scan = vec![stt_dir.clone()];
    if let Ok(entries) = fs::read_dir(&stt_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                dirs_to_scan.push(p);
            }
        }
    }

    // 1. Prefer lightweight Whisper (`base.en` / `tiny.en` int8) for low RAM + accent robustness.
    for dir in &dirs_to_scan {
        if let Some(backend) = resolve_whisper_in_dir(dir) {
            return Some(SttModelFiles { vad_model, backend });
        }
    }

    // 2. Fallback to Parakeet TDT or Moonshine if user installed one manually.
    for dir in &dirs_to_scan {
        if let Some(backend) = resolve_parakeet_in_dir(dir) {
            return Some(SttModelFiles { vad_model, backend });
        }
    }
    for dir in &dirs_to_scan {
        if let Some(backend) = resolve_moonshine_in_dir(dir) {
            return Some(SttModelFiles { vad_model, backend });
        }
    }

    None
}

fn resolve_whisper_in_dir(dir: &Path) -> Option<SttBackendFiles> {
    let entries = fs::read_dir(dir).ok()?;
    let mut encoder = None;
    let mut decoder = None;
    let mut tokens = None;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.ends_with("tokens.txt") {
            tokens = Some(path);
        } else if name.ends_with(".onnx") {
            if name.contains("encoder") && !name.starts_with("encoder") {
                if encoder.is_none() || name.contains("int8") {
                    encoder = Some(path);
                }
            } else if name.contains("decoder") && !name.starts_with("decoder") {
                if decoder.is_none() || name.contains("int8") {
                    decoder = Some(path);
                }
            }
        }
    }

    Some(SttBackendFiles::Whisper {
        encoder: encoder?,
        decoder: decoder?,
        tokens: tokens?,
    })
}

fn resolve_parakeet_in_dir(dir: &Path) -> Option<SttBackendFiles> {
    let entries = fs::read_dir(dir).ok()?;
    let mut encoder = None;
    let mut decoder = None;
    let mut joiner = None;
    let mut tokens = None;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name == "tokens.txt" {
            tokens = Some(path);
        } else if name.ends_with(".onnx") {
            if name.starts_with("encoder") && (encoder.is_none() || name.contains("int8")) {
                encoder = Some(path);
            } else if name.starts_with("decoder") && (decoder.is_none() || name.contains("int8")) {
                decoder = Some(path);
            } else if name.starts_with("joiner") && (joiner.is_none() || name.contains("int8")) {
                joiner = Some(path);
            }
        }
    }

    Some(SttBackendFiles::ParakeetTdt {
        encoder: encoder?,
        decoder: decoder?,
        joiner: joiner?,
        tokens: tokens?,
    })
}

fn resolve_moonshine_in_dir(dir: &Path) -> Option<SttBackendFiles> {
    let entries = fs::read_dir(dir).ok()?;
    let mut preprocessor = None;
    let mut encoder = None;
    let mut uncached_decoder = None;
    let mut cached_decoder = None;
    let mut tokens = None;

    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name == "tokens.txt" {
            tokens = Some(path);
        } else if name.ends_with(".onnx") {
            if name.starts_with("preprocess") {
                preprocessor = Some(path);
            } else if name.starts_with("encode")
                && (encoder.is_none() || name.contains("int8"))
            {
                encoder = Some(path);
            } else if name.starts_with("uncached_decode")
                && (uncached_decoder.is_none() || name.contains("int8"))
            {
                uncached_decoder = Some(path);
            } else if name.starts_with("cached_decode")
                && (cached_decoder.is_none() || name.contains("int8"))
            {
                cached_decoder = Some(path);
            }
        }
    }

    Some(SttBackendFiles::Moonshine {
        preprocessor: preprocessor?,
        encoder: encoder?,
        uncached_decoder: uncached_decoder?,
        cached_decoder: cached_decoder?,
        tokens: tokens?,
    })
}

// =========================================================================
// Exact C ABI layout matching Sherpa-ONNX v1.12.23 `c-api.h`
// =========================================================================

#[repr(C)]
struct SherpaOnnxFeatureConfig {
    sample_rate: i32,
    feature_dim: i32,
}

#[repr(C)]
struct SherpaOnnxOfflineTransducerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineParaformerModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineNemoEncDecCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineWhisperModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    language: *const c_char,
    task: *const c_char,
    tail_paddings: i32,
}

#[repr(C)]
struct SherpaOnnxOfflineTdnnModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineSenseVoiceModelConfig {
    model: *const c_char,
    language: *const c_char,
    use_itn: i32,
}

#[repr(C)]
struct SherpaOnnxOfflineMoonshineModelConfig {
    preprocessor: *const c_char,
    encoder: *const c_char,
    uncached_decoder: *const c_char,
    cached_decoder: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineFireRedAsrModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineDolphinModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineZipformerCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineCanaryModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    src_lang: *const c_char,
    tgt_lang: *const c_char,
    use_pnc: i32,
}

#[repr(C)]
struct SherpaOnnxOfflineWenetCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineOmnilingualAsrCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineMedAsrCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineFunASRNanoModelConfig {
    encoder_adaptor: *const c_char,
    llm: *const c_char,
    embedding: *const c_char,
    tokenizer: *const c_char,
    system_prompt: *const c_char,
    user_prompt: *const c_char,
    max_new_tokens: i32,
    temperature: c_float,
    top_p: c_float,
    seed: i32,
}

#[repr(C)]
struct SherpaOnnxOfflineModelConfig {
    transducer: SherpaOnnxOfflineTransducerModelConfig,
    paraformer: SherpaOnnxOfflineParaformerModelConfig,
    nemo_ctc: SherpaOnnxOfflineNemoEncDecCtcModelConfig,
    whisper: SherpaOnnxOfflineWhisperModelConfig,
    tdnn: SherpaOnnxOfflineTdnnModelConfig,
    tokens: *const c_char,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    telespeech_ctc: *const c_char,
    sense_voice: SherpaOnnxOfflineSenseVoiceModelConfig,
    moonshine: SherpaOnnxOfflineMoonshineModelConfig,
    fire_red_asr: SherpaOnnxOfflineFireRedAsrModelConfig,
    dolphin: SherpaOnnxOfflineDolphinModelConfig,
    zipformer_ctc: SherpaOnnxOfflineZipformerCtcModelConfig,
    canary: SherpaOnnxOfflineCanaryModelConfig,
    wenet_ctc: SherpaOnnxOfflineWenetCtcModelConfig,
    omnilingual: SherpaOnnxOfflineOmnilingualAsrCtcModelConfig,
    medasr: SherpaOnnxOfflineMedAsrCtcModelConfig,
    funasr_nano: SherpaOnnxOfflineFunASRNanoModelConfig,
}

#[repr(C)]
struct SherpaOnnxOfflineLMConfig {
    model: *const c_char,
    scale: c_float,
}

#[repr(C)]
struct SherpaOnnxHomophoneReplacerConfig {
    dict_dir: *const c_char,
    lexicon: *const c_char,
    rule_fsts: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOfflineRecognizerConfig {
    feat_config: SherpaOnnxFeatureConfig,
    model_config: SherpaOnnxOfflineModelConfig,
    lm_config: SherpaOnnxOfflineLMConfig,
    decoding_method: *const c_char,
    max_active_paths: i32,
    hotwords_file: *const c_char,
    hotwords_score: c_float,
    rule_fsts: *const c_char,
    rule_fars: *const c_char,
    blank_penalty: c_float,
    hr: SherpaOnnxHomophoneReplacerConfig,
}

#[repr(C)]
struct SherpaOnnxOfflineRecognizerResult {
    text: *const c_char,
    timestamps: *mut c_float,
    count: i32,
    tokens: *const c_char,
    tokens_arr: *const *const c_char,
    json: *const c_char,
    lang: *const c_char,
    emotion: *const c_char,
    event: *const c_char,
    durations: *mut c_float,
    ys_log_probs: *mut c_float,
}

#[repr(C)]
struct SherpaOnnxSileroVadModelConfig {
    model: *const c_char,
    threshold: c_float,
    min_silence_duration: c_float,
    min_speech_duration: c_float,
    window_size: i32,
    max_speech_duration: c_float,
}

#[repr(C)]
struct SherpaOnnxTenVadModelConfig {
    model: *const c_char,
    threshold: c_float,
    min_silence_duration: c_float,
    min_speech_duration: c_float,
    window_size: i32,
    max_speech_duration: c_float,
}

#[repr(C)]
struct SherpaOnnxVadModelConfig {
    silero_vad: SherpaOnnxSileroVadModelConfig,
    sample_rate: i32,
    num_threads: i32,
    provider: *const c_char,
    debug: i32,
    ten_vad: SherpaOnnxTenVadModelConfig,
}

#[repr(C)]
struct SherpaOnnxSpeechSegment {
    start: i32,
    samples: *mut c_float,
    n: i32,
}

enum SherpaOnnxOfflineRecognizer {}
enum SherpaOnnxOfflineStream {}
enum SherpaOnnxVoiceActivityDetector {}

type FnCreateOfflineRecognizer = unsafe extern "C" fn(
    *const SherpaOnnxOfflineRecognizerConfig,
) -> *const SherpaOnnxOfflineRecognizer;
type FnDestroyOfflineRecognizer = unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizer);
type FnCreateOfflineStream =
    unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizer) -> *const SherpaOnnxOfflineStream;
type FnDestroyOfflineStream = unsafe extern "C" fn(*const SherpaOnnxOfflineStream);
type FnAcceptWaveformOffline =
    unsafe extern "C" fn(*const SherpaOnnxOfflineStream, i32, *const c_float, i32);
type FnDecodeOfflineStream =
    unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizer, *const SherpaOnnxOfflineStream);
type FnGetOfflineStreamResult =
    unsafe extern "C" fn(*const SherpaOnnxOfflineStream) -> *const SherpaOnnxOfflineRecognizerResult;
type FnDestroyOfflineRecognizerResult =
    unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerResult);

type FnCreateVad = unsafe extern "C" fn(
    *const SherpaOnnxVadModelConfig,
    c_float,
) -> *const SherpaOnnxVoiceActivityDetector;
type FnDestroyVad = unsafe extern "C" fn(*const SherpaOnnxVoiceActivityDetector);
type FnVadAcceptWaveform =
    unsafe extern "C" fn(*const SherpaOnnxVoiceActivityDetector, *const c_float, i32);
type FnVadEmpty = unsafe extern "C" fn(*const SherpaOnnxVoiceActivityDetector) -> i32;
type FnVadFront =
    unsafe extern "C" fn(*const SherpaOnnxVoiceActivityDetector) -> *const SherpaOnnxSpeechSegment;
type FnVadPop = unsafe extern "C" fn(*const SherpaOnnxVoiceActivityDetector);
type FnVadClear = unsafe extern "C" fn(*const SherpaOnnxVoiceActivityDetector);
type FnVadReset = unsafe extern "C" fn(*const SherpaOnnxVoiceActivityDetector);
type FnDestroySpeechSegment = unsafe extern "C" fn(*const SherpaOnnxSpeechSegment);

/// In-process Silero VAD + swappable STT engine (`Offline Whisper` or `Groq Whisper Large v3 Turbo`).
///
/// Ownership lives exclusively on the dedicated audio worker thread.
pub struct NativeMoonshineStt {
    _ort_lib: Option<Library>,
    lib: Library,
    /// Non-null only for `SttEngineKind::Offline`; null for `GroqWhisper` (0 MB local STT RAM!).
    recognizer: *const SherpaOnnxOfflineRecognizer,
    vad: *const SherpaOnnxVoiceActivityDetector,
    vad_pending: Vec<f32>,
    raw_ring: VecDeque<f32>,
    ring_start_sample: usize,
    vad_total_samples: usize,
    agc: AdaptiveMicGain,
    options: SttLoadOptions,
}

unsafe impl Send for NativeMoonshineStt {}

impl NativeMoonshineStt {
    /// Loads Silero VAD and offline STT with default options.
    pub fn load(models_dir: &Path) -> Result<Self, String> {
        Self::load_with_options(models_dir, SttLoadOptions::default())
    }

    /// Backwards-compatible helper used by unit tests.
    pub fn load_with_hotwords(models_dir: &Path, hotwords: &[String]) -> Result<Self, String> {
        Self::load_with_options(
            models_dir,
            SttLoadOptions {
                prompt_hints: hotwords.join(", "),
                ..Default::default()
            },
        )
    }

    /// Loads Silero VAD and either the local offline STT model (`Offline`) or a
    /// VAD-only zero-STT-RAM configuration (`GroqWhisper` cloud transcription).
    pub fn load_with_options(models_dir: &Path, options: SttLoadOptions) -> Result<Self, String> {
        let kws_dir = models_dir.join("kws");
        let c_api_lib = find_sherpa_c_api_lib(&kws_dir)
            .ok_or_else(|| "Sherpa-ONNX shared runtime library not found".to_string())?;

        let (ort_lib, lib) = load_shared_libraries(&c_api_lib)?;

        let vad_model = resolve_vad_model(models_dir)
            .ok_or_else(|| "Silero VAD model (`silero_vad.onnx`) not downloaded yet".to_string())?;
        let vad_c = path_to_cstring(&vad_model)?;
        let provider_c = CString::new("cpu").map_err(|e| e.to_string())?;

        let silence_secs = (options.silence_ms.clamp(500, 2500) as f32) / 1000.0;
        let mut vad_cfg: SherpaOnnxVadModelConfig = unsafe { std::mem::zeroed() };
        vad_cfg.silero_vad = SherpaOnnxSileroVadModelConfig {
            model: vad_c.as_ptr(),
            // 0.42 rejects keyboard taps, mouse clicks, and fan noise cleanly while capturing
            // real voice lifted by SNR-gated AGC; supports up to 30s continuous speech.
            threshold: 0.42,
            min_silence_duration: silence_secs,
            min_speech_duration: 0.25,
            window_size: VAD_WINDOW_SAMPLES as i32,
            max_speech_duration: 30.0,
        };
        vad_cfg.sample_rate = 16_000;
        vad_cfg.num_threads = 1;
        vad_cfg.provider = provider_c.as_ptr();
        vad_cfg.debug = 0;

        // Fast zero-STT-RAM path when user selects Groq Whisper Large v3 Turbo:
        // loads ONLY Silero VAD (643 KB) locally!
        if options.engine == SttEngineKind::GroqWhisper {
            let vad = unsafe {
                let create_vad: Symbol<FnCreateVad> = lib
                    .get(b"SherpaOnnxCreateVoiceActivityDetector\0")
                    .map_err(|e| format!("Missing SherpaOnnxCreateVoiceActivityDetector: {e}"))?;
                let vad_ptr = create_vad(&vad_cfg, 30.0);
                if vad_ptr.is_null() {
                    return Err("Failed to initialize Silero VAD".to_string());
                }
                vad_ptr
            };

            info!(
                target: "jarvis::stt",
                backend = "Groq Whisper Large v3 Turbo (VAD-only local, 0 MB STT RAM)",
                silence_ms = options.silence_ms,
                "loaded Silero VAD for cloud Whisper STT"
            );

            return Ok(Self {
                _ort_lib: ort_lib,
                lib,
                recognizer: ptr::null(),
                vad,
                vad_pending: Vec::with_capacity(VAD_WINDOW_SAMPLES * 4),
                raw_ring: VecDeque::with_capacity(RAW_RING_MAX_SAMPLES),
                ring_start_sample: 0,
                vad_total_samples: 0,
                agc: AdaptiveMicGain::new(),
                options,
            });
        }

        let files = resolve_stt_files(models_dir)
            .ok_or_else(|| "Local offline STT model not downloaded yet".to_string())?;
        let greedy_c = CString::new("greedy_search").map_err(|e| e.to_string())?;
        let nemo_type_c = CString::new("nemo_transducer").map_err(|e| e.to_string())?;

        // Keep CStrings alive across `SherpaOnnxCreateOfflineRecognizer`.
        let mut owned_cstrings: Vec<CString> = Vec::new();
        let mut rec_cfg: SherpaOnnxOfflineRecognizerConfig = unsafe { std::mem::zeroed() };
        rec_cfg.feat_config = SherpaOnnxFeatureConfig {
            sample_rate: 16_000,
            feature_dim: 80,
        };
        // Keep num_threads = 1 so ONNX Runtime never spawns busy-spin intra-op worker threads.
        rec_cfg.model_config.num_threads = 1;
        rec_cfg.model_config.debug = 0;
        rec_cfg.model_config.provider = provider_c.as_ptr();
        rec_cfg.decoding_method = greedy_c.as_ptr();
        rec_cfg.max_active_paths = 4;

        let backend_label: &str;
        let model_dir_for_weights: Option<PathBuf>;
        match &files.backend {
            SttBackendFiles::Whisper {
                encoder,
                decoder,
                tokens,
            } => {
                model_dir_for_weights = encoder.parent().map(Path::to_path_buf);
                let enc_c = path_to_cstring(encoder)?;
                let dec_c = path_to_cstring(decoder)?;
                let tok_c = path_to_cstring(tokens)?;
                let lang_c = CString::new("en").map_err(|e| e.to_string())?;
                let task_c = CString::new("transcribe").map_err(|e| e.to_string())?;

                rec_cfg.model_config.whisper = SherpaOnnxOfflineWhisperModelConfig {
                    encoder: enc_c.as_ptr(),
                    decoder: dec_c.as_ptr(),
                    language: lang_c.as_ptr(),
                    task: task_c.as_ptr(),
                    tail_paddings: -1,
                };
                rec_cfg.model_config.tokens = tok_c.as_ptr();
                owned_cstrings.extend([enc_c, dec_c, tok_c, lang_c, task_c]);
                let fname = encoder
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("whisper");
                backend_label = if fname.contains("distil-small") {
                    "Distil-Whisper small.en (int8)"
                } else if fname.contains("small") {
                    "Whisper small.en (int8)"
                } else {
                    "Whisper base.en (int8)"
                };
            }
            SttBackendFiles::ParakeetTdt {
                encoder,
                decoder,
                joiner,
                tokens,
            } => {
                model_dir_for_weights = encoder.parent().map(Path::to_path_buf);
                let enc_c = path_to_cstring(encoder)?;
                let dec_c = path_to_cstring(decoder)?;
                let joi_c = path_to_cstring(joiner)?;
                let tok_c = path_to_cstring(tokens)?;

                rec_cfg.model_config.transducer = SherpaOnnxOfflineTransducerModelConfig {
                    encoder: enc_c.as_ptr(),
                    decoder: dec_c.as_ptr(),
                    joiner: joi_c.as_ptr(),
                };
                rec_cfg.model_config.tokens = tok_c.as_ptr();
                rec_cfg.model_config.model_type = nemo_type_c.as_ptr();
                owned_cstrings.extend([enc_c, dec_c, joi_c, tok_c]);
                backend_label = "NVIDIA Parakeet TDT 0.6B v2 (int8)";
            }
            SttBackendFiles::Moonshine {
                preprocessor,
                encoder,
                uncached_decoder,
                cached_decoder,
                tokens,
            } => {
                model_dir_for_weights = encoder.parent().map(Path::to_path_buf);
                let pre_c = path_to_cstring(preprocessor)?;
                let enc_c = path_to_cstring(encoder)?;
                let unc_c = path_to_cstring(uncached_decoder)?;
                let cac_c = path_to_cstring(cached_decoder)?;
                let tok_c = path_to_cstring(tokens)?;

                rec_cfg.model_config.moonshine = SherpaOnnxOfflineMoonshineModelConfig {
                    preprocessor: pre_c.as_ptr(),
                    encoder: enc_c.as_ptr(),
                    uncached_decoder: unc_c.as_ptr(),
                    cached_decoder: cac_c.as_ptr(),
                };
                rec_cfg.model_config.tokens = tok_c.as_ptr();
                owned_cstrings.extend([pre_c, enc_c, unc_c, cac_c, tok_c]);
                backend_label = "Moonshine Base (int8)";
            }
        }
        let _keep_alive = &owned_cstrings;

        let (recognizer, vad) = unsafe {
            let create_rec: Symbol<FnCreateOfflineRecognizer> = lib
                .get(b"SherpaOnnxCreateOfflineRecognizer\0")
                .map_err(|e| format!("Missing SherpaOnnxCreateOfflineRecognizer: {e}"))?;
            let destroy_rec: Symbol<FnDestroyOfflineRecognizer> = lib
                .get(b"SherpaOnnxDestroyOfflineRecognizer\0")
                .map_err(|e| format!("Missing SherpaOnnxDestroyOfflineRecognizer: {e}"))?;
            let create_vad: Symbol<FnCreateVad> = lib
                .get(b"SherpaOnnxCreateVoiceActivityDetector\0")
                .map_err(|e| format!("Missing SherpaOnnxCreateVoiceActivityDetector: {e}"))?;

            let prev_cwd = std::env::current_dir().ok();
            if let Some(ref dir) = model_dir_for_weights {
                let _ = std::env::set_current_dir(dir);
            }
            let rec_ptr = create_rec(&rec_cfg);
            if let Some(prev) = prev_cwd {
                let _ = std::env::set_current_dir(prev);
            }

            if rec_ptr.is_null() {
                return Err(format!("Failed to initialize {backend_label} offline STT recognizer"));
            }

            let vad_ptr = create_vad(&vad_cfg, 30.0);
            if vad_ptr.is_null() {
                destroy_rec(rec_ptr);
                return Err("Failed to initialize Silero VAD".to_string());
            }

            (rec_ptr, vad_ptr)
        };

        info!(
            target: "jarvis::stt",
            backend = backend_label,
            silence_ms = options.silence_ms,
            "loaded Silero VAD + offline STT engine"
        );

        Ok(Self {
            _ort_lib: ort_lib,
            lib,
            recognizer,
            vad,
            vad_pending: Vec::with_capacity(VAD_WINDOW_SAMPLES * 4),
            raw_ring: VecDeque::with_capacity(RAW_RING_MAX_SAMPLES),
            ring_start_sample: 0,
            vad_total_samples: 0,
            agc: AdaptiveMicGain::new(),
            options,
        })
    }

    /// Resets VAD state and clears buffered audio (e.g., on wake or after TTS finishes).
    pub fn reset(&mut self) {
        self.vad_pending.clear();
        self.raw_ring.clear();
        self.ring_start_sample = 0;
        self.vad_total_samples = 0;
        self.agc.reset();
        unsafe {
            if let Ok(clear) = self
                .lib
                .get::<FnVadClear>(b"SherpaOnnxVoiceActivityDetectorClear\0")
            {
                clear(self.vad);
            }
            if let Ok(reset) = self
                .lib
                .get::<FnVadReset>(b"SherpaOnnxVoiceActivityDetectorReset\0")
            {
                reset(self.vad);
            }
        }
    }

    /// Feeds 16 kHz mono f32 audio into Silero VAD; whenever a complete spoken
    /// utterance ends, transcribes it with Moonshine and returns all transcripts.
    pub fn accept_samples(&mut self, samples: &[f32]) -> Result<Vec<String>, String> {
        if samples.is_empty() {
            return Ok(Vec::new());
        }

        // Apply SNR-gated speech-adaptive gain so quiet USB mics (-24 dB) enter Silero VAD
        // cleanly at ~0.18 RMS without amplifying ambient room noise or laptop fan hum.
        self.agc.apply_chunk(samples, &mut self.vad_pending);

        let mut transcripts = Vec::new();

        unsafe {
            let vad_accept: Symbol<FnVadAcceptWaveform> = self
                .lib
                .get(b"SherpaOnnxVoiceActivityDetectorAcceptWaveform\0")
                .map_err(|e| format!("Missing VAD accept symbol: {e}"))?;
            let vad_empty: Symbol<FnVadEmpty> = self
                .lib
                .get(b"SherpaOnnxVoiceActivityDetectorEmpty\0")
                .map_err(|e| format!("Missing VAD empty symbol: {e}"))?;
            let vad_front: Symbol<FnVadFront> = self
                .lib
                .get(b"SherpaOnnxVoiceActivityDetectorFront\0")
                .map_err(|e| format!("Missing VAD front symbol: {e}"))?;
            let vad_pop: Symbol<FnVadPop> = self
                .lib
                .get(b"SherpaOnnxVoiceActivityDetectorPop\0")
                .map_err(|e| format!("Missing VAD pop symbol: {e}"))?;
            let destroy_seg: Symbol<FnDestroySpeechSegment> = self
                .lib
                .get(b"SherpaOnnxDestroySpeechSegment\0")
                .map_err(|e| format!("Missing VAD destroy segment symbol: {e}"))?;

            while self.vad_pending.len() >= VAD_WINDOW_SAMPLES {
                let win: Vec<f32> = self.vad_pending.drain(..VAD_WINDOW_SAMPLES).collect();
                self.raw_ring.extend(win.iter().copied());
                self.vad_total_samples += win.len();
                if self.raw_ring.len() > RAW_RING_MAX_SAMPLES {
                    let drop_n = self.raw_ring.len() - RAW_RING_MAX_SAMPLES;
                    self.raw_ring.drain(..drop_n);
                    self.ring_start_sample += drop_n;
                }
                vad_accept(self.vad, win.as_ptr(), win.len() as i32);

                while vad_empty(self.vad) == 0 {
                    let seg_ptr = vad_front(self.vad);
                    if !seg_ptr.is_null() {
                        let n = (*seg_ptr).n.max(0) as usize;
                        let seg_start = (*seg_ptr).start.max(0) as usize;
                        if n > 0 && !(*seg_ptr).samples.is_null() {
                            let seg_slice = std::slice::from_raw_parts((*seg_ptr).samples, n);
                            let peak = seg_slice
                                .iter()
                                .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
                            let seg_rms = (seg_slice.iter().map(|&s| s * s).sum::<f32>()
                                / n.max(1) as f32)
                                .sqrt();
                            let seg_dur = n as f32 / 16_000.0;
                            let is_click =
                                seg_dur < 0.45 && (peak / seg_rms.max(1e-5)) > 11.0;
                            // Strict speech-energy gate: ignore quiet background hum & impulsive clicks
                            // so Jarvis never hallucinates words you did not say.
                            if peak >= 0.035 && seg_rms >= 0.014 && !is_click {
                                // Prepend up to 320 ms of real mic audio captured right before
                                // VAD triggered so leading consonants ("J" in "Jarvis") are preserved.
                                let mut pre_roll: Vec<f32> = Vec::new();
                                if seg_start >= self.ring_start_sample {
                                    let rel_end = (seg_start - self.ring_start_sample)
                                        .min(self.raw_ring.len());
                                    let rel_start = rel_end.saturating_sub(PRE_ROLL_SAMPLES);
                                    if rel_start < rel_end {
                                        pre_roll.extend(
                                            self.raw_ring
                                                .range(rel_start..rel_end)
                                                .copied(),
                                        );
                                    }
                                }

                                let full_peak = pre_roll
                                    .iter()
                                    .chain(seg_slice.iter())
                                    .fold(peak, |acc, &s| acc.max(s.abs()));
                                let gain = if full_peak < 0.75 {
                                    (0.80 / full_peak).min(6.0)
                                } else {
                                    1.0
                                };
                                let lead_pad = 1600usize; // 100 ms clean lead-in
                                let tail_pad = 2400usize; // 150 ms clean tail
                                let mut clean =
                                    Vec::with_capacity(lead_pad + pre_roll.len() + n + tail_pad);
                                clean.resize(lead_pad, 0.0_f32);
                                for &s in pre_roll.iter().chain(seg_slice.iter()) {
                                    clean.push((s * gain).clamp(-0.98, 0.98));
                                }
                                clean.resize(clean.len() + tail_pad, 0.0_f32);

                                let duration_secs = (pre_roll.len() + n) as f32 / 16_000.0;
                                match self.transcribe_samples(&clean) {
                                    Ok(text) => {
                                        if !is_stt_hallucination(&text, duration_secs) {
                                            transcripts.push(text);
                                        } else if !text.trim().is_empty() {
                                            debug!(
                                                target: "jarvis::stt",
                                                discarded = %text,
                                                "filtered Whisper noise hallucination"
                                            );
                                        }
                                    }
                                    Err(err) => {
                                        warn!(
                                            target: "jarvis::stt",
                                            error = %err,
                                            "speech transcription failed"
                                        );
                                    }
                                }
                            }
                        }
                        destroy_seg(seg_ptr);
                    }
                    vad_pop(self.vad);
                }
            }
        }

        Ok(transcripts)
    }

    /// Transcribes a single 16 kHz mono f32 speech clip using either the local offline
    /// recognizer or Groq Whisper Large v3 Turbo (`ADR-VP-10`, zero disk writes).
    pub fn transcribe_samples(&self, samples: &[f32]) -> Result<String, String> {
        if samples.is_empty() {
            return Ok(String::new());
        }

        if self.options.engine == SttEngineKind::GroqWhisper {
            return self.transcribe_samples_groq(samples);
        }

        if self.recognizer.is_null() {
            return Err("Offline STT recognizer is not loaded.".to_string());
        }

        let started = Instant::now();

        unsafe {
            let create_stream: Symbol<FnCreateOfflineStream> = self
                .lib
                .get(b"SherpaOnnxCreateOfflineStream\0")
                .map_err(|e| format!("Missing CreateOfflineStream: {e}"))?;
            let destroy_stream: Symbol<FnDestroyOfflineStream> = self
                .lib
                .get(b"SherpaOnnxDestroyOfflineStream\0")
                .map_err(|e| format!("Missing DestroyOfflineStream: {e}"))?;
            let accept: Symbol<FnAcceptWaveformOffline> = self
                .lib
                .get(b"SherpaOnnxAcceptWaveformOffline\0")
                .map_err(|e| format!("Missing AcceptWaveformOffline: {e}"))?;
            let decode: Symbol<FnDecodeOfflineStream> = self
                .lib
                .get(b"SherpaOnnxDecodeOfflineStream\0")
                .map_err(|e| format!("Missing DecodeOfflineStream: {e}"))?;
            let get_result: Symbol<FnGetOfflineStreamResult> = self
                .lib
                .get(b"SherpaOnnxGetOfflineStreamResult\0")
                .map_err(|e| format!("Missing GetOfflineStreamResult: {e}"))?;
            let destroy_result: Symbol<FnDestroyOfflineRecognizerResult> = self
                .lib
                .get(b"SherpaOnnxDestroyOfflineRecognizerResult\0")
                .map_err(|e| format!("Missing DestroyOfflineRecognizerResult: {e}"))?;

            let stream = create_stream(self.recognizer);
            if stream.is_null() {
                return Err("Failed to create offline STT stream".to_string());
            }

            accept(stream, 16_000, samples.as_ptr(), samples.len() as c_int);
            decode(self.recognizer, stream);

            let res_ptr = get_result(stream);
            let text = if !res_ptr.is_null() && !(*res_ptr).text.is_null() {
                CStr::from_ptr((*res_ptr).text)
                    .to_string_lossy()
                    .trim()
                    .to_string()
            } else {
                String::new()
            };

            if !res_ptr.is_null() {
                destroy_result(res_ptr);
            }
            destroy_stream(stream);

            debug!(
                target: "jarvis::stt",
                audio_ms = (samples.len() * 1000) / 16_000,
                infer_ms = started.elapsed().as_millis(),
                transcript = %text,
                "transcribed utterance with offline Whisper"
            );

            Ok(text)
        }
    }

    fn transcribe_samples_groq(&self, samples: &[f32]) -> Result<String, String> {
        let started = Instant::now();
        let api_key = self
            .options
            .groq_profile_id
            .as_deref()
            .and_then(|id| get_provider_secret(id).ok().flatten())
            .or_else(|| get_provider_secret("groq").ok().flatten())
            .or_else(|| crate::providers::keyring::get_secret(GROQ_API_KEY_ACCOUNT).ok().flatten())
            .ok_or_else(|| {
                "Groq Whisper STT requires a Groq API key in Settings → Models (OS Keyring), or switch Speech Recognition to Offline Whisper."
                    .to_string()
            })?;

        let wav_bytes = encode_pcm16_wav_in_memory(samples, 16_000);
        let boundary = "----JarvisWhisperBoundary9f8e7d6c";
        let body = build_groq_whisper_multipart(
            boundary,
            &wav_bytes,
            &self.options.language,
            &self.options.prompt_hints,
        );
        let url = format!("{GROQ_BASE_URL}/audio/transcriptions");
        let content_type = format!("multipart/form-data; boundary={boundary}");

        let text = tauri::async_runtime::block_on(async move {
            // Reuse warm keep-alive HTTP/2 pool so Groq STT skips cold TLS handshakes!
            let client = shared_http_client();

            let resp = client
                .post(&url)
                .timeout(Duration::from_secs(12))
                .header("Authorization", format!("Bearer {}", api_key.trim()))
                .header("Content-Type", content_type)
                .body(body)
                .send()
                .await
                .map_err(|e| format!("Groq Whisper STT request failed: {e}"))?;

            let status = resp.status();
            let raw = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(format!(
                    "Groq Whisper STT failed (HTTP {}): {}",
                    status.as_u16(),
                    raw.chars().take(160).collect::<String>()
                ));
            }

            let val: serde_json::Value = serde_json::from_str(&raw)
                .map_err(|e| format!("Groq Whisper returned invalid JSON: {e}"))?;
            Ok(val
                .get("text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string())
        })?;

        debug!(
            target: "jarvis::stt",
            audio_ms = (samples.len() * 1000) / 16_000,
            infer_ms = started.elapsed().as_millis(),
            transcript = %text,
            "transcribed utterance with Groq Whisper Large v3 Turbo"
        );

        Ok(text)
    }
}

/// Encodes mono f32 PCM samples (`-1.0..=1.0`) into a 16-bit PCM WAV byte vector entirely in RAM.
pub fn encode_pcm16_wav_in_memory(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let byte_rate = sample_rate * 2;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let clamped = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&clamped.to_le_bytes());
    }
    out
}

fn build_groq_whisper_multipart(
    boundary: &str,
    wav_bytes: &[u8],
    language: &str,
    prompt_hints: &str,
) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav_bytes.len() + 1024);

    let push_field = |buf: &mut Vec<u8>, name: &str, value: &str| {
        buf.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        buf.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    };

    push_field(&mut body, "model", "whisper-large-v3-turbo");
    let lang = language.trim().to_ascii_lowercase();
    if !lang.is_empty() && lang != "auto" {
        push_field(&mut body, "language", &lang);
    }
    push_field(&mut body, "temperature", "0");
    push_field(&mut body, "response_format", "json");
    if !prompt_hints.trim().is_empty() {
        let clipped: String = prompt_hints.trim().chars().take(240).collect();
        push_field(&mut body, "prompt", &clipped);
    }

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n",
    );
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

impl Drop for NativeMoonshineStt {
    fn drop(&mut self) {
        unsafe {
            if !self.vad.is_null() {
                if let Ok(destroy_vad) =
                    self.lib.get::<FnDestroyVad>(b"SherpaOnnxDestroyVoiceActivityDetector\0")
                {
                    destroy_vad(self.vad);
                }
                self.vad = ptr::null();
            }
            if !self.recognizer.is_null() {
                if let Ok(destroy_rec) = self
                    .lib
                    .get::<FnDestroyOfflineRecognizer>(b"SherpaOnnxDestroyOfflineRecognizer\0")
                {
                    destroy_rec(self.recognizer);
                }
                self.recognizer = ptr::null();
            }
        }
    }
}

fn load_shared_libraries(c_api_lib_path: &Path) -> Result<(Option<Library>, Library), String> {
    let mut ort_lib = None;

    if let Some(lib_dir) = c_api_lib_path.parent() {
        crate::os_util::add_dll_search_dir(lib_dir);
        let preferred = [
            lib_dir.join("libonnxruntime.so"),
            lib_dir.join("onnxruntime.dll"),
            lib_dir.join("libonnxruntime.dylib"),
        ];
        let ort_path = preferred
            .into_iter()
            .find(|p| p.is_file())
            .or_else(|| {
                fs::read_dir(lib_dir).ok()?.flatten().find_map(|e| {
                    let p = e.path();
                    let n = p.file_name()?.to_str()?;
                    (n.starts_with("libonnxruntime.so") && p.is_file()).then_some(p)
                })
            });

        if let Some(path) = ort_path {
            #[cfg(unix)]
            {
                use libloading::os::unix::{Library as UnixLibrary, RTLD_GLOBAL, RTLD_NOW};
                if let Ok(loaded) = unsafe { UnixLibrary::open(Some(&path), RTLD_NOW | RTLD_GLOBAL) }
                {
                    ort_lib = Some(Library::from(loaded));
                }
            }
            #[cfg(not(unix))]
            {
                if let Ok(loaded) = unsafe { Library::new(&path) } {
                    ort_lib = Some(loaded);
                }
            }
        }
    }

    let c_api_lib = unsafe { Library::new(c_api_lib_path) }.map_err(|e| {
        format!(
            "Failed to load Sherpa-ONNX runtime library {}: {e}",
            c_api_lib_path.display()
        )
    })?;

    Ok((ort_lib, c_api_lib))
}

fn path_to_cstring(path: &Path) -> Result<CString, String> {
    let s = path
        .to_str()
        .ok_or_else(|| format!("Non-UTF-8 path unsupported by runtime: {}", path.display()))?;
    CString::new(s).map_err(|e| format!("Invalid path string {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::match_transcript_to_shortcut;

    #[test]
    fn live_moonshine_stt_transcribes_and_matches_shortcuts_fast() {
        let Some(home) = dirs::data_local_dir() else {
            return;
        };
        let models_dir = home.join("jarvis").join("models");
        let cases = [
            ("/tmp/jarvis_appear_16k.wav", "builtin_appear"),
            ("/tmp/jarvis_show_16k.wav", "builtin_show"),
            ("/tmp/jarvis_turn_off_16k.wav", "builtin_turn_off"),
            ("/tmp/terminal_on_16k.wav", "custom_terminal"),
        ];
        if resolve_stt_files(&models_dir).is_none()
            || !cases.iter().all(|(p, _)| Path::new(p).is_file())
        {
            return;
        }

        let hotwords = vec![
            "Jarvis".to_string(),
            "Jarvis appear".to_string(),
            "Jarvis show".to_string(),
            "Jarvis hide".to_string(),
            "Jarvis sleep".to_string(),
            "Jarvis turn off".to_string(),
            "terminal on".to_string(),
        ];
        let mut stt = NativeMoonshineStt::load_with_hotwords(&models_dir, &hotwords).unwrap();
        let shortcuts = vec![
            ("builtin_appear".to_string(), "JARVIS APPEAR".to_string()),
            ("builtin_show".to_string(), "JARVIS SHOW".to_string()),
            ("builtin_hide".to_string(), "JARVIS HIDE".to_string()),
            ("builtin_sleep".to_string(), "JARVIS SLEEP".to_string()),
            ("builtin_turn_off".to_string(), "JARVIS TURN OFF".to_string()),
            ("custom_terminal".to_string(), "TERMINAL ON".to_string()),
        ];

        let silence = vec![0.0_f32; 1600];
        // Test normal (1.0x), quiet USB mic (0.08x = -22 dB), and ultra-quiet (-28 dB = 0.04x)!
        for scale in [1.0_f32, 0.08_f32, 0.04_f32] {
            for (wav_path, expected_id) in cases {
                stt.reset();
                let raw = fs::read(wav_path).unwrap();
                let samples: Vec<f32> = raw[44..]
                    .chunks_exact(2)
                    .map(|b| (i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0) * scale)
                    .collect();

                let t0 = Instant::now();
                let mut texts = Vec::new();
                for _ in 0..2 {
                    texts.extend(stt.accept_samples(&silence).unwrap());
                }
                for chunk in samples.chunks(1600) {
                    texts.extend(stt.accept_samples(chunk).unwrap());
                }
                // Feed 1.5s silence (> 1.2s default min_silence_duration) to close utterance cleanly.
                for _ in 0..15 {
                    texts.extend(stt.accept_samples(&silence).unwrap());
                }
                let elapsed_ms = t0.elapsed().as_millis();
                println!(
                    "VAD+Whisper(scale={scale}, {wav_path}) -> {texts:?} ({elapsed_ms}ms)"
                );

                let matched = texts
                    .iter()
                    .find_map(|t| match_transcript_to_shortcut(t, &shortcuts));
                assert_eq!(
                    matched.as_deref(),
                    Some(expected_id),
                    "VAD+Whisper (scale={scale}) transcripts {texts:?} failed to match {expected_id}"
                );
            }
        }
    }

    #[test]
    fn hallucination_filter_drops_foreign_blank_and_repetition_loops() {
        assert!(is_stt_hallucination("(speaks in foreign language)", 1.5));
        assert!(is_stt_hallucination("[BLANK_AUDIO]", 0.5));
        assert!(is_stt_hallucination("Thank you.", 0.4));
        assert!(is_stt_hallucination(
            "it's a good game, it's a good game, good, and good, and good, and good, and good",
            3.0
        ));
        assert!(!is_stt_hallucination("Jarvis hide", 0.9));
        assert!(!is_stt_hallucination("Open a new tab in Firefox", 1.8));
    }

    #[test]
    fn wav_encoder_produces_valid_16k_header() {
        let wav = encode_pcm16_wav_in_memory(&[0.0, 0.5, -0.5, 1.0], 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 8);
    }
}
