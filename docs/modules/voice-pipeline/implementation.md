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

1. **Mic Capture (`capture.rs`):**
   - Opens default input device via `cpal` (PipeWire/ALSA on Pop!_OS, WASAPI
     on Windows).
   - Converts/resamples input to **16 kHz mono `f32` PCM** chunks (~1600
     samples / 100 ms per chunk) and sends over a bounded channel.
   - Stops cleanly via an `AtomicBool` stop flag when Wake-Word is turned OFF
     or the app quits.
2. **CPU Wake-Word Loop (`wake_word.rs`):**
   - Loads `models/kws/{encoder,decoder,joiner,tokens.txt}` into RAM.
   - Scores each 100 ms chunk against the configured `wake_phrase`.
   - Non-matching chunks are dropped immediately (zero disk writes).
   - On match, emits `WakeDetected` to `core-fsm`.
3. **Offline TTS & Interruptible Playback (`tts.rs`):**
   - Discovers Piper voices under `voices/<voice-id>/` (requires one `.onnx`
     and one `.onnx.json` file).
   - Synthesizes `"Hey, Sir, how are you doing?"` (using `user_display_name`)
     and plays via `rodio::Sink`.
   - `stop_speaking()` calls `sink.stop()` immediately (< 50 ms halt).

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

## 4. Edge Cases & Linux Prerequisites
- **Missing model files:** Return an actionable error (*"Wake-word model not
  downloaded yet — click Download Default Assets in Settings"*) instead of
  panicking or claiming wake-word is active.
- **No microphone / unplugged mic:** Transition to `Error` with a clear
  message and auto-disable wake-word cleanly.
- **Linux dev dependency:** Requires `libasound2-dev` on Pop!_OS / Ubuntu.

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
