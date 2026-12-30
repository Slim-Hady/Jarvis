//! Sherpa-ONNX keyword spotting (KWS) wake-word engine.
//!
//! Supports arbitrary user-configured wake phrases (e.g., `"HEY JARVIS"`,
//! `"HEY IVY"`) using open-vocabulary Zipformer KWS models without retraining.
//! Phrases are segmented dynamically into BPE pieces from `tokens.txt` and run
//! in-process via [`crate::audio::sherpa_ffi::NativeKeywordSpotter`].

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{debug, info};

use crate::audio::sherpa_ffi::NativeKeywordSpotter;
use crate::audio::WakeWordEngine;

pub const MISSING_KWS_MODEL_ERROR: &str =
    "Wake-word pack not downloaded yet (~12 MB) — click Install Wake Word in Settings";

pub const MISSING_KWS_RUNTIME_ERROR: &str =
    "Wake-word runtime library is not installed yet — click Install Wake Word in Settings to install it automatically.";

/// Readiness snapshot of the local `models/kws/` (and lightweight `models/oww/`) folder sent to the UI.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct KwsModelStatus {
    pub ready: bool,
    pub model_dir: String,
    pub missing_files: Vec<String>,
    pub runtime_available: bool,
    pub detail: String,
}

/// Discovered file paths for a valid Sherpa-ONNX Zipformer KWS model bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KwsModelFiles {
    pub root_dir: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
}

/// Inspects `models/kws/` and lightweight `models/oww/` for ready wake-word models and runtime.
pub fn inspect_kws_model(kws_dir: &Path) -> KwsModelStatus {
    let sherpa_runtime = find_sherpa_c_api_lib(kws_dir).is_some();

    if let Some(files) = resolve_kws_files(kws_dir) {
        let detail = if sherpa_runtime {
            "Wake-word models & runtime ready (supports custom phrases)".to_string()
        } else {
            MISSING_KWS_RUNTIME_ERROR.to_string()
        };
        return KwsModelStatus {
            ready: true,
            model_dir: files.root_dir.to_string_lossy().to_string(),
            missing_files: Vec::new(),
            runtime_available: sherpa_runtime,
            detail,
        };
    }

    // Lightweight OpenWakeWord pack (`~12 MB` Linux / `~22 MB` Windows) makes "Hey Jarvis" ready
    // without downloading the 114 MB Sherpa-ONNX bundle (`ADR-VP-13`).
    if let Some(models_dir) = kws_dir.parent() {
        if crate::audio::openwakeword::is_oww_ready(models_dir) {
            return KwsModelStatus {
                ready: true,
                model_dir: models_dir.join("oww").to_string_lossy().to_string(),
                missing_files: Vec::new(),
                runtime_available: true,
                detail: "Lightweight OpenWakeWord ('Hey Jarvis') ready".to_string(),
            };
        }
    }

    let missing_files = compute_missing_files(kws_dir);
    KwsModelStatus {
        ready: false,
        model_dir: kws_dir.to_string_lossy().to_string(),
        missing_files,
        runtime_available: sherpa_runtime,
        detail: MISSING_KWS_MODEL_ERROR.to_string(),
    }
}

/// Resolves all four required KWS files either directly in `kws_dir` or one
/// subdirectory deep (matching how official model archives extract).
pub fn resolve_kws_files(kws_dir: &Path) -> Option<KwsModelFiles> {
    if let Some(found) = resolve_in_single_dir(kws_dir) {
        return Some(found);
    }

    let entries = fs::read_dir(kws_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = resolve_in_single_dir(&path) {
                return Some(found);
            }
        }
    }

    None
}

