# Jarvis — UI/UX Specification

This document defines the user interface, interaction model, and visual
behavior for Jarvis (or any custom name chosen by the user, e.g., "Ivy").
It aligns with [requirements.md](file:///home/mohamedhady/coding/jarvis/docs/product/requirements.md)
and [user-stories.md](file:///home/mohamedhady/coding/jarvis/docs/product/user-stories.md).

---

## 1. Desktop-First Architecture + Optional Floating HUD Orb

Jarvis is a **desktop-first voice application** backed by a single Rust runtime
in Tauri v2, with one optional floating desktop surface:

1. **Main Desktop App (`main` window)**
   - **Purpose:** Clean, distraction-free workspace for talking with Jarvis,
     viewing live status, managing conversations/activity, and configuring
     settings.
   - **Visual Language:** Ultra-clean zinc-dark palette (`#09090b` canvas,
     `#0e0e11` sidebar, `#131316` surfaces, hairline borders, `#38bdf8` HUD
     cyan accent).
   - **Collapsible Sidebar (`FR-33`):**
     - Left navigation rail (`Home`, `Settings`, and future `Chat`, `Activity`,
       `Skills`, `Providers`) plus compact live mic/state indicators and a
       **Quit** action.
     - Includes an explicit **Collapse Sidebar** button in the sidebar header
       and an **Open Sidebar** button in the content toolbar whenever the
       sidebar is collapsed.
   - **Home View (Orbital HUD):**
     - Centered holographic **HUD orbital core** (`JarvisOrb`) with rotating
       concentric rings, 32 radial voice-waveform bars, and expanding sonar
       rings that animate when listening or speaking.
     - Clicking the orb activates Push-to-Talk when sleeping or immediately
       stops speech/listening when active.
     - Minimal status readout (`STANDBY`, `LISTENING`, `SPEAKING`, `THINKING`,
       etc.) and a one-click offline-asset download card if voice or wake
       models are missing.
   - **Settings View (Top-to-Bottom Vertical List):**
     - **Identity:** Assistant name, wake phrase, user display name, greeting
       template.
     - **Voice & Audio:** Wake-word toggle, microphone input device selector,
       offline voice selector, test greeting, model download & folder actions.
     - **Desktop & Power:** **Floating HUD orb on desktop** toggle (OFF by
       default), **Run in background** toggle, **Start on login** toggle, and
       explicit **Turn Off / Quit** button (`FR-41`).
   - **Background Mode (`FR-32`, `FR-41`):**
     - When **Run in background** is ON, closing the `main` window hides it to
       the system tray while keeping voice wake-word active.
     - Clicking the system tray icon reopens `main` at any time.
     - When **Run in background** is OFF (or **Turn Off / Quit** is clicked),
       all audio streams, wake-word threads, and windows stop completely with
       zero lingering processes.

2. **Optional Floating HUD Orb (`companion` window — OFF by Default, `FR-35`)**
   - **Purpose:** Standalone, frameless, transparent, always-on-top desktop
     mirror of the Home HUD orbital circle (`220 × 220 px`) for users who want
     a floating visual indicator while the main app is closed in the tray.
   - **Opt-In Rule:** Strictly **disabled by default** (`floating_orb_enabled:
     false`). When disabled, voice activation works cleanly in the background
     without opening any floating desktop window.
   - **Interaction when enabled:**
     - Appears on wake and hides automatically when Jarvis returns to
       `Sleeping` or is stopped.
     - Clicking the orb stops speech/listening immediately; dragging moves it
       where supported by the compositor.

---

## 2. State Machine & Visual Cues (`FR-02`, `FR-34`)

Both the Home HUD orbital core and the optional Floating HUD Orb render the
exact same reactive `JarvisOrb` component driven directly by Rust `core-fsm`
events—they never fake completion:

| State | Trigger | Orbital HUD Cue |
| --- | --- | --- |
| `sleeping` | Idle / standby | Dim cyan rings (`65%`), idle rotation, waveform quiet |
| `listening` | Wake phrase or Push-to-Talk | Bright cyan core pulse, faster mid-ring, soft radial wave motion |
| `thinking` | Waiting on model / planning | Violet core accent (`#a78bfa`), accelerated orbital rotation |
| `idea` | Verified result / ready | Warm gold accent (`#facc15`) |
| `speaking` | Streaming TTS response | Active cyan core + energetic 32-bar radial voice waveform + 3 expanding sonar rings |
| `no_idea` / `error` | Cannot solve, blocked, or failed | Red accent (`#f87171`) + clear error readout in main window |

---

## 3. Customizable Assistant Identity (`FR-31`)

- Default name: **Jarvis** (wake phrase: `"HEY JARVIS"`).
- Default user title: **Sir** (editable to any name, e.g., **Hady**, for
  greetings like *"Hey, Hady, how are you doing?"*).
- Renaming the assistant updates the configured wake phrase, window titles,
  sidebar branding, system tray tooltip, and assistant system prompt.

---

## 4. Technical Implementation Notes (Tauri v2 + OS Realities)

- **Multi-window Tauri v2 setup:**
  - `main`: standard desktop window (`980 × 680`, visible on launch, hides to
    tray on close when `run_in_background == true`).
  - `companion`: optional `220 × 220` transparent frameless window (`visible:
    false`, shown on wake **only** when `floating_orb_enabled == true`).
  - Rust emits typed `assistant:state` and `config:updated` events
    (`tauri::Emitter`) so both surfaces stay 100% in sync.
- **Linux Wayland (Pop!_OS COSMIC) & Windows notes:**
  - On Windows and X11, the optional floating orb anchors cleanly at the bottom
    right of the active monitor.
  - On Wayland compositors that restrict global window coordinates, positioning
    falls back gracefully to compositor placement without blocking voice
    execution.
- **Performance & Privacy:**
  - When `wake_word_enabled == false` and Push-to-Talk is idle, the microphone
    capture stream is completely closed (`0%` mic access).
  - Unmistakable mic and state indicators remain visible in the desktop app
    whenever audio capture is active.
