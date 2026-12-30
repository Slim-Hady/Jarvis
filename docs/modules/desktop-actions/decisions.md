# Module: `desktop-actions` — Design Decisions

## ADR-DA-01: Smart Browser Tab Opening vs Raw Browser Launch
- **Decision:** Route `open_browser_tab`, `web_search`, and `open_url` through running-browser detection (`firefox --new-tab ...` when `firefox-bin` is running; `--new-tab` for Chromium/Brave; `xdg-open` fallback).
- **Why:** Launching raw `firefox` opens a duplicate browser window instead of a new tab in the user's open browser. Inspecting running apps lets Jarvis behave naturally like a real desktop assistant.

## ADR-DA-02: Jarvis-Owned Persistent Conversation Memory Over Opaque CLI Sessions
- **Decision:** Persist rolling conversation turns (including executed action summaries) in `~/.local/share/jarvis/conversation.json` and pass recent context explicitly to every provider (including OpenCode), instead of relying on OpenCode's `--archived --session` CLI flag.
- **Why:** Passing `--archived` with `--session` caused dropped context, and provider-specific session IDs break when switching between OpenCode, Groq, and Local Mode. Jarvis-owned memory guarantees 100% consistent context across all providers.

## ADR-DA-03: Sequential Multi-Task Execution with Per-Action Verification
- **Decision:** Execute every action in `turn.actions` sequentially with short inter-spawn spacing, recording exact succeeded and failed summaries (`FR-13`) and surfacing action badges on the Home HUD.
- **Why:** Users naturally chain 2–4 requests in one spoken sentence; dropping subsequent tasks or claiming unverified success breaks trust.
