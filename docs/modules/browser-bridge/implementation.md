# Module: `browser-bridge` — Implementation Spec

**Code Path:** `src-tauri/src/browser_bridge.rs`, `src-tauri/src/cdp_browser.rs`, and optional `extensions/browser-bridge/{manifest.json, background.js, content.js}`  
**Traces To:** `US-08`, `US-09`, `US-12` (`FR-09`, `FR-11`, `FR-13`, `FR-14`, `FR-15`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/browser-bridge/decisions.md)

---

## 1. Architecture Overview

Jarvis provides two-tier loopback browser eyes & hands (`ADR-BB-04`):

1. **Zero-Setup Native CDP Mode (Default, `src-tauri/src/cdp_browser.rs`):**
   Automatically launches an installed Chromium-family browser (Microsoft Edge, Google Chrome, Chromium, or Brave) with `--remote-debugging-port=9222` and a persistent per-user profile (`<data_dir>/browser-profile/`) on first browser command (or via `launch_jarvis_browser` in Settings). Requires **zero manual extension loading** and keeps user logins saved across sessions.
2. **Optional Extension WebSocket Bridge (`src-tauri/src/browser_bridge.rs`, `127.0.0.1:47892`):**
   If a user connects the optional Firefox/Chromium extension (origin-validated `moz-extension://` / `chrome-extension://`), it takes Priority 1 seamlessly.

```text
Priority 1 (if connected): Firefox / Chromium Extension ──► ws://127.0.0.1:47892 ──┐
                                                                                    ├──► BrowserBridge (Rust Core)
Priority 2 (zero setup):   Edge / Chrome / Brave (CDP)  ──► http/ws 127.0.0.1:9222 ┘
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
- Loopback-only (`127.0.0.1:47892` for extension WS with strict `moz-extension://`/`chrome-extension://` Origin validation, and `127.0.0.1:9222` for native CDP).
- Zero credential harvesting: password inputs (`type="password"`) are strictly excluded from DOM inspection and `type_text` in both Extension and CDP modes.
- When no browser is open yet, Jarvis never guesses fake personal URLs (like `x.com/profile`) — it opens the site first via CDP so live DOM elements are visible, then clicks inside the same tab.

---

## 4. Verification Tests
- `rfc6455_accept_key_matches_standard_test_vector`
- `ws_frame_encode_and_decode_masked_payloads`
- `extension_origin_allowlist_blocks_web_pages`
- `browser_bridge_context_formats_active_tab_and_elements`
- `cdp_browser::tests::masked_client_frame_sets_fin_text_and_mask_bit`
