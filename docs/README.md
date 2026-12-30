# Jarvis Documentation

Start with the [README](../README.md) for downloads, first-run setup, and what Jarvis can do.

## User guides

- [Supported systems & platform notes](platforms.md) — Windows 10/11 and Linux formats, prerequisites, per-OS behavior, and data folder paths
- [Privacy & security](privacy.md) — microphone lifecycle, network calls, provider data flow, keyring storage, Browser Bridge security
- [Troubleshooting](troubleshooting.md) — missing models, mic permissions, SmartScreen, `.deb`/AppImage issues, provider errors, full quit

## Contributor & architecture guides

- [Development guide](development.md) — local setup, layout, packaging commands, release process and updater keys
- [Contributing](../CONTRIBUTING.md) — PR workflow, non-negotiable engineering invariants, style
- [Product requirements](product/requirements.md) — `FR-*` functional and non-functional requirements
- [User stories & traceability](product/user-stories.md) — `US-*` stories mapped to requirements
- [UI/UX spec](product/ui-ux-spec.md) — desktop shell, Home HUD, and optional floating orb
- [System architecture (C4)](architecture/architecture.md) — context, container, component, FSM, sequence, and data model diagrams
- [Module specs & decisions](modules/) — `core-fsm`, `live-voice`, `autonomous-agent`, `computer-control`, `workspaces`, `web-research`, `voice-pipeline`, `voice-shortcuts`, `desktop-ui`, `desktop-actions`, `model-providers`, `browser-bridge`, `release-packaging`
- [Project-wide ADRs](decisions/README.md) — cross-cutting architectural decisions
