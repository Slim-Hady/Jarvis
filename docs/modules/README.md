# Jarvis — Modules Index

Every implementation module owns its own documentation folder here
(`implementation.md`, `decisions.md`, and any module-specific notes). Do **not**
name folders after user stories—organize strictly by **module** and trace
user stories (`US-*`) and requirements (`FR-*`) inside each module's docs.

| Module | Code Location | Stories Covered | Docs |
| --- | --- | --- | --- |
| **`core-fsm`** | `src-tauri/src/{state,config,window,commands}.rs` | `US-01`, `US-02`, `US-22`, `US-23` | [implementation.md](file:///home/mohamedhady/coding/jarvis/docs/modules/core-fsm/implementation.md) · [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/core-fsm/decisions.md) |
| **`voice-pipeline`** | `src-tauri/src/audio/` | `US-01`, `US-02`, `US-03`, `US-22` | [implementation.md](file:///home/mohamedhady/coding/jarvis/docs/modules/voice-pipeline/implementation.md) · [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/voice-pipeline/decisions.md) |
| **`companion-overlay`** | `src/companion/`, `src/main/` | `US-01`, `US-02`, `US-23`, `US-24` | [implementation.md](file:///home/mohamedhady/coding/jarvis/docs/modules/companion-overlay/implementation.md) · [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/companion-overlay/decisions.md) |
