# Supported Systems & Platform Notes

Jarvis is built and released for **Windows 10 (22H2+) and Windows 11 (x64)** and **Linux (x86_64)**. macOS is not packaged for release.

## Platform matrix

| System | Packages | Audio capture & playback | API key storage | Auto-update |
| --- | --- | --- | --- | --- |
| **Windows 10 22H2 / 11** (x64) | `.exe` (NSIS) and `.msi` (WiX) | Native WASAPI (`IAudioClient` capture/render on shared-mode mix format); Piper `piper.exe` for TTS | Windows Credential Manager (`CredWriteW`/`CredReadW`, DPAPI per user) | Built-in signed updater on NSIS installs when GitHub release feed is reachable (public repo) |
| **Ubuntu 22.04+, Debian 12+, Pop!_OS 22.04+, Linux Mint 21+** (x64, glibc 2.35+) | `.deb` | PipeWire `pw-record`/`pw-play`, PulseAudio `parec`/`paplay`, or ALSA `arecord`/`aplay`; Piper binary from `voices/piper/` | Freedesktop Secret Service via `secret-tool` (`libsecret-tools`) | Install newer `.deb` from Releases |
| **Other Linux distros** (Fedora, openSUSE, Arch, etc. with glibc 2.35+) | `.AppImage` | Same PipeWire/PulseAudio tools or `pipewire-bin` | `secret-tool` (Secret Service daemon must be running & unlocked) | Built-in signed updater (replaces AppImage in place) on public release feeds |

All Windows and Linux installers are built on GitHub-hosted clean runners (`windows-latest` and `ubuntu-22.04`) by the `Release` workflow. Windows builds are also type-checked and unit-tested on `windows-latest` in the `Check` workflow.

### Testing status (honest summary)

- **Linux (all desktop environments — GNOME, KDE, COSMIC, XFCE, Hyprland, X11)**: developed and run on real hardware; **89 Rust unit tests** pass (plus optional live Gemini Live & Gemini Neural TTS integration probes); `.deb` and `.AppImage` bundles are built and verified in CI.
- **Windows 10 / 11**: native WASAPI 16 kHz capture & 24 kHz streaming render, Core Audio volume, Win32 `SendInput` mouse/keyboard, VirtualScreen capture, Win32 Credential Manager, Registry autostart, and desktop actions are implemented and verified in CI (`windows-latest` MSVC builds `.exe`, `.msi`, and passes all unit tests).

## Windows prerequisites

- **WebView2 Evergreen Runtime**: preinstalled on Windows 11 and updated Windows 10. The NSIS installer uses a silent bootstrapper to download WebView2 if it is missing (requires internet during install only if missing).
- **VC++ 2015–2022 runtime (`MSVCP140.dll`, `VCRUNTIME140.dll`)**: present on supported Windows 10 22H2 / Windows 11 systems. If a stripped system is missing it, Piper or Sherpa DLL loading may fail — install [Microsoft's official x64 redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe) and retry. No extra audio tools are needed thanks to WASAPI.

## Linux runtime helpers

- **Audio input**: `pw-record` (`pipewire-bin`), `parec` (`pulseaudio-utils`), or `arecord` (`alsa-utils`). A specific device chosen in Settings → Voice & Audio prefers `parec` with its `pactl` source name.
- **Audio output**: `paplay`, `pw-play`, or `aplay`.
- **Volume control**: `pactl` (`pulseaudio-utils` works with both PulseAudio and `pipewire-pulse`).
- **Media control**: `playerctl` (`Recommends:` in `.deb` — without it Jarvis tells you media control is unavailable rather than pretending it worked).
- **Secret Service**: `secret-tool` (`libsecret-tools`) plus an unlocked Secret Service keyring (GNOME Keyring, KWallet via KSecretService, or COSMIC Keyring). If `secret-tool` is missing, saving an API key fails with a clear message and **never** writes the key to `config.json`.

## Where Jarvis stores files

| Location | Linux | Windows |
| --- | --- | --- |
| Root data directory | `~/.local/share/jarvis/` (or `$XDG_DATA_HOME/jarvis/`) | `%APPDATA%\jarvis\` (`C:\Users\<you>\AppData\Roaming\jarvis\`) |
| Non-secret preferences | `config.json` (corrupted files backed up to `config.json.bak` automatically) | same |
| Conversation memory | `conversation.json` (rolling turns + action summaries; clear from Settings → Models) | same |
| Piper voices & Piper runtime | `voices/<voice-id>/`, `voices/piper/` | `voices\<voice-id>\`, `voices\piper\piper.exe` |
| Wake-word, VAD, STT models & Sherpa runtime | `models/kws/`, `models/stt/`, `models/kws/runtime/` | same |
| Persistent unpacked browser extensions | `browser-bridge/firefox/`, `browser-bridge/chromium/` | `browser-bridge\firefox\`, `browser-bridge\chromium\` |
| Session workspaces | `sessions/` | `sessions\` |

## Desktop & OS integrations by platform

| Feature | Linux | Windows 10 / 11 |
| --- | --- | --- |
| Open URL | Validated `http(s)` via `xdg-open` | Validated `http(s)` via `ShellExecuteW` (new tab in running default browser) |
| Open app | Dynamically probes installed Linux terminal/file-manager/settings + XDG `.desktop` discovery from `$HOME` | Aliases (`wt`, `explorer`, `code.cmd` via `where.exe`, App Paths `.exe`) from `%USERPROFILE%` |
| Close app | `pgrep` check + `pkill -TERM` on exact process name | Friendly name → `.exe` map, `taskkill /IM` (graceful WM_CLOSE) with `tasklist` running check |
| Volume | `pactl` | Core Audio `IAudioEndpointVolume` with read-back verification |
| Media keys | `playerctl` (verifies an active player responded) | Global media virtual keys via `SendInput` (reports that the media key was sent) |
| System telemetry | `/proc/meminfo`, `/sys/class/thermal`, `/sys/class/power_supply`, `ps` | `GlobalMemoryStatusEx`, `GetSystemPowerStatus`, Toolhelp32 + `GetProcessMemoryInfo` working sets (CPU per-app deltas are not claimed on Windows) |
| Start on login | `~/.config/autostart/jarvis.desktop` | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\Jarvis` (read-back verified) |
| Floating HUD orb | Borderless transparent GTK window; Wayland `gtk-layer-shell` overlay when `libgtk-layer-shell.so.0` is present, otherwise regular positioned window | Lazily created borderless, transparent, always-on-top window with drag & resize |
