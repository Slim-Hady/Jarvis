<div align="center">

<img src="docs/media/logo.svg" width="112" alt="Jarvis icon: glowing cyan arc-reactor core on dark rounded tile">

# Jarvis

<a href="https://github.com/Slim-Hady/Jarvis/releases"><img src="https://img.shields.io/github/downloads/Slim-Hady/Jarvis/total?style=flat-square&color=00d2ff&label=Downloads" alt="GitHub Downloads"></a>

**Your voice-first autonomous desktop agent — real-time neural voice & screen vision, offline-ready, your choice of AI brain.**

Say **"Hey Jarvis"** to wake, then speak naturally in **Arabic, English, German, or 70+ languages**.<br>
It hears and speaks in real time (~350 ms via Gemini Live), sees your screen when you allow it, controls your real desktop & browser with visual verification, runs coding & video editing tasks, and works with **Google Gemini, Groq, OpenCode, Local Ollama, or any custom endpoint**.

<a href="https://github.com/Slim-Hady/Jarvis/releases/latest/download/Jarvis-Windows-Setup.exe"><img src="docs/media/download-windows.svg" width="300" alt="Download Jarvis for Windows"></a>
<a href="https://github.com/Slim-Hady/Jarvis/releases/latest/download/Jarvis-Linux.AppImage"><img src="docs/media/download-linux.svg" width="300" alt="Download Jarvis for Linux"></a>

<sub>Version 0.2.0 · Windows 10 (22H2) and 11, Linux x86_64 · free and open source (MIT) · real-time Gemini Live voice &amp; Screen Eyes + 100% offline wake word, Whisper STT, and Piper TTS<br>Not sure which file? The <a href="https://github.com/Slim-Hady/Jarvis/releases/latest">release page</a> has a table for every system · <a href="https://github.com/Slim-Hady/Jarvis/releases">all versions</a></sub>

<br>

<img src="docs/media/home.png" width="100%" alt="Jarvis Home HUD: dark interface with a glowing cyan arc-reactor core in STANDBY, sidebar with Home and Settings, Mic Off status, and an offline model download card">

<sub>Screenshots throughout this README are real captures of the running app.</sub>

</div>

<br>

## What Jarvis does

### Wake, talk, get things done

Turn on **Wake-word listening** and Jarvis listens for your wake phrase on CPU (`HEY JARVIS` by default; any custom phrase like `"HEY IVY"` works through the built-in open-vocabulary keyword spotter). When it hears you, it greets you by name — `"Hey, Sir, how are you doing?"` with your own voice and name — and stays **awake and listening** for follow-up commands without repeating the wake word.

- **Opt-in microphone.** Wake-word listening is **off by default**. While it is off, the microphone stream stays closed (`Mic Off` on the bottom-left indicator). When on, audio slices are scored in RAM and discarded immediately — never recorded to disk.
- **It doesn't hear itself.** While Jarvis speaks, voice detection pauses on an audio gate plus a short cooldown, so speaker audio doesn't trigger its own commands.
- **Truthful state machine.** A single Rust finite state machine (`Sleeping`, `Listening`, `Thinking`, `Speaking`, `Error`) owns assistant state; the Home HUD, tray icon, and floating orb all reflect it.
- **Sleep and turn off by voice.** Say `"Jarvis, sleep"` to put it back to standby, or `"Jarvis turn off"` while awake to exit completely with zero background process and microphone closed.
- **Low-RAM background mode.** By default (`Run in background` in Settings), closing the main window frees its WebView (~300 MB RAM) while Jarvis keeps running in the system tray. A quiet reminder gently offers to put Jarvis to sleep if it stays awake idle (default 30 minutes, configurable or off).

<img src="docs/media/voice.png" width="100%" alt="Settings Voice & Audio tab: opt-in wake-word toggle, input microphone selector, Offline Whisper vs Groq Whisper speech recognition selector, end-of-speech pause, Piper voice selector, and Download Defaults button">

### Fast local actions — no AI round-trip needed

