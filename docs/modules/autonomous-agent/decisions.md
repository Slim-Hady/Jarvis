# Module: `autonomous-agent` — Architectural Decisions

## ADR-AA-01: Native Structured Function Calling (`tools` / `tool_calls`) Over Text JSON Parsing
- **Decision:** Send an explicit compact OpenAI-compatible `tools` array (20 tools) to Gemini, Groq, Local, and custom endpoints and read `choices[0].message.tool_calls` directly, while keeping a forgiving JSON fallback parser for OpenCode CLI.
- **Why:** Prompt-only JSON caused models to emit conversational text with zero parsed actions or mismatched keys, violating `FR-13`. Native `tool_calls` guarantees schema-valid parameters and eliminates hallucinated action claims.

## ADR-AA-02: True Multi-Step Act -> Wait -> Observe Loop + Shared Live Tool Bridge
- **Decision:** Execute browser, vision, file, shell, video, and coding tools inside a 15-step autonomous loop (and expose the same verified tool executor + safety gate to `live_voice.rs` for async Gemini Live `functionCalls`).
- **Why:** Real multi-step desktop and coding workflows require live observation after every action, and sharing one executor keeps security gates and verification identical across Live Voice and REST modes.

## ADR-AA-03: Real Thinking Depth (`reasoning_effort: "medium"`) for Tool & Vision Tasks
- **Decision:** Use `"reasoning_effort": "medium"` for Gemini 3.x / 4.x when tools are active (and `"low"` for pure tool-less chat), and `"none"` only for `gemini-2.5-flash` / Groq Qwen3/DeepSeek where default thinking stalls for 4–6 seconds.
- **Why:** `"minimal"` and `"low"` on lite models caused rushed unverified guesses (such as guessing `x.com/SlimHady` and opening a stranger's profile without checking). `"medium"` thinking on tool steps ensures the model reads the grid, verifies post-action screenshots (`Edit profile` vs `Follow`), and self-corrects before replying.

## ADR-AA-04: User-Selectable `Review Access` vs. `Full Access` Permission Mode
- **Decision:** Expose live `Review | Full Access` switching both in Settings and inline on the active `JobActivityCard` on Home and Workspaces, evaluated dynamically before each mutating step.
- **Why:** Users can switch to `Full Access` mid-task with one click while keeping secret-path protection (`FR-11`, `FR-23`) and Stop cancellation permanent.

## ADR-AA-05: Silent Intermediate Execution, Guessed-Profile Block & Mandatory Post-Action Visual Verification
- **Decision:** Keep intermediate tool steps silent (`speak_cues: false`), block guessed personal profile URLs (`x.com/<guessed_user>` when the user asked for `"my profile"` without giving a handle), and automatically attach a gridded post-action verification screenshot (with red click crosshair after `os_click`) after every OS click and unmanaged browser open so the model must verify ground-truth UI state before claiming completion (`FR-13`).
- **Why:** Without post-action vision and handle-guessing guards, models guessed strangers' handles or mis-clicked onto strangers' posts and falsely claimed success.