fn resolve_in_single_dir(dir: &Path) -> Option<KwsModelFiles> {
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
            // Prefer fast int8 weights for Sherpa-ONNX KWS fallback (custom wake phrases).
            if name.starts_with("encoder") && (encoder.is_none() || name.contains("int8")) {
                encoder = Some(path);
            } else if name.starts_with("decoder") && (decoder.is_none() || name.contains("int8")) {
                decoder = Some(path);
            } else if name.starts_with("joiner") && (joiner.is_none() || name.contains("int8")) {
                joiner = Some(path);
            }
        }
    }

    Some(KwsModelFiles {
        root_dir: dir.to_path_buf(),
        encoder: encoder?,
        decoder: decoder?,
        joiner: joiner?,
        tokens: tokens?,
    })
}

fn compute_missing_files(dir: &Path) -> Vec<String> {
    let mut has_encoder = false;
    let mut has_decoder = false;
    let mut has_joiner = false;
    let mut has_tokens = false;

    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name == "tokens.txt" {
                has_tokens = true;
            } else if name.starts_with("encoder") && name.ends_with(".onnx") {
                has_encoder = true;
            } else if name.starts_with("decoder") && name.ends_with(".onnx") {
                has_decoder = true;
            } else if name.starts_with("joiner") && name.ends_with(".onnx") {
                has_joiner = true;
            }
        }
    }

    let mut missing = Vec::new();
    if !has_encoder {
        missing.push("encoder*.onnx".to_string());
    }
    if !has_decoder {
        missing.push("decoder*.onnx".to_string());
    }
    if !has_joiner {
        missing.push("joiner*.onnx".to_string());
    }
    if !has_tokens {
        missing.push("tokens.txt".to_string());
    }
    missing
}

/// Normalizes a user-configured wake phrase into clean uppercase words.
pub fn normalize_wake_phrase(phrase: &str) -> Result<String, String> {
    let normalized = phrase
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_uppercase();

    if normalized.is_empty() {
        return Err("Wake phrase cannot be empty".to_string());
    }
    Ok(normalized)
}

/// Segments a wake phrase into Sherpa-ONNX BPE tokens present in `tokens.txt`.
///
/// Uses SentencePiece word-start prefix (`▁`) with greedy longest-match
/// segmentation so any custom English wake phrase works without Python tools.
pub fn encode_phrase_to_bpe_line(phrase: &str, tokens_path: &Path) -> Result<String, String> {
    let normalized = normalize_wake_phrase(phrase)?;
    let label = normalized.replace(' ', "_");
    encode_phrase_with_label(&normalized, &label, tokens_path)
}

