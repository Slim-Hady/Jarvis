# Jarvis — Product Requirements

## 1. Product summary

Jarvis is an open-source, voice-first personal agent for the user's computer.
Its long-term goal is to do anything the user can normally do on their own
laptop: operate applications and the browser, work with files, run programs,
change settings, and complete workflows through connected services. The user
can ask by voice or text and Jarvis should carry out the task using available
integrations and computer controls, rather than being limited to a small
permanent list of commands.

Jarvis asks concise questions when it needs information or the user's intent
is unclear. Before a sensitive operation, it describes the target and change,
asks for confirmation, and proceeds after approval without repeating the same
prompt. Its capabilities are still bounded by the user's permissions, the
computer's hardware and operating system, and the interfaces available to
control applications or services. When it cannot complete a task, it explains
the limitation instead of claiming success or silently doing something else.

## 2. Product goals

- Make common desktop tasks quick to request in natural language.
- Build toward general-purpose control of the user's laptop and connected
  services, including multi-step tasks across applications.
- Support useful conversation, including project discovery and English
  practice.
- Let users choose between local and hosted AI models.
- Support additional languages and voices through separately installable
  language assets.
- Make providers, skills, and integrations extensible by the open-source
  community.
- Let users send voice requests from a paired mobile device to their nearby
  Windows or Linux computer.
- Keep users in control of authentication, data sharing, and consequential
  changes.

## 3. User experience principles

1. **Fast, not falsely instantaneous.** Wake-word detection and simple local
   commands should feel immediate. Opening an application still depends on the
   operating system; network and model-based tasks take longer. Jarvis must not
   promise sub-millisecond application launches.
2. **Ask when uncertain.** Ask one clear question at a time when required
   information or intent is missing. Do not guess at account, destination,
   package, bucket name, or other consequential details.
3. **Show what will happen.** Before a high-impact action, summarize the target
   and planned change and ask the user to confirm.
4. **Be interruptible and transparent.** Users can stop speech or cancel a
   task, and can see what Jarvis is doing.
5. **Keep the user in charge of sign-in.** Use the service's supported OAuth
   flow or an existing browser session. If the user has not specified a
   sign-in method, ask which method to use. If OAuth presents multiple
   accounts, ask the user to choose one. Jarvis may proceed with the selected
   account through the normal OAuth flow, but must not ask the user to tell it
   their password or attempt to bypass authentication.
6. **Confirm sensitive operations once, clearly.** State the account or target
   and exactly what will be submitted or changed. Once the user confirms, do
   that operation; ask again only if its target or material details change or
   another sensitive operation is needed.
7. **Respect language choice.** Speak the selected language and handle
   multilingual text, including technical words that are more natural in
   another language.

## 4. Core user journeys

### 4.1 Wake and open an application

1. The user says, "Hey, Jarvis."
2. Jarvis indicates it is ready and listens for a request.
3. The user says, "Open the terminal."
4. Jarvis opens the configured terminal and reports success or an actionable
   error.

The user can also start this interaction with push-to-talk. Both activation
methods are supported; wake-word listening is opt-in.

### 4.2 Future journey: use a paired mobile device

1. The user pairs their mobile device with their Windows or Linux computer
   through an authenticated setup flow.
2. The user says, "Hey, Jarvis, open [application] on my laptop" to the mobile
   device.
3. Jarvis sends the request to the paired computer, which reports whether it is
   available and carries out the supported action.
4. If the laptop is asleep or powered off, waking it is possible only when the
   computer and network are configured to support it. Jarvis reports when it
   cannot reach or wake the laptop; it must not claim success.

### 4.3 Discuss an idea with a skill

1. The user says, "Let's discuss my app idea."
2. Jarvis searches its built-in and user-installed skills for relevant
   capabilities, such as a "Grill Me" skill.
3. Jarvis uses the skill or combination of skills that best fits the request,
   following their instructions to ask useful questions and help clarify the
   idea. Skill selection happens in the background; Jarvis does not announce
   which skill it chose.
4. If no suitable skill is available, Jarvis continues with its general
   conversation ability or asks what the user wants to focus on.

### 4.4 Sign in, register, and create a cloud resource

1. The user says, "Open Cloudflare R2 and create a bucket."
2. If the user has not said how to sign in, Jarvis asks which available method
   to use, such as OAuth or signing up.
3. For OAuth, Jarvis opens the official flow. If it finds multiple available
   accounts, it asks the user which account to use, then continues with that
   account through the provider's normal flow.
