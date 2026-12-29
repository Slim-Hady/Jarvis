# Module: `core-fsm` — Implementation Spec

**Code Path:** `src-tauri/src/{state.rs, config.rs, window.rs, commands.rs, lib.rs}`  
**Traces To:** `US-01`, `US-02`, `US-22`, `US-23` (`FR-01`, `FR-02`, `FR-31`, `FR-32`, `FR-40`, `FR-41`)

## Responsibilities
1. **Authoritative Finite State Machine (`state.rs`):**
   - Owns the single assistant state: `Sleeping`, `Listening`, `Thinking`,
     `Clarifying`, `Confirming`, `Executing`, `Idea`, `NoIdea`, `Speaking`,
     `Error`.
   - Broadcasts every transition to all UI windows via `assistant:state`.
   - Guarantees instant cancel/stop from any active state back to `Sleeping`.
2. **Configuration & Asset Discovery (`config.rs`):**
   - Reads/writes `~/.local/share/jarvis/config.json` (Windows:
     `%APPDATA%/jarvis/config.json`). **Never stores secrets.**
   - Auto-seeds `characters/default-buddy/` on first run.
   - Dynamically scans `characters/`, `voices/`, and `models/kws/` so users can
     add/swap packs with zero code changes.
3. **Background Lifecycle & Tray (`window.rs`):**
   - Manages the system tray menu (*Open Settings*, *Toggle Wake Word*,
     *Turn Off / Quit*).
   - When `run_in_background == true`, closing `main` hides it to tray.
   - When `run_in_background == false` or **Turn Off / Quit** is clicked,
     stops all audio/TTS threads cleanly and exits the process completely.
   - Controls showing/hiding the transparent `companion` window on state
     transitions without forcing `main` open.
4. **IPC Commands (`commands.rs`):**
   - `get_snapshot()`, `update_config(patch)`, `set_wake_word_enabled(bool)`,
     `trigger_push_to_talk()`, `stop_assistant()`, `preview_state(state)`,
     `open_assets_folder(kind)`, `quit_app()`.

## Test Plan
- Unit tests for all valid/invalid FSM transitions and cancel-from-any-state.
- Unit tests for `config.json` round-trip, default seeding, folder discovery,
  and greeting template formatting (`"Hey, {user}, how are you doing?"`).
- Manual check on Pop!_OS: turning `run_in_background` OFF and closing `main`
  leaves zero running `jarvis` processes.
