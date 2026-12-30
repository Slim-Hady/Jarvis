# Contributing

Thanks for helping. Bug reports, platform testing (especially Windows 10/11 and non-COSMIC Linux desktops), documentation fixes, and pull requests are all welcome.

## Before you start

- Read [AGENTS.md](AGENTS.md). It sets the non-negotiable engineering rules and the repository layout.
- Read [docs/architecture/architecture.md](docs/architecture/architecture.md) and [docs/development.md](docs/development.md). They explain the containers, the authoritative state machine, and how a voice turn flows from microphone to spoken reply.
- Module specs and decisions live in `docs/modules/<module-name>/` — **by module name**, never by user story (`us-01/`). Read the spec and `decisions.md` for the module you are touching, and update both **before** writing code for a design change.
- For anything bigger than a fix, open an issue first so we can agree on the shape and design decisions. Decide design and edge-case behavior up front rather than letting code silently pick defaults.

## Run it

```bash
pnpm install --frozen-lockfile
pnpm tauri dev
```

On first launch open **Settings → Voice & Audio → Download Defaults** to fetch the offline voice, wake-word, Piper runtime, Sherpa runtime, and Whisper STT models (~185 MB total into your user data folder). Until then you can still test push-to-talk state transitions, settings, providers, and preview states.

Prerequisites (Node 22, pnpm 9, Rust 1.95+, and Linux WebKitGTK/AppIndicator packages) are listed in [docs/development.md](docs/development.md). `pnpm dev` alone only starts Vite without a Rust backend — use `pnpm tauri dev` for real functionality.

## Before you open a pull request

Run all of these and verify them truthfully:

```bash
pnpm exec tsc --noEmit
pnpm build
cd src-tauri
cargo test --all-targets
cargo check --all-targets
```

- **Test on the platform you changed.** Say in the pull request which OS and session type you ran it on (e.g. *Windows 11 23H2*, *Pop!_OS 22.04 Wayland*, *Ubuntu 22.04 X11*) and what you clicked or said. CI builds and unit-tests on `windows-latest` and `ubuntu-22.04`, but it cannot speak into a microphone or verify window focus behavior.
- **Keep platform parity in mind.** Features that depend on audio, keyring, volume, media keys, autostart, or opening apps/URLs must have both a Linux path and a Windows path — or return a clear, explicit unsupported error, never a silent no-op stub returning `Ok(())`.
- **Add a unit test for a bug fix** when the logic can be tested without a GUI or microphone. Live model/audio tests must self-skip cleanly when model files are absent (CI runners do not download voice models).
- **Keep pull requests to one logical change.** A fix, a feature, or a refactor — not all three bundled together.
- **Check C4-PlantUML diagrams.** If you add or remove a container, module, FSM state, flow, or data entity, update the `.puml` in `docs/architecture/diagrams/puml/`, re-render the PNG into `docs/architecture/diagrams/images/`, and inspect the image (see `.agents/skills/architecture-diagrams/SKILL.md` — `curl -fsSL -X POST https://kroki.io/plantuml/png --data-binary @file.puml -o file.png`).

## Non-negotiable Jarvis rules

Pull requests that break these will not be merged:

