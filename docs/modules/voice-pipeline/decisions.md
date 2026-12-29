# Module: `voice-pipeline` — Design Decisions

## D-01: Sherpa-ONNX KWS Zipformer 3.3M for Wake-Word
- **Decision:** Use Sherpa-ONNX KWS instead of a fixed single-phrase detector.
- **Why:** Runs 100% offline on CPU (~15 MB, Apache-2.0) and lets users type
  custom wake phrases (`"Hey Jarvis"`, `"Hey Ivy"`) without retraining.

## D-02: Piper `en_US-ryan-medium` as Initial Offline Voice
- **Decision:** Ship folder-based Piper ONNX support with `en_US-ryan-medium`
  as the default downloadable voice.
- **Why:** Fast on CPU, natural male voice, MIT-licensed, and dropping any
  other Piper `.onnx` + `.onnx.json` pair into `voices/` works immediately.

## D-03: Zero Audio Persistence During Wake-Word Waiting
- **Decision:** Discard every 0.1s PCM chunk immediately after KWS scoring;
  never write wake-word audio to disk.
