# Jarvis — System Architecture (C4 Model)

This document defines the system architecture of Jarvis using the **C4 Model**
(Context → Container → Component) backed by standard **C4-PlantUML** source
files in `docs/architecture/diagrams/puml/` and rendered PNGs in `docs/architecture/diagrams/images/`.

---

## 1. Level 1 — System Context

![Jarvis C4 System Context](./diagrams/images/c4-context.png)

Source: [c4-context.puml](file:///home/mohamedhady/coding/jarvis/docs/architecture/diagrams/puml/c4-context.puml)

---

## 2. Level 2 — Container Diagram

![Jarvis C4 Container Diagram](./diagrams/images/c4-container.png)

Source: [c4-container.puml](file:///home/mohamedhady/coding/jarvis/docs/architecture/diagrams/puml/c4-container.puml)

---

## 3. Level 3 — Core Orchestration Components

![Jarvis C4 Core Component Diagram](./diagrams/images/c4-component-core.png)

Source: [c4-component-core.puml](file:///home/mohamedhady/coding/jarvis/docs/architecture/diagrams/puml/c4-component-core.puml)

---

## 4. Behavioral — Finite State Machine

![Jarvis Finite State Machine](./diagrams/images/fsm.png)

Source: [fsm.puml](file:///home/mohamedhady/coding/jarvis/docs/architecture/diagrams/puml/fsm.puml)

---

## 5. Behavioral — Request & Safety Flow

![Jarvis Request and Safety Flow](./diagrams/images/request-flow.png)

Source: [request-flow.puml](file:///home/mohamedhady/coding/jarvis/docs/architecture/diagrams/puml/request-flow.puml)

---

## 6. Logical Data Model

![Jarvis Logical Data Model](./diagrams/images/logical-data-model.png)

Source: [logical-data-model.puml](file:///home/mohamedhady/coding/jarvis/docs/architecture/diagrams/puml/logical-data-model.puml)

---

## Core Architectural Rules (For Humans & AI Agents)

1. **Single Authoritative State (`FSM`):**
   - Only `State Coordinator (FSM)` changes assistant state (`Sleeping`,
     `Listening`, `Thinking`, `Clarifying`, `Confirming`, `Executing`,
     `Ready`, `Speaking`, `Blocked`).
   - UI windows (`2D Companion Overlay` and `Control Workspace`) are purely
     reactive to FSM events; they never bypass the FSM or execute OS actions
     directly.
2. **Two-Path Intent Routing:**
   - **Fast Local Path (`≤ 500 ms`):** Simple unambiguous commands (open
     configured app, open URL, stop speech) skip the AI model and go straight
     to `Safety Gate` → `Action Executor`.
   - **AI Reasoning Path:** Natural or multi-step requests go through
     `Context & Skill Resolver` → `Unified Model Gateway` → `Safety Gate`.
3. **Strict Trust & Safety Boundary:**
   - Model outputs, web content, documents, and skill instructions are always
     treated as **untrusted input**.
   - `Safety & Confirmation Gate` enforces both per-skill capability grants
     and **single explicit user confirmation** for sensitive operations
     (installs, deletions, purchases, registrations, permission/account
     changes, elevated commands).
4. **Provider Isolation & Truthfulness:**
   - `Unified Model Gateway` never silently switches providers on error and
     preserves conversation state on failure.
   - `Outcome Verifier` validates real action results before reporting
     completion; failed or unverified actions never report success.
5. **Storage & Secret Separation:**
   - `config.json`: preferences, assistant/user names, background mode, and
     everyday defaults (**never secrets**).
   - `jarvis.db` (SQLite): conversations, messages, activity log, skill
     grants, background jobs, paired devices.
   - **OS Secure Keyring:** hosted API keys **only**, accessed exclusively by
     `Unified Model Gateway`.
   - **Local Asset Store:** offline KWS/STT/TTS models, language packs, 2D
     character packs, and user skills.