1. **One authoritative state machine.** Only `StateMachine` in `src-tauri/src/state.rs` (driven via `AppRuntime::dispatch`) owns and mutates `AssistantState`. UI windows (`main` and the optional `companion` orb) only render events and snapshots; they never invent their own state.
2. **Secrets only in the OS Secure Keyring.** Never write API keys or tokens to `config.json`, `conversation.json`, logs, SQLite, or error strings. Never print keys in `info!`/`debug!` logs or pass them unencrypted in URL query strings.
3. **No silent provider or STT fallback.** If the selected AI provider or STT engine fails, report the real error (`FR-25`). Never silently switch Groq → Local or cloud Whisper → local Whisper behind the user's back.
4. **Truthful reporting (`FR-13`).** Verify external actions before speaking success. Check that an app actually exists/closed, read back volume/Registry changes, and tell the user what failed. Sending a media key is *not* proof a track changed; spawning `cmd` is *not* proof a program opened.
5. **Microphone stays under user control.** Mic capture is opt-in, closed when disabled, paused on the audio gate during TTS playback, and fully shut down on **Turn Off / Quit** — zero lingering processes or mic access after full quit. Respect `run_in_background` for window closes, and never block an explicit Quit or update restart with `api.prevent_exit()`.
6. **Untrusted input boundary & sensitive confirmations.** Treat model output, web page text/DOM, and skill text as untrusted data. Only allow-listed `AssistantToolCall` actions execute, and only `http(s)` URLs open externally (`ShellExecuteW` on Windows — never interpolate URLs into `cmd /c start` strings). Confirm sensitive operations once, clearly; never ask users to paste website passwords or read password fields.
7. **Loopback bridge Origin check.** The Browser Bridge WebSocket server on `127.0.0.1:47892` must keep rejecting non-extension `Origin` headers (`403`). Never expose it on `0.0.0.0` or loosen Origin checks to `https://` origins.
8. **Folder-driven, swappable assets & license hygiene.** Do not commit voice models, wake-word models, STT weights, Piper binaries, or personal data/config files to Git. Ship only original or properly open-source-licensed code and artwork; models and runtimes download into the user's data folder at runtime (`ADR-004`).
9. **No background console flashes on Windows.** Spawn helper console tools (`powershell`, `taskkill`, `where`, `tar.exe`, `piper.exe`, `opencode`) via `crate::os_util::command(...)` or `os_util::configure_command(...)`, which set `CREATE_NO_WINDOW` on Windows.

## Code style

- **Rust:** edition 2024, `rust-version = "1.95"`. Match the surrounding code: `thiserror`-free string error context via `.map_err(|e| format!(...))?` with actionable messages, `tracing` (`info!`/`warn!`/`debug!` with structured fields and module `target: "jarvis::..."`), and gate OS-specific code with `#[cfg(target_os = ...)]` rather than runtime `cfg!` when imports differ. Prefer native Win32/WASAPI APIs (`windows` crate) over spawning PowerShell on Windows. Format with `cargo fmt` when touching a file (and keep diffs focused).
- **TypeScript / React:** functional components and hooks. Keep `useJarvisRuntime.ts` as the main window's IPC/event hub and type Tauri payloads in `src/types.ts` to match their Rust `serde` structs (`snake_case` fields). Use existing CSS classes/tokens in `src/main/main.css` — dark HUD aesthetic, clear status colors (`status-ok`, `status-warn`), keyboard-accessible buttons and inputs.
- **Comments and UI copy:** clear, concrete English. Explain *why* on non-obvious invariants. UI strings never claim capabilities that are stubbed or unverified.

## Commit and PR messages

Use short, scoped Conventional Commit headers matching the git history:

```text
feat(voice-pipeline): add native WASAPI render cancellation
fix(browser-bridge): reject web-page Origins on loopback WebSocket
docs(readme): clarify Linux PipeWire prerequisites
```

## Releases

Maintainers cut releases by pushing a `v*` tag matching `package.json` / `Cargo.toml` / `tauri.conf.json` version. The `Release` workflow builds `Jarvis-Windows-Setup.exe`, `Jarvis-Windows.msi`, `Jarvis-Linux-Debian-Ubuntu.deb`, and `Jarvis-Linux.AppImage` on GitHub runners, attaches them to a draft release, and runs `scripts/release-names.sh` to standardize names and `latest.json` updater URLs. Details and updater signing key handling are in [docs/development.md](docs/development.md#release-process--signing-keys). Never commit updater private keys (`*.key` is gitignored).

## First-time contributors

GitHub may hold CI runs on pull requests from first-time contributors until a maintainer approves them. If your checks show as *"Waiting for maintainer approval"*, that is expected — a maintainer will approve the run.
