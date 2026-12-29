# Architectural Decision Records (ADRs)

Project-wide technical decisions live here as numbered ADRs (`ADR-001-*.md`,
`ADR-002-*.md`, etc.). Module-specific decisions live inside each module's own
folder under `docs/modules/<module-name>/decisions.md`.

## Index

- **Desktop Framework:** Tauri v2 (Rust backend + React/TypeScript frontend) — Windows 10/11 and Linux.
- **Primary Initial Hosted AI Provider:** OpenCode Free (local server + official auth), alongside Groq API, Google Gemini API, and any local model runtime (Qwen 3.5 4B reference model).
- **Offline Wake-Word Engine:** Sherpa-ONNX KWS Zipformer 3.3M (Apache-2.0, supports custom wake phrases).
- **Default Offline Voice (TTS):** Piper `en_US-ryan-medium` (MIT), folder-discovered under `voices/`.
- **2D Companion Assets:** Folder-discovered under `characters/` (built-in open-source default + user-supplied packs such as Itachi).