4. If the user chooses registration, Jarvis fills only information the user
   has provided or explicitly made available to Jarvis. It asks for missing
   required information and shows the completed registration details for
   confirmation before submitting them.
5. After authentication, Jarvis asks for missing resource details, such as
   the bucket name, then summarizes the account, resource, and settings.
6. After the user confirms the bucket creation, Jarvis creates it and reports
   the verified result. It does not ask for that same confirmation again.

### 4.5 Install or upgrade software

1. The user requests a specific package or application.
2. Jarvis identifies the package source and proposed installation command.
3. Jarvis shows the source and any elevated permissions required.
4. Before the sensitive operation, Jarvis explains what will be downloaded or
   installed, from where, and whether administrator privileges are required.
   It asks for confirmation once, then proceeds if approved. If the package,
   source, or required privileges materially change, it asks again.
5. Jarvis reports the verified outcome and any errors.

### 4.6 Learn English or use another language

1. The user chooses a conversation language and, when available, a voice.
2. Jarvis converses in that language, adapting explanations and practice to the
   user's request.
3. The user can request translation, correction, slower speech, or mixed
   language explanations.
4. For a document explanation, Jarvis can preserve technical terms in their
   original language while explaining surrounding text in the chosen language.

## 5. Functional requirements

Each functional requirement is tagged with its target release: `[v1]` for the
first usable release, or `[Later]` for subsequent milestones.

### 5.1 Voice, activation, and conversation

- **FR-01 `[v1]`:** The system should be able to activate listening via both an
  opt-in configurable wake phrase (e.g., "Hey, Jarvis") and push-to-talk /
  click-to-talk, allowing users to disable wake-word listening and use
  push-to-talk independently.
- **FR-02 `[v1]`:** The system should be able to display clear listening,
  thinking, speaking, and error states, and allow the user to stop speech
  output or cancel an in-progress task at any time.
- **FR-03 `[v1]`:** The system should be able to support text input, speech
  input (STT), and speech output (TTS) as independently selectable
  capabilities, allowing text-only mode or mixing different speech engines.
- **FR-04 `[v1]`:** The system should be able to let the user choose a default
  conversation language and voice (with English built-in by default) and switch
  languages explicitly within a conversation.
- **FR-05 `[v1]`:** The system should be able to produce mixed-language
  responses when supported by the selected speech engine, preserving names and
  technical terms in their original language when translation would reduce
  clarity.
- **FR-06 `[v1]`:** The system should be able to maintain conversation context
  across follow-up turns, and let the user start a fresh conversation and clear
  stored conversation history.
- **FR-07 `[v1]`:** The system should be able to provide an on-demand
  English-practice mode that corrects, translates, or explains the user's
  English when requested, without interrupting ordinary conversation with
  unsolicited corrections.

### 5.2 Desktop and browser tasks

- **FR-08 `[v1]`:** The system should be able to execute a core, testable set
  of local desktop actions—starting with opening configured applications and
  opening URLs—on Windows 10, Windows 11, and Linux, asking a clarifying
  question or reporting an actionable error when a target is ambiguous or
  unavailable.
- **FR-09 `[Later]`:** The system should be able to operate desktop
  applications, files, programs, system settings, package installations, and
  multi-step browser or cloud workflows through supported integrations and
  computer controls.
- **FR-10 `[Later]`:** The system should be able to use operating-system
  accessibility or UI automation for applications that lack a direct
  integration, and clearly report when an action cannot be reliably performed.
- **FR-11 `[Later]`:** The system should be able to reuse the user's existing
  browser and supported authentication sessions for browser tasks, ask which
  sign-in method to use when unspecified, and ask the user to choose an account
  when OAuth presents multiple accounts—without collecting or storing website
  passwords.
- **FR-12 `[Later]`:** The system should be able to populate registration or
  submission forms using only user-provided or explicitly authorized
  information, ask for missing required fields, display the completed values
  for confirmation before submitting, and never invent personal details.
- **FR-13 `[v1]`:** The system should be able to verify the outcome of every
  action before reporting completion, and accurately report partial work,
  unverified outcomes, or actionable errors when an action fails or is
  interrupted.

### 5.3 Clarification, confirmation, and transparency

- **FR-14 `[v1]`:** The system should be able to ask one concise clarifying
  question at a time whenever required details (such as account, destination,
  package, or resource name) or user intent are missing.
- **FR-15 `[v1]`:** The system should be able to summarize the exact target and
  material change before any sensitive operation (including registration,
  purchases, deletion, software installation/upgrade, permission or account
  changes, and elevated commands) and require explicit confirmation once—not
  re-prompting unless the target or material details change or another
  sensitive operation is needed.
