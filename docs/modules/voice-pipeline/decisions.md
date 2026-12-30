# Module: `voice-pipeline` — Design Decisions

All design decisions agreed for the `voice-pipeline` module (`src-tauri/src/audio/`).

---

## D-01: In-Process CPU Execution (No Separate Server or Python)
- **Decision:** Load the tiny wake-word (~15 MB) and Piper TTS (~63 MB) ONNX
  models directly inside Jarvis's Rust process in RAM and run them on CPU.
- **Why:** Zero separate server, zero open network ports, zero Python/PyTorch
  dependencies, instant millisecond calls, and clean RAM release when turned
  off or quit.

## D-02: Raw Audio Keyword Spotting — No Continuous Room Transcription
- **Decision:** While waiting for the wake word, do **not** run full
  Speech-to-Text on everything the user says. Feed raw `16 kHz` mono `f32`
  PCM slices (`0.1s`) directly to the keyword spotter and discard every
  non-matching slice immediately.
- **Why:** Keeps CPU usage minimal and protects privacy (zero audio saved to
  disk while sleeping).

## D-03: Sherpa-ONNX KWS Zipformer 3.3M for Wake-Word (`FR-01`, `FR-31`)
- **Decision:** Use `sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01`
  (Apache-2.0, ~15 MB) behind a `WakeWordEngine` trait.
- **Why:** Unlike fixed single-phrase models (such as `openWakeWord`),
  Sherpa-ONNX KWS accepts **any user-typed wake phrase** (`"HEY JARVIS"`,
  `"HEY IVY"`) as plain text without retraining, and meets the `≤ 500 ms`
  latency target (`P-1`).

## D-04: Piper `en_US-ryan-medium` as Default Offline Voice (`FR-26`)
- **Decision:** Implement `TtsEngine` using Piper ONNX, discovering voices
  dynamically from `voices/<voice-id>/`, with **`en_US-ryan-medium`**
  (`rhasspy/piper-voices`, MIT, ~63 MB) as the user-selected initial voice.
- **Why:** Fast on CPU, natural male voice, MIT-licensed, and dropping any
  other Piper `.onnx` + `.onnx.json` pair into `voices/` works immediately
  with zero code changes.

## D-05: Interruptible Audio Playback (`FR-02`, `FR-38`)
- **Decision:** Play synthesized audio through a cancellable playback handle
  (`rodio::Sink`) so clicking **Stop** or pressing `Esc` halts speech
  immediately mid-sentence even while speakers are active.

## D-06: Strict Opt-In Microphone Control (`FR-01`, `FR-17`)
- **Decision:** Keep the microphone capture stream completely closed when
  `wake_word_enabled == false` and Push-to-Talk is idle.

## D-07: Hybrid OpenWakeWord (`hey_jarvis_v0.1.onnx`) + Sherpa-ONNX KWS & Greeting Cache
- **Decision:** Use dedicated **OpenWakeWord v0.5.1** (`melspectrogram.onnx`,
  `embedding_model.onnx`, `hey_jarvis_v0.1.onnx`, ~3.6 MB total, Apache-2.0)
  via dynamic ONNX Runtime whenever the wake phrase is `"HEY JARVIS"` (or
  `"JARVIS"`), and automatically fall back to **Sherpa-ONNX KWS** (`int8`) for
  custom user-typed wake phrases (e.g., `"HEY IVY"`). Cache synthesized wake
  greetings and `"I am here with you, {user}."` PCM in RAM keyed by
  `(voice_id, text)`.
- **Why:** OpenWakeWord's `hey_jarvis` model is trained on 200k+ accented and
  noisy samples, giving effortless first-try detection at < 1% CPU, while RAM
  caching eliminates Piper's ~420 ms model-reload latency on wake and re-wake.