/// Segments a phrase into Sherpa-ONNX BPE tokens tagged with an explicit `@<label>`
/// (used by the multi-shortcut spotter so matches return the exact `shortcut_id`).
pub fn encode_phrase_with_label(
    phrase: &str,
    label: &str,
    tokens_path: &Path,
) -> Result<String, String> {
    let normalized = normalize_wake_phrase(phrase)?;
    let clean_label = label.trim().replace(' ', "_");
    let raw_tokens = fs::read_to_string(tokens_path)
        .map_err(|e| format!("Failed to read {}: {e}", tokens_path.display()))?;

    let mut vocab: HashSet<String> = HashSet::new();
    for line in raw_tokens.lines() {
        if let Some(tok) = line.split_whitespace().next() {
            if !tok.is_empty() {
                vocab.insert(tok.to_string());
            }
        }
    }

    // Prefer exact SentencePiece Unigram Viterbi segmentation from sibling `bpe.model`
    // so every user-typed English phrase matches the Zipformer model's exact training tokens.
    if let Some(bpe_model_path) = tokens_path.parent().map(|d| d.join("bpe.model")) {
        if bpe_model_path.is_file() {
            if let Ok(scores) = parse_sentencepiece_model(&bpe_model_path) {
                let mut spm_pieces: Vec<String> = Vec::new();
                for word in normalized.split_whitespace() {
                    let clean_word: String = word
                        .chars()
                        .filter(|c| c.is_alphanumeric() || *c == '\'')
                        .collect();
                    if clean_word.is_empty() {
                        continue;
                    }
                    let word_pieces = viterbi_segment_word(&clean_word, &scores, &vocab);
                    spm_pieces.extend(word_pieces);
                }
                if !spm_pieces.is_empty() {
                    let primary = spm_pieces.join(" ");
                    let mut lines = vec![format!("{primary} @{clean_label}")];
                    // Add `V IS` variant for proper nouns like JARVIS where acoustic beam splits VI S vs V IS.
                    if primary.contains("VI S") && vocab.contains("V") && vocab.contains("IS") {
                        let vis_alt = primary.replace("VI S", "V IS");
                        if !lines.iter().any(|l| l.starts_with(&vis_alt)) {
                            lines.push(format!("{vis_alt} @{clean_label}"));
                        }
                    }
                    return Ok(format!("{}\n", lines.join("\n")));
                }
            }
        }
    }

    let mut pieces: Vec<String> = Vec::new();

    for word in normalized.split_whitespace() {
        // Keep alphanumeric characters and apostrophes; strip punctuation.
        let clean_word: String = word
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '\'')
            .collect();
        if clean_word.is_empty() {
            continue;
        }

        let prefixed = format!("\u{2581}{clean_word}");
        let mut remaining: &str = if vocab.contains(&prefixed) {
            pieces.push(prefixed);
            continue;
        } else {
            &prefixed
        };

        while !remaining.is_empty() {
            let mut matched: Option<&str> = None;
            // Walk UTF-8 char boundaries from longest to shortest slice.
            let boundaries: Vec<usize> = remaining
                .char_indices()
                .map(|(idx, _)| idx)
                .chain(std::iter::once(remaining.len()))
                .collect();

            for &end in boundaries.iter().rev() {
                if end == 0 {
                    break;
                }
                let candidate = &remaining[..end];
                if vocab.contains(candidate) {
                    matched = Some(candidate);
                    break;
                }
            }

            if let Some(tok) = matched {
                pieces.push(tok.to_string());
                remaining = &remaining[tok.len()..];
            } else {
                // Advance past one character if an exotic symbol is absent from tokens.txt.
                let mut chars = remaining.chars();
                let first = chars.next().unwrap();
                remaining = chars.as_str();
                if first != '\u{2581}' {
                    let s = first.to_string();
                    if vocab.contains(&s) {
                        pieces.push(s);
                    }
                }
            }
        }
    }

    if pieces.is_empty() {
        return Err(format!(
            "Could not tokenize wake phrase '{normalized}' against {}",
            tokens_path.display()
        ));
    }

    let primary = pieces.join(" ");

    // Also include a space-prefix (`▁ <BPE>`) variant when different, because
    // GigaSpeech BPE models frequently emit standalone `▁` followed by subwords
    // (e.g., `▁ J AR V IS` vs `▁JA R VI S`) for rare proper nouns like JARVIS.
    let mut alt_pieces: Vec<String> = Vec::new();
    if vocab.contains("\u{2581}") {
        for word in normalized.split_whitespace() {
            let clean_word: String = word
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == '\'')
                .collect();
            if clean_word.is_empty() {
                continue;
            }
            alt_pieces.push("\u{2581}".to_string());
            let mut rem = clean_word.as_str();
            while !rem.is_empty() {
                let boundaries: Vec<usize> = rem
                    .char_indices()
                    .map(|(idx, _)| idx)
                    .chain(std::iter::once(rem.len()))
                    .collect();
                let mut found: Option<&str> = None;
                for &end in boundaries.iter().rev() {
                    if end == 0 {
                        break;
                    }
                    let cand = &rem[..end];
                    if vocab.contains(cand) {
                        found = Some(cand);
                        break;
                    }
                }
                if let Some(tok) = found {
                    alt_pieces.push(tok.to_string());
                    rem = &rem[tok.len()..];
                } else {
                    let mut chars = rem.chars();
                    let _ = chars.next();
                    rem = chars.as_str();
                }
            }
        }
    }

    let alt = alt_pieces.join(" ");
    let mut lines = vec![format!("{primary} @{clean_label}")];
    if !alt.is_empty() && alt != primary {
        lines.push(format!("{alt} @{clean_label}"));
    }
    if primary.contains("VI S") && vocab.contains("V") && vocab.contains("IS") {
        let vis_alt = primary.replace("VI S", "V IS");
        if !lines.iter().any(|l| l.starts_with(&vis_alt)) {
            lines.push(format!("{vis_alt} @{clean_label}"));
        }
    }
    Ok(format!("{}\n", lines.join("\n")))
}