Common spoken commands match a **local intent router in under 20 ms** on your CPU — zero AI tokens, zero network latency — and can be **chained in one sentence** (`"open Firefox and turn volume down"`):

- **Open things**: apps (`terminal`, `files`, `VS Code`, `Notepad`, browsers), websites (`"open YouTube"`, `"open X"`), or a new tab inside your **already-running browser** instead of spawning a duplicate browser window.
- **Search**: `"search for rust async traits"` opens the Google search directly in a new tab.
- **Volume**: `"volume up"`, `"volume down"`, `"mute"`, `"unmute"`, `"set volume to 30%"` — verified against the real system volume endpoint (`pactl` on Linux, Core Audio `IAudioEndpointVolume` on Windows).
- **Media**: `"play/pause"`, `"next track"`, `"previous track"`, `"stop"` — `playerctl` on Linux (verifies an active player responded), global media keys via `SendInput` on Windows.
- **Apps & hardware info**: `"close Firefox"` (graceful close, checks it was actually running), `"what time is it"`, `"how much RAM am I using"`, `"battery status"`.
- **Conversation questions & anything else** go to the AI provider you chose, with your recent conversation context and live desktop state.

### Voice shortcuts you can edit

While awake, spoken phrases are matched locally with fuzzy phonetic matching (handles accents and small mishearings) against your **Voice Shortcuts** in Settings:

- Four built-ins come ready to use — `"Jarvis appear"` (show floating HUD orb), `"Jarvis hide"` (hide it), `"Jarvis sleep"` (back to standby), and `"Jarvis turn off"` (full clean exit). Rename Jarvis to `Ivy` and built-in phrases update to `"IVY APPEAR"`, etc., unless you customized them.
- Add unlimited **custom shortcuts** with your own trigger phrase: **Open App**, **Open URL**, **Shell Command**, or built-in HUD actions — each with an editable spoken reply template (`{user}` and `{assistant}` placeholders supported).
- If offline STT models are not downloaded yet, an awake CPU keyword spotter still recognizes your voice shortcuts directly.

### Real-time voice, 70+ languages & `Fola` neural voice on every model

- **Real-Time Gemini Live Mode (`gemini-live-1`):** When Google Gemini is your active provider, waking Jarvis opens a live bidirectional audio stream (~350 ms latency, 0 MB local Whisper RAM) that understands your real accent and speaks back naturally across **70+ languages** (including Arabic, English, and German) with built-in Google Search and non-blocking async tools. Closing or saying `"Jarvis, sleep"` immediately drops the WebSocket so zero audio leaves your PC on standby.
- **Opt-in Screen Eyes (`Live 1 FPS`):** Toggle **Screen Eyes** on the Home HUD anytime so Jarvis can watch your screen continuously and explain errors, code, or UI on the fly — or keep it **Off** for full privacy and on-demand screenshots only.
- **Choose `Fola` or offline `Ryan` on ANY model:** In **Settings → Voice & Audio**, choose **Gemini Neural TTS (`Fola`, `Puck`, `Aoede`, etc.)** so even **Groq, OpenCode, and Local Ollama** speak naturally in Arabic, German, and English — or pick **Offline Piper (`Ryan`)** for 100% local voice with zero internet.

### 15-step autonomous desktop agent & persistent Workspaces

- **Review Access vs. Full Access:** Switch live between **Review Access** (pauses once before mutating files, shell commands, clicks, or code edits) and **Full Access** (hands-free multi-step execution) right from Settings or the live **Job Activity Card**. Secret paths (`.env`, `.ssh`, private keys, keyring) are always blocked.
- **Gridded Vision & Self-Verification:** Screenshots overlay a `0..1000` cyan coordinate ruler grid, scale accurately across mixed-DPI multi-monitor setups, measure before/after pixel diff, and automatically return a post-click red-crosshair screenshot so Jarvis verifies its real outcome instead of guessing.
- **Full PC, Coding & Media Tools:** Find and open local files directly (`"open my CV"`), read/write/edit code files, run bounded shell commands, delegate multi-file coding to OpenCode, search & read the web, and edit videos via `ffmpeg` (`trim`, `extract_audio`, `compress`, `resize`, `mute`, `speed`, `convert`).
- **Workspaces & Living `plan.md`:** Create dedicated project or learning workspaces (e.g. *Learn German*, *System Design*) with custom prompt instructions, isolated conversation memory, and a live resizable `plan.md` checklist that Jarvis researches and updates with you.

