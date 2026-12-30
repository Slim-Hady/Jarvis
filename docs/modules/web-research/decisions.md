# Module: `web-research` — Design Decisions

## ADR-WR-01: Internal Web Search Over Opening Browser Tabs
- **Decision:** Route "search for ..." / "find best ..." queries through internal HTTP search (`web_search_fetch`) in the ReAct agent loop rather than opening a new browser tab.
- **Why:** Users want Jarvis to research and synthesize real answers and resources directly — opening a Google tab and telling the user "I can't see the results" breaks the core assistant experience. Browser tabs open only when the user explicitly asks to open a site or link.

## ADR-WR-02: Bounded 2-Step Observation Loop Before Speaking
- **Decision:** Allow up to 2 observation-only tool hops (`web_search_fetch`, `fetch_url`, `read_local_file`, `browser_read_page`) before generating the final spoken reply.
- **Why:** Enables Jarvis to actually read a local PDF (via `pdftotext`), read web search results, or read an open webpage and then give an informed human answer instead of pretending it read the file.
