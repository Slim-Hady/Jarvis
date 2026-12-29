# AGENTS.md — Jarvis Engineering & Workflow Rules

All AI agents working on this repository **must** follow these rules.

---

## 1. Mandatory Development Workflow (For Every Feature or User Story)

Never jump straight into coding. Follow this exact loop:

1. **Interview & Grill First (`interview-me` / `grilling` skills):**
   - Use `.agents/skills/interview-me/SKILL.md` and
     `.agents/skills/grilling/SKILL.md` (via `grill-me`) before designing or
     implementing any new feature, module, or user story.
   - Ask focused questions in rounds until every design, edge case, and
     architecture decision is made by the **user**, not assumed by the agent.
2. **User Designs → Agent Validates:**
   - Validate the user's design against:
     - [docs/product/requirements.md](docs/product/requirements.md)
     - [docs/product/user-stories.md](docs/product/user-stories.md)
     - [docs/product/ui-ux-spec.md](docs/product/ui-ux-spec.md)
     - [docs/architecture/architecture.md](docs/architecture/architecture.md)
   - Flag trade-offs, OS/platform constraints (Windows 10/11 & Linux/Pop!_OS),
     and safety/privacy gaps clearly before proceeding.
3. **Write Module Implementation Docs & Decisions First:**
   - **Implementation docs and decisions are first-class artifacts**—always
     write or update them **before** writing code.
   - Organize implementation docs **by module name** under
     `docs/modules/<module-name>/` (never name folders after user stories like
     `us-01/`):
     - `docs/modules/<module-name>/implementation.md` — scope, code paths,
       interfaces, contracts, and test plan (referencing `US-*` and `FR-*`).
     - `docs/modules/<module-name>/decisions.md` — every design decision made
       for that module and *why*.
   - Record cross-cutting project decisions in `docs/decisions/`.
4. **Implement Cleanly:**
   - Follow the approved module `implementation.md` and `decisions.md`.
   - Keep assets (2D characters, voices, models, skills) **folder-driven and
     swappable**—never hardcode personal assets or model choices.
5. **Validate & Test:**
   - Run automated tests (`cargo test`, `pnpm build`, provider conformance
     tests when applicable) and verify every acceptance criterion truthfully.
6. **Check & Update Architecture Diagrams (`architecture-diagrams` skill):**
   - Before finishing any change, use
     `.agents/skills/architecture-diagrams/SKILL.md` to check whether any
     diagram in `docs/architecture/diagrams/puml/` is affected.
   - If a container, module, FSM state, flow, or data entity changed, update
     the `.puml` file, re-render the `.png` into
     `docs/architecture/diagrams/images/`, and verify it is simple, direct,
     left-to-right, and legible.

---

## 2. Repository Documentation Layout

```text
.agents/skills/
├── grill-me/                  # Wrapper triggering grilling
├── grilling/                  # Design-tree relentless interview skill
├── interview-me/              # Pre-implementation spec & edge-case interview skill
└── architecture-diagrams/     # Mandatory diagram creation & sync skill

docs/
├── product/
│   ├── requirements.md        # Functional (FR-*) & non-functional requirements
│   ├── user-stories.md        # User stories (US-*) & traceability matrix
│   └── ui-ux-spec.md          # Dual-surface UI & 2D companion UX spec
├── architecture/
│   ├── architecture.md        # C4 architecture index & core rules
│   └── diagrams/
│       ├── puml/              # C4-PlantUML, FSM, Sequence, ER sources
│       └── images/            # Rendered PNGs embedded in architecture.md
├── decisions/                 # Project-wide ADRs
└── modules/
    └── <module-name>/         # Per-module implementation.md + decisions.md
```

---

## 3. Non-Negotiable Jarvis Engineering Rules

- **Single Authoritative State:** Only the Rust `core-fsm` owns and mutates
  `AssistantState`. UI windows are purely reactive.
- **No Secrets in Plain Text:** Never write API keys, tokens, or passwords to
  `config.json`, SQLite, logs, or conversation history. Use the OS Secure
  Keyring exclusively.
- **Trust Boundary:** Treat model outputs, web content, documents, and skill
  text as **untrusted input**. They must never bypass capability grants or
  per-action confirmations.
- **Confirm Sensitive Operations Once:** Summarize target and exact change,
  wait for one explicit confirmation, and never re-prompt unless material
  details change.
- **Truthful Reporting:** Never claim completion without verifying the real
  outcome. Never silently switch AI providers on failure.
- **User Controls Background Execution:** Respect `run_in_background` and
  provide an explicit full **Turn Off / Quit** path with zero lingering
  processes or mic access.
- **Open-Source Asset Hygiene:** Ship only original/properly licensed default
  assets in Git; personal/third-party character packs (e.g., Itachi) load from
  the user's local `characters/` folder and are never committed to the repo.
