//! Streaming downloader for default open-source offline voice, wake-word models,
//! and self-contained native runtimes.
//!
//! Installs:
//! 1. Piper `en_US-ryan-medium` voice (MIT, ~63 MB) into `voices/en_US-ryan-medium/`.
//! 2. Piper standalone TTS runtime (MIT, ~20 MB) into `voices/piper/`.
//! 3. Sherpa-ONNX KWS Zipformer 3.3M model (Apache-2.0, ~15 MB) into `models/kws/`.
//! 4. Sherpa-ONNX v1.12.23 shared runtime (Apache-2.0, ~18 MB) into `models/kws/runtime/`.

use std::path::Path;

use serde::{Deserialize, Serialize};
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tracing::{info, warn};

use crate::audio::stt::resolve_stt_files;
use crate::audio::wake_word::{find_sherpa_c_api_lib, inspect_kws_model};
use crate::config::{AppPaths, DEFAULT_VOICE_ID};

pub const DOWNLOAD_PROGRESS_EVENT: &str = "assets:download-progress";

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

const SHERPA_KWS_ARCHIVE_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2";
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const SHERPA_RUNTIME_LINUX_X64_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.12.23/sherpa-onnx-v1.12.23-linux-x64-shared.tar.bz2";
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
const SHERPA_RUNTIME_WINDOWS_X64_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.12.23/sherpa-onnx-v1.12.23-win-x64-shared-no-tts.tar.bz2";
const SILERO_VAD_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx";
const WHISPER_DISTIL_SMALL_EN_ARCHIVE_URL: &str =
    "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-whisper-distil-small.en.tar.bz2";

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

