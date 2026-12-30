//! Fast offline speech-to-text (Silero VAD + Moonshine Base `int8`) via our
//! bundled `libsherpa-onnx-c-api` v1.12.23 dynamic library.
//!
//! Runs strictly while Jarvis is awake (`Listening`):
//! 1. Silero VAD (`silero_vad.onnx`, 643 KB) detects the exact start and end of
//!    each spoken utterance (`min_silence_duration = 0.30s`).
//! 2. Moonshine (`int8`, 4 CPU threads) transcribes the short utterance in
//!    ~80-160 ms on desktop CPUs with high accuracy across diverse accents.

use std::ffi::{CStr, CString};
use std::fs;
use std::os::raw::{c_char, c_float, c_int};
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::Instant;

use libloading::{Library, Symbol};
use tracing::{debug, info};

use crate::audio::wake_word::find_sherpa_c_api_lib;

const VAD_WINDOW_SAMPLES: usize = 512; // 32 ms @ 16 kHz

/// Discovered file paths for Silero VAD + Moonshine offline STT under `models/stt/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SttModelFiles {
    pub vad_model: PathBuf,
    pub preprocessor: PathBuf,
    pub encoder: PathBuf,
    pub uncached_decoder: PathBuf,
    pub cached_decoder: PathBuf,
    pub tokens: PathBuf,
}

/// Inspects `models/stt/` for `silero_vad.onnx` and a Moonshine model folder.
pub fn resolve_stt_files(models_dir: &Path) -> Option<SttModelFiles> {
    let stt_dir = models_dir.join("stt");
    let vad_model = stt_dir.join("silero_vad.onnx");
    if !vad_model.is_file() {
        return None;
    }

    if let Some(files) = resolve_moonshine_in_dir(&stt_dir, &vad_model) {
        return Some(files);
    }

    let entries = fs::read_dir(&stt_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(files) = resolve_moonshine_in_dir(&path, &vad_model) {
                return Some(files);
            }
        }
    }

    None
}

