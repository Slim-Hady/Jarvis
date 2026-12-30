# Module: `web-research` — Implementation Spec

**Code Path:** `src-tauri/src/web_research.rs` + `src-tauri/src/agent.rs`  
**Traces To:** `US-05`, `US-07`, `US-19` (`FR-08`, `FR-13`, `FR-14`, `FR-28`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/web-research/decisions.md)

---

## 1. Autonomous Web Search & Page Extraction (`src-tauri/src/web_research.rs`)

Instead of opening browser tabs on search queries, Jarvis executes fast internal HTTP search and extraction using the shared keep-alive `reqwest::Client`:
- `search_web(query, limit)` — queries DuckDuckGo HTML endpoint (with automatic Wikipedia API fallback), extracts real titles, decoded URLs, and snippets (`< 700 ms`).
- `fetch_url_text(url, max_chars)` — fetches a target webpage directly over HTTP, strips scripts/styles/HTML tags, decodes HTML entities, and returns concise readable text for the agent.

---

## 2. Two-Step ReAct Observation Loop (`src-tauri/src/agent.rs`)

- **Step 1:** Active AI model receives workspace context, `plan.md`, live desktop/browser context, and recent workspace history.
- **Observation Hops (up to 2 bounded hops):** When the model calls read/research tools (`web_search_fetch`, `fetch_url`, `read_local_file`, `browser_read_page`), Jarvis runs them immediately, injects the real verified observations back into the model, and gets a grounded spoken answer + any follow-up actions (such as saving researched resources to `plan.md`).
- **Action Execution:** All remaining actions run sequentially and truthfully (`FR-13`), followed by sentence-streaming Piper TTS.

---

## 3. Verification Tests
- `ddg_html_parser_extracts_titles_urls_and_snippets`
- `html_to_plain_text_strips_scripts_styles_and_decodes_entities`
- `read_local_file_blocks_sensitive_secret_paths`
