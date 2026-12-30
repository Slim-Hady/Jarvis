# Privacy, Security & Data Flow

Jarvis is a local desktop agent with opt-in voice activation and explicit provider choice. This page describes exactly what leaves your machine and what stays on it.

## Microphone & audio

- **Off until you turn it on.** `wake_word_enabled` defaults to `false`. No microphone stream is opened until you enable wake-word listening (or click a mic control).
- **Closed when disabled.** Turning wake-word off, triggering **Turn Off / Quit**, or hitting a capture error stops and joins the capture thread and closes the stream (`mic_active` becomes `false`). Jarvis never reports the mic as active when it is not.
- **Echo gate while speaking.** While Jarvis speaks via TTS (`Speaking`) the wake/shortcut scoring gate pauses and drains buffered chunks so speakers do not trigger Jarvis on itself.
- **No audio recordings on disk.** Raw microphone slices are processed in RAM (80 Hz high-pass filter, bounded 16-slot channel) and discarded. Local Whisper STT encodes VAD-clipped WAV **in memory** and never writes audio files to disk.

## Network connections Jarvis makes

The desktop WebView runs under a strict Content Security Policy (`connect-src 'self' ipc: http://ipc.localhost ...`): the UI cannot fetch arbitrary internet URLs, load remote fonts, or send analytics. Outbound network calls are made by the Rust backend for specific, explainable reasons:

| Activity | When it happens | What is sent | Destination |
| --- | --- | --- | --- |
| Wake-word detection | Mic enabled & Sleeping | **Nothing (local CPU)** — OpenWakeWord / Sherpa KWS run in-process | None |
| Offline speech-to-text (default `offline` STT) | Awake after wake | **Nothing (local CPU)** — Whisper `base.en` `int8` runs locally | None |
| Cloud STT (`groq_whisper` STT option) | Only if you explicitly select **Groq Whisper** STT and save a Groq key | VAD-clipped 16 kHz WAV clip + domain prompt hints | `api.groq.com` (Groq Whisper Large v3 Turbo). **Never silently falls back** from local STT to cloud STT |
| Real-Time Gemini Live Voice & Screen Eyes (`live_voice_enabled`) | Only while awake AND active provider is Google Gemini | 16 kHz live mic PCM (+ 1 FPS JPEG frames **only** if Screen Eyes is toggled ON, or on-demand `capture_screen`). Closes immediately on Sleep/Stop | `generativelanguage.googleapis.com` (`v1beta` `BidiGenerateContent`, `models/gemini-live-1`) |
| Text-to-speech (`Offline Piper` vs `Gemini Neural TTS`) | Every spoken reply (non-Live mode) | Offline Piper sends **nothing**; Gemini Neural TTS (`Fola`, etc.) sends only the reply text to synthesize 24 kHz audio | None (Piper) or `generativelanguage.googleapis.com/v1beta/interactions` (`gemini-3.8-flash-lite-tts`) |
| Fast local intents (open app/site, volume, media, time, chained local commands) | Matched locally in `< 20 ms` | **Nothing — AI provider is not called at all** | None |
| AI model turns (conversation or non-local-intent requests) | Awake utterance not handled by local intents/shortcuts | Your utterance, recent conversation history, desktop context (running app names, local time, RAM/battery telemetry, and Browser Bridge tab/DOM summary **only if** Browser Bridge is connected) | **Only the active provider you selected:** local `opencode` CLI (its configured model provider), Groq API (`api.groq.com`), a local endpoint you configured (e.g. `http://localhost:11434/v1` Ollama), or a custom OpenAI-compatible `base_url` you configured |
| Download Default Assets | Only when you click **Download Defaults** | HTTP GET requests (user agent `Jarvis-Desktop/0.1.0`) | Hugging Face (`rhasspy/piper-voices`) and GitHub Releases (`rhasspy/piper`, `k2-fsa/sherpa-onnx`) |
| Signed update check | Silent startup check (15 s after launch, skipped on `.deb` and when feed is unreachable) and when you click **Check for updates** | HTTP GET for `latest.json` (and installer download if you approve an update). No device fingerprint or user data in body | `github.com/Slim-Hady/Jarvis/releases/...` |

### What about hosted AI providers and Browser Bridge?

When you use a hosted provider (Groq API, or cloud models through OpenCode), your prompts, conversation history, and injected desktop/browser context travel to that provider under their privacy policy. Use **Local Mode** (Ollama / llama.cpp on `localhost`) with `offline` Whisper STT if you want zero cloud AI calls. Browser Bridge tab titles, URLs, and visible page text excerpts are included in AI context **only while the Browser Bridge extension is connected**.

## API keys and secrets

- Stored **only** in the OS Secure Keyring: Secret Service (`secret-tool`) on Linux, Windows Credential Manager (`CredWriteW`) on Windows, Keychain (`security`) on macOS dev builds.
- Never written to `config.json`, SQLite, logs, or `conversation.json` (`providers::tests::config_never_serializes_api_keys` enforces serialization hygiene).
- On Linux `secret-tool` receives the secret over **stdin**, never command-line arguments. On Windows `CredWriteW` passes it directly in process memory without spawning any subprocess.

## Browser Bridge security

- Listens on **loopback only** (`127.0.0.1:47892`) — no LAN exposure.
- **WebSocket Origin allowlist:** handshakes without a `moz-extension://` or `chrome-extension://` `Origin` header receive `HTTP 403` — a normal website cannot connect to your Jarvis instance.
- **Password exclusion:** `content.js` skips `<input type="password">` elements in DOM inspection and typing.
- **Navigation allowlist:** both the Rust bridge/desktop layer and the extension reject non-HTTP(S) navigation schemes (`javascript:`, `data:`, `file:`) from untrusted model output.

## Local trust boundary

Model output and page content are treated as **untrusted input**. Only allow-listed `AssistantToolCall` actions can be parsed and executed. Each action's real result is verified; when actions fail Jarvis reports the failure instead of speaking a fabricated success (`FR-13`), and it never silently falls back to another AI provider on error (`FR-25`).

## Deleting your data

Click **Clear Conversation** in Settings → Models to wipe `conversation.json` and in-memory history, or quit Jarvis completely (Settings → **Turn Off / Quit** or system tray → Quit) and delete the data directory (`~/.local/share/jarvis/` or `%APPDATA%\jarvis\`). Delete saved API keys from the OS keyring UI or via the **Clear** button next to each provider's key field in Settings → Models.
