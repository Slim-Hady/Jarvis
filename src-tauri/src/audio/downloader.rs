//! Modular streaming downloader for lightweight & optional offline voice/speech packs (`ADR-VP-13`).
//!
//! Packs (downloaded strictly on-demand instead of forcing a 360 MB monolithic dump):
//! 1. `WakeLite` (~12 MB Linux / ~22 MB Windows): OpenWakeWord `"Hey Jarvis"` (3.5 MB) +
//!    ONNX Runtime 1.23.2 (7.9 MB Linux trimmed / 18 MB Windows shared) + Silero VAD (0.6 MB).
//! 2. `OfflineVoice` (~82 MB): Piper `en_US-ryan-medium` voice + Piper standalone runtime.
//! 3. `OfflineStt` (~40 MB `int8` on disk): Sherpa-ONNX runtime + Whisper `tiny.en` (`int8`).
//! 4. `CustomWake` (~15–45 MB): Sherpa-ONNX KWS Zipformer 3.3M + runtime (for custom wake phrases).

use std::path::Path;

use serde::{Deserialize, Serialize};
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tracing::{info, warn};

use crate::audio::openwakeword::{find_onnxruntime_lib, resolve_oww_files};
use crate::audio::stt::resolve_stt_files;
use crate::audio::wake_word::{find_sherpa_c_api_lib, resolve_kws_files};
use crate::config::{AppPaths, DEFAULT_VOICE_ID};

pub const DOWNLOAD_PROGRESS_EVENT: &str = "assets:download-progress";

// --- Pack 1: Lightweight Wake Word (~12 MB Linux / ~22 MB Windows) ---
const OWW_MEL_URL: &str =
    "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/melspectrogram.onnx";
const OWW_EMB_URL: &str =
    "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/embedding_model.onnx";
const OWW_JARVIS_URL: &str =
    "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/hey_jarvis_v0.1.onnx";
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const ORT_LINUX_X64_URL: &str =
    "https://github.com/microsoft/onnxruntime/releases/download/v1.23.2/onnxruntime-linux-x64-1.23.2.tgz";
const SILERO_VAD_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx";

// --- Pack 2: Optional Offline Voice (Piper Ryan) ---
const PIPER_RYAN_ONNX_URL: &str =
    "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/ryan/medium/en_US-ryan-medium.onnx";
const PIPER_RYAN_JSON_URL: &str =
    "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/ryan/medium/en_US-ryan-medium.onnx.json";
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const PIPER_LINUX_X64_URL: &str =
    "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_linux_x86_64.tar.gz";
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
const PIPER_WINDOWS_X64_URL: &str =
    "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip";

// --- Pack 3 & 4: Optional Offline STT (Whisper tiny.en int8) & Custom Wake Phrase (Sherpa KWS) ---
const SHERPA_KWS_ARCHIVE_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2";
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const SHERPA_RUNTIME_LINUX_X64_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.12.23/sherpa-onnx-v1.12.23-linux-x64-shared.tar.bz2";
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
const SHERPA_RUNTIME_WINDOWS_X64_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.12.23/sherpa-onnx-v1.12.23-win-x64-shared-no-tts.tar.bz2";
const WHISPER_TINY_EN_ARCHIVE_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-whisper-tiny.en.tar.bz2";

/// Selectable on-demand local asset pack (`ADR-VP-13`).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AssetPackKind {
    /// Tiny default wake-word pack (~12 MB Linux / ~22 MB Windows): OpenWakeWord + ONNX Runtime + Silero VAD.
    WakeLite,
    /// Optional 100% offline Piper voice (`en_US-ryan-medium` + runtime, ~82 MB).
    OfflineVoice,
    /// Optional 100% offline speech-to-text (`Whisper tiny.en int8`, ~40 MB on disk).
    OfflineStt,
    /// Optional custom wake-phrase spotter (`Sherpa-ONNX Zipformer 3.3M` for non-"Hey Jarvis" phrases).
    CustomWake,
}

