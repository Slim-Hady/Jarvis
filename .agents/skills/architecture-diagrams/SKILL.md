---
name: architecture-diagrams
description: Create, check, and update Jarvis's C4-PlantUML architecture, FSM, sequence, and data model diagrams whenever code or module designs change. Ensures diagrams stay simple, direct, left-to-right, and synced with the codebase.
---

# Architecture Diagrams Skill

Use this skill whenever you add, modify, or remove a module, container, FSM state, external integration, or data entity in Jarvis.

## Core Rules

1. **Always synced with code:** Before finishing any feature or module implementation, check `docs/architecture/diagrams/puml/` to see if any diagram is now stale. Update the `.puml` source and re-render its `.png` in the same PR/commit.
2. **Simple and direct:** Keep every box label to **1 short line** (max ~8 words). Avoid paragraphs, clutter, and redundant arrows.
3. **No implementation noise in high-level diagrams:**
   - **C4 Level 1 (`c4-context.puml`)** and **Level 2 (`c4-container.puml`)** must stay **architectural**—never put specific model versions or brand names (e.g., no `Ember 1.1`, `Qwen 3.5 4B`, `Sherpa-ONNX`, `Pop!_OS`). Put those in module implementation docs under `docs/modules/<module-name>/`.
4. **Left-to-right readability:**
   - Use `LAYOUT_LEFT_RIGHT()` in `c4-context.puml` and `c4-container.puml`.
   - Use `!include <C4/C4_Context>`, `!include <C4/C4_Container>`, `!include <C4/C4_Component>` (never raw GitHub URLs that trigger deprecation banners).
   - For multi-component diagrams (`c4-component-core.puml`, `fsm.puml`), use a compact 2-row grid (`Rel_R`, `Rel_D`, `Rel_U`) so the rendered PNG stays balanced (roughly `1200–2200px` wide) and never hits PlantUML's 4096px width clip.
   - For ER diagrams (`logical-data-model.puml`), use `left to right direction` with generous spacing (`nodesep 55`, `ranksep 95`) and padded relationship labels (`" owns "`) so labels never collide with borders.

## File Locations

- **PlantUML sources:** `docs/architecture/diagrams/puml/*.puml`
- **Rendered PNGs:** `docs/architecture/diagrams/images/*.png`
- **Architecture doc:** `docs/architecture/architecture.md` (embeds the PNGs and links each `.puml` source; never puts raw PlantUML code inline in `architecture.md`).

## Rendering & Verification Procedure

After editing any `.puml` file:

1. Render to PNG (prefer local `plantuml` if installed, otherwise Kroki):
   ```bash
   curl -fsSL -X POST https://kroki.io/plantuml/png \
     --data-binary @docs/architecture/diagrams/puml/<name>.puml \
     -o docs/architecture/diagrams/images/<name>.png
   ```
2. Visually inspect the rendered PNG and check its dimensions:
   - Confirm no text is clipped, no labels overlap box borders, and no deprecation warning banner appears.
   - Confirm the aspect ratio is balanced and legible in a standard Markdown preview pane.
3. Verify `docs/architecture/architecture.md` embeds the updated PNG and still matches the actual module structure in `src-tauri/src/` and `src/`.
