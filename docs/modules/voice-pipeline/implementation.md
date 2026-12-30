# Module: `voice-pipeline` — Implementation Spec

**Code Path:** `src-tauri/src/audio/{mod.rs, capture.rs, wake_word.rs, tts.rs}`  
**Traces To:** `US-01`, `US-02`, `US-03`, `US-22` (`FR-01`, `FR-03`, `FR-17`, `FR-26`, `FR-31`, `FR-38`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/voice-pipeline/decisions.md)

---

## 1. Traits & Swappable Interfaces

```rust
pub trait WakeWordEngine: Send {
    fn set_phrase(&mut self, phrase: &str) -> Result<(), String>;
    /// Feeds 16 kHz mono f32 PCM samples; returns true when wake phrase fires.
    fn accept_samples(&mut self, samples: &[f32]) -> Result<bool, String>;
}

pub trait TtsEngine: Send + Sync {
    /// Synthesizes text into PCM samples + sample rate.
    fn synthesize(&self, text: &str) -> Result<(Vec<f32>, u32), String>;
}
```

---

## 2. Audio Pipeline Flow (`US-01`)

1. **Mic Capture (`capture.rs` + `win_audio.rs`):**
   - Linux: spawns `pw-record` / `parec` / `arecord` at 16 kHz mono (`f32` or `i16`) and reads stdout; devices enumerated via `pactl list sources` (`.monitor` loopbacks excluded).
   - Windows (`#[cfg(target_os = "windows")]`): native WASAPI shared-mode capture via `IMMDeviceEnumerator` / `IAudioClient` / `IAudioCaptureClient` on default endpoint or selected endpoint ID (`win_audio.rs`), devices enumerated by endpoint ID + `PKEY_Device_FriendlyName`. Mix format (`f32` or `i16`) is downmixed and resampled with stateful `LinearResampler` to 16 kHz.
   - Converts/resamples input to **16 kHz mono `f32` PCM** chunks (1600 samples / 100 ms) after the continuous 80 Hz HPF and sends over a bounded channel (`capacity = 16`, drops oldest on backpressure).
   - Stops cleanly via an `AtomicBool` stop flag when Wake-Word is turned OFF, mic disconnects, or the app quits.
2. **CPU Wake-Word Loop (`wake_word.rs`, `openwakeword.rs`):**
   - Uses OpenWakeWord `hey_jarvis` (`ort` `load-dynamic` against `libonnxruntime`) when phrase is `"HEY JARVIS"` and OWW models exist; otherwise Sherpa-ONNX KWS (`libloading` `libsherpa-onnx-c-api` / `sherpa-onnx-c-api.dll`) for any custom phrase.
   - Scores each 100 ms chunk in RAM (zero audio written to disk) and emits `FsmEvent::Wake` on match.
3. **Offline TTS & Interruptible Playback (`tts.rs` + `win_audio.rs`):**
   - Discovers Piper voices under `voices/<voice-id>/` (requires one `.onnx` and one `.onnx.json` file).
   - Synthesizes via `piper` / `piper.exe` subprocess (`voices/piper/piper[.exe]` or PATH), passing `--espeak_data` when `espeak-ng-data` sits beside the binary and setting `LD_LIBRARY_PATH` on Linux. `find_piper_binary` checks `voices/piper/piper.exe` on Windows.
   - Plays `s16le` PCM on Linux via `paplay` / `pw-play` / `aplay` child stdin, or on Windows via a native WASAPI render stream (`win_audio.rs`) resampled to the output mix format. Slices playback into 40 ms chunks; `stop_speaking()` cancels the generation ticket and kills the player child (or sets the WASAPI cancel flag) for `< 50 ms` halt.
   - Caches common greetings/replies in RAM and streams multi-sentence replies sentence-by-sentence while later sentences synthesize in parallel.

### Windows & AppImage Runtime Locations
- Sherpa runtime archive extraction target: `models/kws/runtime/`.
  - Linux: `runtime/sherpa-onnx-v1.12.23-linux-x64-shared/lib/libsherpa-onnx-c-api.so` + sibling `libonnxruntime.so` (`RPATH $ORIGIN`).
  - Windows: `runtime/sherpa-onnx-v1.12.23-win-x64-shared-no-tts/lib/sherpa-onnx-c-api.dll` + sibling `onnxruntime.dll` (preloaded by full path; DLL directory registered via `AddDllDirectory`).
- Dynamic loading (`libloading` + `ort` `load-dynamic`) keeps ONNX/Sherpa libraries **out of build-time linkage**, so AppImage never bundles a conflicting `libonnxruntime.so`.

---

## 3. Documented Offline Assets (`FR-26`)

| Asset | Source | License | Size | Local Folder |
| --- | --- | --- | --- | --- |
| Sherpa-ONNX KWS Zipformer 3.3M | `k2-fsa/sherpa-onnx` releases | Apache-2.0 | ~15 MB | `models/kws/` |
| OpenWakeWord `hey_jarvis_v0.1` | `dscripka/openWakeWord` v0.5.1 | Apache-2.0 | ~3.6 MB | `models/oww/` |
| Silero VAD + Whisper `base.en` (`int8`) STT | `k2-fsa/sherpa-onnx` `asr-models` | MIT | ~85 MB (int8) | `models/stt/` |
| Piper `en_US-ryan-medium` | `huggingface.co/rhasspy/piper-voices` (`en/en_US/ryan/medium`) | MIT | ~63 MB | `voices/en_US-ryan-medium/` |

Settings exposes **Download Default Assets** (with progress events) and
**Remove** / **Open Folder** actions.

---

## 4. Edge Cases & Platform Prerequisites
- **Missing model files:** Return an actionable error (*"Wake-word model not
  downloaded yet — click Download Default Assets in Settings"*) instead of
  panicking or claiming wake-word is active.
- **No microphone / unplugged mic:** Return a truthful error, auto-disable
  `wake_word_enabled` in `config.json`, and emit `config:updated` + `Fault`.
- **Linux runtime helpers:** `pw-record`/`pw-play` (`pipewire-bin`) or
  `parec`/`paplay`/`pactl` (`pulseaudio-utils`), `tar` (`tar`), and
  `secret-tool` (`libsecret-tools` for API keys). `.deb` declares
  `libsecret-tools` and `pulseaudio-utils` in `Depends` and `pipewire-bin` in
  `Recommends`. Build-time deps on Ubuntu 22.04+: `libwebkit2gtk-4.1-dev
  libayatana-appindicator3-dev librsvg2-dev patchelf` (audio capture spawns
  runtime tools, so no `libasound2-dev` build dependency is needed).
- **Windows prerequisites:** Windows 10 22H2 / 11 x64 with WebView2 Runtime
  (preinstalled on Win11 and current Win10; NSIS bootstraps if missing).
  No external audio tools are needed thanks to WASAPI.

---

## 5. Verification & Tests
- `voice_discovery_finds_piper_onnx_pairs`
- `voice_discovery_ignores_incomplete_folders`
- `wake_word_returns_actionable_error_when_model_missing`
- Manual Pop!_OS test: turn Wake-Word ON → say `"Hey, Jarvis"` → verify
  the Home HUD (and optional Floating Orb if enabled) responds within 500 ms
  and Ryan voice speaks *"Hey, Sir, how are you doing?"* → say `"Hey, Jarvis"`
  again while listening and verify it replies *"I am here with you, Sir."* →
  say `"Jarvis, turn off"` and verify Jarvis exits completely with zero
  background process.