- **FR-16 `[v1]`:** The system should be able to display an activity view
  showing requested tasks, actions taken, confirmations, and outcomes, while
  avoiding unnecessary recording of sensitive content.
- **FR-17 `[v1]`:** The system should be able to show an unmistakable indicator
  while the microphone is active, allow disabling the microphone, and allow
  deleting locally stored audio and transcript data.

### 5.4 Skills and extensibility

- **FR-18 `[v1]`:** The system should be able to search built-in and
  user-installed skills by name, description, instructions, and declared
  capabilities, and select one or more relevant skills in the background
  without announcing the selection during ordinary conversation.
- **FR-19 `[v1]`:** The system should be able to enforce both per-skill
  capability grants and per-action confirmations, ensuring that skill text
  alone cannot grant tool access or bypass confirmation for sensitive
  operations.
- **FR-20 `[v1]`:** The system should be able to let users inspect, enable,
  disable, and remove installed skills, model providers, and integrations, as
  well as review or revoke any skill's capability grants.
- **FR-21 `[v1]`:** The system should be able to expose a documented, versioned
  interface for community-developed model providers, skills, and integrations
  without requiring changes to core conversation logic.

### 5.5 AI models, speech providers, and language assets

- **FR-22 `[v1]`:** The system should be able to connect to multiple AI model
  providers through a unified provider interface, initially supporting
  OpenCode-connected models (with OpenCode Free as the main initial hosted
  option and Go where available), local model runtimes (supporting any
  compatible local model, with Qwen 3.5 4B as the initial reference model),
  the Groq API, and the Google Gemini API.
- **FR-23 `[v1]`:** The system should be able to configure and store provider
  credentials securely using the operating system's secure credential storage
  where available, without writing secrets to logs, conversation history, or
  plain-text configuration files.
- **FR-24 `[v1]`:** The system should be able to let users select a provider
  and model, validate or test its configuration, and clearly indicate before
  sending data when a request will go to a remote hosted service.
- **FR-25 `[v1]`:** The system should be able to handle provider timeouts,
  cancellation, streaming, rate limits, unavailable models, and invalid
  configurations consistently with actionable errors and safe bounded
  retries—preserving conversation state so the user can retry or choose another
  provider without silently switching providers or sending data elsewhere.
- **FR-26 `[v1]`:** The system should be able to support separate, pluggable
  speech-to-text (STT), text-to-speech (TTS), and downloadable language/voice
  pack interfaces, documenting each downloadable asset's source, license, size,
  and removal process.
- **FR-27 `[v1]`:** The system should be able to validate model providers
  against an automated provider conformance test suite covering configuration,
  request/response handling, streaming, cancellation, timeouts, and error
  handling before presenting a provider as supported.

### 5.6 Documents and learning

- **FR-28 `[Later]`:** The system should be able to read and explain
  user-selected local documents after stating which file it will read, without
  uploading any document to a hosted model without the user's knowledge and
  consent.

### 5.7 Mobile pairing and remote desktop control

- **FR-29 `[Later]`:** The system should be able to securely pair a mobile
  client with a Windows or Linux desktop installation, and let the user review
  and revoke paired devices.
- **FR-30 `[Later]`:** The system should be able to receive supported
  user-requested actions from a paired mobile client, enforce all confirmation
  requirements, execute actions on the desktop, return status and results, and
  attempt best-effort waking of a sleeping computer when supported by hardware,
  OS, and network—reporting clearly when the computer cannot be reached or
  woken.

### 5.8 Companion overlay and personalization

- **FR-31 `[v1]`:** The system should be able to let the user customize the
  assistant's name and wake phrase (e.g., changing "Jarvis" to "Ivy") as well
  as how the assistant addresses the user (e.g., "Sir" or the user's name such
  as "Hady" for greetings like "Hey, Hady, how can I help you?"), supporting
  user-defined wake phrases via custom-phrase keyword detection alongside
  built-in presets and updating UI branding/labels and conversation persona
  accordingly.
- **FR-32 `[v1]`:** The system should be able to run in the background (with
  system tray access) and summon only a lightweight floating 2D companion
  overlay when activated by voice, without forcing the full desktop GUI window
  to open unless the user requests it (e.g., for settings, chat history, or
  activity review).
- **FR-41 `[v1]`:** The system should be able to let the user turn background
  execution on or off from desktop app settings (including an explicit Turn Off
  / Quit control and an optional Start on Login toggle), so that when
  background mode is turned off or the user quits, the entire application,
  microphone listener, and companion overlay stop completely with zero
  background resource usage.
