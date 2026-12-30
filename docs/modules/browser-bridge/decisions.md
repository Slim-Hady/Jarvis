# Module: `browser-bridge` — Design Decisions

## ADR-BB-01: Localhost WebSocket + Lightweight WebExtension Over Headless Playwright/CDP
- **Decision:** Control the user's real logged-in Firefox/Chrome via a tiny WebExtension connected to an embedded Rust RFC-6455 WebSocket server on `127.0.0.1:47892`.
- **Why:** Reuses the user's real browser sessions and cookies without collecting passwords (`FR-11`), works identically on Wayland (COSMIC/Pop!_OS), X11, Windows, and macOS, uses `< 1 MB RAM` (zero second browser process), and executes in-tab clicks like `"Profile"` in `< 30 ms`.

## ADR-BB-02: Zero-Dependency Pure-Rust RFC-6455 Server
- **Decision:** Implement RFC-6455 handshake (SHA-1 + Base64) and frame codec directly on `tokio::net::TcpListener` with standard unit test vectors.
- **Why:** Avoids adding heavy WebSocket crate trees, keeps build times fast, and keeps binary & memory footprint minimal.

## ADR-BB-03: Password-Field Exclusion
- **Decision:** `content.js` explicitly skips `<input type="password">` in both DOM inspection and automated typing.
- **Why:** Enforces `FR-11` and `AGENTS.md` security rules so Jarvis can never read or inject website passwords.

## ADR-BB-04: Enforce Extension `Origin` Header on WebSocket Upgrade
- **Decision:** Parse the HTTP `Origin` header during the RFC-6455 handshake and reject with `403 Forbidden` any connection that does not start with `moz-extension://` or `chrome-extension://` (with a non-empty host).
- **Why:** Browsers allow a web page's JavaScript to call `new WebSocket("ws://127.0.0.1:47892")` without CORS preflight—the server MUST validate `Origin`. Without this check, any visited website could connect to Jarvis, displace the real extension, and read tab URLs or receive page excerpts. Extension background scripts send their own `moz-extension://` / `chrome-extension://` origin.

## ADR-BB-05: Separate MV2 (Firefox) and MV3 (Chromium) Extension Bundles
- **Decision:** Ship two sibling source folders—`extensions/browser-bridge/` (Manifest V2 with persistent background script, `browser_specific_settings.gecko`, used by Firefox) and `extensions/browser-bridge-chromium/` (Manifest V3 with `background.service_worker`, `scripting` + `host_permissions`, `chrome.alarms` keepalive so the service worker reconnects and stays alive, and `api.scripting.executeScript` instead of `tabs.executeScript`). `content.js` is shared byte-for-byte.
- **Why:** Chrome and Edge (the dominant Windows browsers) have disabled Manifest V2 extensions, so shipping only MV2 breaks Browser Bridge on most Windows machines. Conversely Firefox MV3 background event pages suspend more aggressively than MV2 persistent scripts, so keeping MV2 on Firefox and MV3 on Chromium is the most reliable per-browser pairing. `background.js` feature-detects `api.scripting` so both bundles share identical command logic.
