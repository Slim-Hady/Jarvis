# Module: `voice-shortcuts` — Implementation Spec

**Code Path:** `src-tauri/src/shortcuts.rs` + `src-tauri/src/audio/{wake_word.rs, mod.rs}` + `src/main/components/ShortcutsTab.tsx`  
**Traces To:** `US-22`, `US-23`, `US-24`, `US-27` (`FR-08`, `FR-13`, `FR-31`, `FR-35`, `FR-37`, `FR-41`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/voice-shortcuts/decisions.md)

---

## 1. Data Contract (`src-tauri/src/shortcuts.rs`)

```rust
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShortcutAction {
    Builtin { action: BuiltinAction },
    OpenApp { command: String, #[serde(default)] args: Vec<String> },
    OpenUrl { url: String },
    ShellCommand { command: String },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinAction {
    ShowHud,
    HideHud,
    OpenMainWindow,
    Sleep,
    TurnOff,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceShortcut {
    pub id: String,
    pub name: String,
    pub phrase: String,
    pub action: ShortcutAction,
    pub reply_template: String,
    pub enabled: bool,
    pub builtin: bool,
}
```

### Default Built-In Shortcuts (All Editable)

| ID | Name | Default Phrase | Action | Default Reply |
| --- | --- | --- | --- | --- |
| `builtin_appear` | Show HUD Orb | `{ASSISTANT} APPEAR` | `Builtin(ShowHud)` | `I'm right here, {user}.` |
| `builtin_hide` | Hide HUD Orb | `{ASSISTANT} HIDE` | `Builtin(HideHud)` | *(silent)* |
| `builtin_sleep` | Go to Sleep | `{ASSISTANT} SLEEP` | `Builtin(Sleep)` | `Going to sleep, {user}.` |
| `builtin_turn_off` | Turn Off Completely | `{ASSISTANT} TURN OFF` | `Builtin(TurnOff)` | *(exits immediately)* |

---

## 2. Awake-Only Local STT & Fuzzy Matching Pipeline (`FR-03`, `FR-37`)

1. **While `Sleeping`:** Only the wake-word engine (`OpenWakeWord` or custom
   `SherpaKwsEngine`) scores microphone audio. Voice shortcuts do **not** run
   while sleeping, preventing false triggers during normal conversation.
2. **While `Listening`:**
   - **Primary engine (Silero VAD + Moonshine Base `int8`):**
     - `Silero VAD` (`models/stt/silero_vad.onnx`, 643 KB) detects speech
       boundaries in real time (`min_silence_duration = 0.30s`).
     - The instant a speech segment ends, `Moonshine Base (int8)`
       (`models/stt/sherpa-onnx-moonshine-base-en-int8/`) transcribes it on CPU
       in ~100–160 ms via our bundled `libsherpa-onnx-c-api.so`.
     - `match_transcript_to_shortcut()` normalizes the transcript (strips
       punctuation, filler words) and runs exact + word-level Levenshtein fuzzy
       matching against every enabled shortcut phrase (and also checks if the
       user repeated the wake phrase → `"I am here with you, {user}."`).
   - **Automatic Fallback:** If `models/stt/` is not downloaded yet, falls back
     to the labeled Sherpa-ONNX KWS spotter automatically so existing setups
     never break.
3. **Truthful Execution (`FR-13`) & Persistent Listening:**
   - `execute_shortcut_action()` verifies that the OS application/URL/shell
     command actually started (returning an actionable error on failure).
   - On verified success, Jarvis speaks `reply_template` (expanding `{user}`
     and `{assistant}`, e.g. `"Terminal opened, Sir."`) and remains in
     `Listening`, resetting the awake-idle reminder timer.
   - `Builtin(ShowHud)` displays the floating HUD orb immediately even when
     `floating_orb_enabled` is OFF; `Builtin(HideHud)` hides it.
   - `Builtin(Sleep)` transitions back to `Sleeping` (after speaking its
     optional reply).
   - `Builtin(TurnOff)` runs `shutdown_app_from_background_thread` for a full
     exit with zero background process.

---

## 3. Configurable Awake-Idle Reminder

- `AppConfig::awake_reminder_minutes: u32` (default `30`, `0` = disabled).
- A lightweight background timer checks every 15 seconds while in `Listening`.
- If no wake/shortcut activity occurred for `awake_reminder_minutes`, Jarvis
  speaks:
  `"I've been awake for a while, {user}. Say '{sleep_phrase}' whenever you'd like me to rest."`
  and resets the idle timer.

---

## 4. Verification & Tests
- `default_shortcuts_use_assistant_name_and_valid_ids`
- `open_app_fails_truthfully_for_nonexistent_binary`
- `live_native_kws_distinguishes_multiple_labeled_shortcuts` (verifies
  `"JARVIS APPEAR"`, `"JARVIS TURN OFF"`, and `"TERMINAL ON"` each return
  their exact shortcut ID)
- `pnpm build` passes with tabbed Settings (`Identity`, `Voice & Audio`,
  `Shortcuts`, `Desktop & Power`).
