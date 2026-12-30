//! Folder-backed Jarvis Workspaces (`~/.local/share/jarvis/workspaces/<id>/`).
//!
//! Each workspace owns:
//! - `workspace.json` — name, goal, mode (`general` | `tutor` | `project`), target language.
//! - `plan.md` — living Markdown plan, curated resources, and `- [ ]` / `- [x]` TODO checkboxes.
//! - `history.json` — strictly isolated multi-turn conversation memory for that workspace.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::memory::MemoryEntry;
use crate::providers::ChatMessage;

pub const DEFAULT_WORKSPACE_ID: &str = "general";
const MAX_WORKSPACE_HISTORY: usize = 30;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceMode {
    #[default]
    General,
    Tutor,
    Project,
}

impl WorkspaceMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Tutor => "Learning & Tutor",
            Self::Project => "Project",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceMeta {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub mode: WorkspaceMode,
    #[serde(default = "default_lang")]
    pub language: String,
    #[serde(default)]
    pub updated_at_ms: u64,
}

fn default_lang() -> String {
    "auto".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceSummary {
    pub meta: WorkspaceMeta,
    pub todo_done: usize,
    pub todo_total: usize,
    pub message_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceDetail {
    pub meta: WorkspaceMeta,
    pub plan_md: String,
    pub history: Vec<MemoryEntry>,
    pub todo_done: usize,
    pub todo_total: usize,
}

/// Manages all user workspaces under `<root_dir>/workspaces/`.
#[derive(Clone, Debug)]
pub struct WorkspaceStore {
    root_dir: PathBuf,
}

impl WorkspaceStore {
    pub fn new(jarvis_root: &Path) -> Self {
        let root_dir = jarvis_root.join("workspaces");
        let store = Self { root_dir };
        let _ = store.ensure_default_workspace(jarvis_root);
        store
    }

    fn ensure_default_workspace(&self, jarvis_root: &Path) -> Result<(), String> {
        fs::create_dir_all(&self.root_dir)
            .map_err(|e| format!("Failed to create workspaces dir: {e}"))?;

        let general_dir = self.workspace_dir(DEFAULT_WORKSPACE_ID);
        if !general_dir.join("workspace.json").is_file() {
            fs::create_dir_all(&general_dir)
                .map_err(|e| format!("Failed to create general workspace: {e}"))?;
            let meta = WorkspaceMeta {
                id: DEFAULT_WORKSPACE_ID.to_string(),
                name: "General".to_string(),
                goal: "Everyday assistant, desktop control, and quick questions.".to_string(),
                mode: WorkspaceMode::General,
                language: "auto".to_string(),
                updated_at_ms: now_ms(),
            };
            write_json_atomic(&general_dir.join("workspace.json"), &meta)?;

            let default_plan = "# General Notes & Tasks\n\nAsk Jarvis to research topics, organize ideas, or add checklist items here.\n";
            let _ = fs::write(general_dir.join("plan.md"), default_plan);

            // Migrate legacy root conversation.json once if present.
            let legacy_conv = jarvis_root.join("conversation.json");
            let history_path = general_dir.join("history.json");
            if legacy_conv.is_file() && !history_path.exists() {
                let _ = fs::copy(&legacy_conv, &history_path);
            }
        }
        Ok(())
    }

    pub fn workspace_dir(&self, id: &str) -> PathBuf {
        self.root_dir.join(sanitize_slug(id))
    }

    /// Lists all workspaces sorted with `General` first, then most recently updated.
    pub fn list_workspaces(&self) -> Vec<WorkspaceSummary> {
        let Ok(entries) = fs::read_dir(&self.root_dir) else {
            return Vec::new();
        };
        let mut list = Vec::new();

        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let meta_path = dir.join("workspace.json");
            let Ok(raw) = fs::read_to_string(&meta_path) else {
                continue;
            };
            let Ok(meta) = serde_json::from_str::<WorkspaceMeta>(&raw) else {
                continue;
            };
            let plan_md = fs::read_to_string(dir.join("plan.md")).unwrap_or_default();
            let (todo_done, todo_total) = count_markdown_todos(&plan_md);
            let history = load_history_file(&dir.join("history.json"));

            list.push(WorkspaceSummary {
                meta,
                todo_done,
                todo_total,
                message_count: history.len(),
            });
        }

        list.sort_by(|a, b| {
            if a.meta.id == DEFAULT_WORKSPACE_ID {
                std::cmp::Ordering::Less
            } else if b.meta.id == DEFAULT_WORKSPACE_ID {
                std::cmp::Ordering::Greater
            } else {
                b.meta.updated_at_ms.cmp(&a.meta.updated_at_ms)
            }
        });
        list
    }

    /// Loads full workspace metadata, `plan.md`, and conversation history.
    pub fn get_workspace(&self, id: &str) -> Result<WorkspaceDetail, String> {
        let dir = self.workspace_dir(id);
        let meta_path = dir.join("workspace.json");
        let raw = fs::read_to_string(&meta_path)
            .map_err(|_| format!("Workspace '{id}' does not exist."))?;
        let meta: WorkspaceMeta = serde_json::from_str(&raw)
            .map_err(|e| format!("Corrupted workspace metadata for '{id}': {e}"))?;
        let plan_md = fs::read_to_string(dir.join("plan.md")).unwrap_or_default();
        let history = load_history_file(&dir.join("history.json"));
        let (todo_done, todo_total) = count_markdown_todos(&plan_md);

        Ok(WorkspaceDetail {
            meta,
            plan_md,
            history,
            todo_done,
            todo_total,
        })
    }

    /// Loads the requested workspace, falling back cleanly to `general` if missing.
    pub fn get_workspace_or_default(&self, id: &str) -> WorkspaceDetail {
        self.get_workspace(id)
            .or_else(|_| self.get_workspace(DEFAULT_WORKSPACE_ID))
            .unwrap_or_else(|_| WorkspaceDetail {
                meta: WorkspaceMeta {
                    id: DEFAULT_WORKSPACE_ID.to_string(),
                    name: "General".to_string(),
                    goal: String::new(),
                    mode: WorkspaceMode::General,
                    language: "auto".to_string(),
                    updated_at_ms: now_ms(),
                },
                plan_md: String::new(),
                history: Vec::new(),
                todo_done: 0,
                todo_total: 0,
            })
    }

    /// Creates a new folder-backed workspace with starter `plan.md` and empty history.
    pub fn create_workspace(
        &self,
        name: &str,
        goal: &str,
        mode: WorkspaceMode,
        language: &str,
    ) -> Result<WorkspaceDetail, String> {
        let clean_name = name.trim();
        if clean_name.is_empty() {
            return Err("Workspace name cannot be empty.".to_string());
        }

        let base_slug = sanitize_slug(clean_name);
        let mut slug = if base_slug.is_empty() {
            "workspace".to_string()
        } else {
            base_slug
        };
        let mut suffix = 2usize;
        while self.workspace_dir(&slug).exists() {
            slug = format!("{}_{suffix}", sanitize_slug(clean_name));
            suffix += 1;
        }

        let dir = self.workspace_dir(&slug);
        fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed to create workspace folder: {e}"))?;

        let clean_goal = goal.trim().to_string();
        let clean_lang = {
            let l = language.trim().to_ascii_lowercase();
            if l.is_empty() { "auto".to_string() } else { l }
        };

        let meta = WorkspaceMeta {
            id: slug.clone(),
            name: clean_name.to_string(),
            goal: clean_goal.clone(),
            mode,
            language: clean_lang,
            updated_at_ms: now_ms(),
        };
        write_json_atomic(&dir.join("workspace.json"), &meta)?;

        let starter_plan = if clean_goal.is_empty() {
            format!(
                "# {clean_name}\n\n## Goal\nTell Jarvis what you want to achieve and it will research resources and build your step-by-step plan here.\n\n## Plan & Checklist\n- [ ] Discuss current level and goals with Jarvis\n"
            )
        } else {
            format!(
                "# {clean_name}\n\n## Goal\n{clean_goal}\n\n## Plan & Checklist\n- [ ] Discuss current level and build full roadmap with Jarvis\n"
            )
        };
        fs::write(dir.join("plan.md"), &starter_plan)
            .map_err(|e| format!("Failed to write starter plan.md: {e}"))?;
        write_json_atomic(&dir.join("history.json"), &Vec::<MemoryEntry>::new())?;

        info!(target: "jarvis::workspaces", id = %slug, name = clean_name, "created new workspace");
        self.get_workspace(&slug)
    }

    /// Replaces `plan.md` cleanly and updates workspace timestamp.
    pub fn update_plan(&self, id: &str, plan_md: &str) -> Result<WorkspaceDetail, String> {
        let dir = self.workspace_dir(id);
        if !dir.join("workspace.json").is_file() {
            return Err(format!("Workspace '{id}' does not exist."));
        }
        let tmp = dir.join("plan.md.tmp");
        fs::write(&tmp, plan_md)
            .map_err(|e| format!("Failed to write temporary plan.md: {e}"))?;
        fs::rename(&tmp, dir.join("plan.md"))
            .map_err(|e| format!("Failed to save plan.md: {e}"))?;
        self.touch_meta(id);
        debug!(target: "jarvis::workspaces", id, chars = plan_md.len(), "updated workspace plan.md");
        self.get_workspace(id)
    }

    /// Toggles the Markdown checkbox (`- [ ]` <-> `- [x]`) on a specific 0-based line index.
    pub fn toggle_todo_line(&self, id: &str, line_index: usize) -> Result<WorkspaceDetail, String> {
        let detail = self.get_workspace(id)?;
        let mut lines: Vec<String> = detail.plan_md.lines().map(str::to_string).collect();
        let Some(line) = lines.get_mut(line_index) else {
            return Err("Checklist line index out of range.".to_string());
        };
        if let Some(pos) = line.find("- [ ]") {
            line.replace_range(pos..pos + 5, "- [x]");
        } else if let Some(pos) = line.find("- [x]").or_else(|| line.find("- [X]")) {
            line.replace_range(pos..pos + 5, "- [ ]");
        } else {
            return Err("Selected line is not a Markdown checkbox.".to_string());
        }
        let updated = format!("{}\n", lines.join("\n"));
        self.update_plan(id, &updated)
    }

    /// Finds the best matching `- [ ]` / `- [x]` item in `plan.md` by text substring and marks it `done`.
    pub fn mark_todo_by_text(&self, id: &str, item_query: &str, done: bool) -> Result<String, String> {
        let detail = self.get_workspace(id)?;
        let q = item_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return Err("Todo item text is empty.".to_string());
        }

        let words: Vec<&str> = q.split_whitespace().collect();
        let mut lines: Vec<String> = detail.plan_md.lines().map(str::to_string).collect();
        let mut best_idx: Option<(usize, usize)> = None;

        for (i, line) in lines.iter().enumerate() {
            let trimmed = line.trim_start();
            if !(trimmed.starts_with("- [ ]")
                || trimmed.starts_with("- [x]")
                || trimmed.starts_with("- [X]"))
            {
                continue;
            }
            let lower = line.to_ascii_lowercase();
            if lower.contains(&q) {
                best_idx = Some((i, usize::MAX));
                break;
            }
            let score = words.iter().filter(|&&w| w.len() >= 3 && lower.contains(w)).count();
            if score > 0 && best_idx.map_or(true, |(_, best)| score > best) {
                best_idx = Some((i, score));
            }
        }

        let Some((idx, _)) = best_idx else {
            return Err(format!("Could not find a checklist item matching \"{item_query}\" in plan.md."));
        };

        let line = &mut lines[idx];
        let target_mark = if done { "- [x]" } else { "- [ ]" };
        if let Some(pos) = line
            .find("- [ ]")
            .or_else(|| line.find("- [x]"))
            .or_else(|| line.find("- [X]"))
        {
            line.replace_range(pos..pos + 5, target_mark);
        }
        let label = line
            .trim()
            .trim_start_matches("- [x]")
            .trim_start_matches("- [ ]")
            .trim()
            .to_string();

        let updated = format!("{}\n", lines.join("\n"));
        self.update_plan(id, &updated)?;
        Ok(if done {
            format!("Checked off: {label}")
        } else {
            format!("Unchecked: {label}")
        })
    }

    /// Appends a user/assistant exchange to this workspace's isolated `history.json`.
    pub fn push_turn(&self, id: &str, user_text: &str, reply: &str, actions: Vec<String>) {
        let dir = self.workspace_dir(id);
        let history_path = dir.join("history.json");
        let mut entries = load_history_file(&history_path);
        entries.push(MemoryEntry {
            role: "user".to_string(),
            content: user_text.trim().to_string(),
            actions: Vec::new(),
        });
        entries.push(MemoryEntry {
            role: "assistant".to_string(),
            content: reply.trim().to_string(),
            actions,
        });
        if entries.len() > MAX_WORKSPACE_HISTORY {
            let drop_n = entries.len() - MAX_WORKSPACE_HISTORY;
            entries.drain(0..drop_n);
        }
        if let Err(err) = write_json_atomic(&history_path, &entries) {
            warn!(target: "jarvis::workspaces", id, error = %err, "failed to save workspace history");
        }
        self.touch_meta(id);
    }

    pub fn clear_history(&self, id: &str) {
        let history_path = self.workspace_dir(id).join("history.json");
        let _ = write_json_atomic(&history_path, &Vec::<MemoryEntry>::new());
        self.touch_meta(id);
        info!(target: "jarvis::workspaces", id, "cleared workspace conversation history");
    }

    pub fn delete_workspace(&self, id: &str) -> Result<(), String> {
        if id == DEFAULT_WORKSPACE_ID {
            return Err("Cannot delete the default General workspace.".to_string());
        }
        let dir = self.workspace_dir(id);
        if dir.is_dir() {
            fs::remove_dir_all(&dir)
                .map_err(|e| format!("Failed to delete workspace '{id}': {e}"))?;
        }
        info!(target: "jarvis::workspaces", id, "deleted workspace");
        Ok(())
    }

    fn touch_meta(&self, id: &str) {
        let meta_path = self.workspace_dir(id).join("workspace.json");
        if let Ok(raw) = fs::read_to_string(&meta_path) {
            if let Ok(mut meta) = serde_json::from_str::<WorkspaceMeta>(&raw) {
                meta.updated_at_ms = now_ms();
                let _ = write_json_atomic(&meta_path, &meta);
            }
        }
    }
}