### Choose your AI brain — never switched behind your back

<img src="docs/media/models.png" width="100%" alt="Settings Models tab: provider cards with searchable model list, Test Connection, and Add Provider">

Pick or add providers in **Settings → Models**. Model IDs are loaded dynamically from your selected provider, and **Test Connection** checks real connectivity and auth before you rely on it:

| Provider | How it works | Auth |
| --- | --- | --- |
| **Google Gemini** | Powers both **Real-Time Gemini Live (`gemini-live-1`)** audio/vision streaming, **Gemini Neural TTS (`Fola`)** across all models, and fast multimodal REST tool calling (`gemini-2.5-flash` / `gemini-3.x`) | API key stored **only** in the OS Secure Keyring |
| **OpenCode CLI** | Runs your locally installed `opencode` CLI (`opencode models` list is searchable and refreshed live) using your existing OpenCode login | Handled by OpenCode itself — Jarvis never asks for your password |
| **Groq API** | Fast hosted inference via `https://api.groq.com/openai/v1` — also unlocks optional **Groq Whisper Large v3 Turbo** cloud speech-to-text (0 MB local STT RAM, 99 languages) | API key stored **only** in the OS Secure Keyring |
| **Local Mode** | Any local OpenAI-compatible runtime — **Ollama**, **llama.cpp**, **LM Studio** (e.g. `http://localhost:11434/v1`) for 100% local AI conversations | No API key needed locally |
| **Custom OpenAI-Compatible** | OpenRouter, DeepSeek, Together, Mistral, vLLM, or any custom `/v1` endpoint you configure | Optional API key stored **only** in the OS Secure Keyring |

- **Jarvis owns conversation memory.** Rolling turns and executed action summaries persist locally (`conversation.json`) and are passed explicitly to every provider, so context stays consistent even if you switch models. Clear it any time with **Clear Conversation**.
- **No silent fallback.** If Groq rate-limits you, OpenCode fails, or Ollama isn't running, Jarvis tells you what failed and keeps your configured provider — it never quietly switches to another provider (`FR-25`).
- **Truthful action reports.** Every allow-listed action runs sequentially and its outcome is verified. The Home HUD shows live **Heard / reply / action badges** for what actually succeeded and what failed.

### Live awareness and real-browser control (Browser Bridge)

Jarvis reads lightweight desktop telemetry before answering (`/proc` and `/sys` on Linux; `GlobalMemoryStatusEx`, `GetSystemPowerStatus`, and process working sets on Windows): memory usage, top memory apps, battery status, running apps, and CPU temperature on Linux. Ask *"why is my fan loud?"* or *"what's using my RAM?"* and it answers from live numbers rather than guessing.

Install the optional **Browser Bridge** WebExtension (included in every installer — one folder for Firefox, one Manifest V3 bundle for Chrome/Edge/Brave) and Jarvis connects directly to **your real logged-in browser**:

- **Sees**: all open tabs (titles and URLs), which tab is active, visible clickable buttons/links on the page, and a short text excerpt.
- **Acts**: clicks an element by its label *in the same tab* (say `"open my profile"` on X/Twitter and it clicks `Profile` instead of opening a new browser window), navigates the current tab, opens a new tab, switches to or closes a matching tab, types into fields, scrolls, and goes back / forward / reloads.
- **Respects your accounts**: it never asks for, reads, or injects website passwords (`type="password"` fields are excluded in code). It only listens on loopback (`127.0.0.1:47892`) and **rejects WebSocket connections whose Origin is not a browser extension**, so a normal website cannot connect to your Jarvis.

