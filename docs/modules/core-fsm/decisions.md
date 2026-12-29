# Module: `core-fsm` — Design Decisions

## D-01: Single Authoritative State in Rust
- **Decision:** Only `core-fsm` in Rust may change `AssistantState`. Frontend
  windows are strictly reactive to emitted events.
- **Why:** Prevents the 2D companion animation from ever showing a fake state
  that disagrees with the real backend action or microphone status.

## D-02: Explicit Background & Full-Exit Control (`FR-41`)
- **Decision:** Provide both a `run_in_background` toggle and an explicit
  **Turn Off / Quit** action.
- **Why:** Users must be able to stop Jarvis, the mic listener, and the
  overlay completely whenever they do not want background execution.

## D-03: Zero Secrets in `config.json`
- **Decision:** `config.json` holds only non-sensitive preferences (names,
  wake phrase, toggles, active asset IDs, everyday defaults). Secrets belong
  exclusively in the OS Secure Keyring.
