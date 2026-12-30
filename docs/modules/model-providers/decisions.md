# Module: `model-providers` — Design Decisions

All design decisions agreed with the user for the `model-providers` module.

---

## D-01: Three User-Selected Providers Behind One Unified Interface (`FR-22`)
- **Decision:** Ship 3 first-class providers selectable in **Settings →
  Models**: **OpenCode** (using the locally installed `opencode` CLI & dynamic
  `opencode models`), **Groq API**, and **Local Mode** (any OpenAI-compatible
  local runtime such as Ollama / llama.cpp, e.g., `qwen3.5:4b`).
- **Why:** Lets users seamlessly choose between free/hosted OpenCode models,
  ultra-fast Groq API, or 100% offline local models without changing core voice
  or tool logic.

## D-02: Voice-First Home HUD — No Chat Tab
- **Decision:** Keep Jarvis focused on voice interaction via the clean Home
  HUD (and optional floating orb) rather than adding a text chat sidebar tab.
  Maintain multi-turn conversation memory internally (with a **Clear
  Conversation** control in Settings → Models).
- **Why:** User explicitly wants Jarvis for talking, keeping the UI clean and
  distraction-free.

## D-03: Tiny Offline Whisper `base.en` (`int8`) for Universal Voice Input
- **Decision:** Remove the heavy ~630 MB Parakeet TDT and ~274 MB Moonshine
  models and use **Whisper `base.en` (`int8`, ~85 MB)** loaded on-demand when
  awake and unloaded on sleep (`0 MB` sleeping, `0%` idle CPU).
- **Why:** `OpenCode`, `Groq` chat models, and local `Qwen 3.5 4B` accept text
  rather than raw audio, and Groq's free audio API is rate-limited. Tiny
  offline Whisper `base.en` (`int8`) is ~8× lighter than Parakeet, unlimited,
  and works identically across all 3 providers.

## D-04: Strict OS Secure Keyring Storage & No Silent Provider Fallback (`FR-23`, `FR-25`)
- **Decision:** Store API keys (e.g., Groq API key) exclusively in the OS
  Secure Keyring (`secret-tool` / Secret Service on Linux, Credential Manager
  on Windows). Never write keys to `config.json`, SQLite, or logs. Never
  silently switch to another provider if the active provider fails.
- **Why:** Core non-negotiable security and user-trust invariant.
