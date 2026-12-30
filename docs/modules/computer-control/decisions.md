# Module: `computer-control` — Architectural Decisions

## ADR-CC-01: Cross-OS Native OS Input (Wayland Portal + `/dev/uinput` + Win32 `SendInput` + macOS)
- **Decision:** Route Linux Wayland clicks through the standard XDG Desktop Portal (`RemoteDesktop` + `ScreenCast`), Linux X11/keyboard through pure-Rust `/dev/uinput` (`INPUT_PROP_DIRECT`), Windows through Win32 `SendInput`, and macOS through `cliclick`/`osascript`.
- **Why:** Works cleanly across Windows 10/11, macOS, and every Linux Wayland/X11 desktop environment (GNOME, KDE, COSMIC, XFCE, Hyprland, Sway) without requiring `xdotool` or privileged daemons.

## ADR-CC-02: Dynamic Cross-OS App & Environment Discovery (Zero Pop!_OS Hardcodes)
- **Decision:** Emit OS-neutral logical names (`"terminal"`, `"files"`, `"settings"`, `"calculator"`, `"camera"`) in `fast_intent.rs`, dynamically probe installed Linux DE binaries + XDG `.desktop` entries, read `$XDG_CURRENT_DESKTOP` for OS context, and map cleanly to Windows/macOS native apps.
- **Why:** Jarvis is a cross-OS release product. Hardcoding `cosmic-term` / `cosmic-files` / `"Pop!_OS / COSMIC"` breaks Ubuntu (GNOME), Fedora/Kubuntu (KDE), Windows, and macOS users.

## ADR-CC-03: Fix Wayland `RemoteDesktop` Portal `InvalidArgument (36)` on `persist_mode`
- **Decision:** Never pass `persist_mode` or `restore_token` to `ScreenCast.SelectSources` inside a `RemoteDesktop` session, and automatically retry `RemoteDesktop.SelectDevices` without `persist_mode` if a portal rejects persistence (`InvalidArgument: Remote desktop sessions cannot persist`). Keep the helper process alive for the full Jarvis session so the user grants permission at most once per launch.
- **Why:** `xdg-desktop-portal` forbids `persist_mode` on `ScreenCast.SelectSources` when attached to a `RemoteDesktop` session, causing code 36 crashes on COSMIC and newer portals.

## ADR-CC-04: Multi-Monitor Fractional-Scale Coordinate Mapping, Grid Overlay & Pixel-Diff Verification
- **Decision:** Parse per-monitor logical rectangles (`log_x`, `log_y`, `log_w`, `log_h`) from `cosmic-randr`/`wlr-randr`/`xrandr`, overlay a `0..1000` cyan coordinate ruler grid onto screenshots, and scale `(gx, gy)` from each monitor's logical bounds into the Wayland portal stream's exact buffer dimensions (`lx = ((gx - m.x) / m.w) * stream.w`, `ly = ((gy - m.y) / m.h) * stream.h`). Measure before/after pixel-diff percentage around every `os_click` and automatically return a red-crosshair verification screenshot (warning explicitly if `< 1.2%` changed).
- **Why:** On mixed-DPI Wayland monitors (e.g. `125%` laptop + `75%` HDMI), `xdg-desktop-portal` reports stream buffer sizes in physical pixels (`1360×768`) while screenshots use logical coordinates (`1813×1024`), causing a 155–206 px vertical offset unless scaled per monitor. Adding pixel-diff detection stops false success claims when a click hits empty space.

## ADR-CC-05: Dedicated Verified `edit_video` Tool (`ffmpeg` Wrapper)
- **Decision:** Provide an explicit allow-listed `edit_video` tool that builds direct `ffmpeg` argument arrays (no shell injection), validates paths through `resolve_safe_user_path`, runs asynchronously with a 300 s timeout, and verifies non-zero output file creation before returning success.
- **Why:** Enables Skydive-grade video trimming, audio extraction, compression, format conversion, resizing, and speed adjustments reliably from voice or workspace commands with truthful error reporting (`FR-13`).
