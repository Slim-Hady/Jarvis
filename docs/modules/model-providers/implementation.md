# Module: `model-providers` — Implementation Spec

**Code Path:** `src-tauri/src/providers/{mod.rs, keyring.rs, opencode.rs, openai_compat.rs}` + `src/main/components/ModelsTab.tsx`  
**Traces To:** `US-05`, `US-07`, `US-16`, `US-17`, `US-18`, `US-27` (`FR-06`, `FR-08`, `FR-13`, `FR-21`–`FR-25`, `FR-27`, `FR-37`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/model-providers/decisions.md)

---

## 1. Unified Provider Interface (`src-tauri/src/providers/mod.rs`)

Users can manage any number of named `ProviderProfile` entries (Orca-IDE style: add, configure, switch, test, or remove providers freely):

```rust
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Opencode,
    Groq,
    Local,
    OpenaiCompatible,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderProfile {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub base_url: String,
    pub model: String,
    pub remote: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderTestResult {
    pub ok: bool,
    pub provider: String,
    pub model: String,
    pub latency_ms: u64,
    pub reply: String,
    pub detail: String,
}
```

### Supported Providers (`v1`)

| Provider | Transport | Auth / Secret Storage | Model Discovery | Remote Data Flow |
| --- | --- | --- | --- | --- |
| **OpenCode** | Local `opencode` CLI (`opencode run -m <model> --format json`) | Official `opencode auth` session (zero passwords in Jarvis) | Dynamic via `opencode models` | Remote (hosted via OpenCode) |
| **Groq API** | HTTPS `https://api.groq.com/openai/v1/chat/completions` | OS Secure Keyring (`secret-tool` / OS credential vault) — **never** in `config.json` or logs | Dynamic `/openai/v1/models` with sensible presets | Remote (Groq Cloud) |
| **Local Mode** | Local HTTP (`http://localhost:11434/v1/chat/completions`, configurable) | None required | Dynamic `/models` from local server (e.g., `qwen3.5:4b`) | Local only |

---

## 2. Voice Request Routing Flow (`FR-37` + `FR-22`)

1. User wakes Jarvis (`"Hey Jarvis"`) and speaks any phrase or connected
   sentence (transcribed offline by tiny **Whisper `base.en` `int8`**).
2. **Fast Path (`< 100 ms`):** Check `match_transcript_to_shortcut()`. If an
   enabled shortcut matches (`terminal on`, `Jarvis show`, `Jarvis hide`,
   `Jarvis sleep`, `Jarvis turn off`), run immediately without calling an AI
   model.
3. **AI Brain Path (connected / natural sentences):**
   - Transition FSM → `AssistantState::Thinking`.
   - Call the **user's selected** `ProviderKind` with conversation history and
     the compact Jarvis system + tool prompt.
   - **No Silent Fallback (`FR-25`):** If the selected provider fails (timeout,
     missing API key, unreachable local server, rate limit), report an
     actionable error and preserve conversation history — never switch
     providers silently.
   - **Trust Boundary & Verified Actions (`FR-13`):** Only execute allow-listed
     v1 desktop actions (`OpenApp`, `CloseApp`, `OpenUrl`, `ShowHud`,
     `HideHud`, `Sleep`) after verifying real OS outcomes. If an action fails,
     append the truthful failure reason to the spoken reply.
   - Speak the verified reply via Piper TTS (`Speaking` → `Listening`).

---

## 3. IPC Commands (`commands.rs`)

| Command | Input | Output | Purpose |
| --- | --- | --- | --- |
| `list_provider_models` | `provider_id: String` | `Result<Vec<String>, String>` | Lists available models for the selected provider profile (`opencode models` or `/models`). |
| `set_provider_api_key` | `provider_id: String, api_key: String` | `Result<(), String>` | Stores key strictly in OS Secure Keyring keyed by provider ID (never `config.json`). |
| `clear_provider_api_key` | `provider_id: String` | `Result<(), String>` | Deletes stored key from OS Secure Keyring. |
| `test_provider_connection` | `provider_id: Option<String>` | `Result<ProviderTestResult, String>` | Sends a real tiny test prompt to the model and returns latency + actual reply for inline display. |
| `clear_conversation` | — | `()` | Resets active conversation history & OpenCode session ID (`FR-06`). |

---

## 4. Verification & Conformance Tests (`FR-27`)
- `parse_structured_reply_extracts_reply_and_actions`
- `parse_plain_text_reply_falls_back_gracefully`
- `parse_opencode_ndjson_extracts_text_and_session`
- `groq_missing_key_returns_actionable_error_without_fallback`
- `local_invalid_url_returns_actionable_error`
- `config_never_serializes_api_keys`