/// Converts workspace history entries into OpenAI chat messages (last `limit` entries).
pub fn history_to_chat_messages(entries: &[MemoryEntry], limit: usize) -> Vec<ChatMessage> {
    let skip = entries.len().saturating_sub(limit);
    entries
        .iter()
        .skip(skip)
        .map(|e| {
            let content = if e.role == "assistant" && !e.actions.is_empty() {
                format!("{} [Actions: {}]", e.content, e.actions.join("; "))
            } else {
                e.content.clone()
            };
            ChatMessage {
                role: e.role.clone(),
                content,
            }
        })
        .collect()
}

/// Converts workspace history entries into a compact dialogue transcript (last `limit` entries).
pub fn history_to_transcript(entries: &[MemoryEntry], limit: usize) -> String {
    let skip = entries.len().saturating_sub(limit);
    let mut lines = Vec::new();
    for e in entries.iter().skip(skip) {
        let who = if e.role == "user" { "User" } else { "Jarvis" };
        if e.actions.is_empty() {
            lines.push(format!("{who}: {}", e.content));
        } else {
            lines.push(format!("{who}: {} [Actions: {}]", e.content, e.actions.join("; ")));
        }
    }
    lines.join("\n")
}

pub fn count_markdown_todos(md: &str) -> (usize, usize) {
    let mut done = 0usize;
    let mut total = 0usize;
    for line in md.lines() {
        let t = line.trim_start();
        if t.starts_with("- [x]") || t.starts_with("- [X]") {
            done += 1;
            total += 1;
        } else if t.starts_with("- [ ]") {
            total += 1;
        }
    }
    (done, total)
}

