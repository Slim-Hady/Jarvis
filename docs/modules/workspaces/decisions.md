# Module: `workspaces` — Design Decisions

## ADR-WS-01: Folder-Per-Workspace with Plain Markdown `plan.md`
- **Decision:** Store every workspace under `~/.local/share/jarvis/workspaces/<slug>/` with plain `plan.md`, `workspace.json`, and `history.json`.
- **Why:** Users can inspect, edit, or back up learning plans (e.g., German roadmap + resources + TODO checkboxes) in any Markdown editor, and every topic keeps strictly isolated conversation memory (`FR-06`) so German lessons never mix with coding or CV reviews.

## ADR-WS-02: Unified Voice + Text Entry Point Inside Workspaces
- **Decision:** Keep **Home** as a pure Iron Man voice HUD bound to the active workspace, while **Workspaces** displays `plan.md`, checklist progress, conversation history, and both voice & text input (`FR-03`).
- **Why:** Learning a new language (seeing German spelling and curated resource URLs) or tracking a multi-week plan requires visual Markdown alongside natural voice dialogue.