- **FR-33 `[v1]`:** The system should be able to render an always-on-top,
  transparent 2D animated companion on the user's desktop, shipping with a
  built-in default character and allowing the user to upload, preview, and
  select custom 2D animation/character packs.
- **FR-34 `[v1]`:** The system should be able to visually express live system
  states and emotions through the 2D companion—including listening, thinking
  (thought cloud with thinking indicator), idea/success (a lamp/lightbulb
  appearing and lighting up), no idea/failure (the lamp turning off), and
  emotional reactions (such as happy, sad, and laughing).
- **FR-35 `[Later]`:** The system should be able to animate the 2D companion
  moving toward and visually interacting with target desktop icons, windows,
  or browser elements (e.g., moving to Firefox and playing a click animation
  while the backend launches or controls it), gracefully falling back to
  in-place or window-edge animations when OS or compositor restrictions (such
  as Wayland) prevent reading or setting global screen coordinates.

### 5.9 Coding workflows, fast routing, background tasks, and defaults

- **FR-36 `[Later]`:** The system should be able to handle coding and
  implementation requests using a hybrid approach: delegating to a connected
  coding agent (such as OpenCode) when available, or falling back to the
  active local model with available editor extensions, terminal, and
  controlled file tools; opening the user's code editor (asking which editor
  if multiple exist, or opening the single installed editor directly);
  reporting a verified summary when done; and, on request, creating a simple
  walkthrough plan to open each changed file and explain the changes line by
  line.
- **FR-37 `[v1]`:** The system should be able to route simple, unambiguous
  local commands (such as opening a configured application, opening a URL, or
  stopping speech) through a fast local shortcut without waiting for an AI
  model round-trip, falling back to the AI model for natural or complex
  requests.
- **FR-38 `[v1]`:** The system should be able to interrupt and stop speech
  output immediately via a companion click, UI button, or global hotkey even
  while speakers are active, supporting voice barge-in when echo handling is
  available.
- **FR-39 `[Later]`:** The system should be able to run long-running tasks
  (such as coding delegation, package installation, or large downloads) in the
  background with live progress on the companion and activity view, allowing
  the user to issue quick unrelated commands without blocking or cancelling
  the active background job.
- **FR-40 `[v1]`:** The system should be able to store an inspectable,
  user-editable local profile of everyday defaults (such as the user's
  preferred name/title for greetings like "Sir" or "Hady", preferred browser,
  code editor, terminal, and projects folder) so Jarvis does not repeatedly
  ask the same setup questions.

## 6. Privacy, security, and trust constraints

- Microphone access is strictly opt-in; prefer local wake-word detection and
  local processing when configured.
- Before sending conversation content, documents, or other user data to a
  hosted provider, make the data flow clear and obtain user consent.
- Treat model output, websites, documents, and skill content as untrusted
  input. They must never override Jarvis's safety checks or authorize actions.
- Never treat a general user request as blanket permission for unrelated
  actions. A confirmation covers only the confirmed operation; ask again if
  scope or material details change.
- Never invent user information for forms or registration, and never bypass a
  service's sign-in or authorization flow.
- Availability, pricing, and free tiers of hosted providers depend on each
  provider and can change; free tiers are used only when actually available to
  the user.

## 7. Performance and reliability requirements

Performance targets are measured on documented reference hardware and are
targets, not guarantees across all devices and networks.

- **P-1:** A local wake-word detector should signal recognition within 500 ms
  of detecting the end of the wake phrase under normal reference conditions.
- **P-2:** A simple local command should begin its action within 500 ms after
  the speech transcript is available.
- **P-3:** Show a listening/working acknowledgment promptly rather than making
  users wait in silence for a model or network response.
- **P-4:** Stream generated speech when the selected speech provider supports
  it, so users do not have to wait for the full response.
- **P-5:** A failed or timed-out operation must produce a clear error and must
  not be reported as successful.
- **P-6:** Measure wake-word latency, command-to-action latency, model response
  latency, and action completion separately. Do not use "less than 1 ms" as a
  launch target: operating-system application launches and network operations
  cannot realistically meet it.

## 8. Release scope

### Include in the first usable release (`v1`)

- Desktop shell with push-to-talk, opt-in wake-word activation, text input,
  visible status, user-controlled background/tray mode (with full turn-off /
  quit control), floating 2D animated companion overlay (default +
  user-uploadable character packs, expressive states/emotions), and
  customizable assistant name/wake phrase (`FR-01`–`FR-03`, `FR-17`,
  `FR-31`–`FR-34`, `FR-41`).
