//! Dynamic in-process FFI bindings to the Sherpa-ONNX C API (`v1.12.23`).
//!
//! Loads `libsherpa-onnx-c-api` at runtime via `libloading` so keyword spotting
//! runs directly inside the Rust process with zero subprocess overhead and no
//! compile-time C++ toolchain dependencies.

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_float, c_int};
use std::path::{Path, PathBuf};
use std::ptr;

use libloading::{Library, Symbol};
use tracing::{debug, info};

use crate::audio::wake_word::KwsModelFiles;

// Exact C ABI layout matching Sherpa-ONNX v1.12.23 `c-api.h`.

#[repr(C)]
struct SherpaOnnxOnlineTransducerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineParaformerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineZipformer2CtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineNemoCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineToneCtcModelConfig {
    model: *const c_char,
}

#[repr(C)]
struct SherpaOnnxOnlineModelConfig {
    transducer: SherpaOnnxOnlineTransducerModelConfig,
    paraformer: SherpaOnnxOnlineParaformerModelConfig,
    zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig,
    tokens: *const c_char,
    num_threads: i32,
    provider: *const c_char,
    debug: i32,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    tokens_buf: *const c_char,
    tokens_buf_size: i32,
    nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig,
    t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig,
}

#[repr(C)]
struct SherpaOnnxFeatureConfig {
    sample_rate: i32,
    feature_dim: i32,
}

#[repr(C)]
struct SherpaOnnxKeywordSpotterConfig {
    feat_config: SherpaOnnxFeatureConfig,
    model_config: SherpaOnnxOnlineModelConfig,
    max_active_paths: i32,
    num_trailing_blanks: i32,
    keywords_score: c_float,
    keywords_threshold: c_float,
    keywords_file: *const c_char,
    keywords_buf: *const c_char,
    keywords_buf_size: i32,
}

#[repr(C)]
struct SherpaOnnxKeywordResult {
    keyword: *const c_char,
    tokens: *const c_char,
    tokens_arr: *const *const c_char,
    count: i32,
    timestamps: *mut c_float,
    start_time: c_float,
    json: *const c_char,
}

enum SherpaOnnxKeywordSpotter {}
enum SherpaOnnxOnlineStream {}

type FnCreateSpotter =
    unsafe extern "C" fn(*const SherpaOnnxKeywordSpotterConfig) -> *const SherpaOnnxKeywordSpotter;
type FnDestroySpotter = unsafe extern "C" fn(*const SherpaOnnxKeywordSpotter);
type FnCreateStream =
    unsafe extern "C" fn(*const SherpaOnnxKeywordSpotter) -> *const SherpaOnnxOnlineStream;
type FnDestroyStream = unsafe extern "C" fn(*const SherpaOnnxOnlineStream);
type FnAcceptWaveform =
    unsafe extern "C" fn(*const SherpaOnnxOnlineStream, i32, *const c_float, c_int);
type FnIsReady =
    unsafe extern "C" fn(*const SherpaOnnxKeywordSpotter, *const SherpaOnnxOnlineStream) -> i32;
type FnDecodeStream =
    unsafe extern "C" fn(*const SherpaOnnxKeywordSpotter, *const SherpaOnnxOnlineStream);
type FnResetStream =
    unsafe extern "C" fn(*const SherpaOnnxKeywordSpotter, *const SherpaOnnxOnlineStream);
type FnGetResult = unsafe extern "C" fn(
    *const SherpaOnnxKeywordSpotter,
    *const SherpaOnnxOnlineStream,
) -> *const SherpaOnnxKeywordResult;
type FnDestroyResult = unsafe extern "C" fn(*const SherpaOnnxKeywordResult);

/// Safe owner of a dynamically loaded Sherpa-ONNX keyword spotter and stream.
///
/// Field drop order matters: the stream and spotter are explicitly destroyed in
/// [`Drop`] before the shared libraries are unloaded.
pub struct NativeKeywordSpotter {
    // Keep dependency library loaded for the lifetime of the C API library.
    _ort_lib: Option<Library>,
    lib: Library,
    spotter: *const SherpaOnnxKeywordSpotter,
    stream: *const SherpaOnnxOnlineStream,
    silent_chunks: u32,
}

// Ownership is moved onto the single dedicated wake-word worker thread and never shared concurrently.
unsafe impl Send for NativeKeywordSpotter {}