/// Progress event emitted to the frontend during asset downloads.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DownloadProgressEvent {
    pub asset: String,
    pub status: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: u8,
    pub message: String,
}

/// Removes stale abandoned `.part` temp files from prior interrupted downloads.
async fn cleanup_stale_part_files(dir: &Path) {
    let Ok(mut entries) = fs::read_dir(dir).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let p = entry.path();
        if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("part"))
                .unwrap_or(false)
        {
            let _ = fs::remove_file(&p).await;
        }
    }
}

/// Legacy default entry point now installs ONLY the tiny ~12–22 MB `WakeLite` pack (`ADR-VP-13`).
pub async fn download_default_assets<F>(paths: &AppPaths, on_progress: F) -> Result<(), String>
where
    F: Fn(DownloadProgressEvent) + Send + Sync,
{
    download_asset_pack(paths, AssetPackKind::WakeLite, on_progress).await
}

/// Downloads a single selected modular asset pack, skipping any files already installed.
pub async fn download_asset_pack<F>(
    paths: &AppPaths,
    pack: AssetPackKind,
    on_progress: F,
) -> Result<(), String>
where
    F: Fn(DownloadProgressEvent) + Send + Sync,
{
    paths.ensure_layout()?;
    cleanup_stale_part_files(&paths.models_dir).await;
    cleanup_stale_part_files(&paths.voices_dir).await;

    let client = reqwest::Client::builder()
        .user_agent(format!("Jarvis-Desktop/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))?;

    match pack {
        AssetPackKind::WakeLite => {
            install_wake_lite(&client, paths, &on_progress).await?;
            on_progress(DownloadProgressEvent {
                asset: "wake_lite".to_string(),
                status: "done".to_string(),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: 100,
                message: "Wake Word pack ('Hey Jarvis' + Silero VAD) ready.".to_string(),
            });
        }
        AssetPackKind::OfflineVoice => {
            install_offline_voice(&client, paths, &on_progress).await?;
            on_progress(DownloadProgressEvent {
                asset: "offline_voice".to_string(),
                status: "done".to_string(),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: 100,
                message: "Offline Piper voice (Ryan) is ready.".to_string(),
            });
        }
        AssetPackKind::OfflineStt => {
            install_silero_vad(&client, paths, &on_progress).await?;
            install_sherpa_runtime(&client, paths, &on_progress).await?;
            install_offline_stt(&client, paths, &on_progress).await?;
            on_progress(DownloadProgressEvent {
                asset: "offline_stt".to_string(),
                status: "done".to_string(),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: 100,
                message: "Offline Whisper tiny.en STT is ready.".to_string(),
            });
        }
        AssetPackKind::CustomWake => {
            install_sherpa_runtime(&client, paths, &on_progress).await?;
            install_custom_wake(&client, paths, &on_progress).await?;
            on_progress(DownloadProgressEvent {
                asset: "custom_wake".to_string(),
                status: "done".to_string(),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: 100,
                message: "Custom wake-phrase spotter is ready.".to_string(),
            });
        }
    }

    info!(target: "jarvis::downloader", ?pack, "modular asset pack ready");
    Ok(())
}

async fn install_wake_lite<F>(
    client: &reqwest::Client,
    paths: &AppPaths,
    on_progress: &F,
) -> Result<(), String>
where
    F: Fn(DownloadProgressEvent) + Send + Sync,
{
    let oww_dir = paths.models_dir.join("oww");
    fs::create_dir_all(&oww_dir)
        .await
        .map_err(|e| format!("Failed to create OpenWakeWord folder: {e}"))?;

    if resolve_oww_files(&paths.models_dir).is_none() {
        for (url, fname, label) in [
            (
                OWW_MEL_URL,
                "melspectrogram.onnx",
                "Downloading wake audio encoder (1.0 MB)...",
            ),
            (
                OWW_EMB_URL,
                "embedding_model.onnx",
                "Downloading wake speech embedder (1.3 MB)...",
            ),
            (
                OWW_JARVIS_URL,
                "hey_jarvis_v0.1.onnx",
                "Downloading 'Hey Jarvis' wake model (1.2 MB)...",
            ),
        ] {
            let dest = oww_dir.join(fname);
            if !dest.is_file() {
                download_file_atomic(client, url, &dest, "oww_model", label, on_progress).await?;
            }
        }
    }

    // Install lightweight ONNX Runtime if not already present (7.9 MB on Linux; 18 MB shared on Windows).
    if find_onnxruntime_lib(&paths.models_dir).is_none() {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            let runtime_dir = oww_dir.join("runtime");
            let stage_dir = oww_dir.join("runtime_stage");
            fs::create_dir_all(&runtime_dir)
                .await
                .map_err(|e| format!("Failed to create ONNX Runtime folder: {e}"))?;
            let _ = fs::remove_dir_all(&stage_dir).await;
            fs::create_dir_all(&stage_dir)
                .await
                .map_err(|e| format!("Failed to create ONNX stage folder: {e}"))?;

            let archive_path = paths.models_dir.join("onnxruntime-linux-x64-1.23.2.tgz");
            download_file_atomic(
                client,
                ORT_LINUX_X64_URL,
                &archive_path,
                "ort_runtime",
                "Downloading lightweight ONNX Runtime (7.9 MB)...",
                on_progress,
            )
            .await?;

            on_progress(DownloadProgressEvent {
                asset: "ort_runtime".to_string(),
                status: "extracting".to_string(),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: 96,
                message: "Installing ONNX Runtime library...".to_string(),
            });

            extract_archive_async(&archive_path, &stage_dir).await?;
            let _ = fs::remove_file(&archive_path).await;

            // Keep ONLY `libonnxruntime.so*` and discard headers/docs/cmake (~40 MB disk saved).
            copy_matching_shared_libs(&stage_dir, &runtime_dir)?;
            let _ = fs::remove_dir_all(&stage_dir).await;

            if find_onnxruntime_lib(&paths.models_dir).is_none() {
                return Err(
                    "ONNX Runtime archive extracted, but libonnxruntime.so was not found."
                        .to_string(),
                );
            }
        }

        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        {
            // On Windows, Sherpa's compact 18 MB shared archive is 4× smaller than Microsoft's 78 MB
            // PDB-bloated zip and provides both `onnxruntime.dll` and `sherpa-onnx-c-api.dll`.
            install_sherpa_runtime(client, paths, on_progress).await?;
        }
    }

    install_silero_vad(client, paths, on_progress).await?;
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn copy_matching_shared_libs(root: &Path, dest_dir: &Path) -> Result<(), String> {
    fn walk(dir: &Path, dest_dir: &Path, depth: u8) -> Result<(), String> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() && depth > 0 {
                walk(&p, dest_dir, depth - 1)?;
            } else if p.is_file() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    if name == "libonnxruntime.so" || name.starts_with("libonnxruntime.so.") {
                        let target = dest_dir.join(name);
                        std::fs::copy(&p, &target)
                            .map_err(|e| format!("Failed copying {name}: {e}"))?;
                    }
                }
            }
        }
        Ok(())
    }
    walk(root, dest_dir, 3)
}

