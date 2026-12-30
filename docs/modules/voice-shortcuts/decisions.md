# Module: `voice-shortcuts` — Design Decisions

All design decisions agreed with the user for the `voice-shortcuts` module.

---

## D-01: Local Silero VAD + NVIDIA Parakeet TDT 0.6B v2 (`int8`) STT + Fuzzy Matching (`FR-03`, `FR-37`)
- **Decision:** While sleeping, OpenWakeWord (`hey_jarvis_v0.1.onnx`, `< 1%`
  CPU) listens for the wake phrase. Once awake (`Listening`), use **Silero
  VAD** (`silero_vad.onnx`, 643 KB) + **NVIDIA Parakeet TDT 0.6B v2 (`int8`)**
  offline STT in-process via our bundled `libsherpa-onnx-c-api.so` (falling
  back to Moonshine Base or Sherpa-ONNX KWS if Parakeet is not downloaded),
  paired with a smart fuzzy/phonetic matcher against all enabled built-in and
  custom shortcuts.
- **Why:** Small models (`3.3M` KWS and `61M` Moonshine Base) misheard short
  accented commands like `"Jarvis show"` as `"Love is true"` / `"Jarvis Chu"`.
  Parakeet TDT 0.6B v2 (`600M`, #1 English ASR on HuggingFace) delivers near-
  human accuracy across accents in ~100–150 ms locally on CPU with zero cloud
  dependency, and keeps the STT interface pluggable for Groq Whisper later.

## D-02: Awake-Only Command Execution & Persistent Listening
- **Decision:** All shortcuts (both built-in and user-defined) listen **only**
  while Jarvis is awake (`Listening`). After saying the wake phrase once,
  Jarvis remains in `Listening` across commands until put to sleep or turned
  off.
- **Why:** Zero false triggers while sleeping, and natural multi-command usage
  without repeating `"Hey Jarvis"` before every action.

## D-03: Siri-Style Editable Defaults (`Appear` / `Hide` / `Sleep` / `Turn Off`)
- **Decision:** Ship 4 built-in shortcuts with clean defaults
  (`"{assistant}, appear"`, `"{assistant}, hide"`, `"{assistant}, sleep"`,
  `"{assistant}, turn off"`), all editable by the user plus a 1-click **Reset
  Defaults** option.
- **Why:** Out-of-the-box polish with total personalization of every spoken
  phrase.

## D-04: Configurable Awake-Idle Reminder (`30 min` Default)
- **Decision:** Add `awake_reminder_minutes` (default `30`, `0` = off) in
  Settings. When Jarvis stays awake without activity past that limit, it
  gently reminds the user they can put it to sleep.
- **Why:** Prevents accidentally leaving the assistant awake indefinitely while
  keeping the user in full control (never silently sleeping without notice).

## D-05: Tabbed Settings Layout
- **Decision:** Organize Settings into 4 focused tabs (`Identity`,
  `Voice & Audio`, `Shortcuts`, `Desktop & Power`) while keeping the main
  left sidebar minimal (`Home`, `Settings`).
- **Why:** Scales cleanly as Models, Skills, and Defaults are added in future
  milestones without becoming a cluttered scroll wall.
