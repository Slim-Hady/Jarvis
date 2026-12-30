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

## ADR-CC-06: Pure-Rust In-Process Screen Image Pipeline, DisplayLayout Cache & Child Reaping
- **Decision:**
  1. Replace the per-screenshot `python3` + Pillow subprocess with pure in-process Rust (`image` crate: PNG/JPEG decode, fast `FilterType::Triangle` downscale, inline `0..1000` cyan coordinate grid + red click crosshair + bitmap digit labels, standard JPEG encoder, and single-pass 160×60 luma thumbnail extraction).
  2. Cache `DisplayLayout` for `30 s` instead of spawning `cosmic-randr` / `xrandr` on every frame.
  3. Capture the post-click luma thumbnail and verification JPEG from a **single** decoded screenshot (`capture_verification_screen_with_thumb`) instead of taking two separate post-click screenshots.
  4. Spawn detached desktop apps/browsers via `os_util::spawn_detached` (reaped on a lightweight waiter or double-forked / dropped cleanly) so zero `[firefox-bin] <defunct>` zombie entries accumulate.
- **Why:** Eliminates the 100% single-core Python startup spike (~61 MB RAM churn + ~1.2–2.0 s latency per frame), works identically on Windows 10/11 and Linux with zero Python/Pillow requirement, and makes visual clicks 3–5× faster.

## ADR-CC-07: AppImage Host-Subprocess Environment Sanitization (`os_util.rs`)
- **Decision:** In `os_util::configure_command` (and `os_util::configure_tokio_command` for async subprocesses), whenever running inside a Linux AppImage (`APPIMAGE` or `APPDIR` set), strip AppImage-injected library/Python/GTK environment variables (`LD_LIBRARY_PATH`, `LD_PRELOAD`, `PYTHONHOME`, `PYTHONPATH`, `GI_TYPELIB_PATH`, `GTK_PATH`, `GTK_DATA_PREFIX`, `GTK_EXE_PREFIX`, `GTK_IM_MODULE_FILE`, `GTK_MODULES`, `QT_PLUGIN_PATH`, `GSETTINGS_SCHEMA_DIR`, `GIO_MODULE_DIR`, `GDK_PIXBUF_MODULE_FILE`) and filter `$APPDIR` (`/tmp/.mount_*`) segments out of `PATH` and `XDG_DATA_DIRS`. Route every host subprocess (`python3` Wayland RemoteDesktop portal helper, `run_shell`, `open_app`, browsers, `xdg-open`, `cosmic-screenshot`, `pactl`, `parec`, `paplay`, `ffmpeg`, `secret-tool`) through `os_util::command` / `os_util::tokio_command`.
- **Why:** AppImage bundles Ubuntu 22.04 shared libraries (including an older `libglib-2.0.so.0`). Without stripping those env vars, host `/usr/bin/python3` on Pop!_OS / Ubuntu 24.04+ / Fedora / Arch crashes immediately with `ImportError: libgirepository-2.0.so.0: undefined symbol: g_once_init_leave_pointer`, breaking Wayland clicks and host apps.

## ADR-CC-08: Native Win32 GDI `BitBlt` Screen Capture on Windows (Zero PowerShell)
- **Decision:** Replace the hidden `powershell.exe -WindowStyle Hidden -Command "Add-Type ... CopyFromScreen"` subprocess in `computer_control.rs` with native Win32 GDI (`GetDC`, `CreateCompatibleDC`, `CreateCompatibleBitmap`, `BitBlt` with `SRCCOPY | CAPTUREBLT`, `GetDIBits`) over the full `VirtualScreen` bounding box, converting top-down 32-bit BGRA pixels directly into an `RgbImage` and saving cleanly via the pure-Rust `image` crate.
- **Why:** Spawning hidden `powershell.exe` on every screenshot (and every 3 s under Screen Eyes) is a primary Windows Defender / antivirus false-positive trigger and wastes ~1 s and high CPU per frame. Native GDI `BitBlt` runs in `< 15 ms` with zero child processes and zero AV PowerShell heuristics.