async fn install_silero_vad<F>(
    client: &reqwest::Client,
    paths: &AppPaths,
    on_progress: &F,
) -> Result<(), String>
where
    F: Fn(DownloadProgressEvent) + Send + Sync,
{
    let stt_dir = paths.models_dir.join("stt");
    fs::create_dir_all(&stt_dir)
        .await
        .map_err(|e| format!("Failed to create STT directory: {e}"))?;
    let vad_dest = stt_dir.join("silero_vad.onnx");
    if !vad_dest.is_file() {
        download_file_atomic(
            client,
            SILERO_VAD_URL,
            &vad_dest,
            "silero_vad",
            "Downloading Silero VAD (0.6 MB)...",
            on_progress,
        )
        .await?;
    }
    Ok(())
}

async fn install_offline_voice<F>(
    client: &reqwest::Client,
    paths: &AppPaths,
    on_progress: &F,
) -> Result<(), String>
where
    F: Fn(DownloadProgressEvent) + Send + Sync,
{
    let ryan_dir = paths.voices_dir.join(DEFAULT_VOICE_ID);
    fs::create_dir_all(&ryan_dir)
        .await
        .map_err(|e| format!("Failed to create voice folder: {e}"))?;

    let onnx_dest = ryan_dir.join("en_US-ryan-medium.onnx");
    let json_dest = ryan_dir.join("en_US-ryan-medium.onnx.json");

    if !json_dest.is_file() {
        download_file_atomic(
            client,
            PIPER_RYAN_JSON_URL,
            &json_dest,
            "voice_config",
            "Downloading Ryan voice config...",
            on_progress,
        )
        .await?;
    }

    if !onnx_dest.is_file() {
        download_file_atomic(
            client,
            PIPER_RYAN_ONNX_URL,
            &onnx_dest,
            "voice_model",
            "Downloading offline Piper Ryan voice (~61 MB)...",
            on_progress,
        )
        .await?;
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let piper_bin = paths.voices_dir.join("piper").join("piper");
        if !piper_bin.is_file() {
            let archive_path = paths.voices_dir.join("piper_linux_x86_64.tar.gz");
            download_file_atomic(
                client,
                PIPER_LINUX_X64_URL,
                &archive_path,
                "piper_runtime",
                "Downloading offline Piper TTS runtime (~20 MB)...",
                on_progress,
            )
            .await?;
            on_progress(DownloadProgressEvent {
                asset: "piper_runtime".to_string(),
                status: "extracting".to_string(),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: 96,
                message: "Extracting Piper TTS runtime...".to_string(),
            });
            extract_archive_async(&archive_path, &paths.voices_dir).await?;
            let _ = fs::remove_file(&archive_path).await;
            if !piper_bin.is_file() {
                return Err(format!(
                    "Piper runtime archive extracted, but {} was not found.",
                    piper_bin.display()
                ));
            }
        }
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        let piper_bin = paths.voices_dir.join("piper").join("piper.exe");
        if !piper_bin.is_file() {
            let archive_path = paths.voices_dir.join("piper_windows_amd64.zip");
            download_file_atomic(
                client,
                PIPER_WINDOWS_X64_URL,
                &archive_path,
                "piper_runtime",
                "Downloading offline Piper TTS runtime for Windows (~22 MB)...",
                on_progress,
            )
            .await?;
            on_progress(DownloadProgressEvent {
                asset: "piper_runtime".to_string(),
                status: "extracting".to_string(),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: 96,
                message: "Extracting Piper TTS runtime...".to_string(),
            });
            extract_archive_async(&archive_path, &paths.voices_dir).await?;
            let _ = fs::remove_file(&archive_path).await;
            if !piper_bin.is_file() {
                return Err(format!(
                    "Piper runtime archive extracted, but {} was not found.",
                    piper_bin.display()
                ));
            }
        }
    }

    Ok(())
}

