//! Dedicated OpenWakeWord (`hey_jarvis_v0.1.onnx`) engine via dynamic ONNX Runtime.
//!
//! Runs the official 3-stage OpenWakeWord v0.5.1 pipeline directly in-process:
//!   1. `melspectrogram.onnx`  — 16 kHz PCM (int16 scale) -> 32-bin mel frames (`x / 10 + 2`)
//!   2. `embedding_model.onnx` — 76 mel frames `[1, 76, 32, 1]` -> 96-dim speech embedding
//!   3. `hey_jarvis_v0.1.onnx` — 16 embeddings `[1, 16, 96]` -> probability `[0.0, 1.0]`
//!
//! Trained on 200k+ accented and noisy `"Hey Jarvis"` samples; runs at < 1% CPU.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ort::environment::Environment;
use ort::session::builder::GraphOptimizationLevel;
use ort::session::Session;
use ort::value::Tensor;
use tracing::info;

use crate::audio::wake_word::find_sherpa_c_api_lib;
use crate::audio::WakeWordEngine;

const STEP_SAMPLES: usize = 1_280; // 80 ms @ 16 kHz
const MEL_CONTEXT_SAMPLES: usize = 480; // 3 * 160 overlap for melspectrogram.onnx
const MEL_BINS: usize = 32;
const MEL_WINDOW_FRAMES: usize = 76;
const MEL_STRIDE_FRAMES: usize = 8;
const EMB_DIM: usize = 96;
const EMB_WINDOW_FRAMES: usize = 16;
const DEFAULT_THRESHOLD: f32 = 0.22;
const COOLDOWN_STEPS: u32 = 16; // ~1.3s refractory period after a match
/// Sensitive silence floor in int16 scale (~0.0006 normalized — catches whispers even at 40% OS mic gain).
const SILENCE_RMS_INT16: f32 = 20.0;
/// Run full ONNX pipeline for 25 trailing silent steps (~2.0 s) after speech before sleeping (`ADR-VP-14`).
const SILENCE_HANGOVER_STEPS: u32 = 25;

static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

pub struct OwwModelFiles {
    pub mel: PathBuf,
    pub embedding: PathBuf,
    pub wakeword: PathBuf,
}

/// Checks if the OpenWakeWord `hey_jarvis` model bundle exists under `models/oww/`.
pub fn resolve_oww_files(models_dir: &Path) -> Option<OwwModelFiles> {
    let oww_dir = models_dir.join("oww");
    let mel = oww_dir.join("melspectrogram.onnx");
    let embedding = oww_dir.join("embedding_model.onnx");
    let wakeword = oww_dir.join("hey_jarvis_v0.1.onnx");

    if mel.is_file() && embedding.is_file() && wakeword.is_file() {
        Some(OwwModelFiles {
            mel,
            embedding,
            wakeword,
        })
    } else {
        None
    }
}

/// Returns `true` when the configured wake phrase matches our dedicated OpenWakeWord preset.
pub fn supports_oww_phrase(phrase: &str) -> bool {
    let norm = phrase
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase();
    norm == "HEY JARVIS" || norm == "JARVIS"
}

fn search_ort_in_dir(dir: &Path, depth: u8) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    for name in ["libonnxruntime.so", "onnxruntime.dll", "libonnxruntime.dylib"] {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(n) = p.file_name().and_then(|s| s.to_str()) {
                if n.starts_with("libonnxruntime.so") {
                    return Some(p);
                }
            }
        } else if depth > 0 && p.is_dir() {
            subdirs.push(p);
        }
    }
    for sub in subdirs {
        if let Some(found) = search_ort_in_dir(&sub, depth - 1) {
            return Some(found);
        }
    }
    None
}

/// Resolves `libonnxruntime.so` / `onnxruntime.dll` from either the lightweight
/// `models/oww/runtime/` pack (`~7.9 MB`) or an existing `models/kws/runtime/` install.
pub fn find_onnxruntime_lib(models_dir: &Path) -> Option<PathBuf> {
    if let Some(found) = search_ort_in_dir(&models_dir.join("oww").join("runtime"), 2) {
        return Some(found);
    }
    let kws_dir = models_dir.join("kws");
    if let Some(c_api) = find_sherpa_c_api_lib(&kws_dir) {
        if let Some(lib_dir) = c_api.parent() {
            if let Some(found) = search_ort_in_dir(lib_dir, 0) {
                return Some(found);
            }
        }
    }
    search_ort_in_dir(&kws_dir.join("runtime"), 2)
}

