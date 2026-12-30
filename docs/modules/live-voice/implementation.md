# Module: `live-voice` — Implementation Spec

**Code Paths:**
- `src-tauri/src/live_voice.rs` — Real-time bidirectional Gemini Live (`models/gemini-live-1`, `v1beta` `BidiGenerateContent`) WebSocket client, 16 kHz mic streaming, optional 1 FPS live screen vision, live transcript + workspace persistence, and async non-blocking tool execution bridge
- `src-tauri/src/audio/streaming_out.rs` — Cross-OS 24 kHz 16-bit LE mono PCM low-latency streaming audio output with instant `< 10 ms` barge-in flush (`paplay`/`pw-play`/`aplay` on Linux, native WASAPI on Windows, CoreAudio/afplay on macOS)
- `src-tauri/src/audio/mod.rs` — Unified mic tee routing raw 16 kHz PCM directly to `LiveVoiceManager` while awake in Live Mode (bypassing Whisper STT completely while keeping ultra-light local CPU wake-word while sleeping)
- `src/main/components/HomeHud.tsx` & `src/main/components/SettingsView.tsx` — Live Mode indicator badge, opt-in 1-click Live Screen Vision (`Screen Eyes: Off / Live 1 FPS`) toggle, and Live Voice preset picker (`Fola`, `Puck`, `Charon`, `Kore`, `Fenrir`, `Aoede`, etc.)

**Traces To:** `US-01`, `US-02`, `US-03`, `US-06`, `US-08`, `US-09`, `US-11` (`FR-01`–`FR-06`, `FR-08`, `FR-09`, `FR-13`, `FR-16`, `FR-21`, `FR-23`, `FR-25`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/live-voice/decisions.md)

---

## 1. Architecture & Lifecycle

```text
Sleeping (Standby):
  Local CPU OpenWakeWord ("Hey Jarvis") ONLY -> 0 network, 0 Live WS, 0 screen capture, minimal RAM

Wake ("Hey Jarvis" or Talk button) + Active Provider == Gemini + live_voice_enabled == true:
  1. Read Gemini API key from OS Secure Keyring (never logged, never stored in config.json)
  2. Open WSS to v1beta BidiGenerateContent (`models/gemini-live-1`)
  3. Send BidiGenerateContentSetup:
       - responseModalities: ["AUDIO"]
       - speechConfig.voiceConfig.prebuiltVoiceConfig.voiceName = config.live_voice_name (default "Fola")
       - thinkingConfig.thinkingLevel = "LOW" (UPPERCASE per v1beta BidiGenerateContent spec)
       - inputAudioTranscription: {}, outputAudioTranscription: {}
       - systemInstruction: Workspace plan.md + recent history + custom instructions + live DesktopContext
       - tools: [{ googleSearch: {} }, { functionDeclarations: [...NON_BLOCKING tools...] }]
  4. Wait for setupComplete
  5. Stream live 16 kHz mono s16le PCM from MicCaptureStream -> realtimeInput.audio (skipping Whisper STT!)
  6. Optional Live Screen Vision (strictly opt-in via UI toggle):
       - When live_screen_vision == true: stream compact <= 48 KiB JPEG frames (~1 FPS) -> realtimeInput.video
       - When live_screen_vision == false: 0 background screenshots; capture_screen tool still pushes an on-demand JPEG frame
  7. Receive server messages continuously:
       - serverContent.modelTurn.parts[].inlineData (24 kHz PCM) -> discard empty / <= 4-byte zero leading chunks -> StreamingPcmOutput
       - serverContent.interrupted == true -> flush StreamingPcmOutput immediately (< 10 ms)
       - serverContent.inputTranscription -> emit stt:transcript + check local shortcuts (Sleep / Turn Off / Show HUD / Hide HUD)
       - serverContent.outputTranscription -> emit live assistant subtitle + save completed turn to Workspace history.json
       - toolCall.functionCalls[] -> dispatch async non-blocking execution through agent::execute_live_tool_call + JobManager -> send toolResponse.functionResponses[] with matching id + name
       - goAway / socket close -> report truthfully via FSM Fault (never silently switch providers, FR-25)

Sleep / Stop / Turn Off:
  Close WebSocket immediately + stop 1 FPS screen loop + kill StreamingPcmOutput -> return to low-RAM local wake-word standby
```

---

## 2. Configuration Schema (`config.json` — Zero Secrets)

| Field | Type | Default | Description |
| --- | --- | --- | --- |
| `live_voice_enabled` | `bool` | `true` | Uses real-time `gemini-live-1` audio/vision streaming automatically whenever the active provider is Google Gemini |
| `live_voice_name` | `String` | `"Fola"` | Preset Gemini Live voice (`Fola`, `Puck`, `Charon`, `Kore`, `Fenrir`, `Aoede`, `Leda`, `Orus`, `Zephyr`) |
| `live_screen_vision` | `bool` | `false` | Opt-in 1 FPS desktop vision stream while Live Voice is awake (visible live badge on Home HUD) |

---

## 3. Security & Privacy Invariants
- **Zero audio/video while sleeping:** WebSocket disconnects and screen-capture loop terminates the moment Jarvis enters `Sleeping` or `Stop` (`FR-02`, `FR-16`).
- **Key isolation:** The Gemini API key is read strictly from OS Secure Keyring inside Rust and never appears in logs, tracing spans, error messages, `config.json`, or frontend state (`FR-23`).
- **No silent provider switching:** Connection, auth, or quota failures emit a truthful `Error` state and never silently reroute to Groq, OpenCode, or Local (`FR-25`).
- **Trust boundary:** Every `toolCall` emitted by `gemini-live-1` passes through the exact same `AgentAccessMode` (`review` / `full`) gate, anti-tab-spam guard, and secret-path blocker as REST autonomous runs.

---

## 4. Verification Plan
- `build_live_setup_payload_pins_gemini_live_1_uppercase_thinking_and_non_blocking_tools`
- `filter_leading_zero_pcm_discards_tiny_zero_chunks_and_keeps_real_audio`
- `parse_live_server_message_extracts_audio_transcripts_interrupted_and_tool_calls`
- `f32_to_pcm16_le_clamps_and_encodes_accurately`