/// Parses a SentencePiece `bpe.model` protobuf file into `(piece -> log-prob score)`.
fn parse_sentencepiece_model(path: &Path) -> Result<HashMap<String, f32>, String> {
    let data = fs::read(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let mut scores = HashMap::new();
    let mut pos = 0usize;

    fn read_varint(d: &[u8], pos: &mut usize) -> Option<u64> {
        let mut val = 0u64;
        let mut shift = 0u32;
        while *pos < d.len() {
            let b = d[*pos];
            *pos += 1;
            val |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(val);
            }
            shift += 7;
            if shift >= 64 {
                return None;
            }
        }
        None
    }

    while pos < data.len() {
        let Some(tag) = read_varint(&data, &mut pos) else {
            break;
        };
        let field_num = tag >> 3;
        let wire_type = tag & 7;
        match wire_type {
            2 => {
                let Some(len) = read_varint(&data, &mut pos) else {
                    break;
                };
                let end = pos.saturating_add(len as usize).min(data.len());
                let chunk = &data[pos..end];
                pos = end;

                if field_num == 1 {
                    let mut p2 = 0usize;
                    let mut piece = String::new();
                    let mut score = -100.0_f32;
                    while p2 < chunk.len() {
                        let Some(t2) = read_varint(chunk, &mut p2) else {
                            break;
                        };
                        let f2 = t2 >> 3;
                        let w2 = t2 & 7;
                        match w2 {
                            2 => {
                                let Some(l2) = read_varint(chunk, &mut p2) else {
                                    break;
                                };
                                let e2 = p2.saturating_add(l2 as usize).min(chunk.len());
                                if f2 == 1 {
                                    piece = String::from_utf8_lossy(&chunk[p2..e2]).to_string();
                                }
                                p2 = e2;
                            }
                            5 => {
                                if p2 + 4 <= chunk.len() {
                                    if f2 == 2 {
                                        score = f32::from_le_bytes([
                                            chunk[p2],
                                            chunk[p2 + 1],
                                            chunk[p2 + 2],
                                            chunk[p2 + 3],
                                        ]);
                                    }
                                    p2 += 4;
                                } else {
                                    break;
                                }
                            }
                            0 => {
                                if read_varint(chunk, &mut p2).is_none() {
                                    break;
                                }
                            }
                            1 => p2 = (p2 + 8).min(chunk.len()),
                            _ => break,
                        }
                    }
                    if !piece.is_empty() {
                        scores.insert(piece, score);
                    }
                }
            }
            0 => {
                if read_varint(&data, &mut pos).is_none() {
                    break;
                }
            }
            5 => pos = (pos + 4).min(data.len()),
            1 => pos = (pos + 8).min(data.len()),
            _ => break,
        }
    }

    Ok(scores)
}