/// Returns `true` when the lightweight OpenWakeWord `"Hey Jarvis"` models AND ONNX Runtime are installed.
pub fn is_oww_ready(models_dir: &Path) -> bool {
    resolve_oww_files(models_dir).is_some() && find_onnxruntime_lib(models_dir).is_some()
}

fn ensure_ort_initialized(models_dir: &Path) -> Result<Environment, String> {
    ORT_ENV
        .get_or_init(|| {
            let ort_path = find_onnxruntime_lib(models_dir).ok_or_else(|| {
                "ONNX Runtime library not installed yet — click Install Wake Word in Settings."
                    .to_string()
            })?;
            if let Some(parent) = ort_path.parent() {
                crate::os_util::add_dll_search_dir(parent);
            }
            let env = ort::init_from(&ort_path)
                .map_err(|e| format!("Failed to load ONNX Runtime from {}: {e}", ort_path.display()))?
                .with_name("jarvis-oww")
                .build()
                .map_err(|e| format!("Failed to initialize ONNX Runtime environment: {e}"))?;
            info!(
                target: "jarvis::oww",
                ort = %ort_path.display(),
                "initialized ONNX Runtime for OpenWakeWord"
            );
            Ok(env)
        })
        .clone()
}

fn load_session(env: &Environment, path: &Path) -> Result<Session, String> {
    Session::builder(env)
        .map_err(|e| format!("ORT session builder error: {e}"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|e| format!("ORT optimization error: {e}"))?
        .with_intra_threads(1)
        .map_err(|e| format!("ORT thread config error: {e}"))?
        .with_inter_threads(1)
        .map_err(|e| format!("ORT inter-thread config error: {e}"))?
        .with_memory_pattern(false)
        .map_err(|e| format!("ORT memory pattern config error: {e}"))?
        .commit_from_file(path)
        .map_err(|e| format!("Failed to load ONNX model {}: {e}", path.display()))
}

/// Dedicated OpenWakeWord engine for `"HEY JARVIS"`.
pub struct OpenWakeWordEngine {
    mel_session: Session,
    emb_session: Session,
    ww_session: Session,
    /// Raw int16-scaled PCM buffer (`[-32768.0, 32767.0]`).
    pcm_pending: Vec<f32>,
    /// Previous 480 samples kept for melspectrogram frame overlap.
    pcm_context: Vec<f32>,
    /// Rolling buffer of 32-bin mel frames.
    mel_frames: VecDeque<[f32; MEL_BINS]>,
    mel_frames_since_emb: usize,
    /// Rolling buffer of 96-dim speech embeddings.
    embeddings: VecDeque<[f32; EMB_DIM]>,
    cooldown: u32,
    threshold: f32,
    silent_steps: u32,
}

impl OpenWakeWordEngine {
    pub fn load(models_dir: &Path) -> Result<Self, String> {
        let files = resolve_oww_files(models_dir)
            .ok_or_else(|| "OpenWakeWord models not found in models/oww/".to_string())?;
        let env = ensure_ort_initialized(models_dir)?;

        let mel_session = load_session(&env, &files.mel)?;
        let emb_session = load_session(&env, &files.embedding)?;
        let ww_session = load_session(&env, &files.wakeword)?;

        info!(
            target: "jarvis::oww",
            model = %files.wakeword.display(),
            "loaded OpenWakeWord hey_jarvis_v0.1 engine"
        );

        Ok(Self {
            mel_session,
            emb_session,
            ww_session,
            pcm_pending: Vec::with_capacity(STEP_SAMPLES * 2),
            pcm_context: vec![0.0_f32; MEL_CONTEXT_SAMPLES],
            mel_frames: VecDeque::with_capacity(256),
            mel_frames_since_emb: 0,
            embeddings: VecDeque::with_capacity(32),
            cooldown: 0,
            threshold: DEFAULT_THRESHOLD,
            silent_steps: 0,
        })
    }

    fn process_step(&mut self, step: &[f32]) -> Result<bool, String> {
        // Siri-style silence energy gate (`ADR-VP-14`):
        // Once all rolling buffers are primed and the room has been silent for >2.0 s,
        // skip the 3 ONNX neural networks until any sound rises above `SILENCE_RMS_INT16`.
        let mean_sq: f32 = step.iter().map(|&v| v * v).sum::<f32>() / (step.len().max(1) as f32);
        let rms = mean_sq.sqrt();
        if rms < SILENCE_RMS_INT16 {
            self.silent_steps = self.silent_steps.saturating_add(1);
            if self.silent_steps > SILENCE_HANGOVER_STEPS
                && self.embeddings.len() >= EMB_WINDOW_FRAMES
            {
                self.pcm_context
                    .copy_from_slice(&step[STEP_SAMPLES - MEL_CONTEXT_SAMPLES..]);
                if self.cooldown > 0 {
                    self.cooldown -= 1;
                }
                return Ok(false);
            }
        } else {
            self.silent_steps = 0;
        }
        // 1. Build 1760-sample window (480 overlap + 1280 new samples) in int16 scale.
        let mut window = Vec::with_capacity(MEL_CONTEXT_SAMPLES + STEP_SAMPLES);
        window.extend_from_slice(&self.pcm_context);
        window.extend_from_slice(step);

        // Save trailing 480 samples as next context.
        self.pcm_context
            .copy_from_slice(&step[STEP_SAMPLES - MEL_CONTEXT_SAMPLES..]);

        // Run melspectrogram.onnx: input [1, 1760] -> output [1, 1, F, 32]
        let mel_input = Tensor::from_array(([1usize, window.len()], window))
            .map_err(|e| format!("mel input tensor error: {e}"))?;
        let mel_outputs = self
            .mel_session
            .run(ort::inputs![mel_input])
            .map_err(|e| format!("melspectrogram inference error: {e}"))?;
        let (_, mel_slice) = mel_outputs[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| format!("mel output extract error: {e}"))?;

        let n_frames = mel_slice.len() / MEL_BINS;
        // Skip first 3 overlap frames when > 5 frames are produced; take the 5 new frames (80 ms).
        let take_frames = n_frames.min(MEL_STRIDE_FRAMES);
        let start_frame = n_frames.saturating_sub(take_frames);
        for f_idx in start_frame..n_frames {
            let base = f_idx * MEL_BINS;
            let mut frame = [0.0_f32; MEL_BINS];
            for b in 0..MEL_BINS {
                frame[b] = mel_slice[base + b] / 10.0 + 2.0;
            }
            self.mel_frames.push_back(frame);
            self.mel_frames_since_emb += 1;
        }
        while self.mel_frames.len() > 200 {
            self.mel_frames.pop_front();
        }

        if self.cooldown > 0 {
            self.cooldown -= 1;
        }

        // 2. Run embedding_model.onnx every 8 new mel frames once we have 76 frames.
        let mut triggered = false;
        while self.mel_frames.len() >= MEL_WINDOW_FRAMES
            && self.mel_frames_since_emb >= MEL_STRIDE_FRAMES
        {
            self.mel_frames_since_emb -= MEL_STRIDE_FRAMES;

            let start = self.mel_frames.len() - MEL_WINDOW_FRAMES;
            let mut emb_in = Vec::with_capacity(MEL_WINDOW_FRAMES * MEL_BINS);
            for i in start..self.mel_frames.len() {
                emb_in.extend_from_slice(&self.mel_frames[i]);
            }

            let emb_tensor =
                Tensor::from_array(([1usize, MEL_WINDOW_FRAMES, MEL_BINS, 1usize], emb_in))
                    .map_err(|e| format!("embedding input tensor error: {e}"))?;
            let emb_outputs = self
                .emb_session
                .run(ort::inputs![emb_tensor])
                .map_err(|e| format!("embedding inference error: {e}"))?;
            let (_, emb_slice) = emb_outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| format!("embedding output extract error: {e}"))?;

            if emb_slice.len() >= EMB_DIM {
                let mut emb = [0.0_f32; EMB_DIM];
                emb.copy_from_slice(&emb_slice[..EMB_DIM]);
                self.embeddings.push_back(emb);
                while self.embeddings.len() > EMB_WINDOW_FRAMES {
                    self.embeddings.pop_front();
                }
            }

            // 3. Run hey_jarvis_v0.1.onnx once we have 16 embeddings.
            if self.embeddings.len() == EMB_WINDOW_FRAMES {
                let mut ww_in = Vec::with_capacity(EMB_WINDOW_FRAMES * EMB_DIM);
                for emb in &self.embeddings {
                    ww_in.extend_from_slice(emb);
                }
                let ww_tensor =
                    Tensor::from_array(([1usize, EMB_WINDOW_FRAMES, EMB_DIM], ww_in))
                        .map_err(|e| format!("wakeword input tensor error: {e}"))?;
                let ww_outputs = self
                    .ww_session
                    .run(ort::inputs![ww_tensor])
                    .map_err(|e| format!("hey_jarvis inference error: {e}"))?;
                let (_, scores) = ww_outputs[0]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| format!("wakeword score extract error: {e}"))?;

                let score = scores.first().copied().unwrap_or(0.0);
                if score >= 0.08 {
                    info!(target: "jarvis::oww", score = format!("{score:.3}"), "hey_jarvis candidate score");
                }
                if score >= self.threshold && self.cooldown == 0 {
                    info!(target: "jarvis::oww", score = score, "OpenWakeWord detected HEY JARVIS");
                    self.cooldown = COOLDOWN_STEPS;
                    triggered = true;
                }
            }
        }

        Ok(triggered)
    }
}