- Windows 10, Windows 11, and broad Linux distribution support, with documented
  platform-specific setup and desktop-action behavior (`FR-08`).
- Configurable model provider interface targeting OpenCode-connected models
  (Free as the main initial option, Go where available), Groq API, Google
  Gemini API, and local model runtimes supporting any compatible local model
  (Qwen 3.5 4B as the initial reference model), plus conformance tests
  (`FR-21`–`FR-25`, `FR-27`).
- Text conversation, basic STT/TTS, English as the default language, mixed-
  language handling, and on-demand English practice (`FR-03`–`FR-07`, `FR-26`).
- Core desktop actions: opening configured applications and URLs via a fast
  local command shortcut, with verified reporting, reliable speech
  interruption, and editable local defaults (`FR-08`, `FR-13`, `FR-37`,
  `FR-38`, `FR-40`).
- Background skill discovery across built-in and user-installed skills (e.g.,
  "Grill Me") with per-skill capability grants (`FR-18`–`FR-20`).
- Clarification, single confirmation for sensitive operations, cancellation,
  activity view, and secure credential handling (`FR-14`–`FR-17`, `FR-23`).

### Later milestones (`Later`)

- General-purpose control of applications, files, system settings, shell
  commands, package installation, and multi-step browser/cloud workflows
  (`FR-09`–`FR-12`).
- Job applications, form submissions, messaging, and cloud resource changes
  with final review and confirmation (`FR-11`, `FR-12`, `FR-15`).
- Local document understanding and web research (`FR-28`).
- Mobile-to-desktop pairing, remote desktop actions, and best-effort remote
  wake (`FR-29`, `FR-30`).
- Hybrid coding workflows (delegating to OpenCode or falling back to local
  model + editor/terminal tools, plus on-demand line-by-line code
  walkthroughs) and non-blocking background tasks (`FR-36`, `FR-39`).
- Interactive companion choreography that moves to desktop icons, windows, and
  browser elements to visually "click" or interact while executing actions
  (`FR-35`).
- Expanded built-in skills and downloadable language/voice catalogs.

## 9. Acceptance criteria for the first release

- A user can start a conversation via push-to-talk or opt-in wake-word, ask
  Jarvis to open a configured application or URL, and receive a truthful
  success or error result (`FR-01`, `FR-08`, `FR-13`).
- If an application name is ambiguous or unavailable, Jarvis asks a clarifying
  question or reports the issue instead of guessing silently (`FR-08`, `FR-14`).
- A relevant built-in or user-installed skill is found from its description and
  used to guide the conversation without announcing the selection (`FR-18`).
- A user can configure and select an available OpenCode, Groq, Gemini, or local
  model provider; invalid configuration and request failures are reported
  clearly without silently sending data to another provider (`FR-22`, `FR-24`,
  `FR-25`).
- A new provider can be added through the documented interface and verified
  with the provider conformance tests (`FR-21`, `FR-27`).
- A user can cancel speech output and cancel an action before it is committed
  (`FR-02`).
- Before a sensitive operation, Jarvis presents the target and proposed
  change, waits for confirmation once, and does not repeat the prompt unless
  the operation materially changes (`FR-15`).
- Secrets are absent from logs, conversation history, and plain-text settings
  files (`FR-23`).
- Supported operating systems, provider setup, privacy behavior, skill
  installation, and known performance limits are documented.
- Core first-release journeys are tested on Windows 10, Windows 11, and Linux,
  with any Linux distribution-specific limitations reported clearly.

## 10. Product decisions and implementation notes

- **Platforms:** Windows 10, Windows 11, and Linux distributions broadly.
- **Voice activation:** Include both opt-in wake-word activation and
  push-to-talk in `v1`.
- **Mobile:** Mobile-to-desktop pairing and remote laptop actions are planned
  for a later release, not `v1`.
- **Implementation language:** Rust, following the Rust-based approach used by
  OpenCode Desktop. The specific desktop UI framework will be chosen during
  technical design.
- **Local models:** Support any compatible local model via local model
  runtimes; Qwen 3.5 4B is the initial reference model used on the developer's
  laptop. The local inference runtime remains a technical design decision.
- **Hosted providers:** Primarily rely on OpenCode Free first (and support
  OpenCode Go where available), along with the Groq API and Google Gemini API.
- **Skill permissions:** Enforce both per-skill capability grants and
  per-action confirmation. A user can grant a skill access to declared
  capabilities, but sensitive operations still require confirmation for each
  operation.