fn load_history_file(path: &Path) -> Vec<MemoryEntry> {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<MemoryEntry>>(&raw).ok())
        .unwrap_or_default()
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(value)
        .map_err(|e| format!("Failed to serialize JSON: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, format!("{json}\n"))
        .map_err(|e| format!("Failed to write {}: {e}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|e| format!("Failed to replace {}: {e}", path.display()))?;
    Ok(())
}

fn sanitize_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for c in raw.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            prev_sep = false;
        } else if !prev_sep && !out.is_empty() {
            out.push('_');
            prev_sep = true;
        }
    }
    out.trim_end_matches('_').to_string()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn workspace_lifecycle_creates_persists_toggles_todos_and_deletes() {
        let tmp = TempDir::new().unwrap();
        let store = WorkspaceStore::new(tmp.path());

        let initial = store.list_workspaces();
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].meta.id, "general");

        let german = store
            .create_workspace("Learn German", "Reach A2 conversational German", WorkspaceMode::Tutor, "de")
            .unwrap();
        assert_eq!(german.meta.id, "learn_german");
        assert_eq!(german.todo_total, 1);
        assert_eq!(german.todo_done, 0);

        let updated = store
            .update_plan(
                "learn_german",
                "# Learn German\n\n- [ ] Master basic greetings\n- [ ] Learn numbers 1 to 20\n",
            )
            .unwrap();
        assert_eq!(updated.todo_total, 2);
        assert_eq!(updated.todo_done, 0);

        let msg = store
            .mark_todo_by_text("learn_german", "basic greetings", true)
            .unwrap();
        assert!(msg.contains("Master basic greetings"));

        let checked = store.get_workspace("learn_german").unwrap();
        assert_eq!(checked.todo_done, 1);
        assert!(checked.plan_md.contains("- [x] Master basic greetings"));

        assert!(store.delete_workspace("general").is_err());
        store.delete_workspace("learn_german").unwrap();
        assert_eq!(store.list_workspaces().len(), 1);
    }
}