impl WakeWordEngine for OpenWakeWordEngine {
    fn set_phrase(&mut self, _phrase: &str) -> Result<(), String> {
        Ok(())
    }

    fn reset(&mut self) {
        self.pcm_pending.clear();
        self.pcm_context.fill(0.0);
        self.mel_frames.clear();
        self.mel_frames_since_emb = 0;
        self.embeddings.clear();
        self.cooldown = 0;
        self.silent_steps = 0;
    }

    fn accept_samples(&mut self, samples: &[f32]) -> Result<bool, String> {
        // OpenWakeWord expects int16-range float samples [-32768.0, 32767.0].
        for &s in samples {
            self.pcm_pending.push((s.clamp(-1.0, 1.0)) * 32767.0);
        }

        let mut matched = false;
        while self.pcm_pending.len() >= STEP_SAMPLES {
            let step: Vec<f32> = self.pcm_pending.drain(..STEP_SAMPLES).collect();
            if self.process_step(&step)? {
                matched = true;
            }
        }

        Ok(matched)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_openwakeword_detects_hey_jarvis_when_local_assets_exist() {
        let wav_path = Path::new("/tmp/hj_16k.wav");
        let Some(home) = dirs::data_local_dir() else {
            return;
        };
        let models_dir = home.join("jarvis").join("models");
        if !wav_path.is_file() || resolve_oww_files(&models_dir).is_none() {
            return;
        }

        let raw = std::fs::read(wav_path).unwrap();
        let samples: Vec<f32> = raw[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
            .collect();

        let mut engine = OpenWakeWordEngine::load(&models_dir).unwrap();
        // Pre-warm with 1.5s silence like a live mic stream.
        let silence = vec![0.0_f32; 1600];
        for _ in 0..15 {
            let _ = engine.accept_samples(&silence).unwrap();
        }

        let mut detected = false;
        for chunk in samples.chunks(1600) {
            if engine.accept_samples(chunk).unwrap() {
                detected = true;
                break;
            }
        }
        if !detected {
            for _ in 0..10 {
                if engine.accept_samples(&silence).unwrap() {
                    detected = true;
                    break;
                }
            }
        }
        assert!(detected, "OpenWakeWord must detect HEY JARVIS in /tmp/hj_16k.wav");
    }
}
