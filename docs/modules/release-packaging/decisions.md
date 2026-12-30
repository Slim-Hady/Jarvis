# Module: `release-packaging` — Design Decisions

All design decisions below were agreed with the user during release planning.

## ADR-RP-01: Ship Windows 10/11 (NSIS `.exe` + `.msi`) and Linux (`.deb` + `.AppImage`)
- **Decision:** Produce `Jarvis-Windows-Setup.exe` (NSIS) and `Jarvis-Windows.msi` for Windows 10 22H2/11, plus `Jarvis-Linux-Debian-Ubuntu.deb` and `Jarvis-Linux.AppImage` for Linux. Skip macOS and `.rpm` for now.
- **Why:** Directly matches the user's requested platforms while giving both a friendly graphical installer (NSIS) and a managed-PC installer (MSI) on Windows, and both package-manager and portable formats on Linux.

## ADR-RP-02: Build on `windows-latest` and `ubuntu-22.04` via `tauri-action` on `v*` tags
- **Decision:** Build installers on clean GitHub-hosted runners triggered by `v*` tags (plus a `workflow_dispatch` mode for re-naming an existing draft), never upload binaries built on a developer laptop. Create a **draft** release for the maintainer to review and publish.
- **Why:** Reproducible builds without laptop-specific paths; `ubuntu-22.04` maximizes glibc and WebKitGTK compatibility across modern Debian/Ubuntu/Pop!_OS derivatives; draft releases let us verify `latest.json` URLs before anything goes live.

## ADR-RP-03: Stable System-Named Assets with `latest.json` URL Rewrite
- **Decision:** Rename Tauri's versioned/arch filenames to `Jarvis-Windows-Setup.exe`, `Jarvis-Windows.msi`, `Jarvis-Linux.AppImage`, `Jarvis-Linux-Debian-Ubuntu.deb` (and `.sig` counterparts), and rewrite every URL inside `latest.json` accordingly, failing CI if any URL does not resolve to a real release asset.
- **Why:** README download badges (`releases/latest/download/Jarvis-Windows-Setup.exe`) need stable URLs across versions, and renaming assets without rewriting `latest.json` breaks the Tauri updater. Pattern proven by `AmmarKeon/superblock`.

## ADR-RP-04: Signed Built-In Updater That Degrades Gracefully on Private Repos
- **Decision:** Enable `tauri-plugin-updater` with a generated minisign keypair (private key + password only in GitHub Actions Secrets), `createUpdaterArtifacts: true`, and custom `check_for_update` / `download_and_install_update` Tauri commands. When the repository is private (HTTP 404 on the release feed) or running from a `.deb` install, silent startup checks do nothing and manual checks explain the state truthfully.
- **Why:** User chose built-in signed updates like superblock while also choosing to keep the repo private. GitHub serves release downloads anonymously only on public repos, so a naive updater would always 404. Shipping no private token in the binary avoids credential leaks while making updates activate automatically if/when the repo becomes public.

## ADR-RP-05: Unsigned Authenticode Installers — Documented Honestly
- **Decision:** Ship unsigned Windows installers (no Authenticode certificate configured) and document the exact SmartScreen bypass (**More info → Run anyway**) in the README and release notes.
- **Why:** The user has no code-signing certificate. Pretending otherwise or silently omitting SmartScreen behavior violates truthful reporting.

## ADR-RP-06: Persist Browser Extension Files in the User Data Directory
- **Decision:** Bundle both extension variants as Tauri resources and copy them at startup into `<data_dir>/jarvis/browser-bridge/{firefox,chromium}/`.
- **Why:** Firefox `about:debugging` and Chromium `chrome://extensions` load unpacked extensions from a filesystem path on every browser start. AppImage mount paths (`/tmp/.mount_Jarvis*`) disappear when the app closes and `/usr/lib/...` is read-only/system-owned. A per-user data folder path is stable, writable, and refreshed on every Jarvis update.

## ADR-RP-07: Universal Update Detection (Windows, AppImage & Linux `.deb`) + One-Click `.deb` Install & Restart
- **Decision:** Check GitHub Releases `latest.json` on **all** platforms (including Linux `.deb` installs), cache the latest `UpdateStatusPayload` in `updater` state and include `app_version` + `pending_update` in `AppSnapshot`, and run the quiet startup check 5 s after launch. On Windows (`.exe`/`.msi`) and Linux (`AppImage`), clicking **Update** performs signed in-app download, verification, install, and restart. On Linux (`.deb`), clicking **Update** downloads `Jarvis-Linux-Debian-Ubuntu.deb` into `~/Downloads` with live progress, runs `pkexec apt-get install -y <deb>` for native OS-authenticated in-place upgrade, cleanly stops audio, and restarts Jarvis automatically (falling back to `xdg-open` if `pkexec` is unavailable).
- **Why:** Previously `.deb` users never saw update notifications at all and `update:available` events fired before Settings mounted. Native PolicyKit upgrade + restart gives `.deb` users the same one-click update-and-restart workflow as Windows and AppImage.

## ADR-RP-08: Size-Optimized Stripped Release Profile (`strip`, `lto = "thin"`, `opt-level = "s"`)
- **Decision:** Configure `[profile.release]` in `src-tauri/Cargo.toml` with `strip = true`, `lto = "thin"`, `codegen-units = 1`, and `opt-level = "s"` (keeping `ort` and `ndarray` at `opt-level = 3` for fast CPU audio/wake-word inference).
- **Why:** Unstripped Rust release builds produced a 26 MB binary, inflating `.exe`, `.deb`, and `.AppImage` downloads unnecessarily. Thin LTO + symbol stripping cuts the binary by ~60–70% with zero runtime speed regression.