async fn install_sherpa_runtime<F>(
    client: &reqwest::Client,
    paths: &AppPaths,
    on_progress: &F,
) -> Result<(), String>
where
    F: Fn(DownloadProgressEvent) + Send + Sync,
{
    if find_sherpa_c_api_lib(&paths.kws_dir).is_some() {
        return Ok(());
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let runtime_dir = paths.kws_dir.join("runtime");
        fs::create_dir_all(&runtime_dir)
            .await
            .map_err(|e| format!("Failed to create Sherpa runtime directory: {e}"))?;
        let archive_path = paths
            .models_dir
            .join("sherpa-onnx-v1.12.23-linux-x64-shared.tar.bz2");
        download_file_atomic(
            client,
            SHERPA_RUNTIME_LINUX_X64_URL,
            &archive_path,
            "kws_runtime",
            "Downloading Sherpa-ONNX offline runtime (~28 MB)...",
            on_progress,
        )
        .await?;
        on_progress(DownloadProgressEvent {
            asset: "kws_runtime".to_string(),
            status: "extracting".to_string(),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: 98,
            message: "Extracting Sherpa-ONNX runtime...".to_string(),
        });
        extract_archive_async(&archive_path, &runtime_dir).await?;
        let _ = fs::remove_file(&archive_path).await;
        if find_sherpa_c_api_lib(&paths.kws_dir).is_none() {
            return Err(
                "Sherpa-ONNX runtime extracted, but libsherpa-onnx-c-api.so was not found."
                    .to_string(),
            );
        }
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        let runtime_dir = paths.kws_dir.join("runtime");
        fs::create_dir_all(&runtime_dir)
            .await
            .map_err(|e| format!("Failed to create Sherpa runtime directory: {e}"))?;
        let archive_path = paths
            .models_dir
            .join("sherpa-onnx-v1.12.23-win-x64-shared-no-tts.tar.bz2");
        download_file_atomic(
            client,
            SHERPA_RUNTIME_WINDOWS_X64_URL,
            &archive_path,
            "kws_runtime",
            "Downloading ONNX / Sherpa runtime for Windows (~18 MB)...",
            on_progress,
        )
        .await?;
        on_progress(DownloadProgressEvent {
            asset: "kws_runtime".to_string(),
            status: "extracting".to_string(),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: 98,
            message: "Extracting Windows runtime DLLs...".to_string(),
        });
        extract_archive_async(&archive_path, &runtime_dir).await?;
        let _ = fs::remove_file(&archive_path).await;
        if find_sherpa_c_api_lib(&paths.kws_dir).is_none() {
            return Err(
                "Sherpa-ONNX runtime extracted, but sherpa-onnx-c-api.dll was not found."
                    .to_string(),
            );
        }
    }

    Ok(())
}

