# Module: `autonomous-agent` — Implementation Spec

**Code Paths:**
- `src-tauri/src/agent.rs` — Full 15-step Act -> Wait -> Observe -> Verify autonomous loop, shared `execute_live_tool_call` bridge for Gemini Live, anti-tab-spam & URL-hallucination guard, and post-failure honesty check
- `src-tauri/src/jobs.rs` — Non-blocking Background Job Coordinator, step timeline, cancellation, and Review/Full approval gate
- `src-tauri/src/providers/{mod.rs, openai_compat.rs}` — Native OpenAI/Gemini `tools` function calling (including `edit_video`), multimodal JPEG vision messages, balanced `reasoning_effort`, and forgiving JSON fallback parser
- `src/main/components/JobActivityCard.tsx` — Live step timeline, elapsed timer, inline `Review | Full Access` switch, Approve/Deny controls, and Stop kill-switch

**Traces To:** `US-06`, `US-07`, `US-08`, `US-09`, `US-12` (`FR-06`, `FR-08`, `FR-09`, `FR-10`, `FR-12`, `FR-13`, `FR-14`, `FR-15`, `FR-25`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/autonomous-agent/decisions.md)

---

## 1. Architecture Overview

Supports BOTH **REST Autonomous Runs** (up to 15 sequential Act -> Wait -> Observe -> Verify steps) and **Async Tool Calls from Gemini Live (`live_voice.rs`)** using one shared execution, safety-gate, and verification core:

```text
Voice (Gemini Live) OR Workspace / REST Voice Input
  ├── Fast Local Path (< 15 ms) -> unambiguous single desktop/file/media commands
  └── Autonomous Job Coordinator (src-tauri/src/jobs.rs)
        ├── Step Loop (1..=15) OR Single Live Tool Dispatch:
        │     1. Anti-Tab-Spam & URL-Hallucination Guard (blocks duplicate host tabs, guessed /profile /notifications /explore URLs, and tab opens when user asked for "same tab/browser")
        │     2. Safety Gate (`review` pauses once for mutating/external actions; `full` runs straight through)
        │     3. Truthful Tool Execution (Browser CDP/Default, Screen Vision, OS Input, Files, Shell, OpenCode, edit_video, Web Research)
        │     4. Emit live `job:updated` event (silent intermediate steps by default)
        │     5. Post-failure honesty check: if actions failed, forbid false "I clicked/opened it" claims (`FR-13`)
        └── Persist verified turn + tool summaries into active Workspace (`history.json` / `plan.md`)
```

---

## 2. Native Structured Tool Catalog (20 Compact Tools)

| Category | Tools |
| --- | --- |
| **Browser (CDP / Extension / Default)** | `open_browser_tab`, `browser_control` (`click`, `navigate`, `type`, `scroll`, `history`, `switch_tab`, `close_tab`, `read_page`, `screenshot`) |
| **Screen Vision & OS Input** | `capture_screen`, `os_input` (`click`, `type`, `hotkey`, `scroll`) |
| **Files, Shell, Coding & Video** | `find_files`, `open_file`, `list_directory`, `read_local_file`, `write_local_file`, `edit_local_file`, `run_shell`, `delegate_coding_task`, `edit_video` |
| **Web Research** | `web_search_fetch`, `fetch_url` |
| **Desktop & System** | `open_app`, `close_app`, `system_control` (`volume`, `media`, `info`, `show_hud`, `hide_hud`, `sleep`, `clear_memory`) |
| **Workspace** | `workspace_write_plan`, `workspace_check_todo` |

---

## 3. Anti-Tab-Spam, URL-Hallucination & Honesty Guards
1. **Per-Host Tab Limit:** Tracks normalized hostnames opened via `open_browser_tab` within a job; blocks opening a second tab to the same host (e.g., `x.com` twice) and instructs the model to interact with the already-open tab.
2. **"Same Tab / Same Browser" Respect:** If the user prompt explicitly says `"same tab"`, `"same browser"`, `"already open"`, or `"don't open a new tab"`, blocks `open_browser_tab` and routes directly to visual/DOM interaction.
3. **Guessed Social Subpath Block:** Rejects hallucinated URLs like `x.com/profile`, `twitter.com/profile`, or unrequested `x.com/notifications` / `x.com/explore` when the user asked for their profile.
4. **Post-Failure Honesty Guard:** If an attempted OS/browser action failed and zero clicks succeeded, prevents claiming `"I have clicked your profile"` and nudges the model to report the real error truthfully (`FR-13`).

---

## 4. Verification Tests
- `openai_tool_schema_contains_full_autonomous_catalog`
- `forgiving_parser_normalizes_name_args_and_nested_tool_shapes`
- `parse_chat_completion_extracts_native_tool_calls_and_text`
- `safety_classifier_distinguishes_safe_reads_from_mutating_actions`
- `job_store_tracks_steps_approval_and_cancellation`
- `tab_spam_guard_blocks_duplicate_host_and_guessed_x_subpaths`
- `hallucination_detector_catches_fake_opening_and_research_claims`