<img src="docs/media/desktop.png" width="100%" alt="Settings Desktop & Power tab: Browser Bridge connection status and Firefox/Chromium extension folder instructions, floating HUD orb toggle, background mode, and power settings">

### Optional floating HUD orb

The Iron-Man-style floating HUD orb is **off by default** to keep Jarvis a clean desktop/tray app. Enable **Auto-show floating HUD orb on wake** in Settings → Desktop & Power (or say `"Jarvis appear"`) to summon a transparent, borderless orb on top of your desktop. Drag it anywhere, resize it (`120–420 px`), and your position is remembered. Hiding it **destroys** the orb WebView window so it uses zero WebView RAM until summoned again.

## How to use it

### 1. Install it

Every installer on the [release page](https://github.com/Slim-Hady/Jarvis/releases/latest) is named after its system: `Jarvis-Windows-Setup.exe`, `Jarvis-Windows.msi`, `Jarvis-Linux-Debian-Ubuntu.deb`, and `Jarvis-Linux.AppImage`.

**Windows 10 (22H2) / 11 (64-bit)**: download `Jarvis-Windows-Setup.exe` and run it. It is a standard NSIS installer:

- Choose **just for you** (no admin prompt, installs into your user folder) or **for all users** (installs to `Program Files`).
- Pick the **Start menu** folder and create a desktop shortcut with the **Create desktop shortcut** button on the finish screen (which also offers **Run Jarvis**).
- Registers in **Settings › Apps** with an uninstaller.
- WebView2 Runtime is already present on Windows 11 and current Windows 10; if it is missing, the installer downloads it silently for you.

If Windows shows *"Windows protected your PC"*, click **More info**, then **Run anyway**. That warning appears because the installer is not Authenticode code-signed yet. Prefer MSI for IT or managed machines? Download `Jarvis-Windows.msi`.

**Linux (Ubuntu 22.04+, Debian 12+, Pop!_OS 22.04+, Linux Mint 21+)**:

- **`.deb` (recommended for package-manager integration):**
  ```bash
  sudo apt install ./Jarvis-Linux-Debian-Ubuntu.deb
  ```
  Installs `jarvis` into `/usr/bin` with desktop menu entry and AppStream metadata, and pulls in WebKitGTK, the tray library, `libsecret-tools` (keyring CLI), and `pulseaudio-utils` (works with PipeWire's PulseAudio compatibility layer and PulseAudio). `apt` also installs recommended extras (`playerctl` for media control and `pipewire-bin`).
- **`.AppImage` (portable, works on Fedora/Arch/openSUSE and other distros with glibc 2.35+):**
  ```bash
  chmod +x Jarvis-Linux.AppImage
  ./Jarvis-Linux.AppImage
  ```
  If your distro has no FUSE (or lacks `libfuse2` on Ubuntu 24.04+), install `libfuse2` (`libfuse2t64` on Ubuntu 24.04) or run `./Jarvis-Linux.AppImage --appimage-extract-and-run`.

**Updates**: Jarvis includes a **signed Tauri updater** (ed25519/minisign signatures verified before any install; microphone and speech stop cleanly before an update restarts the app). Check manually under **Settings → Desktop & Power → Updates**, or let the quiet startup check look for releases.

- **Built-in updates apply on Windows (NSIS)** and **Linux AppImage** (the AppImage updates itself in place).
- **`.deb` installs**: download and install the newer `.deb` from Releases when you want to update. Installing a newer Windows NSIS build also updates your existing installation in place.

### 2. Download the offline voice & wake models

On the first launch, click **Download** on the Home banner (or **Settings → Voice & Audio → Download Defaults**) and leave it for a minute or two. It downloads, once, into your local data folder:

| Asset | Source | License | Approx. download | Where it goes |
| --- | --- | --- | --- | --- |
| Piper `en_US-ryan-medium` voice + config | `rhasspy/piper-voices` (Hugging Face) | MIT | ~63 MB | `voices/en_US-ryan-medium/` |
| Piper TTS runtime (`piper` / `piper.exe` + libs) | `rhasspy/piper` releases | MIT | ~20–22 MB | `voices/piper/` |
| Sherpa-ONNX Zipformer KWS wake-word model | `k2-fsa/sherpa-onnx` releases | Apache-2.0 | ~15 MB | `models/kws/` |
| Sherpa-ONNX shared runtime (ONNX Runtime + C API) | `k2-fsa/sherpa-onnx` releases | Apache-2.0 / MIT | ~18 MB | `models/kws/runtime/` |
| Silero VAD + Whisper `base.en` (`int8`) STT | `k2-fsa/sherpa-onnx` `asr-models` | MIT | ~85 MB (int8) | `models/stt/` |

Downloads show a live progress bar, skip anything already installed, and finish into `.part` files that rename atomically so an interrupted download never leaves a half-written model. To use **another Piper voice**, drop a folder containing a matching `.onnx` and `.onnx.json` pair into `voices/` (via **Voices Folder** in Settings) — voices are auto-discovered from the folder, never hardcoded.

### 3. Enable voice and pick a model provider

1. In **Settings → Voice & Audio**, turn **Wake-word listening** ON and optionally pick a specific input microphone (default is your system's default input). Click **Test Voice** to verify Piper playback.
2. In **Settings → Models**, click your active provider (or **+ Add Provider**), choose a model, and click **Test Connection**:
   - **OpenCode**: install and sign in to the [`opencode` CLI](https://opencode.ai) beforehand (`opencode auth login`). Jarvis runs it locally and lists its models.
   - **Groq**: paste your Groq API key into the key field — it is saved to Secret Service (`secret-tool` on Linux) or Windows Credential Manager (DPAPI-encrypted), never to `config.json`.
   - **Local Mode**: start Ollama (`ollama serve`, e.g. `ollama pull qwen2.5:3b` or another model of your choice) and set `http://localhost:11434/v1` plus your model name.
3. Optionally set your display name and greeting under **Settings → Identity** (for example `user = Mohamed` makes Jarvis say `"Hey, Mohamed, how are you doing?"`).

### 4. Optional: connect Browser Bridge

Click **Extension Folder** in **Settings → Desktop & Power**. It opens a **persistent folder in your user data directory** (`~/.local/share/jarvis/browser-bridge/` or `%APPDATA%\jarvis\browser-bridge\`) containing `firefox/` and `chromium/` — Jarvis copies these there on every startup from its bundled resources, so they never point into a temporary AppImage mount.

- **Firefox (Manifest V2)**:
  1. Open `about:debugging#/runtime/this-firefox` in Firefox.
  2. Click **Load Temporary Add-on…** and select `firefox/manifest.json`.
  3. In Jarvis click **Refresh** — status turns green (**Connected (Firefox)**).
  - *Firefox unloads temporary unpacked add-ons on browser restart.* After restarting Firefox, load `firefox/manifest.json` from the same `about:debugging` page again (takes a few seconds). For permanent unsigned loading without `about:debugging`, use Firefox Developer Edition or Nightly with `xpinstall.signatures.required` set to `false`.
- **Chrome, Edge, Brave, Chromium (Manifest V3)**:
  1. Open `chrome://extensions` (or `edge://extensions` / `brave://extensions`).
  2. Turn on **Developer mode** (top-right toggle).
  3. Click **Load unpacked** and select the `chromium/` folder (the one containing `manifest.json`).
  - Unpacked MV3 extensions stay loaded across browser restarts. A built-in keepalive alarm plus WebSocket heartbeat keeps the service worker connected.

See the extension READMEs in [`extensions/browser-bridge/`](extensions/browser-bridge/README.md) and [`extensions/browser-bridge-chromium/`](extensions/browser-bridge-chromium/README.md).

<details>
<summary><b>Voice commands to try</b></summary>

<br>

Say the wake phrase first (default **"Hey Jarvis"**) or click the Home core / use **Tray → Push-to-Talk** to wake without a microphone wake word. Then speak naturally:

| Say | What Jarvis does |
| --- | --- |
| `"Open YouTube"` / `"Open a new tab"` | Opens the site or a new tab inside your running/default browser (`< 20 ms` local path) |
| `"Open terminal"` / `"Open VS Code"` / `"Open files"` | Launches the matching desktop app from your home folder |
| `"Open X and turn volume down"` | Chains both commands sequentially and reports what succeeded |
| `"Search for nearest coffee shops"` | Opens a Google search in a new tab |
| `"Volume up"` / `"Mute"` / `"Set volume to 30%"` | Adjusts system master volume through the verified OS volume endpoint |
| `"Pause music"` / `"Next track"` / `"Play"` | Sends media playback control (via `playerctl` on Linux, media keys on Windows) |
| `"Close Firefox"` | Gracefully closes Firefox only if it is actually running (never claims success otherwise) |
| `"What time is it?"` | Reads the current local time |
| `"How much RAM am I using?"` / `"What is using memory?"` | Reads live RAM and top memory-consuming app groups from OS interfaces |
| `"Battery status"` | Reads battery percentage and charging state (laptops) |
| `"Jarvis, sleep"` (shortcut: `"Jarvis sleep"`) | Puts Jarvis back to standby |
| `"Jarvis turn off"` | Shuts down Jarvis completely — stops microphone and threads, removes tray icon, exits |
| `"Open my profile"` *(with Browser Bridge connected, on X/Twitter)* | Clicks `Profile` in your current browser tab rather than opening a duplicate window |
| `"Switch to the GitHub tab"` / `"Close this tab"` *(Bridge connected)* | Focuses or closes matching tabs in your real browser |

You can edit any phrase, add new ones, or turn them off in **Settings → Shortcuts**. Global hotkey note: `push_to_talk_shortcut` is currently a display label in settings (no OS-wide key binding is registered yet, so `Alt+Space` isn't hijacked from Windows); trigger manual push-to-talk by clicking the Home core or **system tray → Push-to-Talk**.

</details>

## Good to know

- **The microphone is never secretly open.** `wake_word_enabled` is off by default. Turning it off, turning Jarvis off, or unplugging a mic closes the capture stream and updates `config.json` and the UI indicator truthfully. Audio slices live only in RAM and are discarded after scoring.
- **Local ears and voice by default.** Wake-word detection, Whisper `base.en` (`int8`) speech-to-text, and Piper speech synthesis all run on your CPU offline. Cloud STT (`Groq Whisper`) and cloud AI models are explicit choices — never silent fallbacks.
- **Secrets never touch config files or logs.** API keys live exclusively in the OS Secure Keyring (Freedesktop Secret Service via `secret-tool` on Linux, Windows Credential Manager via native `CredWriteW` on Windows). Secrets are never written to `config.json`, `conversation.json`, or tracing logs, and never passed on Linux command-line arguments.
- **Untrusted model output cannot run arbitrary commands by itself.** Only an allow-listed set of structured actions (`open_url`, `open_app`, `close_app`, `volume_control`, `media_control`, `browser_*`, HUD controls, etc.) can be requested by the model, and external URLs are validated to `http://` or `https://` and opened via `ShellExecuteW` on Windows (never interpolated into `cmd /c start`, where `&` could split shell commands). Password fields are excluded by Browser Bridge, and the loopback WebSocket bridge rejects non-extension Origins.
- **Strict Content Security Policy, zero analytics.** The WebView CSP blocks remote scripts, fonts, and network beacons from the UI; no telemetry, analytics, or remote fonts exist in Jarvis. Outbound HTTP happens in the Rust backend only for your selected AI provider, the optional cloud STT you chose, asset downloads you start, and release update checks.
- **No fake success and no silent provider switching.** When an app cannot open, a keyring write fails, or an AI provider errors, Jarvis tells you the real reason and marks the failed action — never claiming it worked or quietly switching to another provider.
- **Explicit full quit path.** System tray → **Turn Off / Quit Jarvis**, **Settings → Turn Off / Quit**, or saying `"Jarvis turn off"` while awake halts TTS and microphone threads, stops the reminder timer, removes the tray icon, and exits the process cleanly. Closing the main window only stays in the background if you enabled `Run in background`.
- **Folder-driven and asset-hygienic.** No model weights or personal assets are committed to Git. Voices and wake-word models load from your local data folder and are swappable by dropping folders in.

## Documentation

The [docs](docs/README.md) cover installation and usage across platforms in detail:

- [Supported systems & platform notes](docs/platforms.md) — per-OS audio, keyring, desktop action backends, and where data is stored
- [Privacy & security](docs/privacy.md) — exact network calls, what context is sent to which provider, mic lifecycle, bridge security
- [Troubleshooting](docs/troubleshooting.md) — mic permissions, missing models/runtimes, SmartScreen, `.deb` / AppImage issues, full quit
- [Development guide](docs/development.md) — local setup, architecture layout, packaging commands, release process and signing keys
- [System architecture (C4 & FSM diagrams)](docs/architecture/architecture.md) and [module specs & decisions](docs/modules/) (`core-fsm`, `live-voice`, `autonomous-agent`, `computer-control`, `workspaces`, `web-research`, `voice-pipeline`, `voice-shortcuts`, `desktop-ui`, `desktop-actions`, `model-providers`, `browser-bridge`, `release-packaging`)
- [Product requirements](docs/product/requirements.md), [user stories](docs/product/user-stories.md), and [UI/UX spec](docs/product/ui-ux-spec.md)

Want to help? See [CONTRIBUTING.md](CONTRIBUTING.md) for setup, invariants, and PR checks.

## Supported systems

| System | Status |
| --- | --- |
| **Windows 10 (22H2) / 11 (x64)** | Built in CI (`windows-latest` MSVC) as NSIS `.exe` and `.msi`; unit-tested on Windows runners. Uses native WASAPI audio, Windows Credential Manager, and Core Audio volume. Not yet hand-tested on physical Windows hardware by the maintainer. |
| **Ubuntu 22.04+, Debian 12+, Pop!_OS 22.04+, Linux Mint 21+** (x64) | `.deb` built and inspected (runtime dependencies, desktop file, AppStream metadata, bundled extensions); CI tests on `ubuntu-22.04`. Developed and run on Pop!_OS. |
| **Other Linux (x64, glibc 2.35+)** (Fedora, Arch, openSUSE, etc.) | `.AppImage` built, signed, and launched locally (including persistent extension sync from AppImage). Runtime helper tools (`pipewire-bin` or `pulseaudio-utils`, `libsecret-tools`, `playerctl`) must be present on the host. |

## Build from source

You need **Node.js 22** (20+ works), **pnpm 9**, and **Rust 1.95+** (edition 2024).

- **Windows**: MSVC C++ Build Tools (Visual Studio Build Tools, "Desktop development with C++") and WebView2 Runtime (preinstalled on Windows 11).
- **Linux**: `build-essential pkg-config libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf` (plus `libsecret-tools pulseaudio-utils` at runtime).

```bash
pnpm install --frozen-lockfile

pnpm tauri dev                                  # run the app with hot-reloading UI
pnpm tauri build --bundles nsis,msi             # on Windows -> src-tauri/target/release/bundle/
pnpm tauri build --bundles deb,appimage         # on Linux   -> src-tauri/target/release/bundle/
```

Installers land in `src-tauri/target/release/bundle/{nsis,msi,deb,appimage}/`. Note: local builds with updater artifacts require `TAURI_SIGNING_PRIVATE_KEY` (and password) set in the environment; CI gets these from GitHub Actions Secrets.

<details>
<summary><b>More for contributors</b></summary>

<br>

**Releases.** Bump `version` together in `package.json`, `src-tauri/Cargo.toml`, and `src-tauri/tauri.conf.json`, then push a tag like `v0.1.0`. The `Release` workflow builds `nsis,msi` on `windows-latest` and `deb,appimage` on `ubuntu-22.04` on GitHub's machines, signs updater artifacts, and attaches them to a **draft** release. A final `name-files` job runs `scripts/release-names.sh` to rename files to `Jarvis-Windows-Setup.exe`, `Jarvis-Windows.msi`, `Jarvis-Linux.AppImage`, and `Jarvis-Linux-Debian-Ubuntu.deb` (plus `.sig`), rewrites `latest.json` to point at the new URLs, verifies every asset and signature exists, and writes the **Which file do I need?** table into the release notes. Publish the draft from the Releases page. Pushing to `main` or opening a PR runs the `Check` workflow (AppStream validation, TypeScript + Vite build, `cargo check`, and `cargo test --lib` on Windows and Linux).

**Updater keys.** The updater public key is in `tauri.conf.json` (`plugins.updater.pubkey`). The private key and password live **only** in GitHub Actions Secrets (`TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`). Never commit them. Avoid rotating the keypair after publishing a release, because already-installed copies only trust the embedded public key.

**Icons.** Regenerate the PNG icon set and multi-size `icon.ico` from `scripts/generate-icons.py` (`python3 scripts/generate-icons.py`, requires Pillow).

**Layout.**

```text
src-tauri/src/
  lib.rs, state.rs, window.rs, config.rs, commands.rs, os_util.rs, updater.rs
                                    # FSM coordinator, tray/orb lifecycle, config, IPC, updater
  live_voice.rs                     # Real-time Gemini Live (gemini-live-1) bidirectional AV & async tools
  agent.rs, jobs.rs                 # 15-step autonomous loop, safety gate, tab-spam guard & job timeline
  computer_control.rs               # Cross-OS gridded vision, fractional-scale input, files, shell & ffmpeg
  workspaces.rs, web_research.rs    # Persistent workspaces with plan.md checklists & built-in web search
  audio/                            # Mic capture (WASAPI/PipeWire), KWS, STT, Piper TTS, Gemini Neural TTS & 24kHz sink
  desktop/                          # Fast local intent router, cross-OS app/browser actions & system telemetry
  providers/                        # Google Gemini, OpenCode, Groq, Local, custom OpenAI-compatible + OS keyring
  browser_bridge.rs, cdp_browser.rs # Loopback RFC-6455 extension bridge + zero-setup Chromium CDP controller
extensions/
  browser-bridge/                   # Firefox extension (MV2)
  browser-bridge-chromium/          # Chrome / Edge / Brave extension (MV3)
src/main/                           # Main desktop UI: Home HUD, Workspaces, JobActivityCard, Settings & Models
src/companion/                      # Optional floating HUD orb window UI
docs/                               # Product, C4 architecture, user guides, per-module specs & ADRs
```

**Disk space.** Rust build output grows fast; `cd src-tauri && cargo clean` reclaims it.

</details>

## Credits

Built with [Tauri](https://tauri.app), [React](https://react.dev), and [Vite](https://vite.dev). Offline voice pipeline powered by [Sherpa-ONNX](https://github.com/k2-fsa/sherpa-onnx) (Apache-2.0), [Piper](https://github.com/rhasspy/piper) TTS and [Piper voices](https://huggingface.co/rhasspy/piper-voices) (MIT), [Silero VAD](https://github.com/snakers4/silero-vad) (MIT), and OpenAI [Whisper](https://github.com/openai/whisper) `base.en` (MIT, via Sherpa-ONNX) — with optional [OpenWakeWord](https://github.com/dscripka/openWakeWord) support (placing `melspectrogram.onnx`, `embedding_model.onnx`, and `hey_jarvis_v0.1.onnx` in `models/oww/` enables the dedicated `hey_jarvis` engine automatically; otherwise the built-in Sherpa KWS engine handles `"HEY JARVIS"` out of the box) — all inference via [ONNX Runtime](https://github.com/microsoft/onnxruntime) and Piper's embedded runtime. README layout and release pipeline conventions inspired by [Superblock](https://github.com/AmmarKeon/superblock).

## License

MIT — see [LICENSE](LICENSE).
