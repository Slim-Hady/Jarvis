# Module: `desktop-actions` — Design Decisions

## ADR-DA-01: Smart Browser Tab Opening vs Raw Browser Launch
- **Decision:** Route `open_browser_tab`, `web_search`, and `open_url` through running-browser detection (`firefox --new-tab ...` when `firefox-bin` is running; `--new-tab` for Chromium/Brave; `xdg-open` fallback).
- **Why:** Launching raw `firefox` opens a duplicate browser window instead of a new tab in the user's open browser. Inspecting running apps lets Jarvis behave naturally like a real desktop assistant.

## ADR-DA-02: Jarvis-Owned Persistent Conversation Memory Over Opaque CLI Sessions
- **Decision:** Persist rolling conversation turns (including executed action summaries) in `~/.local/share/jarvis/conversation.json` and pass recent context explicitly to every provider (including OpenCode), instead of relying on OpenCode's `--archived --session` CLI flag.
- **Why:** Passing `--archived` with `--session` caused dropped context, and provider-specific session IDs break when switching between OpenCode, Groq, and Local Mode. Jarvis-owned memory guarantees 100% consistent context across all providers.

## ADR-DA-03: Sequential Multi-Task Execution with Per-Action Verification
- **Decision:** Execute every action in `turn.actions` sequentially with short inter-spawn spacing, recording exact succeeded and failed summaries (`FR-13`) and surfacing action badges on the Home HUD.
- **Why:** Users naturally chain 2–4 requests in one spoken sentence; dropping subsequent tasks or claiming unverified success breaks trust.

## ADR-DA-04: Safe URL Opening via `ShellExecuteW` / `xdg-open` with `http(s)` Allowlist (No `cmd /c start`)
- **Decision:** Validate external URLs to `http://` or `https://` only (rejecting `file:`, `javascript:`, `data:`, UNC paths, and control characters), and open them on Windows via `ShellExecuteW` (`"open"`) instead of `cmd /C start "" <url>`.
- **Why:** Rust's `Command` does not quote `&`, `^`, or `|` for `cmd.exe`—passing an AI-generated URL like `https://x/?a=1&calc` to `cmd /c start` splits at `&` and executes a second command (command injection across a trust boundary). `ShellExecuteW` passes the URL string straight to the shell association without shell parsing, and also opens a new tab inside an already-running default browser.

## ADR-DA-05: Native Windows Volume, Media, Process & Autostart Backends (Zero Console Flash)
- **Decision:**
  - Volume: Core Audio `IAudioEndpointVolume` on default render endpoint (`up`, `down`, `mute`, `unmute`, `set`), reading back the scalar/mute state after setting so spoken summaries reflect the real level.
  - Media: `SendInput` global media virtual keys (`VK_MEDIA_PLAY_PAUSE`, `VK_MEDIA_NEXT_TRACK`, `VK_MEDIA_PREV_TRACK`, `VK_MEDIA_STOP`); summaries say `"Sent … media key"` rather than claiming a track changed because key delivery is not a confirmation from a player.
  - Running apps & RAM usage: `CreateToolhelp32Snapshot` (`Process32FirstW/NextW`) + `GetProcessMemoryInfo` `WorkingSetSize` grouped by normalized app name; `GlobalMemoryStatusEx` for total/used RAM and pagefile; `GetSystemPowerStatus` for battery percent and charging state; `chrono::Local` for local date/time on all OSes.
  - Open App: resolve aliases (`terminal`→`wt`, `files`/`explorer`→`explorer`, `vscode`→`code`, `browser`→running/default browser), try direct spawn, resolve `.cmd`/`.bat` shims via `where.exe`, then fall back to `ShellExecuteW` App Paths; never open a `cmd` error dialog on failure. Close App: friendly `process_name`→`.exe` map with `taskkill /IM` (without `/F` first) and `CREATE_NO_WINDOW`.
  - Autostart (`start_on_login`): `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `"Jarvis"` = quoted `current_exe()` path via Win32 Registry APIs (`RegSetKeyValueW` / `RegDeleteKeyValueW`), verified by reading the value back (`RegGetValueW`). Value name stays `"Jarvis"` even if assistant display name changes so renames never leave orphan entries.
  - Console helpers: every `Command` spawned for a CLI helper (`powershell`, `taskkill`, `where`, `tar.exe`, `piper.exe`, etc.) sets `CREATE_NO_WINDOW` (`0x08000000`) on Windows via a shared `configure_command` helper.
- **Why:** Stubs that say `"not yet wired on this OS"` after toggling a setting are untruthful. Native Win32/WASAPI calls run in `< 5 ms`, never flash black console windows on a `windows_subsystem = "windows"` GUI app, and report real outcomes (`FR-13`).
