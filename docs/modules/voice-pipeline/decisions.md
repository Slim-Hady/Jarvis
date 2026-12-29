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
- **Decision:** Keep the `cpal` microphone stream completely closed when
  `wake_word_enabled == false` and Push-to-Talk is idle.
