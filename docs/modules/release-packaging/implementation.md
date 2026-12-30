# Module: `release-packaging` — Implementation Spec

**Code Paths:** `.github/workflows/{check.yml, release.yml}`, `scripts/release-names.sh`, `scripts/generate-icons.py`, `src-tauri/tauri.conf.json`, `src-tauri/linux/com.jarvis.desktop.metainfo.xml`  
**Traces To:** `ADR-001` (Windows 10/11 + Linux desktop targets), `ADR-008` (signed updates & release naming), `FR-23` (no secrets in repo), `FR-25` (truthful reporting)  
**Decisions:** See [decisions.md](decisions.md)

---

## 1. Supported Release Artifacts

| Target | Runner | Bundles (`tauri build --bundles`) | Renamed release asset | Updater payload |
| --- | --- | --- | --- | --- |
| Windows 10 22H2 / 11 (x86_64, MSVC) | `windows-latest` | `nsis,msi` | `Jarvis-Windows-Setup.exe` (recommended), `Jarvis-Windows.msi` | `Jarvis-Windows-Setup.exe` + `.sig` |
| Linux (x86_64, glibc 2.35+) | `ubuntu-22.04` | `deb,appimage` | `Jarvis-Linux-Debian-Ubuntu.deb`, `Jarvis-Linux.AppImage` | `Jarvis-Linux.AppImage` + `.sig` |

`tauri-action` first uploads Tauri's native file names to a **draft** GitHub release (`releaseDraft: true`, `prerelease: false`, `includeUpdaterJson: true`). A final `name-files` job then runs `scripts/release-names.sh` to:
1. Rename installer/AppImage assets (and their `.sig` signatures) to the stable names above.
2. Rewrite every asset URL inside `latest.json` so signed update URLs match the renamed files, verifying that every referenced asset exists on the release before exiting 0.
3. Write the **Which file do I need?** Markdown table into the release body with direct download links and SmartScreen notes.

Because all URLs in `latest.json` point to `releases/download/<tag>/...` on the repository, automatic updates work anonymously **only when the repository is public**. While `Slim-Hady/Jarvis` is private, startup update checks catch feed errors quietly (debug log only) and manual update checks explain how to download from Releases. Flipping repository visibility to public activates signed auto-updates with zero code changes.

---

## 2. CI Workflows

### `.github/workflows/check.yml`
Triggered on pushes to `main` and on pull requests:
- `appstream` job (`ubuntu-24.04`): `appstreamcli validate --no-net --explain src-tauri/linux/*.metainfo.xml`.
- `check` job (`fail-fast: false`, matrix `[windows-latest, ubuntu-22.04]`):
  - `pnpm/action-setup@v4` (`version: 9`) + `actions/setup-node@v4` (`node-version: 22`, `cache: pnpm`).
  - Linux system packages: `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf pkg-config build-essential`.
  - `dtolnay/rust-toolchain@stable` + `swatinem/rust-cache@v2` (`workspaces: src-tauri -> target`).
  - Steps: `pnpm install --frozen-lockfile`, `pnpm exec tsc --noEmit`, `pnpm build`, `cargo check --all-targets` and `cargo test --lib` (working directory `src-tauri`). Live hardware/model tests self-skip when local model files or `/tmp` WAV fixtures are absent.

### `.github/workflows/release.yml`
Triggered on tag pushes matching `v*` and manual `workflow_dispatch` (`tag` input to re-run renaming/notes on an existing release without rebuilding).
- `build` matrix (`fail-fast: false`):
  - `windows-latest` -> `--bundles nsis,msi`
  - `ubuntu-22.04` -> `--bundles deb,appimage` (built on 22.04 so binaries link against glibc 2.35 and `libwebkit2gtk-4.1` available on Ubuntu 22.04+, Pop!_OS 22.04+, Debian 12+, Linux Mint 21+).
