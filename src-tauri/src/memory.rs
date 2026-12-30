//! Persistent rolling voice conversation memory (`~/.local/share/jarvis/conversation.json`).
//!
//! Guarantees consistent multi-turn context across **all** providers (OpenCode, Groq,
//! Local Mode, Custom) and across app restarts until cleared (`FR-06`).
//! Never stores API keys or credentials (`FR-23`).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::providers::ChatMessage;

const MAX_STORED_ENTRIES: usize = 24;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryEntry {
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub actions: Vec<String>,
}

/// Authoritative in-memory + on-disk conversation memory store.
#[derive(Debug)]
pub struct ConversationMemory {
    path: PathBuf,
    entries: Vec<MemoryEntry>,
}

impl ConversationMemory {
    /// Loads existing conversation memory from `path`, starting empty if absent or invalid.
    pub fn load(path: PathBuf) -> Self {
        let entries = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<MemoryEntry>>(&raw).ok())
            .unwrap_or_default();

        debug!(
            target: "jarvis::memory",
            count = entries.len(),
            path = %path.display(),
            "loaded conversation memory"
        );

        Self { path, entries }
    }

    pub fn push_turn(&mut self, user_text: &str, assistant_reply: &str, actions: Vec<String>) {
        self.entries.push(MemoryEntry {
            role: "user".to_string(),
            content: user_text.trim().to_string(),
            actions: Vec::new(),
        });
        self.entries.push(MemoryEntry {
            role: "assistant".to_string(),
            content: assistant_reply.trim().to_string(),
            actions,
        });
        if self.entries.len() > MAX_STORED_ENTRIES {
            let drain = self.entries.len() - MAX_STORED_ENTRIES;
            self.entries.drain(0..drain);
        }
        self.persist();
    }

    /// Returns recent turns formatted as OpenAI-style `ChatMessage` history,
    /// including summaries of actions executed on previous turns so the AI resolves
    /// references like "close it" or "open another tab" accurately.
    pub fn as_chat_messages(&self) -> Vec<ChatMessage> {
        self.entries
            .iter()
            .map(|e| {
                let content = if e.role == "assistant" && !e.actions.is_empty() {
                    format!("{} [Actions executed: {}]", e.content, e.actions.join("; "))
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

    /// Formats recent conversation turns cleanly as a compact dialogue block for CLI providers.
    pub fn format_transcript(&self, max_entries: usize) -> String {
        if self.entries.is_empty() {
            return String::new();
        }
        let skip = self.entries.len().saturating_sub(max_entries);
        let mut lines = Vec::new();
        for e in self.entries.iter().skip(skip) {
            let speaker = if e.role == "user" { "User" } else { "Assistant" };
            if e.actions.is_empty() {
                lines.push(format!("{speaker}: {}", e.content));
            } else {
                lines.push(format!(
                    "{speaker}: {} [Actions executed: {}]",
                    e.content,
                    e.actions.join("; ")
                ));
            }
        }
        lines.join("\n")
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.persist();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn persist(&self) {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let Ok(json) = serde_json::to_string_pretty(&self.entries) else {
            return;
        };
        let tmp = self.path.with_extension("json.tmp");
        if let Err(err) = fs::write(&tmp, format!("{json}\n")) {
            warn!(target: "jarvis::memory", error = %err, "failed to write conversation.json.tmp");
            return;
        }
        if let Err(err) = fs::rename(&tmp, &self.path) {
            warn!(target: "jarvis::memory", error = %err, "failed to replace conversation.json");
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn memory_store_persists_trims_and_clears_cleanly() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("conversation.json");

        let mut mem = ConversationMemory::load(path.clone());
        assert!(mem.is_empty());

        mem.push_turn(
            "Open a new tab in Firefox",
            "Opened a new tab for you, Sir.",
            vec!["Opened a new browser tab".to_string()],
        );
        mem.push_turn("Now open the terminal too", "Opening terminal now.", vec!["Opened cosmic-term".to_string()]);

        let reloaded = ConversationMemory::load(path);
        assert_eq!(reloaded.len(), 4);
        let transcript = reloaded.format_transcript(10);
        assert!(transcript.contains("Open a new tab in Firefox"));
        assert!(transcript.contains("Actions executed: Opened a new browser tab"));

        let mut reloaded = reloaded;
        reloaded.clear();
        assert!(reloaded.is_empty());
    }
}
