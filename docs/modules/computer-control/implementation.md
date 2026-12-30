# Module: `computer-control` — Implementation Spec

**Code Paths:**
- `src-tauri/src/computer_control.rs` — Cross-OS Screen Vision, Display Layout Detection, OS Mouse/Keyboard Control, Dynamic App Discovery, File System, Shell Runner, Coding Agent Delegation, and Async `ffmpeg` Video/Media Editing
- `src-tauri/src/desktop/{mod.rs, fast_intent.rs, system_eyes.rs}` — OS-neutral desktop context, app alias resolution, browser control, volume/media controls, and live hardware telemetry

**Traces To:** `US-08`, `US-09`, `US-12` (`FR-09`, `FR-11`, `FR-13`, `FR-14`, `FR-15`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/computer-control/decisions.md)

---

## 1. Scope & Cross-OS Parity (Windows 10/11 · macOS · All Linux Distros)

Zero Pop!_OS or single-DE hardcodes anywhere in the codebase. Every platform capability probes dynamically at runtime:

1. **OS-Neutral App & Environment Resolution (`desktop/mod.rs`, `desktop/fast_intent.rs`):**
   - `fast_intent.rs` emits strictly OS-neutral logical names (`"terminal"`, `"files"`, `"settings"`, `"calculator"`, `"browser"`, `"camera"`).
   - **Linux (GNOME, KDE, COSMIC, XFCE, Hyprland, Sway, X11):** Dynamically selects installed binaries in PATH (`xdg-terminal-exec`, `cosmic-term`, `gnome-terminal`, `konsole`, `xfce4-terminal`, `kitty`, `alacritty`, `wezterm`, `foot`, `xterm` for terminal; `cosmic-files`, `nautilus`, `dolphin`, `thunar`, `nemo`, `pcmanfm`, or `xdg-open ~` for files; `cosmic-settings`, `gnome-control-center`, `systemsettings`, `xfce4-settings-manager` for settings) + dynamic XDG `.desktop` discovery.
   - **Windows 10/11:** Native `wt`/`powershell`, `explorer`, `ms-settings:`, `calc`, `microsoft.windows.camera:`, Win32 Toolhelp32 + `SendInput` + WASAPI.
   - **macOS:** Native `open -a` (`Terminal`, `Finder`, `System Settings`, `Calculator`, `Visual Studio Code`), `screencapture -x`, `osascript` volume/media/quit support.
2. **Cross-OS Screen Vision (`capture_screen` & `capture_live_screen_jpeg`):**
   - **Linux:** Probes `cosmic-screenshot`, `spectacle -b -n -o` (KDE), `grim` (wlroots/Hyprland/Sway), `gnome-screenshot -f` (GNOME), `scrot`, `import -window root`.
   - **Windows:** Virtual-desktop multi-monitor capture (`SystemInformation.VirtualScreen` via `CopyFromScreen`).
   - **macOS:** Native `screencapture -x`.
   - **Downscaling & Encoding:** Downscales to `<= 1920px` JPEG (for precision agent clicking) or `<= 1024px` `<= 48 KiB` JPEG (for 1 FPS Live Vision) via Python/Pillow -> `ffmpeg` fallback -> `sips` (macOS) -> raw bytes fallback.
3. **Cross-OS Mouse & Keyboard Input (`os_click`, `os_type`, `os_hotkey`, `os_scroll`):**
   - **Linux Wayland:** Native XDG Desktop Portal `RemoteDesktop` + `ScreenCast` session (`NotifyPointerMotionAbsolute`, `NotifyPointerButton`, `NotifyPointerAxisDiscrete`, plus `NotifyKeyboardKeysym` fallback) — cleanly omits invalid `persist_mode` on `ScreenCast.SelectSources` and falls back cleanly if a portal rejects `persist_mode` on `RemoteDesktop.SelectDevices` (fixes `GDBus.Error:org.freedesktop.portal.Error.InvalidArgument: Remote desktop sessions cannot persist (36)`).
   - **Linux X11 / Keyboard:** Pure-Rust `/dev/uinput` virtual pointer (`INPUT_PROP_DIRECT`) and virtual AT keyboard.
   - **Windows:** Native Win32 `SendInput` (`MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK`, `KEYEVENTF_UNICODE`).
   - **macOS:** `cliclick` / `osascript` System Events keyboard & hotkey automation.
4. **Files, Shell, Coding Agent & Video/Media Editing (`edit_video`):**
   - `find_files`, `open_file` (fast detached default viewer), `list_directory`, `read_local_file`, `write_local_file`, `edit_local_file`, `run_shell` (never `sudo`/`pkexec`), `delegate_coding_task` (OpenCode CLI).
   - `edit_video(action, input_path, output_path, start_time, end_time, extra_args)`: Safe, verified `ffmpeg` wrapper supporting `trim`, `extract_audio`, `compress`, `convert`, `resize`, `mute`, `speed`, and `custom` without raw shell injection. Verifies `ffmpeg` exit code AND non-empty output file on disk before reporting success (`FR-13`).

---

## 2. Security Invariants
- Never reads or writes sensitive secret paths (`.env`, `~/.ssh/*`, `~/.gnupg/*`, `id_rsa`, `credentials.json`, Jarvis keyring).
- `edit_video` passes argument vectors directly to `ffmpeg` (never `sh -c`) and validates both input and output paths through `resolve_safe_user_path`.
- All portal helper processes terminate cleanly on `shutdown_computer_control()` (`FR-16`).

---

## 3. Verification Tests
- `desktop_entry_parser_resolves_camera_and_strips_exec_placeholders`
- `secret_path_guard_blocks_ssh_and_env_writes`
- `hotkey_parser_maps_modifiers_and_keys_cleanly`
- `shell_runner_captures_stdout_and_exit_status`
- `write_and_edit_local_file_roundtrip_and_verification`
- `cosmic_randr_parser_strips_ansi_and_computes_exact_dual_monitor_layout`
- `edit_video_builds_safe_ffmpeg_arguments_for_trim_audio_and_compress`
- `resolve_app_alias_is_cross_os_without_single_de_hardcodes`
