# Project-Wide Architectural Decisions (ADRs)

Every cross-cutting decision made during product and architecture design is
recorded here. Module-specific decisions live inside each module's own folder
under `docs/modules/<module-name>/decisions.md`.

---

## ADR-001: Desktop Stack — Rust + Tauri v2 + React/TypeScript
- **Decision:** Build Jarvis in **Rust** with **Tauri v2** (backend in Rust,
  UI in React + TypeScript + Vite), targeting **Windows 10/11** and **Linux**
  (tested on **Pop!_OS 26.04 LTS / COSMIC Wayland**).
- **Why:** Matches OpenCode Desktop's Rust approach, gives tiny binaries and
  low RAM overhead (uses OS WebView instead of bundling Chromium), keeps audio
  and OS automation native in Rust, and supports future mobile pairing cleanly.
- **Alternatives rejected:** Electron (heavy RAM/binary), pure-Rust GUI
  (`egui`/`iced`/`Slint` — slower to build rich HUD animations, voice
  waveforms, and full settings/chat UI).

## ADR-002: AI Providers — OpenCode Free First, Groq API, Gemini API & Any Local Model
- **Decision:** Build a unified `ModelProvider` trait with four initial
  targets:
  1. **OpenCode** (primary initial hosted option, starting with **Ember 1.1**
     Free, plus Go where available). Ember 1.1 runs in OpenCode's cloud;
     Jarvis connects through the locally installed `opencode` CLI bridge and
     official `opencode auth login` (never asks for passwords).
  2. **Groq API** (fast hosted inference — explicitly **Groq**, not xAI/Grok).
  3. **Google Gemini API**.
  4. **Local Model Runtimes** supporting **any compatible local model**;
     **Qwen 3.5 4B** is the developer's initial reference model on their laptop,
     never hardcoded as the only option.
- **Rules:** Never silently switch providers on failure; preserve conversation
  state on error; require provider conformance tests before marking a provider
  supported.

## ADR-003: Pure Local Storage — Zero External Database Servers
- **Decision:** Split local persistence into four isolated buckets on the
  user's machine:
  1. `config.json` — human-readable preferences, names, toggles, and everyday
     defaults (**never stores secrets**).
  2. `jarvis.db` (embedded SQLite) — conversations, messages, activity log,
     skill capability grants, background jobs, and paired devices.
  3. **OS Secure Keyring** — hosted API keys **only** (Secret Service on
     Linux, Credential Manager on Windows).
  4. **Local Assets Folder** (`~/.local/share/jarvis/` or `%APPDATA%/jarvis/`)
     — `models/`, `voices/`, `skills/`.
- **Why:** Zero setup (no Docker/Postgres), instant privacy wipe, strict
  secret isolation.

## ADR-004: Folder-Driven Swappable Assets & Open-Source Hygiene
- **Decision:** All offline voices, wake-word/STT models, and skills are
  **folder-discovered** at runtime—never hardcoded in source code.
- **Open-Source Rule:** Commit only original or open-source-licensed defaults
  and download open-source models (e.g., Apache-2.0 OpenWakeWord / Sherpa-ONNX
  KWS, MIT Piper voices) into the user's local data folder at runtime rather
  than committing binary weights to Git.

## ADR-005: Hybrid Coding Workflows (`FR-36`, Later Milestone)
- **Decision:** For coding requests, delegate to **OpenCode** when connected;
  when running only a local model, open the user's code editor (asking which
  if multiple exist, opening VS Code directly if it is the only one), use
  available extensions/terminal/file tools, verify and summarize changes, and
  support on-demand **line-by-line file walkthroughs**.
- **Alternatives rejected:** Faking keyboard typing line-by-line inside VS
  Code UI (slow, fragile, hijacks mouse/keyboard).

## ADR-006: Documentation & Diagram Discipline
- **Decision:** Organize implementation docs strictly **by module name** under
  `docs/modules/<module-name>/` (never by user story). Use `interview-me` /
  `grilling` before designing, write `implementation.md` and `decisions.md`
  before coding, and keep left-to-right **C4-PlantUML** diagrams synced via
  `.agents/skills/architecture-diagrams/SKILL.md`.

## ADR-007: Cross-Platform Windows 10/11 Parity & Production Packaging
- **Decision:** Treat Windows 10 (22H2+) and Windows 11 (x64) and Linux (`.deb`
  + `.AppImage`) as first-class production targets:
  - Native WASAPI capture/playback, Core Audio volume, `SendInput` media keys,
    Credential Manager (`CredReadW`/`CredWriteW`/`CredDeleteW`), and Registry
    `Run` key autostart on Windows; PipeWire/PulseAudio/ALSA tools, Secret
    Service (`secret-tool`), `pactl` and `playerctl` on Linux.
  - No console-window flashes (`CREATE_NO_WINDOW`) from helper processes in
    release Windows builds; no `cmd /c start` URL interpolation (use
    `ShellExecuteW` with an `http(s)` allowlist).
  - Release builds run only on GitHub Actions from `v*` tags into draft
    GitHub Releases with signed updater artifacts and stable system-named
    files (`scripts/release-names.sh`).
- **Why:** Shipping installers whose core voice and desktop features are stubbed
  on one OS is not production-ready. Users agreed to built-in signed updates and
  a draft release workflow while keeping the repository private until they
  choose to publish it.
