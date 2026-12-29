# Module: `core-fsm` — Implementation Spec

**Code Path:** `src-tauri/src/{state.rs, config.rs, window.rs, commands.rs, lib.rs}`  
**Traces To:** `US-01`, `US-02`, `US-22`, `US-23` (`FR-01`, `FR-02`, `FR-31`, `FR-32`, `FR-40`, `FR-41`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/core-fsm/decisions.md)

---

## 1. Data Contracts

### `AssistantState` (`src-tauri/src/state.rs`)
```rust
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssistantState {
    Sleeping,
    Listening { source: ActivationSource, greeting: String },
    Thinking { note: Option<String> },
    Idea { message: String },
    NoIdea { reason: String },
    Speaking { text: String },
    Error { message: String },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ActivationSource {
    WakeWord,
    PushToTalk,
    Preview,
}
```

### `AppConfig` (`src-tauri/src/config.rs` → `config.json`)
```json
{
  "assistant_name": "Jarvis",
  "wake_phrase": "HEY JARVIS",
  "user_display_name": "Sir",
  "greeting_template": "Hey, {user}, how are you doing?",
  "wake_word_enabled": false,
  "run_in_background": true,
  "start_on_login": false,
  "push_to_talk_shortcut": "Alt+Space",
  "active_character": "default-buddy",
  "active_voice": "en_US-ryan-medium"
}
```

---

## 2. State Transition Rules

| Current State | Trigger | Next State | Side Effects |
| --- | --- | --- | --- |
| `Sleeping` | `WakeWord` / `PushToTalk` | `Listening` | Show `companion` window (do NOT open `main`); format greeting; trigger TTS greeting; emit `assistant:state`. |
| `Listening` | TTS starts greeting | `Speaking` | Emit `assistant:state`. |
| `Speaking` | TTS finishes | `Listening` / `Sleeping` | Emit `assistant:state` (in `US-01`, returns to `Listening` briefly or `Sleeping` on dismiss). |
| Any active state | `Stop` / `Esc` / Cancel | `Sleeping` | Immediately stop TTS audio; hide `companion` window; emit `assistant:state`. |
| Any state | `Preview(target)` | `target` | Show `companion` (unless `Sleeping`); emit `assistant:state` for UI testing. |
| Any state | `Quit` | *(process exit)* | Stop mic/KWS thread, stop TTS sink, remove tray, exit `0`. |

---

## 3. IPC Command Contract (`commands.rs`)

| Command | Input | Output | Purpose |
| --- | --- | --- | --- |
| `get_snapshot` | — | `AppSnapshot` | Returns current `AssistantState`, `AppConfig`, discovered characters/voices, and KWS/TTS model readiness. |
| `update_config` | `ConfigPatch` | `AppConfig` | Validates & saves `config.json`, updates wake phrase / shortcut / tray behavior. |
| `set_wake_word_enabled` | `enabled: bool` | `Result<bool, String>` | Starts or completely stops mic capture + CPU KWS thread. |
| `trigger_push_to_talk` | — | `Result<(), String>` | Wakes companion & speaks greeting even when wake-word is OFF. |
| `stop_assistant` | — | `()` | Halts TTS playback immediately, transitions to `Sleeping`, hides `companion`. |
| `preview_state` | `AssistantState` | `()` | Previews any companion state live from Settings. |
| `refresh_assets` | — | `AssetsInventory` | Re-scans `characters/`, `voices/`, and `models/kws/`. |
| `open_assets_folder` | `kind: "characters" \| "voices" \| "models"` | `Result<(), String>` | Opens folder in OS file manager. |
| `quit_app` | — | `()` | Clean full shutdown with zero lingering threads/processes. |

---

## 4. Edge Cases & Error Handling
- **Corrupted `config.json`:** Back up broken file as `config.json.bak` and
  regenerate clean defaults with a clear warning banner (never crash on boot).
- **Double wake trigger while already active:** Ignore `WakeDetected` when
  state is not `Sleeping` so Jarvis doesn't interrupt itself.
- **Missing `active_character` folder:** Automatically fall back to
  `default-buddy` and re-seed it if deleted.

---

## 5. Verification & Unit Tests
- `fsm_wake_from_sleeping_transitions_to_listening`
- `fsm_stop_from_any_active_state_returns_to_sleeping`
- `fsm_ignores_duplicate_wake_while_active`
- `config_roundtrip_and_greeting_formatting` (`"Sir"` → `"Hey, Sir, how are you doing?"`, `"Hady"` → `"Hey, Hady, how are you doing?"`)
- `asset_discovery_finds_custom_character_and_voice_folders`
- Manual Pop!_OS test: `run_in_background = false` + close `main` → `pgrep jarvis` returns empty.