impl NativeKeywordSpotter {
    /// Loads `libsherpa-onnx-c-api` and creates an active streaming keyword spotter.
    pub fn load(
        c_api_lib_path: &Path,
        files: &KwsModelFiles,
        keywords_file: &Path,
    ) -> Result<Self, String> {
        let (ort_lib, lib) = load_shared_libraries(c_api_lib_path)?;

        let encoder_c = path_to_cstring(&files.encoder)?;
        let decoder_c = path_to_cstring(&files.decoder)?;
        let joiner_c = path_to_cstring(&files.joiner)?;
        let tokens_c = path_to_cstring(&files.tokens)?;
        let keywords_c = path_to_cstring(keywords_file)?;
        let provider_c = CString::new("cpu").map_err(|e| e.to_string())?;
        let empty_c = CString::new("").map_err(|e| e.to_string())?;

        let config = SherpaOnnxKeywordSpotterConfig {
            feat_config: SherpaOnnxFeatureConfig {
                sample_rate: 16_000,
                feature_dim: 80,
            },
            model_config: SherpaOnnxOnlineModelConfig {
                transducer: SherpaOnnxOnlineTransducerModelConfig {
                    encoder: encoder_c.as_ptr(),
                    decoder: decoder_c.as_ptr(),
                    joiner: joiner_c.as_ptr(),
                },
                paraformer: SherpaOnnxOnlineParaformerModelConfig {
                    encoder: ptr::null(),
                    decoder: ptr::null(),
                },
                zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig { model: ptr::null() },
                tokens: tokens_c.as_ptr(),
                num_threads: 1,
                provider: provider_c.as_ptr(),
                debug: 0,
                model_type: empty_c.as_ptr(),
                modeling_unit: empty_c.as_ptr(),
                bpe_vocab: empty_c.as_ptr(),
                tokens_buf: ptr::null(),
                tokens_buf_size: 0,
                nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig { model: ptr::null() },
                t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig { model: ptr::null() },
            },
            max_active_paths: 8,
            num_trailing_blanks: 1,
            keywords_score: 3.0,
            keywords_threshold: 0.10,
            keywords_file: keywords_c.as_ptr(),
            keywords_buf: ptr::null(),
            keywords_buf_size: 0,
        };

        let (spotter, stream) = unsafe {
            let create_spotter: Symbol<FnCreateSpotter> = lib
                .get(b"SherpaOnnxCreateKeywordSpotter\0")
                .map_err(|e| format!("Missing SherpaOnnxCreateKeywordSpotter symbol: {e}"))?;
            let create_stream: Symbol<FnCreateStream> = lib
                .get(b"SherpaOnnxCreateKeywordStream\0")
                .map_err(|e| format!("Missing SherpaOnnxCreateKeywordStream symbol: {e}"))?;
            let destroy_spotter: Symbol<FnDestroySpotter> = lib
                .get(b"SherpaOnnxDestroyKeywordSpotter\0")
                .map_err(|e| format!("Missing SherpaOnnxDestroyKeywordSpotter symbol: {e}"))?;

            let spotter_ptr = create_spotter(&config);
            if spotter_ptr.is_null() {
                return Err(
                    "Sherpa-ONNX failed to initialize keyword spotter (check model files and keywords.txt)."
                        .to_string(),
                );
            }

            let stream_ptr = create_stream(spotter_ptr);
            if stream_ptr.is_null() {
                destroy_spotter(spotter_ptr);
                return Err("Sherpa-ONNX failed to create keyword spotting stream.".to_string());
            }

            (spotter_ptr, stream_ptr)
        };

        info!(
            target: "jarvis::kws",
            library = %c_api_lib_path.display(),
            "initialized in-process Sherpa-ONNX keyword spotter"
        );

        Ok(Self {
            _ort_lib: ort_lib,
            lib,
            spotter,
            stream,
            silent_chunks: 0,
        })
    }

    /// Resets streaming decoder state cleanly (e.g., on Sleeping -> Active transitions).
    pub fn reset(&mut self) {
        unsafe {
            if let Ok(reset_stream) = self
                .lib
                .get::<FnResetStream>(b"SherpaOnnxResetKeywordStream\0")
            {
                reset_stream(self.spotter, self.stream);
            }
        }
        self.silent_chunks = 0;
    }

