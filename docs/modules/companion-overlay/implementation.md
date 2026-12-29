# Module: `companion-overlay` — Implementation Spec

**Code Path:** `src/{main.tsx, types.ts, companion/*, main/*}`  
**Traces To:** `US-01`, `US-02`, `US-23`, `US-24` (`FR-02`, `FR-17`, `FR-32`, `FR-33`, `FR-34`, `FR-41`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/companion-overlay/decisions.md)

---

## 1. File Breakdown

```text
src/
├── main.tsx                        # Routes by window label: "companion" vs "main"
├── types.ts                        # Shared TS types matching Rust FSM, Config & Assets
├── companion/
│   ├── CompanionApp.tsx            # Transparent root, subscribes to "assistant:state"
│   ├── CharacterRenderer.tsx       # Renders SVG / GIF / PNG / WebP / Lottie / SpriteSheet
│   ├── StatusBadges.tsx            # Mic ring, thought cloud, lamp ON/OFF, greeting, Stop/Settings
│   └── companion.css               # Transparent body, animations, pixelated rendering
└── main/
    ├── MainApp.tsx                 # Full Control Workspace (US-01 Settings & Controls)
    └── main.css                    # Clean dark desktop settings UI
```

---

## 2. `character.json` Pack Contract

```json
{
  "name": "Itachi",
  "version": "1.0",
  "format": "image",
  "width": 160,
  "height": 160,
  "pixelated": true,
  "states": {
    "idle": "idle.gif",
    "listening": "listening.gif",
    "thinking": "thinking.gif",
    "speaking": "speaking.gif",
    "idea": "idea.gif",
    "no_idea": "no_idea.gif"
  }
}
```

- Uses Tauri's `convertFileSrc` (with asset protocol scoped strictly to
  `$APPDATA/jarvis/characters/**`) to load local character pack files safely.
- When `"pixelated": true`, applies `image-rendering: pixelated` so pixel-art
  sprites (e.g., Itachi) stay crisp with zero blur.

---

## 3. UI Controls in `MainApp.tsx` (`US-01`)
1. **Activation & Identity:**
   - **Wake-Word Listening** toggle (OFF by default) + live mic status badge.
   - **Assistant Name** (`Jarvis`), **Wake Phrase** (`HEY JARVIS`), **Your
     Name** (`Sir` / `Hady`), **Greeting Preview** (`"Hey, Hady, how are you
     doing?"`).
   - **Push-to-Talk** button + shortcut display (`Alt+Space`).
2. **2D Companion Character:**
   - Dropdown of all discovered folders in `characters/` (`default-buddy`,
     `itachi`, etc.).
   - **Open Characters Folder** + **Refresh** buttons.
3. **Offline Voice (TTS) & Wake Model:**
   - Dropdown of all discovered Piper voices in `voices/` (`en_US-ryan-medium`).
   - **Download Default Voice & Wake Model** button (with progress bar).
   - **Test Greeting** + **Open Voices Folder** buttons.
4. **Power & Background:**
   - **Run in Background (Tray)** toggle.
   - **Start on Login** toggle.
   - Explicit red **Turn Off / Quit Jarvis** button.
5. **Live Companion State Preview:**
   - One-click buttons for `Listening`, `Thinking`, `Idea (Lamp ON)`,
     `NoIdea (Lamp OFF)`, `Speaking`, and `Sleeping`.

---

## 4. Verification & Tests
- `pnpm build` (`tsc && vite build`) passes with zero errors under strict TS.
- Manual Pop!_OS checks:
  - `companion` window renders with transparent background and zero title bar.
  - Clicking **Thinking** shows thought cloud; **Idea** turns lamp ON;
    **NoIdea** turns lamp OFF; **Stop** hides companion immediately.
  - Dropping `characters/itachi/` and clicking **Refresh** loads Itachi with
    crisp pixel rendering.
