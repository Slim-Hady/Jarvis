# Module: `companion-overlay` — Design Decisions

All design decisions agreed for the `companion-overlay` module (`src/{main.tsx,types.ts,companion/*,main/*}`).

---

## D-01: Single Frontend Bundle Routed by Tauri Window Label
- **Decision:** Both `companion` and `main` windows load the same React + TS
  Vite build; `src/main.tsx` checks `getCurrentWindow().label` to mount
  `CompanionApp` or `MainApp`.
- **Why:** Shared types, single build step (`pnpm build`), zero duplicated
  frontend config.

## D-02: Folder-Driven Swappable 2D Character Packs (`FR-33`)
- **Decision:** Auto-discover characters from `characters/<pack-id>/character.json`
  supporting `"image"` (GIF/WebP/PNG/SVG), `"lottie"`, and `"spritesheet"`,
  with an optional `"pixelated": true` flag for crisp pixel-art sprites.
- **Open-Source Hygiene:** Ship only an original open-source `default-buddy`
  in Git. Personal/third-party characters such as **Itachi**
  (`ygor-farias.itch.io/itachi-uchiha`) or **Iron Man** load strictly from the
  user's local `characters/` folder and are never committed to Git.

## D-03: Minimal Pack Fallback + Mandatory Visual Cues (`FR-02`, `FR-17`, `FR-34`)
- **Decision:** Only `states.idle` is required in `character.json`. Missing
  states fall back to `idle` combined with built-in overhead badges:
  - `Listening` → glowing active mic ring + greeting bubble.
  - `Thinking` → thought cloud (`"Thinking..."`).
  - `Idea` → lightbulb/lamp ON.
  - `NoIdea` / `Error` → lightbulb/lamp OFF + brief error note.
  - `Speaking` → speech wave + instant **Stop** button.
- **Why:** Anyone can drop a single image/GIF and still get unmistakable mic,
  thinking, lamp, and stop feedback.

## D-04: Pop!_OS 26.04 (COSMIC Wayland) Positioning & Future Choreography (`FR-35`)
- **Decision:** Default companion size is `200 × 240 px`, anchored
  bottom-right and draggable where supported. On Linux Wayland (COSMIC),
  support overlay layer-shell where available with graceful in-place fallback
  when global window positioning is restricted.
- **Truthfulness Rule:** Future interactive movement (e.g., gliding to Firefox
  to "click" it) is synchronized with real backend execution and never plays
  a fake success state when the backend fails.