async fn install_custom_wake<F>(
    client: &reqwest::Client,
    paths: &AppPaths,
    on_progress: &F,
) -> Result<(), String>
where
    F: Fn(DownloadProgressEvent) + Send + Sync,
{
    if resolve_kws_files(&paths.kws_dir).is_some() {
        return Ok(());
    }
    let archive_path = paths
        .models_dir
        .join("sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2");
    download_file_atomic(
        client,
        SHERPA_KWS_ARCHIVE_URL,
        &archive_path,
        "kws_model",
        "Downloading custom wake-phrase model (~15 MB)...",
        on_progress,
    )
    .await?;
    on_progress(DownloadProgressEvent {
        asset: "kws_model".to_string(),
        status: "extracting".to_string(),
        downloaded_bytes: 0,
        total_bytes: None,
        percent: 96,
        message: "Extracting custom wake-phrase model...".to_string(),
    });
    extract_archive_async(&archive_path, &paths.kws_dir).await?;
    let _ = fs::remove_file(&archive_path).await;
    Ok(())
}

async fn install_offline_stt<F>(
    client: &reqwest::Client,
    paths: &AppPaths,
    on_progress: &F,
) -> Result<(), String>
where
    F: Fn(DownloadProgressEvent) + Send + Sync,
{
    if resolve_stt_files(&paths.models_dir).is_some() {
        return Ok(());
    }
    let stt_dir = paths.models_dir.join("stt");
    fs::create_dir_all(&stt_dir)
        .await
        .map_err(|e| format!("Failed to create STT directory: {e}"))?;

    let archive_path = paths.models_dir.join("sherpa-onnx-whisper-tiny.en.tar.bz2");
    download_file_atomic(
        client,
        WHISPER_TINY_EN_ARCHIVE_URL,
        &archive_path,
        "whisper_stt",
        "Downloading lightweight Whisper tiny.en STT...",
        on_progress,
    )
    .await?;

    on_progress(DownloadProgressEvent {
        asset: "whisper_stt".to_string(),
        status: "extracting".to_string(),
        downloaded_bytes: 0,
        total_bytes: None,
        percent: 98,
        message: "Extracting Whisper tiny.en int8 model...".to_string(),
    });

    extract_archive_async(&archive_path, &stt_dir).await?;
    let _ = fs::remove_file(&archive_path).await;
    // Remove fp32 weights so only the ~40 MB int8 models remain on disk.
    let extracted = stt_dir.join("sherpa-onnx-whisper-tiny.en");
    let _ = fs::remove_file(extracted.join("tiny.en-encoder.onnx")).await;
    let _ = fs::remove_file(extracted.join("tiny.en-decoder.onnx")).await;
    Ok(())
}

