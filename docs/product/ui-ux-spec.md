# Jarvis — UI/UX Specification

This document defines the user interface, interaction model, and visual
behavior for Jarvis (or any custom name chosen by the user, e.g., "Ivy").
It aligns with [requirements.md](file:///home/mohamedhady/coding/jarvis/docs/product/requirements.md)
and [user-stories.md](file:///home/mohamedhady/coding/jarvis/docs/product/user-stories.md).

---

## 1. Dual-Surface Architecture

Jarvis uses **two coordinated UI surfaces** backed by a single Rust runtime in
Tauri v2:

1. **Floating 2D Companion Overlay (`companion` window)**
   - **Purpose:** Lightweight, always-on-top, frameless, transparent 2D
     animated character that lives on the user's desktop.
   - **Default behavior:** When Jarvis runs in the background (system tray) and
     the user says the wake phrase (e.g., `"Hey Jarvis"` or `"Hey Ivy"`),
     **only the companion overlay wakes up**—the full application window stays
     hidden so the user's workflow is not disrupted.
   - **Click-through:** Transparent areas around the character ignore mouse
     events so the user can keep working normally. Clicking the character
     itself opens quick controls (push-to-talk, cancel, open full app, mute).
   - **Compact speech/status bubble:** Appears directly above/beside the
     character for brief transcripts, clarifying questions, or one-click
     sensitive-action confirmations.

2. **Full Desktop GUI (`main` window)**
   - **Purpose:** Complete workspace for longer conversations, settings,
     configuration, and auditing.
   - **How to open:** Click the system tray icon, click "Open Full App" on the
     companion, press a global shortcut, or ask by voice ("Open settings").
   - **Primary sections:**
     - **Chat:** Full multi-turn text/voice conversation, push-to-talk bar,
       language switcher, and English-practice controls.
     - **Activity Log:** Chronological record of requested tasks, actions
       taken, confirmations, and verified outcomes (`FR-16`).
     - **Companion Studio:** Preview the 2D character, switch between built-in
       and user-uploaded character packs, test states/emotions, and toggle
       overlay behavior (`FR-33`, `FR-34`).
     - **Skills & Integrations:** Inspect, enable/disable, remove skills, and
       manage per-skill capability grants (`FR-18`–`FR-20`).
     - **Models & Providers:** Configure OpenCode (Free/Go), Groq, Gemini, and
       local models (e.g., Qwen 3.5 4B), test connections, and view remote
       data-flow indicators (`FR-22`–`FR-25`).
     - **Settings:** Assistant name & wake phrase (`FR-31`), **Run in
       Background** toggle, **Start on Login** toggle, explicit **Turn Off /
       Quit** button (`FR-41`), microphone/privacy controls, STT/TTS engines,
       and language packs.

---

## 2. Companion State Machine & Visual Cues

The 2D companion is driven directly by Rust backend state events—it never fakes
completion. Every state maps to a clear animation + optional overhead badge:

| State / Emotion | Trigger | Visual Cue |
| --- | --- | --- |
| `sleeping` / `hidden` | Idle in background (tray) | Minimized or docked quietly at screen edge |
| `listening` | Wake word or push-to-talk active | Alert pose + unmistakable active mic ring/wave |
| `thinking` | Waiting on model / planning | Thought cloud above character with `"Thinking..."` |
| `idea` / `success` | Found answer/plan or verified action | **Lightbulb/lamp appears and lights up** + happy pose |
| `no_idea` / `error` | Cannot solve, blocked, or action failed | **Lamp dims/turns off** + puzzled/sad pose + brief error note |
| `working` / `moving` | Executing a local or browser action | Glides toward target (when supported) + tap/click animation |
| `confirming` | Sensitive operation pending approval | Pauses with compact confirmation card (Target + Change + Confirm/Cancel) |
| `speaking` | Streaming TTS response | Subtle talking animation + one-click Stop button |
| `happy` / `laughing` / `sad` | Conversational tone or user feedback | Expressive reaction animations driven by response metadata |

---

## 3. Interactive Choreography ("Alive" Desktop Feel)

When the user asks for an action—e.g., *"Open Firefox"* or *"Click login in
the browser"*:

1. **Backend executes the real action reliably** (via OS launcher, browser
   integration, or accessibility automation).
2. **Companion performs synchronized visual choreography:**
   - **If target coordinates are known** (e.g., Firefox icon on the dock or a
     browser button on X11 / Windows): the companion glides smoothly to the
     target coordinates and plays a short `"click"` / `"tap"` animation.
   - **During browser workflows:** the companion stays near the active browser
     window/edge, visually showing each step (`thinking` → `moving` → `click` →
     `confirming` → `lamp on`).
   - **Graceful fallback:** If target coordinates are unavailable (app not on
     dock, headless action, or Wayland compositor restrictions), the companion
     plays the action animation in place or glides toward the newly opened
     window once detected.
   - **Truthfulness rule:** If the backend action fails, the animation
     transitions immediately to `no_idea` / `error` (lamp off) and never plays
     a fake success state.

---

## 4. Custom 2D Character Pack Format (`FR-33`)

Users get a **built-in default 2D character** and can upload their own via a
simple folder or `.zip` character pack containing a `character.json` manifest:

```json
{
  "name": "Default Buddy",
  "version": "1.0",
  "author": "Jarvis",
  "format": "lottie",
  "size": { "width": 140, "height": 140 },
  "states": {
    "idle": "idle.json",
    "listening": "listening.json",
    "thinking": "thinking.json",
    "idea": "lamp_on.json",
    "no_idea": "lamp_off.json",
    "working": "working.json",
    "speaking": "speaking.json",
    "happy": "happy.json",
    "sad": "sad.json",
    "laughing": "laughing.json"
  }
}
```

- **Supported asset formats:**
  - **Lottie (`.json` / `.lottie`)** — recommended for crisp, lightweight
    vector animations.
  - **Animated WebP / GIF / SVG / PNG sprite sheets** — easy for users to
    create and upload without animation tools.
- **Fallback rule:** Only `idle` is strictly required in a custom pack; any
  missing emotion/state automatically falls back to `idle` + standard overlay
  badges (thought cloud, lit/unlit lamp, mic indicator) so simple custom
  avatars still communicate every state clearly.

---

## 5. Customizable Assistant Identity (`FR-31`)

- Default name: **Jarvis** (wake phrase: `"Hey Jarvis"`).
- Default user title: **Sir** (editable to any name, e.g., **Hady**, for
  wake greetings like *"Hey, Hady, how can I help you?"* — shown in the
  companion bubble now and spoken once TTS is added).
- Users can rename the assistant to anything (e.g., **Ivy**, **Nova**,
  **Atlas**) in Settings:
  - Updates the configured wake phrase (e.g., `"Hey Ivy"`).
  - Updates window titles, tray tooltip, and companion labels.
  - Injects the chosen name into the assistant's system prompt so it responds
    naturally to its new name.

---

## 6. Technical Implementation Notes (Tauri v2 + OS Realities)

- **Multi-window Tauri v2 setup:**
  - `main`: regular desktop window (`visible: false` on background startup,
    opened via tray or companion).
  - `companion`: `transparent: true`, `decorations: false`,
    `alwaysOnTop: true`, `skipTaskbar: true`.
  - Rust emits typed state/choreography events (`tauri::Emitter`) to both
    windows so they stay 100% in sync.
- **Linux (Pop!_OS) & Windows positioning realities:**
  - **Windows & Linux X11 (e.g., Pop!_OS 22.04):** Moving the small
    `companion` window to `(x, y)` coordinates works natively via Tauri's
    window positioning APIs, and icon/window locations can be discovered via
    AT-SPI (Linux) / UI Automation (Windows).
  - **Linux Wayland (e.g., Pop!_OS 24.04 COSMIC / GNOME Wayland):** Wayland
    restricts arbitrary global window positioning for security. On Wayland,
    the overlay uses a transparent click-through layer-shell surface where
    supported, or falls back to a corner-anchored companion that animates in
    place.
- **Performance & unobtrusiveness:**
  - When `sleeping`, animation loops pause (`0%` active canvas redraw) to keep
    CPU/GPU and battery usage near zero.
  - Unmistakable microphone indicator is always rendered when listening, even
    if a user uploads a minimal custom avatar.
