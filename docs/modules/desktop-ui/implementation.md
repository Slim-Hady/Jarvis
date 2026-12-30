# Module: `desktop-ui` — Implementation Spec

**Code Path:** `src/{main.tsx, types.ts, components/*, main/*, companion/*}`  
**Traces To:** `US-01`, `US-02`, `US-23`, `US-24` (`FR-02`, `FR-17`, `FR-32`, `FR-33`, `FR-34`, `FR-35`, `FR-41`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/desktop-ui/decisions.md)

---

## 1. File Breakdown

```text
src/
├── main.tsx                        # Routes by window label: "companion" (opt-in orb) vs "main"
├── types.ts                        # Shared TS types matching Rust FSM, Config, Audio Devices & Assets
├── components/
│   ├── JarvisOrb.tsx               # Shared orbital HUD core (32 radial voice bars + 3 sonar rings)
│   └── jarvis-orb.css              # Core ring rotations, state colors, waveform & sonar keyframes
├── companion/
│   ├── CompanionApp.tsx            # Opt-in transparent desktop orb (`floating_orb_enabled == true`)
│   └── companion.css               # Transparent 220x220 frameless root
└── main/
    ├── MainApp.tsx                 # Shell with collapsible sidebar routing Home HUD vs Settings
    ├── useJarvisRuntime.ts         # Custom hook owning all Tauri IPC & live event listeners
    ├── components/
    │   ├── Sidebar.tsx             # Collapsible nav rail, live Mic/State status, Quit
    │   ├── HomeHud.tsx             # Centered JarvisOrb + readout + offline model download card
    │   ├── SettingsView.tsx        # Tabbed Settings (Identity, Voice & Audio, Shortcuts, Desktop & Power)
    │   └── ShortcutsTab.tsx        # Editable built-in commands + custom local CPU voice shortcuts
    └── main.css                    # T3 Code zinc-dark palette, collapsible shell & Settings styles
```

---

## 2. Shared `JarvisOrb` Component Contract (`FR-33`, `FR-34`)

`JarvisOrb` renders a pure vector orbital HUD core (`size`, `state`, `title`,
`onClick`):
- **Concentric rings:** Outer (`26s` CW), Mid (`16s` CCW, speeds up to `5s`
  when active), and Inner (`11s` CW).
- **32 radial voice-waveform bars:** Quiet at `sleeping`, soft pulse at
  `listening`, energetic multi-harmonic oscillation at `speaking`.
- **3 expanding sonar waves:** Visible while `listening` or `speaking`.
- **State palette:**
  - `sleeping`: muted cyan (`rgba(56, 189, 248, 0.65)`)
  - `listening`: bright cyan (`#22d3ee`)
  - `thinking`: violet (`#a78bfa`)
  - `idea`: warm gold (`#facc15`)
  - `speaking`: HUD cyan (`#38bdf8`)
  - `no_idea` / `error`: crimson (`#f87171`)

---

## 3. UI Controls in `MainApp.tsx`

1. **Collapsible Sidebar (`Sidebar.tsx`):**
   - Header includes a collapse toggle button (`sidebarOpen` state in
     `MainApp`).
   - When collapsed, `.content-toolbar` displays an expand button so the user
     can reopen the sidebar anytime.
   - Footer shows live Mic (`On`/`Off`), current FSM state label, and a
     **Quit** button.
2. **Home (`HomeHud.tsx`):**
   - Centered `JarvisOrb` (`size={272}`). Clicking triggers Push-to-Talk when
     sleeping or stops speech/listening when active.
   - Status readout + greeting text.
   - Automatic one-click **Download Default Assets** card when KWS or Piper
     voice assets are missing.
3. **Settings (`SettingsView.tsx` — 4 Tabs):**
   - **Identity:** Assistant name, wake phrase, user display name, greeting
     template, push-to-talk shortcut, and Save action.
   - **Voice & Audio:** Wake-word listening toggle, microphone input device
     dropdown (`pactl` sources), Piper voice dropdown, **Test Greeting**,
     **Download / Update Assets**, and folder shortcuts (`Voices`, `Models`).
   - **Shortcuts (`ShortcutsTab.tsx`):** Siri-style editable built-in voice
     commands (`Appear`, `Hide`, `Sleep`, `Turn Off`) with Reset Defaults,
     plus **+ Add Shortcut** for custom local CPU commands (Open App, Open
     URL, Shell Command, Built-in) with optional `{user}` spoken replies and
     one-click **Test**.
   - **Desktop & Power:** **Auto-show floating HUD orb on wake** toggle (OFF
     by default), **Show quick buttons on Home** toggle, **Awake reminder
     (minutes)** input (default `30`, `0` = off), **Run in background**,
     **Start on login**, and explicit red **Turn Off / Quit** button.
4. **Optional Floating HUD Orb (`CompanionApp.tsx`):**
   - Shown when `floating_orb_enabled` is ON on wake, or anytime the user
     says their `Appear` voice command while awake.
   - Renders `JarvisOrb` scaled dynamically (`100vw × 100vh`, `120–420 px`)
     on a borderless transparent window (using Wayland `gtk-layer-shell`
     anchored `TOP | LEFT` on Pop!_OS COSMIC when `libgtk-layer-shell0` is
     installed).
   - **Drag & Drop:** Drag anywhere on the screen (`move_floating_orb_by` on
     Wayland layer-shell or native `startDragging` on X11/Windows), persisting
     `(orb_x, orb_y)` to `config.json`.
   - **Mouse Resize:** Both mouse scroll wheel over the orb and a subtle
     hover resize handle on the bottom-right rim resize smoothly (`120–420 px`),
     persisting `orb_size` to `config.json`.
   - **Interaction:** Single click does nothing (prevents accidental stops
     while dragging); **double-click** opens the main desktop app.

---

## 4. Verification & Tests
- `pnpm build` (`tsc && vite build`) passes with zero errors under strict TS.
- Manual Pop!_OS checks:
  - Sidebar collapses and reopens cleanly on both Home and Settings.
  - With **Floating HUD orb on desktop** OFF (default), saying `"Hey Jarvis"`
    speaks the greeting and animates the Home orb without opening any
    floating desktop window.
  - Turning **Floating HUD orb on desktop** ON shows only the clean circular
    HUD orb on wake and hides it immediately when saying `"Stop"` or clicking
    the orb.
