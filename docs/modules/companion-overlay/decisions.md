# Module: `companion-overlay` — Design Decisions

## D-01: Folder-Based Character Packs (`characters/<id>/`)
- **Decision:** Auto-discover characters from `characters/<id>/character.json`
  rather than hardcoding sprites in source code.
- **Why:** Allows shipping a 100% open-source original `default-buddy` in Git
  while letting users drop personal characters (e.g., Itachi, Iron Man, custom
  Lottie packs) locally and switch with 1 click.

## D-02: Only `states.idle` Is Mandatory
- **Decision:** If a custom character pack only supplies `idle`, missing
  states fall back to `idle` combined with built-in overhead badges (mic ring,
  thought cloud, lit/unlit lamp).
- **Why:** Keeps creating custom packs effortless while guaranteeing every
  safety/mic/status cue remains unmistakably visible (`FR-02`, `FR-17`).