/// Runs SentencePiece Unigram Viterbi DP over `▁<word>` using `bpe.model` log-prob scores.
fn viterbi_segment_word(
    word: &str,
    scores: &HashMap<String, f32>,
    vocab: &HashSet<String>,
) -> Vec<String> {
    let input = format!("\u{2581}{word}");
    let boundaries: Vec<usize> = input
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(input.len()))
        .collect();
    let n = boundaries.len() - 1;

    let mut dp = vec![(f32::NEG_INFINITY, usize::MAX); n + 1];
    dp[0] = (0.0, 0);

    for i in 0..n {
        if dp[i].0.is_infinite() {
            continue;
        }
        let start_b = boundaries[i];
        for j in (i + 1)..=n {
            let end_b = boundaries[j];
            let sub = &input[start_b..end_b];
            if vocab.contains(sub) {
                if let Some(&sc) = scores.get(sub) {
                    let cand = dp[i].0 + sc;
                    if cand > dp[j].0 {
                        dp[j] = (cand, i);
                    }
                }
            }
        }
    }

    if dp[n].0.is_infinite() {
        return Vec::new();
    }

    let mut result = Vec::new();
    let mut cur = n;
    while cur > 0 {
        let prev = dp[cur].1;
        result.push(input[boundaries[prev]..boundaries[cur]].to_string());
        cur = prev;
    }
    result.reverse();
    result
}

