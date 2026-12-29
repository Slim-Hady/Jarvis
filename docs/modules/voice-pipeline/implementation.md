# Module: `voice-pipeline` — Implementation Spec

**Code Path:** `src-tauri/src/audio/{mod.rs, capture.rs, wake_word.rs, tts.rs}`  
**Traces To:** `US-01`, `US-02`, `US-03`, `US-22` (`FR-01`, `FR-03`, `FR-17`, `FR-26`, `FR-31`, `FR-38`)

## Responsibilities
1. **Microphone Capture (`capture.rs`):**
   - Uses `cpal` on a dedicated thread to capture 16 kHz mono `f32` PCM
     chunks (PipeWire/ALSA on Pop!_OS, WASAPI on Windows).
   - Strictly opt-in: microphone stream is closed completely when wake-word is
     OFF and push-to-talk is idle.
2. **Offline CPU Wake-Word Detection (`wake_word.rs`):**
   - Defines `WakeWordEngine` trait with a **Sherpa-ONNX KWS Zipformer 3.3M**
     implementation loading from `models/kws/`.
   - Accepts any user-configured wake phrase (`"HEY JARVIS"`, `"HEY IVY"`).
   - Emits `WakeDetected` to `core-fsm` (`≤ 500 ms` target per `P-1`).
3. **Offline CPU Speech Synthesis (`tts.rs`):**
   - Defines `TtsEngine` trait with a **Piper ONNX** implementation discovering
     voices dynamically from `voices/<voice-id>/`.
   - Default initial voice: **`en_US-ryan-medium`** (`en_US-ryan-medium.onnx`
     + `.onnx.json`).
   - Speaks the personalized wake greeting (`"Hey, Sir, how are you doing?"` /
     `"Hey, Hady, how are you doing?"`) via interruptible `rodio` playback so
     **Stop** halts audio immediately.

## Documented Offline Assets (`FR-26`)
| Asset | Source | License | Size | Location |
| --- | --- | --- | --- | --- |
| Sherpa-ONNX KWS Zipformer 3.3M | k2-fsa / Sherpa-ONNX | Apache-2.0 | ~15 MB | `models/kws/` |
| Piper `en_US-ryan-medium` | HuggingFace `rhasspy/piper-voices` | MIT | ~63 MB | `voices/en_US-ryan-medium/` |

## Linux System Dependency
Requires `libasound2-dev` on Ubuntu / Pop!_OS for `cpal` and `rodio`.

## Test Plan
- Unit tests for voice folder discovery and missing-model actionable errors.
- Manual test on Pop!_OS: enable Wake-Word → say `"Hey, Jarvis"` → verify
  companion pops up and Ryan voice speaks `"Hey, Sir, how are you doing?"` →
  click Stop mid-sentence and verify immediate audio halt.
