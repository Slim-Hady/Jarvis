# Module: `core-fsm` — Design Decisions

All design decisions agreed for the `core-fsm` module (`src-tauri/src/{state,config,window,commands,lib}.rs`).

---

## D-01: Single Authoritative Finite State Machine in Rust
- **Decision:** Only `core-fsm` in Rust owns and mutates `AssistantState`.
  Both frontend windows (`main` and the optional floating HUD orb) are purely
  reactive to emitted `assistant:state` IPC events.
- **Why:** Guarantees the Home HUD orbital core, optional floating orb,
  microphone indicator, and real backend behavior can never disagree or fake a
  state.

## D-02: Desktop-First Lifecycle + Opt-In Floating HUD Orb (`FR-32`, `FR-35`)
- **Decision:** Jarvis runs primarily as a desktop app (`main` Control
  Workspace) that hides to the system tray on close when `run_in_background`
  is enabled. The standalone floating HUD orb window (`companion`, `220 × 220`)
  is strictly **opt-in** (`floating_orb_enabled: false` by default).
- **Behavior:**
  - With `floating_orb_enabled == false`: voice activation works normally in
    the desktop app or background without spawning any floating window.
  - With `floating_orb_enabled == true`: saying the wake phrase displays only
    the floating HUD orb on the desktop while `main` stays hidden in the tray.
- **Why:** Keeps the desktop completely uncluttered unless the user explicitly
  asks to float the Home HUD circle on their desktop.

## D-03: User-Controlled Background Mode & Full Turn-Off (`FR-41`)
- **Decision:** Provide a `run_in_background` toggle (default `true`), an
  optional `start_on_login` toggle (default `false`), and an explicit
  **Turn Off / Quit** button in Settings and the tray menu.
- **Behavior:**
  - When `run_in_background == true`: closing `main` intercepts the close event
    and hides `main` to the tray.
  - When `run_in_background == false` or **Turn Off / Quit** is clicked: stops
    all audio/wake-word/TTS threads cleanly and exits the process completely
    with zero background CPU, RAM, or mic usage.

## D-04: Customizable Assistant Name, Wake Phrase & User Greeting (`FR-31`, `FR-40`)
- **Decision:** Never hardcode `"Jarvis"` or `"Sir"`. Store in `config.json`:
  - `assistant_name`: default `"Jarvis"` (editable, e.g., `"Ivy"`).
  - `wake_phrase`: default `"HEY JARVIS"` (editable, e.g., `"HEY IVY"`).
  - `user_display_name`: default `"Sir"` (editable, e.g., `"Hady"`).
  - `greeting_template`: default `"Hey, {user}, how are you doing?"` (renders
    `"Hey, Sir, how are you doing?"` or `"Hey, Hady, how are you doing?"`).

## D-05: Independent Push-to-Talk & Opt-In Wake-Word (`FR-01`)
- **Decision:** `wake_word_enabled` defaults to `false` (strictly opt-in for
  privacy). Push-to-Talk (`Alt+Space` default, editable in Settings) works
  independently even when wake-word is OFF.

## D-06: Folder-Driven Asset Discovery (`FR-26`)
- **Decision:** `config.rs` dynamically scans `~/.local/share/jarvis/`
  (`%APPDATA%/jarvis/` on Windows) for `voices/` and `models/kws/`.
- **Why:** Users can drop in new Piper voices or wake models and switch in 1
  click without touching code.

## D-07: Zero Secrets in `config.json` (`FR-23`)
- **Decision:** `config.json` stores only non-sensitive settings and everyday
  defaults. API keys and tokens are forbidden in `config.json` and logs.

## D-08: Cross-OS Single-Instance Guard & Respectful Floating HUD Lifecycle (`FR-35`, `FR-41`)
- **Decision:**
  1. **Strict Single-Instance Enforcement (`src-tauri/src/single_instance.rs`):**
     At process startup (before creating windows, tray icons, or audio capture),
     Jarvis binds a loopback-only control guard (`127.0.0.1:47893`) with an
     explicit protocol handshake (`JARVIS_SHOW` → `JARVIS_OK` /
     `JARVIS_RESTARTING`). Launching a second instance on Windows or Linux
     immediately focuses the existing main window and exits with code `0`.
     During `shutdown()` and `Update & Restart`, the guard releases the port
     synchronously before spawning the new binary so restarts hand over cleanly
     with zero race conditions.
  2. **Never Auto-Spawn Floating HUD on Errors & Respect Explicit Hide:**
     `FsmEvent::Fault` emits `AssistantState::Error` without emitting
     `StateEffect::ShowCompanionOnly`, preventing a dismissed red HUD from
     reappearing repeatedly. Clicking `×` (`hide_floating_orb`) or saying
     `"{Jarvis}, hide"` immediately unmaps (`hide()`) and destroys the floating
     orb, marks `hud_dismissed = true` for the current awake session (cleared
     only on explicit `ShowHud` / fresh wake from `Sleeping`), and clears any
     stale `Error` state back to `Sleeping`.
- **Why:** Eliminates duplicate Jarvis instances (which caused double voices,
  double HUDs, and cross-instance speaker feedback loops) and ensures dismissing
  the floating HUD always stays dismissed.

## D-09: Windows Runtime Hardening, Diagnostics Log, Visible WebView2 & Real Windows Launch CI
- **Decision:**
  1. Never shrink background thread stacks below the OS default on Windows (remove
     `256 KB` caps on Windows COM `jarvis-media-gate` and Winsock
     `jarvis-single-instance` threads so audio/AV hooks never trigger
     `STATUS_STACK_OVERFLOW`).
  2. Write structured runtime and panic diagnostics to `<data_dir>/jarvis.log`
     (truncated cleanly per launch) and show a native Windows `MessageBoxW` error
     dialog on fatal startup failure instead of failing silently under
     `windows_subsystem = "windows"`.
  3. Bundle WebView2 using `embedBootstrapper` with `silent: false` in
     `tauri.conf.json` so Windows 10 machines missing Edge WebView2 install it
     visibly and reliably.
  4. Add a real Windows launch smoke test on GitHub Actions (`windows-latest`)
     that executes `jarvis.exe`, verifies it stays alive, binds loopback ports
     `47892` and `47893`, writes `config.json` and `jarvis.log`, and enforces
     single-instance handoff before any release ships.
- **Why:** Guarantees Windows builds are verified end-to-end as real running
  executables (not just unit tests) and ensures any startup failure is immediately
  diagnosable.