async fn download_file_atomic<F>(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    asset_key: &str,
    label: &str,
    on_progress: &F,
) -> Result<(), String>
where
    F: Fn(DownloadProgressEvent) + Send + Sync,
{
    info!(target: "jarvis::downloader", asset = asset_key, url, "starting asset download");

    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Network request failed for {asset_key}: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Download server returned error for {asset_key}: {e}"))?;

    let total_bytes = response.content_length();
    let part_path = dest.with_extension("part");
    let mut file = fs::File::create(&part_path)
        .await
        .map_err(|e| format!("Failed to create {}: {e}", part_path.display()))?;

    let mut downloaded: u64 = 0;
    let mut last_percent: u8 = 255;

    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("Stream read failed for {asset_key}: {e}"))?
    {
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("Disk write failed for {asset_key}: {e}"))?;
        downloaded += chunk.len() as u64;

        let percent = total_bytes
            .filter(|&t| t > 0)
            .map(|t| ((downloaded.saturating_mul(100)) / t).min(99) as u8)
            .unwrap_or(50);

        if percent != last_percent {
            last_percent = percent;
            on_progress(DownloadProgressEvent {
                asset: asset_key.to_string(),
                status: "downloading".to_string(),
                downloaded_bytes: downloaded,
                total_bytes,
                percent,
                message: label.to_string(),
            });
        }
    }

    file.flush()
        .await
        .map_err(|e| format!("Failed to flush {}: {e}", part_path.display()))?;
    drop(file);

    // Retry briefly on Windows where real-time antivirus scans can briefly lock freshly written `.part` files.
    let mut last_err = None;
    for attempt in 0..4u64 {
        match fs::rename(&part_path, dest).await {
            Ok(()) => {
                last_err = None;
                break;
            }
            Err(e) => {
                last_err = Some(e);
                tokio::time::sleep(std::time::Duration::from_millis(120 * (attempt + 1))).await;
            }
        }
    }
    if let Some(e) = last_err {
        return Err(format!("Failed to finalize {}: {e}", dest.display()));
    }

    Ok(())
}

async fn extract_archive_async(archive: &Path, target_dir: &Path) -> Result<(), String> {
    let archive_owned = archive.to_path_buf();
    let target_owned = target_dir.to_path_buf();
    tokio::task::spawn_blocking(move || extract_archive(&archive_owned, &target_owned))
        .await
        .map_err(|e| format!("Archive extraction worker failed: {e}"))?
}

/// Validates and normalizes an archive-relative path, strictly blocking path traversal (`..`, root, drive prefix).
fn sanitize_archive_rel_path(rel: &Path) -> Option<std::path::PathBuf> {
    use std::path::{Component, PathBuf};

    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        None
    } else {
        Some(clean)
    }
}

