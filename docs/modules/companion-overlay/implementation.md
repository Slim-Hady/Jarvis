# Module: `companion-overlay` — Implementation Spec

**Code Path:** `src/{main.tsx, types.ts, companion/*, main/*}`  
**Traces To:** `US-01`, `US-02`, `US-23`, `US-24` (`FR-02`, `FR-17`, `FR-32`, `FR-33`, `FR-34`, `FR-41`)

## Responsibilities
1. **Window Routing (`src/main.tsx`):**
   - Inspects the Tauri window label (`"companion"` vs `"main"`) and mounts
     `CompanionApp` or `MainApp`.
2. **Floating 2D Companion (`src/companion/`):**
   - Transparent, frameless, skip-taskbar overlay window.
   - `CharacterRenderer.tsx` renders any character pack from `characters/`:
     - `"image"` (GIF / WebP / PNG / SVG, with optional `"pixelated": true`
       for pixel art such as Itachi).
     - `"lottie"` (`.json` animation).
     - `"spritesheet"` (horizontal PNG strip with frame size & FPS).
   - `StatusBadges.tsx` renders clear state cues even for minimal packs:
     - `Listening`: active mic ring + greeting bubble.
     - `Thinking`: thought cloud (`"Thinking..."`).
     - `Idea`: lit lightbulb/lamp.
     - `NoIdea`: dimmed/off lamp + error note.
     - `Speaking`: speech wave + instant **Stop** control.
   - Clicking the character toggles quick controls: **Stop** and **Settings**.
3. **Control Workspace (`src/main/MainApp.tsx`):**
   - Wake-Word ON/OFF toggle, Wake Phrase & User Name (`Sir`/`Hady`) inputs,
     Push-to-Talk button & shortcut.
   - Character picker (lists all folders in `characters/`) + **Open Folder** +
     **Refresh**.
   - Voice picker (lists all folders in `voices/`) + **Download Default Assets**
     + **Test Greeting**.
   - **Run in Background** toggle + explicit **Turn Off / Quit** button.
   - State preview buttons (`Listening`, `Thinking`, `Idea`, `NoIdea`,
     `Speaking`, `Sleep`).

## Test Plan
- `pnpm build` passes with strict TypeScript (`tsc && vite build`).
- Manual test on Pop!_OS: verify default buddy renders transparently, drop
  custom `characters/itachi/` pack, click Refresh, switch to Itachi, and
  verify crisp pixel rendering + all status badges.