## D-08: Tiny Offline Whisper `base.en` (`int8`) — On-Demand Low-RAM Lifecycle
- **Decision:** Keep only OpenWakeWord (`~15 MB`) in RAM while `Sleeping`.
  Load tiny offline **Whisper `base.en` (`int8`, ~85 MB)** with `num_threads=1`
  (zero ONNX spin-wait threads) on demand when Jarvis wakes, and unload it
  immediately with `malloc_trim(0)` on `Sleeping`.
- **Why:** ~8× lighter than Parakeet 0.6B (~85 MB vs ~630 MB), trained on
  680k hours of accented English, unlimited & free (no API rate limits), and
  works identically with OpenCode, Groq API, and Local Mode.

## ADR-VP-09: Continuous 80 Hz High-Pass Filter & SNR-Gated Speech AGC
- **Decision:** Replace per-100ms chunk mean subtraction in `capture.rs` with a continuous 1st-order 80 Hz high-pass filter, and apply SNR-gated speech-adaptive gain (up to `12x` into `-12 dB` target) before Silero VAD. Raise `min_silence_duration` to `1.25 s` (configurable via `stt_silence_ms`) and `pre_roll` to `400 ms`.
- **Why:** Measured USB-MIC hardware on host runs at `-23.88 dB` OS gain with a `-0.02234` DC offset and nearby laptop fan noise. Continuous HPF removes DC offset and fan rumble without 100 ms boundary clicks; adaptive gain brings speech into Silero VAD's optimal operating range. (Default end-of-speech silence is now `850 ms` / `0.85 s` (`DEFAULT_STT_SILENCE_MS`), user-adjustable in Settings → Voice & Audio.)

