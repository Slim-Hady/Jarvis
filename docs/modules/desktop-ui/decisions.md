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

## D-04: Optional Floating Desktop HUD Orb — Lazy Lifecycle, Zero Idle CPU & Layer-Shell (`FR-35`)
- **Decision:** Keep the standalone floating desktop orb disabled by default
  (`floating_orb_enabled: false`), and **dynamically create** the `companion`
  WebView window only when shown and **destroy** it when hidden (saving ~250 MB
  RAM). Pause all SVG animations during both `sleeping` and `listening` (only
  animating while `speaking` / `thinking`) so idle WebKitGTK CPU stays ~0%.
  Support free mouse drag-and-drop anywhere on screen, dual mouse resizing
  (hover rim handle + scroll wheel, `120–420 px`), double-click to open the
  main app, and persist `(orb_x, orb_y, orb_size)` in `config.json`.
- **Why:** Keeps background RAM and CPU near zero while giving full Iron Man
  HUD freedom whenever summoned.

## ADR-UI-06: Zero-WebView Background Tray Mode
- **Decision:** When `run_in_background = true` and the user closes the `main` Control Workspace window, destroy the `main` WebView instead of merely hiding it, intercepting `RunEvent::ExitRequested` (`prevent_exit()`) unless an explicit Quit/Turn Off was requested, and lazily recreating `main` when clicked from the system tray.
- **Why:** A hidden Tauri WebKitGTK window keeps ~310 MB of `WebKitWebProcess` + `WebKitNetworkProcess` RAM resident permanently. Destroying it on close-to-tray cuts idle background footprint by >300 MB while preserving instant wake-word and tray availability.

## ADR-UI-07: Truthful Push-to-Talk Copy Until Global Hotkey Listener Ships
- **Decision:** Home HUD and Settings label `push_to_talk_shortcut` as a saved display label rather than promising an active `Alt+Space` global hotkey. Document real manual activation paths: clicking the Home core / Talk button or system tray → **Push-to-Talk** (`FsmEvent::Wake { source: PushToTalk }`).
- **Why:** `tauri-plugin-global-shortcut` is not enabled and `Alt+Space` is the native Windows window-system menu chord (and a common Linux desktop shortcut). Telling users to press `Alt+Space` when nothing listens for it violates truthful reporting. Real global hotkey binding will land behind an opt-in shortcut picker with a non-colliding default.

## ADR-UI-08: Low-CPU GPU-Composited Orb & Visibility Auto-Pause + Heap Trim
- **Decision:**
  1. Replace the 32 simultaneous per-bar SVG keyframe animations on `JarvisOrb` with lightweight GPU-composited group transforms (1 outer ring, 1 inner ring, 1 subtle pulse — zero 32-element per-frame Skia SVG repaint storm) and auto-pause all animations whenever `document.hidden` is true.
  2. Call `malloc_trim(0)` on Linux after closing the `main` window to tray or ending a Gemini Live session, and configure ONNX Runtime (`OpenWakeWordEngine`) with minimal arena/thread footprint (`intra_threads = 1`, `inter_threads = 1`, `with_memory_pattern(false)`).
- **Why:** Cuts `WebKitWebProcess` `SkiaGPU` CPU from ~16–20% down to ~1–2% while speaking, 0% when hidden/minimized, and returns freed Rust heap pages immediately to the OS.

## ADR-UI-09: Always-Visible Update Controls & Post-Update "What's New" Explanation Modal
- **Decision:** Lift update state into `useJarvisRuntime` so it is active from app launch on every tab. Display:
  1. A top-right **Settings header update bar** showing the installed release number (`vX.Y.Z`), a **Check for Updates** button, a clear **"No update available"** status when current, and an **Update** button when newer builds exist.
  2. A dismissible top update banner (with inline release notes preview) + a persistent Sidebar **Update to vX.Y.Z** button.
  3. A one-time post-update **"Updated to Jarvis vX.Y.Z — What's New"** modal triggered automatically on first launch whenever `config.last_seen_version != app_version`.
- **Why:** Users immediately see their installed version, can check/install updates from the top right of Settings or the Sidebar, and immediately learn what changed after every upgrade.
