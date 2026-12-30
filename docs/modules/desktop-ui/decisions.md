# Module: `desktop-ui` — Design Decisions

All design decisions agreed for the `desktop-ui` module (`src/{main.tsx,types.ts,components/*,main/*,companion/*}`).

---

## D-01: Single Frontend Bundle Routed by Tauri Window Label
- **Decision:** Both `main` and the optional floating orb (`companion`) load
  the same React + TS Vite build; `src/main.tsx` checks
  `getCurrentWindow().label` to mount `MainApp` or `CompanionApp`.
- **Why:** Shared `JarvisOrb` component, shared types, single `pnpm build`
  step, zero duplicated frontend configuration.

## D-02: Desktop-First Experience with Vector HUD Core
- **Decision:** Present Jarvis as a clean voice-first desktop application using
  a T3 Code-inspired zinc-dark palette (`#09090b` / `#0e0e11` / `#131316`) and
  a vector orbital HUD core (`JarvisOrb`) with radial voice waves.
- **Why:** Keeps the interface fast, cohesive, distraction-free, and free of
  third-party art dependencies.

## D-03: Collapsible Left Sidebar (`FR-33`)
- **Decision:** Give the left navigation sidebar a built-in collapse toggle in
  its header and a matching reopen toggle in the main content toolbar when
  collapsed.
- **Why:** Lets users focus purely on the Home HUD orb or Settings without
  wasting horizontal space.

## D-04: Optional Floating Desktop HUD Orb — Drag, Resize & Wayland Layer-Shell (`FR-35`)
- **Decision:** Keep the standalone floating desktop orb disabled by default
  (`floating_orb_enabled: false`), summonable anytime via Settings or the
  `"{assistant}, appear"` voice command. Support free mouse drag-and-drop
  anywhere on screen, dual mouse resizing (hover rim handle + scroll wheel,
  `120–420 px`), double-click to open the main app (single click ignored so
  dragging never stops Jarvis), and persist `(orb_x, orb_y, orb_size)` in
  `config.json`. On Pop!_OS COSMIC Wayland, dynamically bind
  `libgtk-layer-shell.so.0` anchored `TOP | LEFT` with live margins so the
  orb stays completely borderless while moving freely.
- **Why:** Gives full Iron Man HUD freedom on Wayland and Windows without
  compositor frames or accidental clicks.
