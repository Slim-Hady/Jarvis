# Jarvis — User Stories

User stories derived directly from the functional requirements in
[requirements.md](file:///home/mohamedhady/coding/jarvis/docs/product/requirements.md).
Each story is tagged with its target release (`[v1]` or `[Later]`) and mapped
to the exact `FR-*` IDs it satisfies.

---

## Epic 1: Voice, Activation & Conversation

### US-01: Activate Jarvis by wake word or push-to-talk `[v1]`
- **FRs:** `FR-01`, `FR-02`, `FR-17`
- **Story:** As a desktop user, I want to start talking to Jarvis using either
  an opt-in wake phrase ("Hey, Jarvis") or push-to-talk, so that I can use
  hands-free voice when convenient and manual activation when I want stricter
  privacy.
- **Acceptance criteria:**
  - Wake-word listening is disabled by default (opt-in) and can be toggled off
    without affecting push-to-talk.
  - A clear visual indicator appears whenever the microphone is actively
    listening.
  - Saying the wake phrase or holding/clicking push-to-talk transitions Jarvis
    into the listening state.

### US-02: See status and interrupt Jarvis anytime `[v1]`
- **FRs:** `FR-02`, `FR-38`
- **Story:** As a user, I want to see whether Jarvis is listening, thinking,
  speaking, or in an error state, and stop speech or tasks immediately (even
  while audio is playing from my speakers), so that I always stay in control
  and never have to wait through an unwanted response or action.
- **Acceptance criteria:**
  - The UI clearly distinguishes listening, thinking, speaking, and error
    states.
  - Clicking the companion, clicking Stop, or pressing the cancel hotkey
    immediately halts TTS playback or cancels an uncommitted in-progress task
    and reports the stopped state.

### US-03: Mix text, speech input, and speech output `[v1]`
- **FRs:** `FR-03`, `FR-26`
- **Story:** As a user, I want to enable or disable speech input and speech
  output independently, so that I can use text-only mode in quiet environments
  or combine different STT and TTS engines.
- **Acceptance criteria:**
  - The user can send requests via text even when microphone/STT is disabled.
  - The user can disable TTS to receive text-only responses.
  - STT and TTS engines can be configured independently.

### US-04: Choose language, voice, and mixed-language handling `[v1]`
- **FRs:** `FR-04`, `FR-05`, `FR-26`
- **Story:** As a multilingual user, I want to choose a default language and
  voice, install additional language packs, and keep technical terms in their
  original language, so that Jarvis speaks naturally without awkwardly
  translating technical concepts.
- **Acceptance criteria:**
  - English works out of the box without extra downloads.
  - The user can explicitly switch conversation language mid-session.
  - Technical terms and proper names remain in their original language when
    translation would reduce clarity.
  - Downloadable language/voice assets list their source, license, size, and
    removal instructions.

### US-05: Manage conversation context and privacy `[v1]`
- **FRs:** `FR-06`, `FR-17`
- **Story:** As a user, I want Jarvis to remember follow-up context within a
  conversation while letting me start fresh and delete stored audio or
  transcript history, so that multi-turn chats feel natural without losing
  control over my data.
- **Acceptance criteria:**
  - Follow-up requests reference prior turns in the active conversation.
  - The user can start a new conversation with empty context.
  - The user can delete locally stored conversation history, transcripts, and
    audio data.

### US-06: Practice English on demand `[v1]`
- **FRs:** `FR-07`, `FR-04`, `FR-05`
- **Story:** As a learner, I want to ask Jarvis to help me practice English
  with corrections, translations, or slower explanations only when I ask for
  it, so that I can improve my English without getting unsolicited grammar
  corrections during normal tasks.
- **Acceptance criteria:**
  - In ordinary conversation, Jarvis does not interrupt with unsolicited
    English corrections.
  - When the user requests English practice, corrections, or translations,
    Jarvis adapts its responses accordingly.

---

## Epic 2: Desktop & Browser Actions

### US-07: Open local applications and URLs `[v1]`
- **FRs:** `FR-08`, `FR-13`, `FR-14`
- **Story:** As a Windows or Linux user, I want to ask Jarvis to open an
  application or URL by voice or text, so that I can launch everyday tools
  quickly without touching the keyboard or mouse.
- **Acceptance criteria:**
  - Asking to open a configured application (e.g., terminal) or URL launches it
    and reports a verified success result.
  - If the application name is ambiguous or not found, Jarvis asks one
    clarifying question or reports an actionable error instead of guessing.
  - Supported on Windows 10, Windows 11, and Linux (with distro-specific
    limitations documented).

### US-08: Control applications, files, settings, and software installs `[Later]`
- **FRs:** `FR-09`, `FR-10`, `FR-13`, `FR-15`
- **Story:** As a power user, I want Jarvis to manage files, change settings,
  run commands, install/upgrade packages, and operate desktop apps (including
  via OS accessibility/UI automation when no direct integration exists), so
  that Jarvis can complete full multi-step workflows on my laptop.
- **Acceptance criteria:**
  - For software installs/upgrades, Jarvis displays the package source, command,
    and whether elevated privileges are needed, then asks for confirmation once.
  - When an application lacks a direct integration, Jarvis uses supported OS
    accessibility/UI automation or truthfully reports that it cannot reliably
    perform the action.
  - Completion is reported only after verifying the outcome.

### US-09: Sign in and run browser/cloud workflows safely `[Later]`
- **FRs:** `FR-09`, `FR-11`, `FR-12`, `FR-14`, `FR-15`, `FR-13`
- **Story:** As a user, I want Jarvis to help me sign into web services,
  register accounts, or create cloud resources (e.g., a Cloudflare R2 bucket)
  using my browser and official OAuth flows, so that I can automate web tasks
  without giving away passwords or letting Jarvis submit unverified data.
- **Acceptance criteria:**
  - If the sign-in method is unspecified, Jarvis asks which method to use.
  - If OAuth shows multiple accounts, Jarvis asks which account to pick.
  - Jarvis never asks for or stores website passwords.
  - For registration or form submission, Jarvis uses only user-provided or
    authorized details, asks for missing fields, never invents personal data,
    and shows the final summary for confirmation before submitting.
  - After creation/submission, Jarvis reports the verified result.

---

## Epic 3: Clarification, Confirmation & Activity Transparency

### US-10: Clarify missing details before acting `[v1]`
- **FRs:** `FR-14`
- **Story:** As a user, I want Jarvis to ask one concise question whenever my
  request is ambiguous or missing required details, so that it does not guess
  at important parameters like account, target app, or resource name.
- **Acceptance criteria:**
  - When required parameters are missing or ambiguous, Jarvis asks one focused
    question at a time before executing.

### US-11: Confirm sensitive operations once, clearly `[v1]`
- **FRs:** `FR-15`, `FR-13`
- **Story:** As a user, I want Jarvis to show me the exact target and planned
  change before any sensitive operation and ask for confirmation once, so that
  I prevent accidents without being annoyed by repeated prompts for the same
  action.
- **Acceptance criteria:**
  - Before deletions, installs, purchases, registrations, permission/account
    changes, or elevated commands, Jarvis summarizes the target and material
    changes.
  - After one explicit approval, Jarvis executes the operation without asking
    again unless the target or material details change or a new sensitive
    operation is needed.

### US-12: Review what Jarvis did in an activity view `[v1]`
- **FRs:** `FR-16`
- **Story:** As a user, I want to view a log of requested tasks, actions taken,
  confirmations given, and outcomes, so that I can audit what Jarvis did on my
  computer without exposing sensitive data.
- **Acceptance criteria:**
  - The activity view lists each task, its executed actions, confirmations, and
    verified outcome or error.
  - Secrets and unnecessary sensitive content are excluded from the activity
    view.

---

## Epic 4: Skills & Community Extensibility

### US-13: Use relevant skills automatically in the background `[v1]`
- **FRs:** `FR-18`
- **Story:** As a user, I want Jarvis to automatically discover and apply
  relevant built-in or installed skills (such as a "Grill Me" skill for
  brainstorming an app idea) without announcing which skill it picked, so that
  conversations feel natural and helpful.
- **Acceptance criteria:**
  - Jarvis searches built-in and user-installed skills using their descriptions
    and applies one or more matching skills silently.
  - Jarvis does not announce the selected skill name during ordinary
    conversation.
  - If no skill matches, Jarvis falls back cleanly to general conversation.

### US-14: Control skill capabilities and manage extensions `[v1]`
- **FRs:** `FR-19`, `FR-20`
- **Story:** As a security-conscious user, I want to inspect, enable, disable,
  and remove skills, providers, and integrations, and control which capabilities
  each skill can access, so that third-party skills cannot abuse my system.
- **Acceptance criteria:**
  - Users can list, enable, disable, and remove installed skills, model
    providers, and integrations.
  - Users can review and revoke per-skill capability grants.
  - Skill instructions alone cannot grant capabilities or bypass per-action
    confirmation for sensitive operations.

### US-15: Build and test community providers and integrations `[v1]`
- **FRs:** `FR-21`, `FR-27`
- **Story:** As an open-source contributor, I want a documented, versioned
  provider/integration interface and an automated conformance test suite, so
  that I can add a new AI provider, skill, or tool without modifying Jarvis's
  core conversation engine.
- **Acceptance criteria:**
  - The provider and integration interfaces are documented and versioned.
  - Adding a new model provider does not require changing core conversation
    flow.
  - A provider conformance test suite verifies configuration, request/response,
    streaming, cancellation, timeouts, and error handling.

---

## Epic 5: AI Models & Provider Management

### US-16: Configure and switch between hosted and local AI providers `[v1]`
- **FRs:** `FR-22`, `FR-24`
- **Story:** As a user, I want to choose between OpenCode Free/Go, Groq API,
  Google Gemini API, and any local model (such as Qwen 3.5 4B on my laptop)
  and test my setup, so that I can balance cost, speed, and privacy.
- **Acceptance criteria:**
  - Users can configure and select OpenCode (Free/Go where available), Groq,
    Gemini, or a local model runtime.
  - Users can validate/test a provider configuration before using it.
  - The UI clearly indicates when a selected provider will send data to a remote
    hosted service.

### US-17: Store API credentials securely `[v1]`
- **FRs:** `FR-23`
- **Story:** As a user, I want my API keys and tokens stored in my operating
  system's secure credential store, so that secrets are never leaked in logs,
  chat history, or plain-text config files.
- **Acceptance criteria:**
  - Provider credentials are stored via OS secure credential storage where
    available.
  - Secrets never appear in application logs, conversation history, or
    plain-text settings files.

### US-18: Handle provider failures without silent data redirection `[v1]`
- **FRs:** `FR-25`
- **Story:** As a user, I want clear, actionable errors when an AI provider
  times out, hits rate limits, or fails—while keeping my conversation intact—so
  that I can retry or manually switch providers without my data being silently
  sent to another service.
- **Acceptance criteria:**
  - Timeouts, rate limits, invalid configs, and unavailable models produce clear
    actionable errors.
  - Jarvis never silently switches to another provider on failure.
  - Conversation history is preserved so the user can retry or explicitly pick
    another provider.

---

## Epic 6: Documents & Local Knowledge

### US-19: Read and explain local documents with consent `[Later]`
- **FRs:** `FR-28`, `FR-05`
- **Story:** As a user, I want Jarvis to read and explain a local document I
  select—preserving technical terms when helpful—while clearly telling me which
  file it will read and never uploading it to a hosted model without my
  consent.
- **Acceptance criteria:**
  - Jarvis states which local file it will read before accessing it.
  - If a hosted model is active, Jarvis obtains explicit user awareness and
    consent before uploading document content.
  - Technical terms can be preserved in their original language during
    explanations.

---

## Epic 7: Mobile Pairing & Remote Control

### US-20: Pair a mobile device and revoke access `[Later]`
- **FRs:** `FR-29`
- **Story:** As a user, I want to securely pair my phone with my Windows or
  Linux laptop and review or revoke paired devices, so that only my trusted
  devices can send commands to my computer.
- **Acceptance criteria:**
  - Pairing uses an authenticated setup flow.
  - Users can view all paired devices and revoke any device at any time.

### US-21: Send desktop commands from a paired mobile device `[Later]`
- **FRs:** `FR-30`, `FR-15`, `FR-13`
- **Story:** As a user away from my desk, I want to speak a command to my
  paired mobile device (e.g., "open terminal on my laptop") and get back the
  real status, so that I can control my nearby computer remotely without false
  success messages.
- **Acceptance criteria:**
  - Supported desktop actions sent from a paired mobile device execute on the
    paired computer and return verified status/results.
  - Paired mobile requests still enforce confirmation rules for sensitive
    operations.
  - Waking a sleeping computer is best-effort; if the computer is unreachable
    or cannot be woken, Jarvis truthfully reports the failure.

---

## Epic 8: Companion Overlay & Personalization

### US-22: Customize assistant name, wake phrase, and user greeting `[v1]`
- **FRs:** `FR-31`, `FR-40`, `FR-01`
- **Story:** As a user, I want to rename Jarvis to a name I prefer (such as
  "Ivy"), use that name as my wake phrase, and choose how the assistant
  addresses me (e.g., "Sir" or "Hady" → "Hey, Hady, how can I help you?"), so
  that the assistant feels personal to me.
- **Acceptance criteria:**
  - Users can set a custom assistant name, wake phrase, and preferred user
    name/title in settings.
  - Wake-word detection, UI labels, wake greeting (text now, spoken once TTS
    is enabled), and assistant self-references reflect the chosen names.

### US-23: Summon only the 2D companion overlay and control background running `[v1]`
- **FRs:** `FR-32`, `FR-41`, `FR-01`, `FR-02`
- **Story:** As a desktop user, I want saying my wake phrase to wake only the
  lightweight 2D companion on my screen while the full application stays in
  the background, and I want a clear setting to turn background running ON or
  OFF (or quit completely), so that Jarvis never runs in the background when I
  don't want it to.
- **Acceptance criteria:**
  - When background mode is enabled, the app stays in the system tray and
    voice activation wakes only the floating 2D companion without forcing the
    full GUI window open.
  - Clicking the companion, tray icon, or requesting settings opens the full
    desktop GUI on demand.
  - Users can toggle **Run in Background** and **Start on Login** in desktop
    settings, or click **Turn Off / Quit** to completely stop the app,
    microphone listener, and companion overlay (zero background process).

### US-24: Choose or upload a 2D companion with expressive states `[v1]`
- **FRs:** `FR-33`, `FR-34`, `FR-02`
- **Story:** As a user, I want a floating 2D animated companion on my screen
  (using a built-in default or my own uploaded animation pack) that visually
  shows when it is listening, thinking, has an idea, is stuck, or reacting
  emotionally, so that interacting with the assistant feels alive and
  immediately readable.
- **Acceptance criteria:**
  - A built-in default 2D companion works out of the box.
  - Users can upload and select custom 2D character/animation packs from the
    full GUI settings.
  - The companion displays distinct visual cues for listening, thinking
    (thought cloud), idea/success (lit lamp), no idea/failure (lamp off), and
    emotions (happy, sad, laughing).

### US-25: Watch the 2D companion visually interact with apps and browser `[Later]`
- **FRs:** `FR-35`, `FR-08`, `FR-09`, `FR-13`
- **Story:** As a user, I want the 2D companion to move toward target apps or
  browser elements (such as gliding to Firefox and playing a click animation)
  while executing my request, so that I can visually follow what the assistant
  is doing on my screen.
- **Acceptance criteria:**
  - When target screen coordinates are available (e.g., X11/Windows), the
    companion moves toward the target icon or window and plays an interaction
    animation in sync with backend execution.
  - When target coordinates are unavailable or restricted by the OS/compositor
    (e.g., Wayland), the companion falls back gracefully to an in-place or
    window-edge animation without blocking the action.
  - Visual animations never falsely indicate success if the underlying action
    fails.

---

## Epic 9: Coding Workflows, Fast Routing & Background Tasks

### US-26: Implement code and get a line-by-line walkthrough `[Later]`
- **FRs:** `FR-36`, `FR-14`, `FR-15`, `FR-13`
- **Story:** As a developer, I want Jarvis to implement coding requests—using
  OpenCode when available or falling back to my local model with editor and
  terminal tools—open my code editor, summarize what changed, and explain each
  changed file line by line when I ask, so that I stay in control and
  understand every change.
- **Acceptance criteria:**
  - If multiple code editors are installed and no default is set, Jarvis asks
    which editor to open; if only one (e.g., VS Code) is installed, it opens
    it directly.
  - When a coding agent like OpenCode is available, Jarvis delegates to it;
    otherwise it uses the active local model with available extensions,
    terminal, and file tools.
  - Sensitive actions (such as destructive deletes, package installs, or git
    push) still require single explicit confirmation.
  - After completion, Jarvis reports a verified summary and, if asked to
    explain line by line, opens each changed file and explains it simply.

### US-27: Execute simple local commands instantly `[v1]`
- **FRs:** `FR-37`, `FR-08`
- **Story:** As a user, I want simple commands like "Open Firefox" or "Stop"
  to run immediately via a fast local shortcut without waiting for an AI model
  response, so that everyday actions feel snappy.
- **Acceptance criteria:**
  - Unambiguous local commands begin execution within the local latency target
    without requiring an LLM round-trip.
  - Natural or complex requests automatically fall back to the configured AI
    model.

### US-28: Run long tasks in the background without blocking quick commands `[Later]`
- **FRs:** `FR-39`, `FR-02`, `FR-16`
- **Story:** As a user, I want long-running tasks (like coding or installing
  software) to run in the background with live progress while I can still ask
  Jarvis to do quick unrelated tasks, so that my assistant never feels frozen.
- **Acceptance criteria:**
  - Long-running jobs show live progress on the companion and in the activity
    view.
  - The user can run quick unrelated commands (e.g., opening an app or asking
    a question) without cancelling the active background job.

### US-29: Save and edit everyday defaults `[v1]`
- **FRs:** `FR-40`, `FR-14`
- **Story:** As a user, I want Jarvis to remember my preferred browser, code
  editor, terminal, and projects folder in an editable settings list, so that
  it doesn't ask me the same basic setup questions every day.
- **Acceptance criteria:**
  - Users can view, update, and clear saved defaults in Settings.
  - Jarvis uses saved defaults automatically unless the user specifies
    otherwise, and asks only when a default is missing or ambiguous.

---

## Traceability Matrix

| FR ID | Release | Covered By User Stories |
| --- | --- | --- |
| `FR-01` | v1 | `US-01` |
| `FR-02` | v1 | `US-01`, `US-02` |
| `FR-03` | v1 | `US-03` |
| `FR-04` | v1 | `US-04`, `US-06` |
| `FR-05` | v1 | `US-04`, `US-06`, `US-19` |
| `FR-06` | v1 | `US-05` |
| `FR-07` | v1 | `US-06` |
| `FR-08` | v1 | `US-07` |
| `FR-09` | Later | `US-08`, `US-09` |
| `FR-10` | Later | `US-08` |
| `FR-11` | Later | `US-09` |
| `FR-12` | Later | `US-09` |
| `FR-13` | v1 | `US-07`, `US-08`, `US-09`, `US-11`, `US-21` |
| `FR-14` | v1 | `US-07`, `US-09`, `US-10` |
| `FR-15` | v1 | `US-08`, `US-09`, `US-11`, `US-21` |
| `FR-16` | v1 | `US-12` |
| `FR-17` | v1 | `US-01`, `US-05` |
| `FR-18` | v1 | `US-13` |
| `FR-19` | v1 | `US-14` |
| `FR-20` | v1 | `US-14` |
| `FR-21` | v1 | `US-15` |
| `FR-22` | v1 | `US-16` |
| `FR-23` | v1 | `US-17` |
| `FR-24` | v1 | `US-16` |
| `FR-25` | v1 | `US-18` |
| `FR-26` | v1 | `US-03`, `US-04` |
| `FR-27` | v1 | `US-15` |
| `FR-28` | Later | `US-19` |
| `FR-29` | Later | `US-20` |
| `FR-30` | Later | `US-21` |
| `FR-31` | v1 | `US-22` |
| `FR-32` | v1 | `US-23` |
| `FR-33` | v1 | `US-24` |
| `FR-34` | v1 | `US-24` |
| `FR-35` | Later | `US-25` |
| `FR-36` | Later | `US-26` |
| `FR-37` | v1 | `US-27` |
| `FR-38` | v1 | `US-02` |
| `FR-39` | Later | `US-28` |
| `FR-40` | v1 | `US-29` |
| `FR-41` | v1 | `US-23` |