/// Downloads the default Piper voice, Piper runtime, Sherpa-ONNX KWS model, and
/// Sherpa-ONNX shared runtime library, skipping any component already installed.
pub async fn download_default_assets<F>(paths: &AppPaths, on_progress: F) -> Result<(), String>
where
    F: Fn(DownloadProgressEvent) + Send + Sync,
{
    paths.ensure_layout()?;

    let client = reqwest::Client::builder()
        .user_agent("Jarvis-Desktop/0.1.0")
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))?;

    // 1. Piper Ryan voice (.onnx + .onnx.json)
    let ryan_dir = paths.voices_dir.join(DEFAULT_VOICE_ID);
    fs::create_dir_all(&ryan_dir)
        .await
        .map_err(|e| format!("Failed to create voice folder: {e}"))?;

    let onnx_dest = ryan_dir.join("en_US-ryan-medium.onnx");
    let json_dest = ryan_dir.join("en_US-ryan-medium.onnx.json");

    if !json_dest.exists() {
        download_file_atomic(
            &client,
            PIPER_RYAN_JSON_URL,
            &json_dest,
            "voice_config",
            "Downloading Ryan voice config...",
            &on_progress,
        )
        .await?;
    }

    if !onnx_dest.exists() {
        download_file_atomic(
            &client,
            PIPER_RYAN_ONNX_URL,
            &onnx_dest,
            "voice_model",
            "Downloading Piper en_US-ryan-medium (~63 MB)...",
            &on_progress,
        )
        .await?;
    }

    // 2. Piper standalone runtime (Linux x86_64 or Windows x86_64)
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        let piper_bin = paths.voices_dir.join("piper").join("piper");
        if !piper_bin.is_file() {
            let archive_path = paths.voices_dir.join("piper_linux_x86_64.tar.gz");
            download_file_atomic(
                &client,
                PIPER_LINUX_X64_URL,
                &archive_path,
                "piper_runtime",
                "Downloading Piper TTS runtime (~20 MB)...",
                &on_progress,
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
                &client,
                PIPER_WINDOWS_X64_URL,
                &archive_path,
                "piper_runtime",
                "Downloading Piper TTS runtime for Windows (~22 MB)...",
                &on_progress,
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

    // 3. Sherpa-ONNX KWS Zipformer 3.3M model archive
    if !inspect_kws_model(&paths.kws_dir).ready {
        let archive_path = paths
            .models_dir
            .join("sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2");
        download_file_atomic(
            &client,
            SHERPA_KWS_ARCHIVE_URL,
            &archive_path,
            "kws_model",
            "Downloading Sherpa-ONNX KWS Zipformer (~15 MB)...",
            &on_progress,
        )
        .await?;

        on_progress(DownloadProgressEvent {
            asset: "kws_model".to_string(),
            status: "extracting".to_string(),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: 95,
            message: "Extracting Sherpa-ONNX KWS model...".to_string(),
        });

        extract_archive(&archive_path, &paths.kws_dir)?;
        let _ = fs::remove_file(&archive_path).await;
    }

    // 4. Sherpa-ONNX shared runtime library (Linux x86_64)
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        if find_sherpa_c_api_lib(&paths.kws_dir).is_none() {
            let runtime_dir = paths.kws_dir.join("runtime");
            fs::create_dir_all(&runtime_dir)
                .await
                .map_err(|e| format!("Failed to create KWS runtime directory: {e}"))?;

            let archive_path = paths
                .models_dir
                .join("sherpa-onnx-v1.12.23-linux-x64-shared.tar.bz2");
            download_file_atomic(
                &client,
                SHERPA_RUNTIME_LINUX_X64_URL,
                &archive_path,
                "kws_runtime",
                "Downloading Sherpa-ONNX in-process runtime...",
                &on_progress,
            )
            .await?;

            on_progress(DownloadProgressEvent {
                asset: "kws_runtime".to_string(),
                status: "extracting".to_string(),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: 98,
                message: "Extracting Sherpa-ONNX runtime libraries...".to_string(),
            });

            extract_archive(&archive_path, &runtime_dir)?;
            let _ = fs::remove_file(&archive_path).await;
            if find_sherpa_c_api_lib(&paths.kws_dir).is_none() {
                return Err(
                    "Sherpa-ONNX runtime archive extracted, but libsherpa-onnx-c-api.so was not found."
                        .to_string(),
                );
            }
        }
    }

    // 4b. Sherpa-ONNX shared runtime library (Windows x86_64)
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        if find_sherpa_c_api_lib(&paths.kws_dir).is_none() {
            let runtime_dir = paths.kws_dir.join("runtime");
            fs::create_dir_all(&runtime_dir)
                .await
                .map_err(|e| format!("Failed to create KWS runtime directory: {e}"))?;

            let archive_path = paths
                .models_dir
                .join("sherpa-onnx-v1.12.23-win-x64-shared-no-tts.tar.bz2");
            download_file_atomic(
                &client,
                SHERPA_RUNTIME_WINDOWS_X64_URL,
                &archive_path,
                "kws_runtime",
                "Downloading Sherpa-ONNX runtime for Windows...",
                &on_progress,
            )
            .await?;

            on_progress(DownloadProgressEvent {
                asset: "kws_runtime".to_string(),
                status: "extracting".to_string(),
                downloaded_bytes: 0,
                total_bytes: None,
                percent: 98,
                message: "Extracting Sherpa-ONNX runtime DLLs...".to_string(),
            });

            extract_archive(&archive_path, &runtime_dir)?;
            let _ = fs::remove_file(&archive_path).await;
            if find_sherpa_c_api_lib(&paths.kws_dir).is_none() {
                return Err(
                    "Sherpa-ONNX runtime archive extracted, but sherpa-onnx-c-api.dll was not found."
                        .to_string(),
                );
            }
        }
    }

    // 5. Silero VAD + Moonshine Base (int8) local STT for accurate awake voice commands
    let stt_dir = paths.models_dir.join("stt");
    fs::create_dir_all(&stt_dir)
        .await
        .map_err(|e| format!("Failed to create STT directory: {e}"))?;

    let vad_dest = stt_dir.join("silero_vad.onnx");
    if !vad_dest.exists() {
        download_file_atomic(
            &client,
            SILERO_VAD_URL,
            &vad_dest,
            "silero_vad",
            "Downloading Silero VAD (~640 KB)...",
            &on_progress,
        )
        .await?;
    }

    if resolve_stt_files(&paths.models_dir).is_none() {
        let archive_path = paths
            .models_dir
            .join("sherpa-onnx-whisper-distil-small.en.tar.bz2");
        download_file_atomic(
            &client,
            WHISPER_DISTIL_SMALL_EN_ARCHIVE_URL,
            &archive_path,
            "whisper_stt",
            "Downloading Distil-Whisper small.en STT...",
            &on_progress,
        )
        .await?;

        on_progress(DownloadProgressEvent {
            asset: "whisper_stt".to_string(),
            status: "extracting".to_string(),
            downloaded_bytes: 0,
            total_bytes: None,
            percent: 98,
            message: "Extracting Distil-Whisper small.en int8 STT model...".to_string(),
        });

        extract_archive(&archive_path, &stt_dir)?;
        let _ = fs::remove_file(&archive_path).await;
        // Remove large fp32 copies so only lightweight int8 files remain on disk.
        let extracted = stt_dir.join("sherpa-onnx-whisper-distil-small.en");
        let _ = fs::remove_file(extracted.join("distil-small.en-encoder.onnx")).await;
        let _ = fs::remove_file(extracted.join("distil-small.en-decoder.onnx")).await;
    }

    on_progress(DownloadProgressEvent {
        asset: "all".to_string(),
        status: "done".to_string(),
        downloaded_bytes: 0,
        total_bytes: None,
        percent: 100,
        message: "Offline voice, wake-word, and Distil-Whisper small.en STT models are ready."
            .to_string(),
    });

    info!(target: "jarvis::downloader", "default offline assets and runtimes ready");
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