- Uses `tauri-apps/tauri-action@v0` with `tagName`, `releaseName`, `releaseBody`, `releaseDraft: true`, `includeUpdaterJson: true`, and env secrets:
  - `GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}`
  - `TAURI_SIGNING_PRIVATE_KEY: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}`
  - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY_PASSWORD }}`
- `name-files` (`needs: build`, `ubuntu-22.04`): checks out repo, installs `jq`, runs `bash scripts/release-names.sh "${{ github.repository }}" "$TAG"`.

---

## 3. Bundle Configuration & Icons

`src-tauri/tauri.conf.json`:
- `productName: "Jarvis"`, `version` kept in lockstep with `Cargo.toml` and `package.json`.
- `identifier: "com.jarvis.desktop"`.
- `bundle.targets`: `["nsis", "msi", "deb", "appimage"]`, `createUpdaterArtifacts: true`.
- Icons: `icons/32x32.png`, `icons/128x128.png`, `icons/128x128@2x.png`, `icons/icon.ico` (multi-size 16..256 `.ico`), generated from the original arc-reactor design by `scripts/generate-icons.py` (Pillow). Never commit personal or unlicensed brand assets.
- Metadata: `publisher`, `copyright`, `license: "MIT"`, `licenseFile: "../LICENSE"`, `category: "Utility"`, `shortDescription`, `longDescription`, `homepage`.
- `app.security.csp`: `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost ws://localhost:1420` (loopback Vite HMR allowed for dev; frontend never fetches remote origins directly—HTTP runs in Rust via `reqwest`).
- Windows NSIS: `installMode: "both"` (per-user without admin or all-users to Program Files), `installerIcon: "icons/icon.ico"`, `startMenuFolder: "Jarvis"`, `displayLanguageSelector: false`. WebView2 uses Tauri's default `downloadBootstrapper` (Evergreen WebView2 is preinstalled on Windows 11 and current Windows 10).
- Linux `deb`:
  - `depends`: `["libsecret-tools", "pulseaudio-utils"]` (`tauri-cli` appends `libwebkit2gtk-4.1-0`, `libgtk-3-0`, and `libayatana-appindicator3-1` automatically).
  - `recommends`: `["playerctl", "pipewire-bin", "librsvg2-common"]`.
  - `files`: maps `src-tauri/linux/com.jarvis.desktop.metainfo.xml` to `/usr/share/metainfo/com.jarvis.desktop.metainfo.xml` (same mapping for `appimage.files`).
- Resources (`bundle.resources` map): bundles both browser extension variants (`../extensions/browser-bridge` -> `browser-bridge/firefox` and `../extensions/browser-bridge-chromium` -> `browser-bridge/chromium`); at startup `BrowserBridge` copies them to the persistent per-user data directory so Firefox/Chromium never reference a temporary AppImage mount.

---

## 4. In-App Update Flow (`src-tauri/src/updater.rs` or `lib.rs` + `commands.rs`)

- Plugin: `tauri-plugin-updater` registered in `tauri::Builder` with `pubkey` and `endpoints: ["https://github.com/Slim-Hady/Jarvis/releases/latest/download/latest.json"]`, `windows.installMode: "passive"`.
- Custom Tauri IPC commands (no broad frontend updater permissions needed in `capabilities/default.json`):
  - `check_for_update(manual: bool) -> UpdateInfo { available: bool, version?: string, notes?: string, message: String }` — on `.deb` installs or private-repo/HTTP 404 responses returns `available: false` with a truthful explanation when `manual == true`, and stays silent (`available: false`, no error) for startup silent checks.
  - `download_and_install_update() -> Result<(), String>` — downloads and verifies signature, installs passively, then restarts the app cleanly after `runtime.shutdown()` stops mic capture and audio threads.
- Settings → **Desktop & Power** has an **Updates** card with version, last status, **Check for updates** button, and **Download & Install** when a signed update is available. Startup runs a silent check and emits `update:available` to surface a banner/button in Settings.

---

## 5. Secrets & Signing Hygiene

- Tauri updater private key and password are generated locally outside the repo and uploaded **only** to GitHub Actions Secrets via `gh secret set` (`TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`). Only the public key is committed in `tauri.conf.json`.
- Authenticode (Windows installer code signing) and GPG `.deb` signing are **not** configured because no certificate is owned. The README and release notes explicitly tell Windows users to click **More info → Run anyway** on SmartScreen.
- `.gitignore` ignores `.env*`, `*.key`, and `*.pem`.

## 6. Test Plan

- Local Linux: `pnpm build`, `cargo test --all-targets`, `appstreamcli validate --no-net src-tauri/linux/com.jarvis.desktop.metainfo.xml`, local `pnpm tauri build --bundles deb,appimage`, inspect `.deb` (`dpkg-deb -I`, `-c`) for `Depends`, desktop file, metainfo and bundled `browser-bridge/` resources, and verify `bash -n scripts/release-names.sh` plus unit-tested `name_for` mapping.
- Cross-platform compile verification: `cargo check --target x86_64-pc-windows-msvc --all-targets` (with `rust-std` overlay sysroot) plus GitHub Actions `Check` matrix running real Windows MSVC build & unit tests on `windows-latest`.