/// Locates `libsherpa-onnx-c-api.so` (Linux) or `sherpa-onnx-c-api.dll` (Windows)
/// inside `models/kws/runtime/` (or `models/kws/`).
pub fn find_sherpa_c_api_lib(kws_dir: &Path) -> Option<PathBuf> {
    let lib_name = if cfg!(target_os = "windows") {
        "sherpa-onnx-c-api.dll"
    } else if cfg!(target_os = "macos") {
        "libsherpa-onnx-c-api.dylib"
    } else {
        "libsherpa-onnx-c-api.so"
    };

    let direct_candidates = [
        kws_dir.join(lib_name),
        kws_dir.join("lib").join(lib_name),
        kws_dir.join("runtime").join(lib_name),
        kws_dir.join("runtime").join("lib").join(lib_name),
    ];
    for candidate in direct_candidates {
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    // Check extracted release folder inside `models/kws/runtime/<archive-folder>/lib/`.
    let runtime_dir = kws_dir.join("runtime");
    if let Ok(entries) = fs::read_dir(&runtime_dir) {
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            for candidate in [dir.join("lib").join(lib_name), dir.join(lib_name)] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    None
}

/// In-process Sherpa-ONNX KWS engine implementation behind [`WakeWordEngine`].
pub struct SherpaKwsEngine {
    files: KwsModelFiles,
    phrase: String,
    keywords_file: PathBuf,
    c_api_lib: Option<PathBuf>,
    spotter: Option<NativeKeywordSpotter>,
}

impl SherpaKwsEngine {
    /// Loads and validates Sherpa-ONNX KWS model files from `kws_dir`.
    pub fn load(kws_dir: &Path, phrase: &str) -> Result<Self, String> {
        Self::load_with_filename(kws_dir, phrase, "jarvis_keywords.txt")
    }

    /// Loads KWS using a custom keywords filename (so separate wake & stop spotters don't overwrite each other).
    pub fn load_with_filename(
        kws_dir: &Path,
        phrase: &str,
        keywords_filename: &str,
    ) -> Result<Self, String> {
        let files =
            resolve_kws_files(kws_dir).ok_or_else(|| MISSING_KWS_MODEL_ERROR.to_string())?;
        let c_api_lib = find_sherpa_c_api_lib(kws_dir);
        let keywords_file = files.root_dir.join(keywords_filename);

        let mut engine = Self {
            files,
            phrase: String::new(),
            keywords_file,
            c_api_lib,
            spotter: None,
        };
        engine.set_phrase(phrase)?;

        info!(
            target: "jarvis::kws",
            model_dir = %engine.files.root_dir.display(),
            phrase = %engine.phrase,
            runtime_present = engine.c_api_lib.is_some(),
            "loaded Sherpa-ONNX KWS configuration"
        );

        Ok(engine)
    }

    /// Loads KWS for multiple trigger phrases (e.g., `["STOP", "CANCEL", "SLEEP"]`).
    pub fn load_multi_phrases(
        kws_dir: &Path,
        phrases: &[&str],
        keywords_filename: &str,
    ) -> Result<Self, String> {
        let files =
            resolve_kws_files(kws_dir).ok_or_else(|| MISSING_KWS_MODEL_ERROR.to_string())?;
        let c_api_lib = find_sherpa_c_api_lib(kws_dir);
        let keywords_file = files.root_dir.join(keywords_filename);

        let mut combined = String::new();
        for p in phrases {
            if let Ok(encoded) = encode_phrase_to_bpe_line(p, &files.tokens) {
                combined.push_str(&encoded);
            }
        }
        if combined.is_empty() {
            return Err("No valid stop keywords could be encoded".to_string());
        }
        fs::write(&keywords_file, &combined)
            .map_err(|e| format!("Failed to write {}: {e}", keywords_file.display()))?;

        Ok(Self {
            files,
            phrase: phrases.join(" / ").to_uppercase(),
            keywords_file,
            c_api_lib,
            spotter: None,
        })
    }

    /// Loads KWS for multiple labeled shortcut phrases `(shortcut_id, phrase)`,
    /// returning the matched `shortcut_id` via [`Self::accept_samples_labeled`].
    pub fn load_labeled_phrases(
        kws_dir: &Path,
        labeled_phrases: &[(String, String)],
        keywords_filename: &str,
    ) -> Result<Self, String> {
        let files =
            resolve_kws_files(kws_dir).ok_or_else(|| MISSING_KWS_MODEL_ERROR.to_string())?;
        let c_api_lib = find_sherpa_c_api_lib(kws_dir);
        let keywords_file = files.root_dir.join(keywords_filename);

        let mut combined = String::new();
        let mut summary = Vec::new();
        for (id, phrase) in labeled_phrases {
            if let Ok(encoded) = encode_phrase_with_label(phrase, id, &files.tokens) {
                combined.push_str(&encoded);
                summary.push(format!("{id}={phrase}"));
            }
        }
        if combined.is_empty() {
            return Err("No valid shortcut phrases could be encoded".to_string());
        }
        fs::write(&keywords_file, &combined)
            .map_err(|e| format!("Failed to write {}: {e}", keywords_file.display()))?;

        Ok(Self {
            files,
            phrase: summary.join(", "),
            keywords_file,
            c_api_lib,
            spotter: None,
        })
    }

    /// Feeds 16 kHz mono f32 PCM samples and returns the matched `@<label>` ID when triggered.
    pub fn accept_samples_labeled(&mut self, samples: &[f32]) -> Result<Option<String>, String> {
        let Some(spotter) = self.spotter.as_mut() else {
            return Err(MISSING_KWS_RUNTIME_ERROR.to_string());
        };
        spotter.accept_samples(samples)
    }

    /// Resets the active streaming spotter state cleanly.
    pub fn reset(&mut self) {
        if let Some(spotter) = self.spotter.as_mut() {
            spotter.reset();
        }
    }

    /// Initializes the native in-process keyword spotter before opening the microphone.
    pub fn activate_runtime(&mut self) -> Result<(), String> {
        let lib_path = self
            .c_api_lib
            .as_ref()
            .ok_or_else(|| MISSING_KWS_RUNTIME_ERROR.to_string())?;

        let spotter = NativeKeywordSpotter::load(lib_path, &self.files, &self.keywords_file)?;
        self.spotter = Some(spotter);
        Ok(())
    }

    pub fn files(&self) -> &KwsModelFiles {
        &self.files
    }

    pub fn phrase(&self) -> &str {
        &self.phrase
    }
}

impl WakeWordEngine for SherpaKwsEngine {
    fn set_phrase(&mut self, phrase: &str) -> Result<(), String> {
        let normalized = normalize_wake_phrase(phrase)?;
        let line = encode_phrase_to_bpe_line(&normalized, &self.files.tokens)?;
        fs::write(&self.keywords_file, &line)
            .map_err(|e| format!("Failed to write {}: {e}", self.keywords_file.display()))?;
        self.phrase = normalized;

        debug!(
            target: "jarvis::kws",
            phrase = %self.phrase,
            encoded = %line.trim(),
            "updated KWS wake phrase"
        );

        // Reload active spotter if already running so the new keyword takes effect immediately.
        if self.spotter.is_some() {
            if let Some(lib_path) = &self.c_api_lib {
                self.spotter = Some(NativeKeywordSpotter::load(
                    lib_path,
                    &self.files,
                    &self.keywords_file,
                )?);
            }
        }

        Ok(())
    }

    fn reset(&mut self) {
        SherpaKwsEngine::reset(self);
    }

    fn accept_samples(&mut self, samples: &[f32]) -> Result<bool, String> {
        let Some(spotter) = self.spotter.as_mut() else {
            return Err(MISSING_KWS_RUNTIME_ERROR.to_string());
        };

        if let Some(matched) = spotter.accept_samples(samples)? {
            info!(target: "jarvis::kws", keyword = %matched, "wake phrase matched");
            return Ok(true);
        }

        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn wake_word_returns_actionable_error_when_model_missing() {
        let tmp = TempDir::new().unwrap();
        let err = SherpaKwsEngine::load(tmp.path(), "HEY JARVIS")
            .err()
            .expect("expected missing model error");
        assert_eq!(err, MISSING_KWS_MODEL_ERROR);
    }

    #[test]
    fn kws_inspection_and_bpe_tokenization_work_with_required_files() {
        let tmp = TempDir::new().unwrap();
        let nested = tmp
            .path()
            .join("sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01");
        fs::create_dir_all(&nested).unwrap();
        fs::write(
            nested.join("encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx"),
            b"e",
        )
        .unwrap();
        fs::write(
            nested.join("decoder-epoch-12-avg-2-chunk-16-left-64.onnx"),
            b"d",
        )
        .unwrap();
        fs::write(
            nested.join("joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx"),
            b"j",
        )
        .unwrap();
        fs::write(
            nested.join("tokens.txt"),
            "<blk> 0\n\u{2581}HEY 10\n\u{2581}J 11\nAR 12\nVIS 13\n\u{2581}IV 14\nY 15\n",
        )
        .unwrap();

        let status = inspect_kws_model(tmp.path());
        assert!(status.ready);
        assert!(status.missing_files.is_empty());

        let mut engine = SherpaKwsEngine::load(tmp.path(), "hey ivy").unwrap();
        assert_eq!(engine.phrase(), "HEY IVY");
        let encoded_ivy = fs::read_to_string(nested.join("jarvis_keywords.txt")).unwrap();
        assert_eq!(encoded_ivy, "\u{2581}HEY \u{2581}IV Y @HEY_IVY\n");

        engine.set_phrase("hey jarvis").unwrap();
        assert_eq!(engine.phrase(), "HEY JARVIS");
        let encoded_jarvis = fs::read_to_string(nested.join("jarvis_keywords.txt")).unwrap();
        assert_eq!(encoded_jarvis, "\u{2581}HEY \u{2581}J AR VIS @HEY_JARVIS\n");
    }

    #[test]
    fn live_native_kws_detects_hey_jarvis_when_local_assets_exist() {
        let wav_path = Path::new("/tmp/hj_16k.wav");
        let Some(home) = dirs::data_local_dir() else {
            return;
        };
        let kws_dir = home.join("jarvis").join("models").join("kws");
        if !wav_path.is_file() || find_sherpa_c_api_lib(&kws_dir).is_none() {
            return;
        }

        let raw = fs::read(wav_path).unwrap();
        // Skip 44-byte standard WAV header; convert i16 PCM to f32.
        let samples: Vec<f32> = raw[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
            .collect();

        let mut engine = SherpaKwsEngine::load(&kws_dir, "HEY JARVIS").unwrap();
        engine.activate_runtime().unwrap();

        let mut detected = false;
        for chunk in samples.chunks(1600) {
            if engine.accept_samples(chunk).unwrap() {
                detected = true;
                break;
            }
        }
        // Feed 0.5s trailing silence so final streaming frames flush.
        if !detected {
            let silence = vec![0.0_f32; 1600];
            for _ in 0..5 {
                if engine.accept_samples(&silence).unwrap() {
                    detected = true;
                    break;
                }
            }
        }
        assert!(detected, "NativeKeywordSpotter must detect HEY JARVIS in /tmp/hj_16k.wav");
    }

    #[test]
    fn live_native_kws_detects_jarvis_turn_off_when_local_assets_exist() {
        let wav_path = Path::new("/tmp/jarvis_turn_off_16k.wav");
        let Some(home) = dirs::data_local_dir() else {
            return;
        };
        let kws_dir = home.join("jarvis").join("models").join("kws");
        if !wav_path.is_file() || find_sherpa_c_api_lib(&kws_dir).is_none() {
            return;
        }

        let raw = fs::read(wav_path).unwrap();
        let samples: Vec<f32> = raw[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
            .collect();

        let mut engine = SherpaKwsEngine::load_with_filename(
            &kws_dir,
            "JARVIS TURN OFF",
            "jarvis_turn_off_test_keywords.txt",
        )
        .unwrap();
        engine.activate_runtime().unwrap();

        let mut detected = false;
        for chunk in samples.chunks(1600) {
            if engine.accept_samples(chunk).unwrap() {
                detected = true;
                break;
            }
        }
        if !detected {
            let silence = vec![0.0_f32; 1600];
            for _ in 0..5 {
                if engine.accept_samples(&silence).unwrap() {
                    detected = true;
                    break;
                }
            }
        }
        assert!(
            detected,
            "NativeKeywordSpotter must detect JARVIS TURN OFF in /tmp/jarvis_turn_off_16k.wav"
        );
    }

    #[test]
    fn live_native_kws_distinguishes_multiple_labeled_shortcuts() {
        let Some(home) = dirs::data_local_dir() else {
            return;
        };
        let kws_dir = home.join("jarvis").join("models").join("kws");
        let cases = [
            ("/tmp/jarvis_appear_16k.wav", "builtin_appear"),
            ("/tmp/jarvis_turn_off_16k.wav", "builtin_turn_off"),
            ("/tmp/terminal_on_16k.wav", "custom_terminal"),
        ];
        if find_sherpa_c_api_lib(&kws_dir).is_none()
            || !cases.iter().all(|(p, _)| Path::new(p).is_file())
        {
            return;
        }

        let phrases = vec![
            ("builtin_appear".to_string(), "JARVIS APPEAR".to_string()),
            ("builtin_hide".to_string(), "JARVIS HIDE".to_string()),
            ("builtin_sleep".to_string(), "JARVIS SLEEP".to_string()),
            ("builtin_turn_off".to_string(), "JARVIS TURN OFF".to_string()),
            ("custom_terminal".to_string(), "TERMINAL ON".to_string()),
        ];

        let mut engine = SherpaKwsEngine::load_labeled_phrases(
            &kws_dir,
            &phrases,
            "jarvis_multi_shortcuts_test.txt",
        )
        .unwrap();
        engine.activate_runtime().unwrap();

        let silence = vec![0.0_f32; 1600];
        for (wav_path, expected_id) in cases {
            engine.reset();
            let raw = fs::read(wav_path).unwrap();
            let samples: Vec<f32> = raw[44..]
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
                .collect();

            let mut matched = None;
            for chunk in samples.chunks(1600) {
                if let Some(id) = engine.accept_samples_labeled(chunk).unwrap() {
                    matched = Some(id);
                    break;
                }
            }
            if matched.is_none() {
                for _ in 0..5 {
                    if let Some(id) = engine.accept_samples_labeled(&silence).unwrap() {
                        matched = Some(id);
                        break;
                    }
                }
            }
            assert_eq!(
                matched.as_deref(),
                Some(expected_id),
                "Expected {expected_id} for {wav_path}, got {matched:?}"
            );
        }
    }
}
