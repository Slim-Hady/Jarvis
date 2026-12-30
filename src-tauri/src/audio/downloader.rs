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

            extract_archive(&archive_path, &stage_dir)?;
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
            extract_archive(&archive_path, &paths.voices_dir)?;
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
            extract_archive(&archive_path, &paths.voices_dir)?;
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
        extract_archive(&archive_path, &runtime_dir)?;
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
        extract_archive(&archive_path, &runtime_dir)?;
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
    extract_archive(&archive_path, &paths.kws_dir)?;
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

    extract_archive(&archive_path, &stt_dir)?;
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

    fs::rename(&part_path, dest)
        .await
        .map_err(|e| format!("Failed to finalize {}: {e}", dest.display()))?;

    Ok(())
}

fn extract_archive(archive: &Path, target_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(target_dir)
        .map_err(|e| format!("Failed to prepare extraction directory: {e}"))?;

    let name = archive
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_zip = name.ends_with(".zip");
    let flags = if is_zip {
        "-xf"
    } else if name.ends_with(".tar.bz2") || name.ends_with(".tbz2") {
        "-xjf"
    } else {
        "-xzf"
    };

    // On Windows always prefer %SystemRoot%\System32\tar.exe (bsdtar/libarchive), which
    // handles both .zip and .tar.bz2, rather than Git's GNU tar earlier in PATH.
    let tar_bin = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .map(|r| r.join("System32").join("tar.exe"))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| std::path::PathBuf::from("tar"));

    let output = crate::os_util::command(&tar_bin)
        .arg(flags)
        .arg(archive)
        .arg("-C")
        .arg(target_dir)
        .output()
        .map_err(|e| format!("Failed to run tar to extract archive: {e}"))?;

    if output.status.success() {
        return Ok(());
    }

    // Windows fallback for .zip via PowerShell Expand-Archive if tar failed.
    #[cfg(target_os = "windows")]
    if is_zip {
        let esc = |p: &Path| p.to_string_lossy().replace('\'', "''");
        let script = format!(
            "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            esc(archive),
            esc(target_dir)
        );
        let ps = crate::os_util::command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output();
        if let Ok(out) = ps {
            if out.status.success() {
                return Ok(());
            }
        }
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    warn!(target: "jarvis::downloader", error = %stderr, "archive extraction failed");
    Err(format!("Failed to extract archive: {}", stderr.trim()))
}
