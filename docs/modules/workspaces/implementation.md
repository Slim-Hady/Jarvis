# Module: `workspaces` — Implementation Spec

**Code Path:** `src-tauri/src/workspaces.rs` + `src/main/components/WorkspacesView.tsx`  
**Traces To:** `US-03`, `US-04`, `US-05`, `US-06`, `US-12` (`FR-03`, `FR-04`, `FR-06`, `FR-07`, `FR-16`)  
**Decisions:** See [decisions.md](file:///home/mohamedhady/coding/jarvis/docs/modules/workspaces/decisions.md)

---

## 1. Folder Layout (`~/.local/share/jarvis/workspaces/<id>/`)

Each workspace is a self-contained local folder (open-source, inspectable, editable Markdown — zero secrets):

```text
~/.local/share/jarvis/workspaces/
├── general/
│   ├── workspace.json    # id, name, goal, mode, language, updated_at_ms
│   ├── plan.md           # optional notes/plan/checklist
│   └── history.json      # isolated conversation memory for this workspace
└── learn_german/
    ├── workspace.json    # mode = "tutor", language = "de"
    ├── plan.md           # Jarvis-researched roadmap, links & - [ ] / - [x] TODOs
    └── history.json      # German lessons, quiz history & progress
```

---

## 2. Core Data Structures & Operations

- `WorkspaceMode`: `General | Tutor | Project`
- `WorkspaceMeta`: `{ id, name, goal, mode, language, updated_at_ms }`
- `WorkspaceSummary`: `{ meta, todo_done, todo_total, message_count }`
- `WorkspaceDetail`: `{ meta, plan_md, history, todo_done, todo_total }`
- Operations:
  - `list_workspaces`, `get_workspace`, `create_workspace`, `delete_workspace`, `set_active_workspace`
  - `update_workspace_plan(id, plan_md)`
  - `toggle_workspace_todo_line(id, line_index)` & `mark_workspace_todo_by_text(id, query, done)`
  - `clear_workspace_history(id)`
  - `push_workspace_turn(id, user, reply, actions)`

---

## 3. Agent Tools Bound to Active Workspace
- `workspace_write_plan { markdown }` — writes/updates `plan.md` with structured roadmap, real researched resources, and `- [ ]` TODO checkboxes.
- `workspace_check_todo { item, done }` — checks off (`- [x]`) or unchecks (`- [ ]`) a matching checklist item in `plan.md` only after verified progress/mastery.

---

## 4. Verification Tests
- `workspace_lifecycle_creates_persists_toggles_todos_and_deletes`
- `workspace_mark_todo_by_text_updates_exact_checkbox`
- `workspace_cannot_delete_default_general`