fn unpack_tar_stream<R: std::io::Read>(reader: R, target_dir: &Path) -> Result<(), String> {
    let mut archive = tar::Archive::new(reader);
    let entries = archive
        .entries()
        .map_err(|e| format!("Failed to read tar archive entries: {e}"))?;

    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| format!("Corrupt tar archive entry: {e}"))?;
        let entry_type = entry.header().entry_type();

        // Skip symlinks/hardlinks on Windows so non-admin users never hit ERROR_PRIVILEGE_NOT_HELD (1314),
        // and reject special device/FIFO entries everywhere.
        if entry_type.is_symlink() || entry_type.is_hard_link() {
            #[cfg(target_os = "windows")]
            continue;
            #[cfg(not(target_os = "windows"))]
            {
                let rel = entry
                    .path()
                    .map_err(|e| format!("Invalid tar symlink path: {e}"))?
                    .into_owned();
                let Some(safe_rel) = sanitize_archive_rel_path(&rel) else {
                    continue;
                };
                let dest = target_dir.join(&safe_rel);
                if let Some(parent) = dest.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = entry.unpack(&dest);
                continue;
            }
        }
        if !entry_type.is_file() && !entry_type.is_dir() {
            continue;
        }

        let rel = entry
            .path()
            .map_err(|e| format!("Invalid tar entry path: {e}"))?
            .into_owned();
        let Some(safe_rel) = sanitize_archive_rel_path(&rel) else {
            warn!(target: "jarvis::downloader", path = %rel.display(), "skipping unsafe tar entry path");
            continue;
        };

        let dest = target_dir.join(&safe_rel);
        if entry_type.is_dir() {
            std::fs::create_dir_all(&dest)
                .map_err(|e| format!("Failed to create directory {}: {e}", dest.display()))?;
            continue;
        }

        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create parent directory {}: {e}", parent.display()))?;
        }
        let mut out_file = std::fs::File::create(&dest)
            .map_err(|e| format!("Failed to create extracted file {}: {e}", dest.display()))?;
        std::io::copy(&mut entry, &mut out_file)
            .map_err(|e| format!("Failed writing extracted file {}: {e}", dest.display()))?;

        #[cfg(unix)]
        if let Ok(mode) = entry.header().mode() {
            use std::os::unix::fs::PermissionsExt;
            if mode & 0o111 != 0 {
                let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(mode & 0o777));
            }
        }
    }
    Ok(())
}