    /// Feeds 16 kHz mono f32 PCM samples into the streaming spotter and returns
    /// the matched keyword phrase if triggered.
    pub fn accept_samples(&mut self, samples: &[f32]) -> Result<Option<String>, String> {
        if samples.is_empty() {
            return Ok(None);
        }

        unsafe {
            let accept: Symbol<FnAcceptWaveform> = self
                .lib
                .get(b"SherpaOnnxOnlineStreamAcceptWaveform\0")
                .map_err(|e| format!("Missing SherpaOnnxOnlineStreamAcceptWaveform: {e}"))?;
            let is_ready: Symbol<FnIsReady> = self
                .lib
                .get(b"SherpaOnnxIsKeywordStreamReady\0")
                .map_err(|e| format!("Missing SherpaOnnxIsKeywordStreamReady: {e}"))?;
            let decode: Symbol<FnDecodeStream> = self
                .lib
                .get(b"SherpaOnnxDecodeKeywordStream\0")
                .map_err(|e| format!("Missing SherpaOnnxDecodeKeywordStream: {e}"))?;
            let get_result: Symbol<FnGetResult> = self
                .lib
                .get(b"SherpaOnnxGetKeywordResult\0")
                .map_err(|e| format!("Missing SherpaOnnxGetKeywordResult: {e}"))?;
            let destroy_result: Symbol<FnDestroyResult> = self
                .lib
                .get(b"SherpaOnnxDestroyKeywordResult\0")
                .map_err(|e| format!("Missing SherpaOnnxDestroyKeywordResult: {e}"))?;
            let reset_stream: Symbol<FnResetStream> = self
                .lib
                .get(b"SherpaOnnxResetKeywordStream\0")
                .map_err(|e| format!("Missing SherpaOnnxResetKeywordStream: {e}"))?;

            accept(self.stream, 16_000, samples.as_ptr(), samples.len() as c_int);

            while is_ready(self.spotter, self.stream) != 0 {
                decode(self.spotter, self.stream);
            }

            let res_ptr = get_result(self.spotter, self.stream);
            if res_ptr.is_null() {
                return Ok(None);
            }

            let matched = if !(*res_ptr).keyword.is_null() {
                let text = CStr::from_ptr((*res_ptr).keyword)
                    .to_string_lossy()
                    .trim()
                    .to_string();
                if text.is_empty() {
                    None
                } else {
                    Some(text)
                }
            } else {
                None
            };

            destroy_result(res_ptr);

            if matched.is_some() {
                // Reset decoder state immediately after a match so subsequent wake phrases trigger cleanly.
                reset_stream(self.spotter, self.stream);
                self.silent_chunks = 0;
            } else {
                // Periodically reset stream after ~4s of silence so beam state never goes stale.
                let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
                if rms < 0.008 {
                    self.silent_chunks = self.silent_chunks.saturating_add(1);
                    if self.silent_chunks >= 40 {
                        reset_stream(self.spotter, self.stream);
                        self.silent_chunks = 0;
                    }
                } else {
                    self.silent_chunks = 0;
                }
            }

            Ok(matched)
        }
    }
}

impl Drop for NativeKeywordSpotter {
    fn drop(&mut self) {
        unsafe {
            if !self.stream.is_null() {
                if let Ok(destroy_stream) =
                    self.lib.get::<FnDestroyStream>(b"SherpaOnnxDestroyOnlineStream\0")
                {
                    destroy_stream(self.stream);
                }
                self.stream = ptr::null();
            }
            if !self.spotter.is_null() {
                if let Ok(destroy_spotter) = self
                    .lib
                    .get::<FnDestroySpotter>(b"SherpaOnnxDestroyKeywordSpotter\0")
                {
                    destroy_spotter(self.spotter);
                }
                self.spotter = ptr::null();
            }
        }
        debug!(target: "jarvis::kws", "released Sherpa-ONNX spotter resources");
    }
}

/// Preloads the sibling `libonnxruntime` library (when present) before loading
/// `libsherpa-onnx-c-api` so dynamic symbol resolution succeeds without needing
/// `LD_LIBRARY_PATH`.
fn load_shared_libraries(c_api_lib_path: &Path) -> Result<(Option<Library>, Library), String> {
    let mut ort_lib = None;

    if let Some(lib_dir) = c_api_lib_path.parent() {
        crate::os_util::add_dll_search_dir(lib_dir);
        let ort_candidate = find_sibling_onnxruntime(lib_dir);
        if let Some(ort_path) = ort_candidate {
            #[cfg(unix)]
            {
                use libloading::os::unix::{Library as UnixLibrary, RTLD_GLOBAL, RTLD_NOW};
                if let Ok(loaded) = unsafe { UnixLibrary::open(Some(&ort_path), RTLD_NOW | RTLD_GLOBAL) }
                {
                    debug!(
                        target: "jarvis::kws",
                        ort = %ort_path.display(),
                        "preloaded bundled libonnxruntime"
                    );
                    ort_lib = Some(Library::from(loaded));
                }
            }
            #[cfg(not(unix))]
            {
                if let Ok(loaded) = unsafe { Library::new(&ort_path) } {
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

fn find_sibling_onnxruntime(lib_dir: &Path) -> Option<PathBuf> {
    let preferred = [
        lib_dir.join("libonnxruntime.so"),
        lib_dir.join("onnxruntime.dll"),
    ];
    for p in preferred {
        if p.is_file() {
            return Some(p);
        }
    }

    let entries = std::fs::read_dir(lib_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name.starts_with("libonnxruntime.so") && path.is_file() {
                return Some(path);
            }
        }
    }

    None
}

fn path_to_cstring(path: &Path) -> Result<CString, String> {
    let s = path
        .to_str()
        .ok_or_else(|| format!("Non-UTF-8 path unsupported by runtime: {}", path.display()))?;
    CString::new(s).map_err(|e| format!("Invalid path string {}: {e}", path.display()))
}
