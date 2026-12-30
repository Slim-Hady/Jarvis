# Development Guide

## Prerequisites

- **Node.js** 22 (20+ works) and **pnpm** 9 (`npm install -g pnpm@9` or `corepack enable`).
- **Rust** stable **1.95+** (edition 2024; `Cargo.toml` declares `rust-version = "1.95"`).
- **Linux build packages** (Ubuntu 22.04+/24.04, Pop!_OS, Debian 12+):
  ```bash
  sudo apt update
  sudo apt install -y build-essential pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf
  # Recommended runtime helpers so voice and keyring work in dev:
  sudo apt install -y pulseaudio-utils libsecret-tools playerctl pipewire-bin
  ```
- **Windows build prerequisites:** Visual Studio Build Tools (Desktop development with C++ / MSVC) and WebView2 Runtime (preinstalled on Windows 11). Use PowerShell or a terminal with MSVC environment configured.

## Run & test

```bash
pnpm install --frozen-lockfile

pnpm tauri dev                 # full desktop app (React/Vite frontend + Rust Tauri backend)
pnpm build                     # tsc type-check + production Vite bundle into dist/
pnpm exec tsc --noEmit         # type-check only

cd src-tauri
cargo test --lib               # unit tests (89 tests)
cargo check --all-targets      # fast compile check
```

Note: `pnpm dev` alone starts only the Vite dev server without a Tauri backend — use `pnpm tauri dev` to run the real app. Live voice/STT tests (`live_*`) self-skip when local model files or `/tmp` test WAV fixtures are not present on the machine, so CI and fresh clones run clean.

## Repository layout

```text
src-tauri/src/
├── lib.rs            # AppRuntime coordinator, Tauri builder, tray/window setup, command dispatch
├── state.rs          # Authoritative FSM (Sleeping, Listening, Thinking, Speaking, Error) — sole state mutator
├── config.rs         # config.json load/atomic save, folder asset scan, OS autostart (XDG / HKCU Run)
├── window.rs         # Lazy floating HUD orb, tray menu, background-mode lifecycle, clean shutdown
├── commands.rs       # Thin Tauri IPC handlers
├── os_util.rs        # CREATE_NO_WINDOW command helper, http(s) URL allowlist, ShellExecuteW, app spawn
├── updater.rs        # Signed Tauri updater integration (graceful on private repos and non-AppImage Linux)
├── live_voice.rs     # Real-time Gemini Live (gemini-live-1) bidirectional AV WebSocket & async tools
├── agent.rs, jobs.rs # 15-step autonomous loop, safety gate, tab-spam guard & live job timeline
├── computer_control.rs # Cross-OS gridded vision, fractional-scale input, files, shell, OpenCode & ffmpeg
├── workspaces.rs     # Persistent per-project/learning workspaces with plan.md & checklist tracking
├── web_research.rs   # Built-in web search and page text reader
├── audio/            # capture.rs, win_audio.rs (WASAPI), wake_word.rs, openwakeword.rs, stt.rs, tts.rs, gemini_tts.rs, streaming_out.rs, downloader.rs, sherpa_ffi.rs
├── desktop/          # mod.rs (verified OS actions), fast_intent.rs (<20 ms router), system_eyes.rs (telemetry)
├── providers/        # mod.rs (tool parsing & dispatch), openai_compat.rs, opencode.rs, keyring.rs (OS keyring)
├── browser_bridge.rs # Loopback 127.0.0.1:47892 RFC-6455 server with extension Origin allowlist
├── cdp_browser.rs    # Zero-setup Chromium CDP browser controller
└── memory.rs         # Persistent rolling conversation memory

src/                  # React 19 + TypeScript UI
├── main/             # Main desktop shell, Home HUD, WorkspacesView, JobActivityCard, ModelsTab, SettingsView, ShortcutsTab
├── companion/        # Optional floating HUD orb window UI
└── components/       # Shared orbital JarvisOrb animation component

extensions/
├── browser-bridge/          # Firefox extension (Manifest V2, persistent background script)
└── browser-bridge-chromium/ # Chrome / Edge / Brave extension (Manifest V3, service worker)

scripts/
├── generate-icons.py # Generates PNG icons and multi-size icon.ico from Pillow
└── release-names.sh  # Renames release assets, updates latest.json URLs, writes release tables

.github/workflows/
├── check.yml         # AppStream validation + Windows & Linux tsc/build/cargo check/test on push & PR
└── release.yml       # v* tag builds -> draft GitHub release -> release-names.sh
```

Module specs and decisions live in `docs/modules/<module-name>/{implementation.md,decisions.md}`. Project rules for agents and contributors are in `AGENTS.md`. C4 and FSM diagrams live in `docs/architecture/diagrams/puml/` (render via `architecture-diagrams` skill conventions).

## Building installers locally

```bash
# Windows 10 / 11 (PowerShell, MSVC toolchain):
pnpm tauri build --bundles nsis,msi
# -> src-tauri/target/release/bundle/nsis/Jarvis_0.1.0_x64-setup.exe
# -> src-tauri/target/release/bundle/msi/Jarvis_0.1.0_x64_en-US.msi

# Linux (Ubuntu/Debian):
pnpm tauri build --bundles deb,appimage
# -> src-tauri/target/release/bundle/deb/jarvis_0.1.0_amd64.deb
# -> src-tauri/target/release/bundle/appimage/Jarvis_0.1.0_amd64.AppImage
```

## Release process & signing keys

1. Keep `version` in sync across `package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json` (and `Cargo.lock` / metainfo `<release>`). CI fails early if tag version does not match `tauri.conf.json`.
2. Push a tag matching `v*`, e.g.:
   ```bash
   git tag -a v0.1.0 -m "Jarvis v0.1.0"
   git push origin v0.1.0
   ```
3. `Release` workflow builds `nsis,msi` on `windows-latest` and `deb,appimage` on `ubuntu-22.04`, signs updater artifacts with `TAURI_SIGNING_PRIVATE_KEY`, and attaches them plus `latest.json` to a **draft** release.
4. `name-files` runs `scripts/release-names.sh`, renaming files to `Jarvis-Windows-Setup.exe`, `Jarvis-Windows.msi`, `Jarvis-Linux.AppImage`, and `Jarvis-Linux-Debian-Ubuntu.deb` (plus `.sig` counterparts), rewriting `latest.json` URLs to the new names and asserting all required files and signatures exist.
5. Review and **publish** the draft on the GitHub Releases page.

### Updater signing keys

The Tauri updater minisign keypair's **private key** and **password** live in GitHub Actions Secrets:

- `TAURI_SIGNING_PRIVATE_KEY`
- `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`

Only the public key is committed (in `src-tauri/tauri.conf.json` → `plugins.updater.pubkey`). **Never commit the private key** to this repo. **Do not rotate the keypair casually:** installed Jarvis copies verify updates against the embedded public key, so rotating to a new keypair prevents already-installed clients from verifying future updates. Keep a secure offline backup of the private key.
