# Module: `live-voice` — Architectural Decisions

## ADR-LV-01: Native Rust `BidiGenerateContent` WebSocket (`v1beta`, `models/gemini-live-1`)
- **Decision:** Connect directly from the Rust backend to `wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent` using `tokio-tungstenite` (`rustls-tls-webpki-roots`), keeping the existing REST + Piper TTS pipeline intact for Groq, OpenCode, Local Ollama, and users who disable Live Mode.
- **Why:** Eliminates the 3-hop sequential voice pipeline (Whisper STT -> REST LLM -> Piper TTS, which took 3–8 seconds and mangled multilingual/accented speech) in favor of native ~350 ms speech-to-speech understanding across 70+ languages (English, German, Arabic) with built-in Google Search, native screen vision, and async tool calling—all available on both Free and Paid Gemini tiers while keeping API keys strictly inside Rust + OS Keyring (`FR-23`).

## ADR-LV-02: Hybrid Local CPU Wake-Word + On-Wake Live Session
- **Decision:** Keep the tiny local CPU OpenWakeWord engine (`Hey Jarvis`) running while `Sleeping` and open the `gemini-live-1` WebSocket **only** after wake, closing it immediately on `Sleep` / `Stop` / `Quit`.
- **Why:** Guarantees zero microphone audio leaves the device and zero API quota or tokens are spent while Jarvis is on standby (`FR-02`, `FR-16`), matching Siri/Skydive standby efficiency.

## ADR-LV-03: Uppercase `thinkingLevel: "MEDIUM"` + `NON_BLOCKING` Async Function Declarations + Auto Post-Action Verification
- **Decision:** Configure `generationConfig.thinkingConfig.thinkingLevel = "MEDIUM"` (UPPERCASE, required on `BidiGenerateContent`) and declare all custom tools with `"behavior": "NON_BLOCKING"`, injecting a fresh gridded post-action verification screenshot (with red crosshair on clicks) via `realtimeInput.video` before returning `toolResponse` (`{ id, name, response }` — omitting `scheduling`, which `gemini-live-1` rejects with WS `1007`).
- **Why:** Prevents rushed unverified actions (like landing on a stranger's profile and declaring success) by giving `gemini-live-1` genuine thinking budget and visual proof of what every click/open actually produced before speaking.

## ADR-LV-04: Opt-In Live 1 FPS Screen Vision + On-Demand `capture_screen` Frame Injection
- **Decision:** Keep continuous 1 FPS screen streaming (`live_screen_vision`) **off by default** with an explicit 1-click Home HUD toggle and visible active indicator; when off, calling the `capture_screen` tool injects a single fresh JPEG frame (`realtimeInput.video`) right before returning the tool result.
- **Why:** Protects user privacy and saves CPU/tokens when continuous screen sharing is not needed, while still enabling instant `"explain my screen"` both on-demand and continuously when toggled on.

## ADR-LV-05: Persistent 24 kHz Streaming PCM Sink & Cross-Model Gemini Neural TTS (`Fola` on All Providers)
- **Decision:** Stream 24 kHz 16-bit LE mono PCM into a persistent cross-OS sink (`paplay` / WASAPI / `ffplay`) for BOTH Gemini Live sessions AND a new selectable `tts_engine: "gemini_tts"` (`POST /v1beta/interactions` streaming `gemini-3.8-flash-lite-tts`), letting users choose `Fola` (and all Gemini preset voices across Arabic/English/German/70+ languages) or offline Piper (`Ryan`) regardless of whether their active brain is Gemini, Groq, OpenCode, or Local Ollama.
- **Why:** Users love `Fola`'s natural multilingual voice and want the exact same voice experience across every model provider while keeping offline Piper (`Ryan`) available with one click whenever offline.

## ADR-LV-06: Ordered Verification Frame Flush (`350 ms`) Before `toolResponse`
- **Decision:** In `live_voice.rs`, send any post-action verification `realtimeInput.video` JPEG frame and pause `350 ms` before sending the matching `toolResponse`.
- **Why:** On `BidiGenerateContent`, `realtimeInput.video` and `toolResponse` are concurrent streams without guaranteed ordering; flushing the frame first ensures `gemini-live-1` actually inspects the post-click screen before speaking.
