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