## ADR-VP-10: Swappable STT Engine (`Offline Whisper` vs `Groq Whisper Large v3 Turbo`)
- **Decision:** Support an explicit user-selectable `stt_engine` (`offline` default, `groq_whisper` opt-in using the user's OS Keyring Groq API key). When `groq_whisper` is selected, load ONLY Silero VAD (`643 KB`) locally — zero Whisper ONNX RAM — and stream VAD-clipped 16 kHz WAV buffers in memory (zero disk writes) to Groq's `whisper-large-v3-turbo` with domain `prompt` biasing. Never silently fall back between cloud and local STT.
- **Why:** Gives users the choice between 100% offline local Whisper (zero network) and near-100% multi-accent accuracy at ~250 ms with **0 MB local STT RAM**.

## ADR-VP-11: Native WASAPI Capture & Playback on Windows 10/11 (`win_audio.rs`)
- **Decision:** Implement Windows microphone capture and TTS playback natively via WASAPI (`windows` crate COM: `IMMDeviceEnumerator`, `IAudioClient`, `IAudioCaptureClient`, `IAudioRenderClient`) in `src-tauri/src/audio/win_audio.rs`, feeding the exact same bounded `Vec<f32>` 16 kHz channel as the Linux PipeWire/PulseAudio/ALSA subprocess backends.
- **Why:** A voice-first assistant cannot ship on Windows with `"audio backend pending"` stubs. WASAPI is built into every Windows 10/11 system—zero external executables (no NAudio/PowerShell sox hacks), ~40 ms shared-mode buffer latency, real input device enumeration by endpoint ID + friendly name, and immediately cancellable playback via a shared `AtomicBool` checked inside the render thread (never touching `IAudioClient` from another thread).
- **Format handling:** Open endpoints in shared mode with `GetMixFormat()` (float32 or int16 PCM / extensible), downmix interleaved channels to mono, and resample linearly with a stateful phase-carrying `LinearResampler` to 16 kHz (capture) or from voice rate to mix rate (playback). Avoids `AUDCLNT_E_UNSUPPORTED_FORMAT` driver rejections.

## ADR-VP-12: Optional Desktop / Recording Audio Gate (`listen_to_desktop_audio`)
- **Decision:** Add a user-controlled boolean setting `listen_to_desktop_audio` (default `false`, live-toggleable in **Settings → Voice & Audio**) backed by a lightweight cross-OS playback monitor (`src-tauri/src/audio/desktop_audio.rs`):
  - **Linux:** Inspects `pactl list short sinks` (`RUNNING` fast-path) and `pactl list sink-inputs` while awake, ignoring Jarvis's own TTS (`paplay`/`ffplay`/`pw-cat`/`jarvis`) and system dummy streams (`sd_dummy`/`speech-dispatcher`).
  - **Windows 10/11:** Reads native WASAPI `IAudioMeterInformation::GetPeakValue()` on the default render endpoint (`< 0.1 ms`, zero subprocesses) while `AUDIO_GATE_LISTENING`.
  - When `listen_to_desktop_audio == false` and external desktop media/recordings are playing, mic chunks are paused before Gemini Live and awake STT (0 CPU while sleeping or when toggled ON).
- **Why:** Prevents laptop speakers playing recordings, videos, or calls from acoustically triggering Jarvis via an open desk mic, while letting the user opt in whenever they want Jarvis to listen to a recording and answer it.

## ADR-VP-13: Modular On-Demand Asset Packs (~12–22 MB Default Wake Pack Instead of ~360 MB)
- **Decision:** Split local voice/speech assets into four independent on-demand packs (`AssetPackKind`: `wake_lite`, `offline_voice`, `offline_stt`, `custom_wake`):
  - **Cloud / Gemini Live start:** `0 MB` downloaded (Home no longer nags for Piper TTS when Gemini Live or Gemini Neural TTS is active).
  - **`wake_lite` (default quick install — ~12 MB Linux / ~22 MB Windows):** Downloads ONLY OpenWakeWord `v0.5.1` (`3.5 MB`), ONNX Runtime `1.23.2` (`7.9 MB` Linux `.tgz` trimmed to `libonnxruntime.so*`; `18 MB` Windows shared runtime), and `silero_vad.onnx` (`0.6 MB`). Marks `kws_ready = true` without requiring the 114 MB Sherpa KWS bundle.
  - **`offline_voice` (optional, ~82 MB):** Piper `en_US-ryan-medium` + Piper runtime (only needed for 100% offline TTS).
  - **`offline_stt` (optional, ~40 MB `int8` on disk):** Whisper `tiny.en` `int8` + Sherpa runtime (only needed for 100% offline STT).
  - **`custom_wake` (optional, ~15–45 MB):** Sherpa-ONNX Zipformer KWS (only needed for custom wake phrases beyond `"Hey Jarvis"`).
  - Auto-purge abandoned `*.part` temp files before downloading so failed/interrupted runs never waste disk space.
- **Why:** Cuts first-run download size by >94% (~360 MB → ~12–22 MB) while keeping 100% offline mode one click away in Settings → Voice & Audio.

## ADR-VP-14: Dynamic System-Default Input, Wake Word On by Default & Silence Energy Gate
- **Decision:**
  1. Default `input_device = ""` to follow the OS default input device dynamically (`parec` without `--device` on Linux PipeWire/PulseAudio, WASAPI `eCapture/eConsole` on Windows), surface the active OS device name in `AppSnapshot.default_input_device`, and auto-fallback if a previously pinned hardware ID is unplugged.
  2. Default `wake_word_enabled = true` (auto-starting immediately once the ~12 MB wake pack is present, while staying cleanly toggleable Off anytime).
  3. Gate OpenWakeWord ONNX inference with a sensitive silence energy floor (`rms < 0.0018` for `1.6 s`) so quiet-room standby CPU drops from ~3.3% to `< 0.5%` with zero wake-latency penalty.
- **Why:** Users expect Jarvis to immediately follow the mic/headset selected in OS Sound Settings, wake up out of the box without hunting for a hidden toggle, and stay near 0% CPU while silent.

## ADR-VP-12: Cross-Platform Piper & Sherpa Runtime Auto-Download & Windows `tar.exe`
- **Decision:** Extend `downloader.rs` to install Piper Windows x64 (`piper_windows_amd64.zip` -> `voices/piper/piper.exe`) and Sherpa-ONNX Windows x64 shared runtime (`sherpa-onnx-v1.12.23-win-x64-shared-no-tts.tar.bz2`, `lib/sherpa-onnx-c-api.dll` + `lib/onnxruntime.dll`) alongside the existing Linux packages. On Windows invoke `%SystemRoot%\System32\tar.exe` (bsdtar) with `-xf` for `.zip` and `-xjf` for `.tar.bz2` (fallback to PowerShell `Expand-Archive` for `.zip`), always with `CREATE_NO_WINDOW`.
- **Why:** Windows 10/11 `tar.exe` is libarchive/bsdtar which handles both `.zip` and `.tar.bz2`, whereas a developer's Git-for-Windows GNU `tar` earlier in PATH cannot read `.zip`. Using the absolute `System32\tar.exe` path guarantees consistent extraction. Preloading `onnxruntime.dll` by full path and adding its directory via `AddDllDirectory` resolves sibling DLL imports without mutating global `PATH`.

## ADR-VP-15: Linux Real Speaker-Monitor Peak/RMS Metering (`desktop_audio.rs`)
- **Decision:** Upgrade Linux `detect_other_desktop_audio_playing()` in `src-tauri/src/audio/desktop_audio.rs` to match Windows WASAPI `IAudioMeterInformation::GetPeakValue()` parity:
  1. Fast-path (`< 2 ms`): inspect `pactl list short sinks` (`RUNNING`) and `pactl list sink-inputs` to find active uncorked, unmuted external streams (ignoring Jarvis TTS and `sd_dummy`). If none exist, return `false` immediately with zero audio capture.
  2. Real audio verification: when an external uncorked sink-input exists, sample ~80 ms of raw 8 kHz mono PCM from the running sink's `.monitor` source via `parec` (bounded by a 350 ms wall-clock deadline and sanitized via `os_util::command`) and return `true` **only** when actual speaker output exceeds audible threshold (`peak >= 0.015` or `rms >= 0.005`).
- **Why:** Apps such as `opencode` (`miniaudio:0`), idle Electron/Chromium tabs, and VoIP clients hold an uncorked (`Corked: no`) PipeWire/PulseAudio playback stream open even while outputting pure silence (`0.0` RMS). Checking real speaker energy eliminates permanent false mic muting while still reliably pausing Jarvis during actual videos or recordings.

## ADR-VP-16: Pure-Rust Cross-OS Archive Extraction & Proper Windows DLL Search Paths
- **Decision:**
  1. Replace external `tar.exe` / `bzip2` / `PowerShell Expand-Archive` subprocesses in `downloader.rs` with pure in-process Rust extraction (`bzip2`, `flate2`, `tar`, `zip`) running on `tokio::task::spawn_blocking`, with strict path-traversal rejection, Windows symlink skipping (avoiding non-admin `ERROR_PRIVILEGE_NOT_HELD`), and a brief retry on `fs::rename` to survive transient Windows Defender file scans.
  2. In `os_util::add_dll_search_dir`, enable `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)` once before `AddDllDirectory(dir)` (and keep `AddDllDirectory` cookies alive) so Windows `LoadLibraryW` (`ort` / `libloading`) resolves sibling DLLs (`onnxruntime.dll`, `cargs.dll`, `sherpa-onnx-c-api.dll`) reliably.
- **Why:** Windows's built-in `System32\tar.exe` lacks `libbz2` and fails on every `.tar.bz2` pack with `Can't initialize filter; unable to run command "bzip2 -d"`, breaking `WakeLite`, `OfflineStt`, and `CustomWake` on 100% of Windows machines. Furthermore, Win32 `AddDllDirectory` is ignored by standard `LoadLibraryW` unless `SetDefaultDllDirectories` has been enabled.