/// Pure-Rust in-process archive extractor supporting `.zip`, `.tar.bz2`/`.tbz2`, and
/// `.tar.gz`/`.tgz` identically on Windows 10/11, Linux, and macOS with zero external
/// `tar.exe`, `bzip2`, or PowerShell subprocesses (`ADR-VP-16`).
pub fn extract_archive(archive: &Path, target_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(target_dir)
        .map_err(|e| format!("Failed to prepare extraction directory: {e}"))?;

    let name = archive
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let file = std::fs::File::open(archive)
        .map_err(|e| format!("Failed to open archive {}: {e}", archive.display()))?;

    if name.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(file)
            .map_err(|e| format!("Failed to open zip archive {}: {e}", archive.display()))?;
        for idx in 0..zip.len() {
            let mut entry = zip
                .by_index(idx)
                .map_err(|e| format!("Failed to read zip entry #{idx}: {e}"))?;
            let Some(safe_rel) = entry.enclosed_name() else {
                warn!(target: "jarvis::downloader", entry = %entry.name(), "skipping unsafe zip path");
                continue;
            };
            let dest = target_dir.join(&safe_rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&dest)
                    .map_err(|e| format!("Failed to create directory {}: {e}", dest.display()))?;
                continue;
            }
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create parent directory {}: {e}", parent.display()))?;
            }
            let mut out = std::fs::File::create(&dest)
                .map_err(|e| format!("Failed to create extracted file {}: {e}", dest.display()))?;
            std::io::copy(&mut entry, &mut out)
                .map_err(|e| format!("Failed writing extracted file {}: {e}", dest.display()))?;

            #[cfg(unix)]
            if let Some(mode) = entry.unix_mode() {
                use std::os::unix::fs::PermissionsExt;
                if mode & 0o111 != 0 {
                    let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(mode & 0o777));
                }
            }
        }
        return Ok(());
    }

    let buffered = std::io::BufReader::new(file);
    if name.ends_with(".tar.bz2") || name.ends_with(".tbz2") {
        let decoder = bzip2::read::MultiBzDecoder::new(buffered);
        unpack_tar_stream(decoder, target_dir)
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        let decoder = flate2::read::GzDecoder::new(buffered);
        unpack_tar_stream(decoder, target_dir)
    } else {
        Err(format!("Unsupported archive format: {}", archive.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn pure_rust_extract_archive_handles_tar_bz2_tar_gz_and_zip_on_all_os() {
        let tmp = tempfile::tempdir().expect("tempdir");

        // 1. Create and extract a real `.tar.bz2` archive (the exact format that failed Windows tar.exe!)
        let bz2_path = tmp.path().join("sample.tar.bz2");
        {
            let f = std::fs::File::create(&bz2_path).unwrap();
            let enc = bzip2::write::BzEncoder::new(f, bzip2::Compression::fast());
            let mut builder = tar::Builder::new(enc);
            let data = b"hello-onnxruntime-dll";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, "pkg/lib/onnxruntime.dll", &data[..])
                .unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        let out_bz2 = tmp.path().join("out_bz2");
        extract_archive(&bz2_path, &out_bz2).expect("tar.bz2 extraction must succeed in pure Rust");
        assert_eq!(
            std::fs::read(out_bz2.join("pkg").join("lib").join("onnxruntime.dll")).unwrap(),
            b"hello-onnxruntime-dll"
        );

        // 2. Create and extract a real `.tgz` (`.tar.gz`) archive
        let tgz_path = tmp.path().join("sample.tgz");
        {
            let f = std::fs::File::create(&tgz_path).unwrap();
            let enc = flate2::write::GzEncoder::new(f, flate2::Compression::fast());
            let mut builder = tar::Builder::new(enc);
            let data = b"hello-tgz";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, "bin/tool", &data[..])
                .unwrap();
            builder.into_inner().unwrap().finish().unwrap();
        }
        let out_tgz = tmp.path().join("out_tgz");
        extract_archive(&tgz_path, &out_tgz).expect("tgz extraction must succeed in pure Rust");
        assert_eq!(
            std::fs::read(out_tgz.join("bin").join("tool")).unwrap(),
            b"hello-tgz"
        );

        // 3. Create and extract a real `.zip` archive
        let zip_path = tmp.path().join("sample.zip");
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("piper/piper.exe", opts).unwrap();
            zw.write_all(b"hello-piper-exe").unwrap();
            zw.finish().unwrap();
        }
        let out_zip = tmp.path().join("out_zip");
        extract_archive(&zip_path, &out_zip).expect("zip extraction must succeed in pure Rust");
        assert_eq!(
            std::fs::read(out_zip.join("piper").join("piper.exe")).unwrap(),
            b"hello-piper-exe"
        );

        // 4. Verify path traversal paths are strictly rejected
        assert!(sanitize_archive_rel_path(Path::new("../escape.txt")).is_none());
        assert!(sanitize_archive_rel_path(Path::new("a/../../escape.txt")).is_none());
        assert!(sanitize_archive_rel_path(Path::new("/abs/path.txt")).is_none());
        assert_eq!(
            sanitize_archive_rel_path(Path::new("./pkg/lib/a.dll")),
            Some(std::path::PathBuf::from("pkg").join("lib").join("a.dll"))
        );
    }
}
