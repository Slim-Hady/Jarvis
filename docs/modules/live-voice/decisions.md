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

## ADR-LV-06: Ordered Verification Frame Flush (`120 ms`) Before `toolResponse`
- **Decision:** In `live_voice.rs`, send any post-action verification `realtimeInput.video` JPEG frame and pause `120 ms` (reduced from `350 ms` once pure-Rust encoding removed pipeline jitter) before sending the matching `toolResponse`.
- **Why:** On `BidiGenerateContent`, `realtimeInput.video` and `toolResponse` are concurrent streams without guaranteed ordering; flushing the frame first ensures `gemini-live-1` actually inspects the post-click screen before speaking without adding sluggish delay.

## ADR-LV-07: Strict Per-Turn Language Mirroring & Ultra-Low-Latency `thinkingLevel: "LOW"`
- **Decision:**
  1. Enforce a non-negotiable **strict per-turn language-mirroring rule** in `build_live_system_instruction` and `providers/mod.rs`: always reply in the exact language spoken in the user's **latest** utterance (English → English, Arabic → Arabic, German → German), explicitly forbidding carryover from older workspace history turns.
  2. Switch `gemini-live-1` `thinkingLevel` from `"MEDIUM"` to `"LOW"` (preserving `NON_BLOCKING` async function declarations and post-click visual verification while slashing voice turn latency to near-instant Nova-class speed).
- **Why:** Earlier Arabic turns in `workspaces/general/history.json` caused `gemini-live-1` to stay locked in Arabic even when the user switched back to English, and `"MEDIUM"` thinking added 1–2 seconds of avoidable silence on routine turns.

## ADR-LV-08: Low-Power Adaptive Screen Eyes (Off by Default on Launch, 3s Frame-Diff Gating)
- **Decision:** Never auto-start continuous screen capture on app launch (`live_screen_vision` always initializes `false` per session until explicitly toggled on in Home HUD), throttle ambient Screen Eyes to `3.0 s` (`960 px` JPEG quality `60`, no coordinate-grid overhead), and drop unchanged frames when 16×16 luma diff is `< 1.5%`.
- **Why:** Continuous 1.2 s `cosmic-screenshot` + `python3` Pillow spawning drove `xdg-desktop-portal-cosmic` + `cosmic-comp` + Python to ~150% burst CPU and 83°C fan noise while burning ~15k video tokens/min on static screens. On-demand `capture_screen` still captures high-res gridded frames whenever Jarvis needs to see or click.

## ADR-LV-09: Seamless Auto-Reconnect, User-Selectable `thinking_level` & Guaranteed Browser Navigation
- **Decision:**
  1. Automatically reconnect Gemini Live up to 3 times on `GoAway` or unexpected socket drops (preserving active workspace context without flashing a red error orb), and sleep cleanly on idle `1000`/`1001` closes instead of entering `Error`.
  2. Expose `config.thinking_level` (`"minimal"` | `"low"` | `"medium"` | `"high"`, default `"low"`) in Settings → Models and map it to UPPERCASE `thinkingLevel` on `gemini-live-1` and `reasoning_effort` on REST reasoning models.
  3. In `agent.rs` `BrowserNavigate`, measure screen pixel diff around `Ctrl+L` + typing; if `< 1.2%` changed (e.g., Jarvis window had focus instead of Firefox), automatically fall back to `open_browser_tab` so the target profile/page always opens truthfully.
- **Why:** Eliminates random red-orb session crashes, prevents false `"Navigated active tab"` reports when Jarvis is focused, and lets users tune speed vs deep reasoning directly.

## ADR-LV-10: True Hardware-Drain Acoustic Echo Gating & Single-Voice Exclusivity
- **Decision:**
  1. **Hardware-Drain Playback Gate (`streaming_out.rs`):** Track real sink
     liveness (`active_flag`, held `true` until `paplay`/`pw-play`/`aplay`/WASAPI
     `finish()` actually drains the speaker buffer) plus `finished_at_ms` stamped
     when hardware playback exits. Suppress outbound Live mic PCM while
     `active_flag` is `true` **and** for `750 ms` after playback finishes—both
     at capture ingress (`push_mic_chunk` / `standalone_mic`) and right before
     `ws_write.send(AudioPcm16)` so queued channel frames cannot leak.
  2. **Independent of `listen_to_desktop_audio`:** Turning ON `"Listen to screen /
     recording audio"` allows external apps/videos to be heard, while Jarvis's
     own speaker output (`StreamingPcmOutput` and `AudioService::PlaybackHandle`)
     ALWAYS suppresses mic capture so Jarvis never listens to or replies to itself.
  3. **Single-Voice Exclusivity:** While Gemini Live is active, built-in shortcuts
     (`ShowHud`, `HideHud`, `OpenMainWindow`) and awake idle reminders never open
     a competing second Piper/Gemini REST TTS stream; `Sleep` and `TurnOff`
     always bypass per-turn shortcut de-duplication so `"Jarvis, sleep"` works
     even right after `"Jarvis, hide"`.
  4. **Low-Gain Mic Wake Sensitivity:** Lower OpenWakeWord's silence gate RMS
     floor from `55.0` to `20.0` (int16 scale) so quiet USB mics (~40% OS gain)
     still wake reliably while silent rooms remain `< 0.5%` CPU.
- **Why:** Stops speaker-to-mic self-echo feedback loops completely (even when
  screen/recording audio listening is enabled), prevents overlapping dual voices,
  and keeps voice commands (`hide`, `sleep`) immediately responsive.

## ADR-LV-11: Multilingual Sleep/Hide/Appear Recognition & Live `sleep` Tool Enforcement
- **Decision:**
  1. Extend local voice shortcut matching (`shortcuts.rs`) with multilingual
     script/phonetic aliases for built-in commands (including Arabic `"جارفس"` /
     `"جارفيس"`, `"سليب"` / `"نام"` / `"استريح"`, `"اخفي"` / `"اختفي"`,
     `"اظهر"` / `"اطلع"`, `"اقفل"` / `"اطفي"`, and German `"schlaf"` /
     `"versteck"` / `"zeig"`), requiring the assistant name alongside the action
     word so normal conversation never false-triggers.
  2. Wire `AssistantToolCall::Sleep` inside `execute_live_tool_call` /
     `live_voice.rs` (`sleep_after_turn`) so whenever Gemini Live invokes the
     `sleep` tool in any language, Jarvis lets the brief farewell finish draining
     and then genuinely shuts down the Live WebSocket and transitions FSM to
     `Sleeping` (previously `dismiss_to_sleep` was ignored in Live mode!).
  3. Explicitly instruct Gemini Live in `build_live_system_instruction` to call
     `sleep`, `hide_hud`, or `show_hud` immediately whenever asked in any
     language rather than merely saying `"Going to sleep"` / `"أنا في وضع الاستعداد"`.
- **Why:** Fixes the bug where saying `"ماشي يا Jarvis سليب"` caused Gemini Live
  to answer `"أنا في وضع الاستعداد"` while staying permanently awake on the WebSocket.