fn resolve_moonshine_in_dir(dir: &Path, vad_model: &Path) -> Option<SttModelFiles> {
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

    Some(SttModelFiles {
        vad_model: vad_model.to_path_buf(),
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

/// In-process Silero VAD + Moonshine Base (`int8`) speech-to-text engine.
///
/// Ownership lives exclusively on the dedicated audio worker thread.
pub struct NativeMoonshineStt {
    _ort_lib: Option<Library>,
    lib: Library,
    recognizer: *const SherpaOnnxOfflineRecognizer,
    vad: *const SherpaOnnxVoiceActivityDetector,
    vad_pending: Vec<f32>,
    /// Unclipped 16 kHz microphone history aligned with Silero VAD sample indices
    /// so we can extract pristine audio with real pre-roll and post-roll context.
    raw_history: Vec<f32>,
    raw_history_offset: usize,
}

unsafe impl Send for NativeMoonshineStt {}

impl NativeMoonshineStt {
    /// Loads Silero VAD and Moonshine Base (`int8`) from `models/stt/`.
    pub fn load(models_dir: &Path) -> Result<Self, String> {
        let files = resolve_stt_files(models_dir)
            .ok_or_else(|| "Local Moonshine STT / Silero VAD models not downloaded yet".to_string())?;
        let kws_dir = models_dir.join("kws");
        let c_api_lib = find_sherpa_c_api_lib(&kws_dir)
            .ok_or_else(|| "Sherpa-ONNX shared runtime library not found".to_string())?;

        let (ort_lib, lib) = load_shared_libraries(&c_api_lib)?;

        let pre_c = path_to_cstring(&files.preprocessor)?;
        let enc_c = path_to_cstring(&files.encoder)?;
        let unc_c = path_to_cstring(&files.uncached_decoder)?;
        let cac_c = path_to_cstring(&files.cached_decoder)?;
        let tok_c = path_to_cstring(&files.tokens)?;
        let vad_c = path_to_cstring(&files.vad_model)?;
        let provider_c = CString::new("cpu").map_err(|e| e.to_string())?;
        let greedy_c = CString::new("greedy_search").map_err(|e| e.to_string())?;

        // Zero-initialize all unused sub-model configs cleanly.
        let mut rec_cfg: SherpaOnnxOfflineRecognizerConfig = unsafe { std::mem::zeroed() };
        rec_cfg.feat_config = SherpaOnnxFeatureConfig {
            sample_rate: 16_000,
            feature_dim: 80,
        };
        rec_cfg.model_config.moonshine = SherpaOnnxOfflineMoonshineModelConfig {
            preprocessor: pre_c.as_ptr(),
            encoder: enc_c.as_ptr(),
            uncached_decoder: unc_c.as_ptr(),
            cached_decoder: cac_c.as_ptr(),
        };
        rec_cfg.model_config.tokens = tok_c.as_ptr();
        rec_cfg.model_config.num_threads = 4;
        rec_cfg.model_config.debug = 0;
        rec_cfg.model_config.provider = provider_c.as_ptr();
        rec_cfg.decoding_method = greedy_c.as_ptr();
        rec_cfg.max_active_paths = 4;

        let mut vad_cfg: SherpaOnnxVadModelConfig = unsafe { std::mem::zeroed() };
        vad_cfg.silero_vad = SherpaOnnxSileroVadModelConfig {
            model: vad_c.as_ptr(),
            threshold: 0.28,
            min_silence_duration: 0.25,
            min_speech_duration: 0.10,
            window_size: VAD_WINDOW_SAMPLES as i32,
            max_speech_duration: 4.5,
        };
        vad_cfg.sample_rate = 16_000;
        vad_cfg.num_threads = 1;
        vad_cfg.provider = provider_c.as_ptr();
        vad_cfg.debug = 0;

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

            let rec_ptr = create_rec(&rec_cfg);
            if rec_ptr.is_null() {
                return Err("Failed to initialize Moonshine offline STT recognizer".to_string());
            }

            let vad_ptr = create_vad(&vad_cfg, 15.0);
            if vad_ptr.is_null() {
                destroy_rec(rec_ptr);
                return Err("Failed to initialize Silero VAD".to_string());
            }

            (rec_ptr, vad_ptr)
        };

        info!(
            target: "jarvis::stt",
            encoder = %files.encoder.display(),
            "loaded Silero VAD + Moonshine offline STT engine"
        );

        Ok(Self {
            _ort_lib: ort_lib,
            lib,
            recognizer,
            vad,
            vad_pending: Vec::with_capacity(VAD_WINDOW_SAMPLES * 4),
            raw_history: Vec::with_capacity(16_000 * 10),
            raw_history_offset: 0,
        })
    }

    /// Resets VAD state and clears buffered audio (e.g., on wake or after TTS finishes).
    pub fn reset(&mut self) {
        self.vad_pending.clear();
        self.raw_history.clear();
        self.raw_history_offset = 0;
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

        // Keep pristine unclipped audio in `raw_history` while feeding smooth 6x tanh
        // soft-boosted audio into Silero VAD so quiet USB mics (-24 dB) trigger reliably.
        self.raw_history.extend_from_slice(samples);
        for &s in samples {
            self.vad_pending.push((s * 6.0).tanh());
        }
        // Cap raw history to last ~12 seconds to keep RAM tiny.
        const MAX_HISTORY: usize = 16_000 * 12;
        if self.raw_history.len() > MAX_HISTORY {
            let drop_n = self.raw_history.len() - MAX_HISTORY;
            self.raw_history.drain(..drop_n);
            self.raw_history_offset += drop_n;
        }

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
                vad_accept(self.vad, win.as_ptr(), win.len() as i32);

                while vad_empty(self.vad) == 0 {
                    let seg_ptr = vad_front(self.vad);
                    if !seg_ptr.is_null() {
                        let start_abs = (*seg_ptr).start.max(0) as usize;
                        let n = (*seg_ptr).n.max(0) as usize;
                        if n > 0 && !(*seg_ptr).samples.is_null() {
                            // Extract pristine unclipped audio from raw_history with 150 ms real
                            // pre-roll and post-roll so initial/final consonants are never chopped.
                            let roll = 2400usize; // 150 ms @ 16 kHz
                            let seg_slice: &[f32] = if start_abs >= self.raw_history_offset {
                                let rel_start = start_abs.saturating_sub(self.raw_history_offset);
                                let from = rel_start.saturating_sub(roll);
                                let to = (rel_start + n + roll).min(self.raw_history.len());
                                if to > from {
                                    &self.raw_history[from..to]
                                } else {
                                    std::slice::from_raw_parts((*seg_ptr).samples, n)
                                }
                            } else {
                                std::slice::from_raw_parts((*seg_ptr).samples, n)
                            };

                            // Soft peak-normalize quiet USB mic clips (up to 20x for -24 dB mics) without clipping.
                            let peak = seg_slice
                                .iter()
                                .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
                            let gain = if peak > 0.002 && peak < 0.80 {
                                (0.85 / peak).min(20.0)
                            } else {
                                1.0
                            };
                            let mut clean = Vec::with_capacity(seg_slice.len());
                            for &s in seg_slice {
                                clean.push((s * gain).clamp(-0.98, 0.98));
                            }

                            if let Ok(text) = self.transcribe_samples(&clean) {
                                if !text.is_empty() {
                                    transcripts.push(text);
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

    /// Transcribes a single 16 kHz mono f32 speech clip directly with Moonshine.
    pub fn transcribe_samples(&self, samples: &[f32]) -> Result<String, String> {
        if samples.is_empty() {
            return Ok(String::new());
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
                "transcribed utterance with Moonshine"
            );

            Ok(text)
        }
    }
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
            ("/tmp/jarvis_turn_off_16k.wav", "builtin_turn_off"),
            ("/tmp/terminal_on_16k.wav", "custom_terminal"),
        ];
        if resolve_stt_files(&models_dir).is_none()
            || !cases.iter().all(|(p, _)| Path::new(p).is_file())
        {
            return;
        }

        let mut stt = NativeMoonshineStt::load(&models_dir).unwrap();
        let shortcuts = vec![
            ("builtin_appear".to_string(), "JARVIS APPEAR".to_string()),
            ("builtin_hide".to_string(), "JARVIS HIDE".to_string()),
            ("builtin_sleep".to_string(), "JARVIS SLEEP".to_string()),
            ("builtin_turn_off".to_string(), "JARVIS TURN OFF".to_string()),
            ("custom_terminal".to_string(), "TERMINAL ON".to_string()),
        ];

        let silence = vec![0.0_f32; 1600];
        // Test BOTH normal volume (1.0x) AND very quiet USB mic volume (0.08x = -22 dB).
        for scale in [1.0_f32, 0.08_f32] {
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
                for _ in 0..5 {
                    texts.extend(stt.accept_samples(&silence).unwrap());
                }
                let elapsed_ms = t0.elapsed().as_millis();
                println!(
                    "VAD+Moonshine(scale={scale}, {wav_path}) -> {texts:?} ({elapsed_ms}ms)"
                );

                let matched = texts
                    .iter()
                    .find_map(|t| match_transcript_to_shortcut(t, &shortcuts));
                assert_eq!(
                    matched.as_deref(),
                    Some(expected_id),
                    "VAD+Moonshine (scale={scale}) transcripts {texts:?} failed to match {expected_id}"
                );
            }
        }
    }
}
