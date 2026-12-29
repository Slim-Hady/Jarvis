# Module: `core-fsm` — Design Decisions

All design decisions agreed for the `core-fsm` module (`src-tauri/src/{state,config,window,commands,lib}.rs`).

---

## D-01: Single Authoritative Finite State Machine in Rust
- **Decision:** Only `core-fsm` in Rust owns and mutates `AssistantState`.
  Both frontend windows (`companion` and `main`) are purely reactive to
  emitted `assistant:state` IPC events.
- **Why:** Guarantees the 2D companion animation, microphone indicator, and
  real backend behavior can never disagree or fake a state.

## D-02: Dual-Window Lifecycle — Overlay-Only Wake (`FR-32`)
- **Decision:** Run two Tauri windows in one binary: `main` (full Control
  Workspace) and `companion` (transparent floating 2D character).
- **Behavior:** Saying the wake phrase wakes **only** the `companion` window;
  `main` stays hidden in the system tray until explicitly opened via tray,
  companion Settings button, or hotkey.
- **Why:** Quick voice commands should never interrupt the user's workspace
  with a full settings window.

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

## D-06: Folder-Driven Asset Discovery (`FR-26`, `FR-33`)
- **Decision:** `config.rs` dynamically scans `~/.local/share/jarvis/`
  (`%APPDATA%/jarvis/` on Windows) for `characters/`, `voices/`, and
  `models/kws/`, and auto-seeds `characters/default-buddy/` on first run.
- **Why:** Users can drop in new characters (e.g., Itachi) or new Piper
  voices and switch in 1 click without touching code.

## D-07: Zero Secrets in `config.json` (`FR-23`)
- **Decision:** `config.json` stores only non-sensitive settings and everyday
  defaults. API keys and tokens are forbidden in `config.json` and logs.
