# Module: `desktop-actions` — Implementation Spec

**Code Path:** `src-tauri/src/desktop/{mod.rs, fast_intent.rs}` + `src-tauri/src/memory.rs`  
**Traces To:** `US-05`, `US-07`, `US-12`, `US-13`, `US-14`, `US-15` (`FR-06`, `FR-08`, `FR-12`, `FR-13`, `FR-15`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/desktop-actions/decisions.md)

---

## 1. Live Desktop Context Snapshot (`src-tauri/src/desktop/mod.rs`)

Before every AI provider turn, `inspect_desktop_context(hud_visible)` collects read-only desktop state in `< 15 ms` (zero screen capture):
- Platform OS (`Linux Pop!_OS COSMIC` / `Windows` / `macOS`)
- Running desktop apps (normalized names: `firefox`, `google-chrome`, `chromium`, `brave`, `code`, `cosmic-term`, `cosmic-files`, `discord`, `spotify`, `obsidian`, `vlc`, etc.)
- Currently running browser (`running_browser: Option<String>`)
- Floating HUD orb visibility (`hud_visible: bool`)
- Current local timestamp (for time/date-aware replies)

---

## 2. Verified Multi-Task Action Toolset (`AssistantToolCall`)

Every action requested in an AI model's `"actions": [...]` array is executed sequentially and verified truthfully (`FR-13`). Model outputs remain untrusted — only allow-listed tools below can run:

| Tool | Behavior & Truthful Verification |
| --- | --- |
| `open_browser_tab` | Detects running browser (`firefox-bin` → `firefox --new-tab <url>`, Chromium family → `--new-tab`), opening a tab inside the **existing browser window** rather than launching a duplicate browser. |
| `web_search` | URL-encodes the query and opens a Google search in a new tab of the active browser. |
| `open_url` | Normalizes scheme (`https://`) and opens in a new tab of the active browser. |
| `open_app` | Resolves friendly aliases (`terminal`, `files`, `browser`, `vscode`) and spawns in `$HOME`. |
| `close_app` | Matches real Linux process names (`firefox` ↔ `firefox-bin`, `cosmic-files` ↔ `cosmic-files-ap`), checks running status first, terminates cleanly, or reports truthful error. |
| `volume_control` | Adjusts system audio (`up`, `down`, `mute`, `unmute`, `set`) via `pactl` (Linux) and verifies exit code. |
| `media_control` | Controls active media playback (`play_pause`, `next`, `previous`, `stop`) via `playerctl`. |
| `system_info` | Reads live RAM usage and battery status directly from OS `/proc` & `/sys` interfaces. |
| `show_hud` / `hide_hud` / `open_main_window` / `sleep` / `clear_memory` | Built-in Jarvis runtime controls. |

---

## 3. Authoritative Persistent Voice Memory (`src-tauri/src/memory.rs`)

- Stored in `~/.local/share/jarvis/conversation.json` (non-secret rolling history, capped at 24 messages).
- Records `role`, `content`, and executed `actions_summary` so Jarvis resolves pronouns (*"close it"*, *"open another tab"*, *"do that again"*) reliably across **every** provider (OpenCode, Groq, Local Mode, Custom) and across app restarts until cleared.
- Never stores API keys, tokens, or passwords (`FR-23`).

---

## 4. Verification Tests
- `url_encode_handles_spaces_and_symbols`
- `resolve_app_alias_maps_common_desktop_names`
- `detect_running_browser_identifies_firefox_bin`
- `memory_store_persists_trims_and_clears_cleanly`
- `multi_task_reply_parses_multiple_ordered_actions`
