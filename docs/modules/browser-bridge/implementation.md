# Module: `browser-bridge` — Implementation Spec

**Code Path:** `src-tauri/src/browser_bridge.rs` + `extensions/browser-bridge/{manifest.json, background.js, content.js}`  
**Traces To:** `US-08`, `US-09`, `US-12` (`FR-09`, `FR-11`, `FR-13`, `FR-14`, `FR-15`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/browser-bridge/decisions.md)

---

## 1. Architecture Overview

Jarvis embeds a zero-dependency RFC-6455 WebSocket server bound strictly to **`127.0.0.1:47892`** (loopback only, `< 1 MB RAM`). A lightweight open-source browser extension (`extensions/browser-bridge/`, compatible with Firefox and Chromium-based browsers) connects automatically and exposes live active-tab DOM eyes and hands over JSON-RPC without ever reading or storing user passwords (`FR-11`).

```text
User's Existing Logged-In Browser (Firefox / Chrome)
  content.js (inspects visible clickable controls & text in active tab)
      ↕ browser.tabs.sendMessage
  background.js (tab list, click, navigate, scroll, switch, close, auto-reconnect)
      ↕ ws://127.0.0.1:47892 (loopback JSON-RPC)
  src-tauri/src/browser_bridge.rs (BrowserBridge manager in Rust Core)
```

---

## 2. JSON-RPC Commands

| Command | Arguments | Behavior |
| --- | --- | --- |
| `get_state` | — | Returns all open tabs (`id, title, url, active`) plus up to 45 visible interactive controls (`index, tag, text, role, testid`) and a short visible text snippet from the active tab. |
| `click` | `{ target: string, index?: number }` | Clicks a matching button/link inside the **SAME active tab** (e.g. `"Profile"` on X/Twitter), scrolling it into view and returning the exact clicked element label truthfully. |
| `navigate` | `{ url: string }` | Navigates the **SAME active tab** (without opening a duplicate tab). |
| `new_tab` | `{ url?: string }` | Opens a new tab in the active browser window. |
| `switch_tab` | `{ query: string }` | Focuses an already-open tab matching title or URL substring. |
| `close_tab` | `{ query?: string }` | Closes the active tab (or a tab matching `query`). |
| `scroll` | `{ direction: "up"|"down"|"top"|"bottom" }` | Scrolls the active tab smoothly. |
| `history` | `{ direction: "back"|"forward"|"reload" }` | Navigates browser history in the active tab. |
| `type_text` | `{ target?: string, text: string, submit?: boolean }` | Focuses an input/search field in the active tab and fills user-specified text. |
| `read_page` | `{ max_chars?: number }` | Extracts readable text from the active tab for summarization or Q&A. |

---

## 3. Safety & Truthfulness Invariants
- Loopback-only (`127.0.0.1:47892`); refuses non-local interfaces.
- Zero credential harvesting: password inputs (`type="password"`) are strictly excluded from DOM inspection and `type_text`.
- When the extension is **not** connected, Jarvis truthfully reports that browser control is disconnected and **never** guesses fake URLs (like `x.com/profile`).

---

## 4. Verification Tests
- `rfc6455_accept_key_matches_standard_test_vector`
- `ws_frame_encode_and_decode_masked_payloads`
- `browser_bridge_context_formats_active_tab_and_elements`
