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

## D-08: Re-Wake Acknowledgment & Voice Full Shutdown (`"{assistant_name}, turn off"`)
- **Decision:**
  1. Keep wake-word detection active during `Listening` (paused only while
     `Speaking` plus a 600 ms echo cooldown) so saying the wake phrase again
     when already listening replies `"I am here with you, {user}."`.
  2. Replace the `"STOP"` voice spotter with a continuous Sherpa-ONNX KWS
     spotter for `"{assistant_name} TURN OFF"` (e.g., `"JARVIS TURN OFF"` or
     `"IVY TURN OFF"`), which triggers full `shutdown_app()` so Jarvis closes
     completely and does not stay running in the background.
- **Why:** Matches natural conversation when the user didn't notice Jarvis was
  already listening, and gives a clear hands-free way to shut Jarvis down
  completely without leaving background processes running.
