//! Fast local voice shortcuts executed directly by the lightweight CPU KWS model
//! without waiting for an AI model round-trip (`FR-37`, `FR-08`, `FR-13`).
//!
//! Includes editable built-in shortcuts (`Appear`, `Hide`, `Sleep`, `Turn Off`)
//! as well as arbitrary user-defined shortcuts (Open App, Open URL, Shell Command).

#[cfg(not(target_os = "windows"))]
use std::process::Stdio;
#[cfg(target_os = "windows")]
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

pub const BUILTIN_APPEAR_ID: &str = "builtin_appear";
pub const BUILTIN_HIDE_ID: &str = "builtin_hide";
pub const BUILTIN_SLEEP_ID: &str = "builtin_sleep";
pub const BUILTIN_TURN_OFF_ID: &str = "builtin_turn_off";

/// Built-in Jarvis runtime actions that can be bound to editable voice phrases.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinAction {
    ShowHud,
    HideHud,
    OpenMainWindow,
    Sleep,
    TurnOff,
}

/// Target action executed when a voice shortcut is recognized while awake.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShortcutAction {
    Builtin {
        action: BuiltinAction,
    },
    OpenApp {
        command: String,
        #[serde(default)]
        args: Vec<String>,
    },
    CloseApp {
        process_name: String,
    },
    OpenUrl {
        url: String,
    },
    ShellCommand {
        command: String,
    },
}

/// A single editable voice command recognized locally on CPU while Jarvis is awake.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct VoiceShortcut {
    pub id: String,
    pub name: String,
    pub phrase: String,
    pub action: ShortcutAction,
    #[serde(default)]
    pub reply_template: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
}

fn default_true() -> bool {
    true
}

/// Builds the default Siri-style editable built-in voice commands for the given assistant name.
pub fn default_shortcuts(assistant_name: &str) -> Vec<VoiceShortcut> {
    let name = assistant_name.trim();
    let upper = if name.is_empty() {
        "JARVIS".to_string()
    } else {
        name.to_uppercase()
    };

    vec![
        VoiceShortcut {
            id: BUILTIN_APPEAR_ID.to_string(),
            name: "Show HUD Orb".to_string(),
            phrase: format!("{upper} APPEAR"),
            action: ShortcutAction::Builtin {
                action: BuiltinAction::ShowHud,
            },
            reply_template: "I'm right here, {user}.".to_string(),
            enabled: true,
            builtin: true,
        },
        VoiceShortcut {
            id: BUILTIN_HIDE_ID.to_string(),
            name: "Hide HUD Orb".to_string(),
            phrase: format!("{upper} HIDE"),
            action: ShortcutAction::Builtin {
                action: BuiltinAction::HideHud,
            },
            reply_template: String::new(),
            enabled: true,
            builtin: true,
        },
        VoiceShortcut {
            id: BUILTIN_SLEEP_ID.to_string(),
            name: "Go to Sleep".to_string(),
            phrase: format!("{upper} SLEEP"),
            action: ShortcutAction::Builtin {
                action: BuiltinAction::Sleep,
            },
            reply_template: "Going to sleep, {user}.".to_string(),
            enabled: true,
            builtin: true,
        },
        VoiceShortcut {
            id: BUILTIN_TURN_OFF_ID.to_string(),
            name: "Turn Off Completely".to_string(),
            phrase: format!("{upper} TURN OFF"),
            action: ShortcutAction::Builtin {
                action: BuiltinAction::TurnOff,
            },
            reply_template: String::new(),
            enabled: true,
            builtin: true,
        },
    ]
}

/// Ensures built-in shortcuts exist, IDs are safe for KWS `@<id>` labels, and phrases are normalized.
pub fn sanitize_shortcuts(shortcuts: &mut Vec<VoiceShortcut>, assistant_name: &str) {
    if shortcuts.is_empty() {
        *shortcuts = default_shortcuts(assistant_name);
        return;
    }

    let mut seen_ids = std::collections::HashSet::new();
    let mut counter: usize = 1;

    for s in shortcuts.iter_mut() {
        s.name = s.name.trim().to_string();
        if s.name.is_empty() {
            s.name = "Custom Shortcut".to_string();
        }

        s.phrase = s
            .phrase
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_uppercase();

        s.reply_template = s.reply_template.trim().to_string();

        // Keep IDs strictly alphanumeric + underscore so Sherpa-ONNX `@<id>` labels never break.
        let mut clean_id: String = s
            .id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        if clean_id.is_empty() {
            clean_id = format!("custom_{counter}");
        }
        while seen_ids.contains(&clean_id) {
            counter += 1;
            clean_id = format!("{clean_id}_{counter}");
        }
        seen_ids.insert(clean_id.clone());
        s.id = clean_id;
    }

    // Drop any broken custom shortcut with an empty phrase; restore missing built-ins.
    shortcuts.retain(|s| s.builtin || !s.phrase.is_empty());

    for def in default_shortcuts(assistant_name) {
        if !shortcuts.iter().any(|s| s.id == def.id) {
            shortcuts.push(def);
        }
    }
}

/// Updates built-in shortcut phrases when the user renames the assistant,
/// ONLY if the shortcut still holds the previous assistant's default phrase.
pub fn sync_builtin_phrases_on_rename(
    shortcuts: &mut [VoiceShortcut],
    old_assistant: &str,
    new_assistant: &str,
) {
    let old_defaults = default_shortcuts(old_assistant);
    let new_defaults = default_shortcuts(new_assistant);

    for (old_def, new_def) in old_defaults.iter().zip(new_defaults.iter()) {
        if let Some(existing) = shortcuts.iter_mut().find(|s| s.id == old_def.id) {
            if existing.phrase.eq_ignore_ascii_case(&old_def.phrase) {
                existing.phrase = new_def.phrase.clone();
            }
        }
    }
}

/// Executes a non-builtin shortcut action (`OpenApp`, `OpenUrl`, `ShellCommand`)
/// and truthfully verifies whether the OS accepted and launched it (`FR-13`).
pub fn execute_external_action(action: &ShortcutAction) -> Result<(), String> {
    match action {
        ShortcutAction::Builtin { .. } => Ok(()),

        ShortcutAction::OpenApp { command, args } => {
            let trimmed = command.trim();
            if trimmed.is_empty() {
                return Err("Application command is empty".to_string());
            }

            // Support users typing either "cosmic-term" or "code ~/projects" in the command field.
            let mut parts = trimmed.split_whitespace();
            let bin = parts.next().unwrap_or(trimmed);
            let mut full_args: Vec<String> = parts.map(str::to_string).collect();
            full_args.extend(args.iter().cloned());

            info!(target: "jarvis::shortcuts", bin, args = ?full_args, "launching application shortcut");

            crate::os_util::spawn_app_command(bin, &full_args).map_err(|e| {
                warn!(target: "jarvis::shortcuts", bin, error = %e, "failed to launch application");
                e
            })?;

            Ok(())
        }

        ShortcutAction::CloseApp { process_name } => {
            let target = process_name.trim();
            if target.is_empty() {
                return Err("Application process name is empty".to_string());
            }

            info!(target: "jarvis::shortcuts", process_name = target, "closing application shortcut");

            #[cfg(target_os = "linux")]
            {
                // Truthfully check whether the app is actually running before closing it (`FR-13`).
                let check = crate::os_util::command("pgrep")
                    .args(["-x", target])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                let is_running = matches!(check, Ok(s) if s.success());
                if !is_running {
                    return Err(format!("'{target}' is not currently open"));
                }

                let status = crate::os_util::command("pkill")
                    .args(["-TERM", "-x", target])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map_err(|e| format!("Failed to run pkill for '{target}': {e}"))?;

                if !status.success() {
                    return Err(format!("Could not close '{target}'"));
                }
                Ok(())
            }

            #[cfg(target_os = "windows")]
            {
                let lower = target.to_ascii_lowercase();
                let candidates: Vec<String> = match lower.as_str() {
                    "firefox" => vec!["firefox.exe".to_string()],
                    "chrome" | "google-chrome" => vec!["chrome.exe".to_string()],
                    "msedge" | "edge" => vec!["msedge.exe".to_string()],
                    "code" | "vscode" | "vs code" => {
                        vec!["Code.exe".to_string(), "code.exe".to_string()]
                    }
                    "terminal" | "wt" => {
                        vec!["WindowsTerminal.exe".to_string(), "wt.exe".to_string()]
                    }
                    "discord" => vec!["Discord.exe".to_string()],
                    "spotify" => vec!["Spotify.exe".to_string()],
                    "notepad" => vec!["notepad.exe".to_string()],
                    _ if target.to_ascii_lowercase().ends_with(".exe") => {
                        vec![target.to_string()]
                    }
                    _ => vec![format!("{target}.exe")],
                };

                for exe in &candidates {
                    // Graceful WM_CLOSE first (never force-kill unsaved work silently).
                    let status = crate::os_util::command("taskkill")
                        .args(["/IM", exe.as_str()])
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                    if matches!(status, Ok(s) if s.success()) {
                        return Ok(());
                    }

                    // Distinguish "not running" from "running but refused graceful close".
                    let filter = format!("IMAGENAME eq {exe}");
                    if let Ok(out) = crate::os_util::command("tasklist")
                        .args(["/FI", &filter, "/NH"])
                        .stdin(Stdio::null())
                        .output()
                    {
                        let listing = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
                        if listing.contains(&exe.to_ascii_lowercase()) {
                            return Err(format!(
                                "Could not close '{target}' (it may be open or prompting to save)"
                            ));
                        }
                    }
                }

                Err(format!("'{target}' is not currently open"))
            }

            #[cfg(target_os = "macos")]
            {
                let status = crate::os_util::command("pkill")
                    .args(["-TERM", "-x", target])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .map_err(|e| format!("Failed to close '{target}': {e}"))?;
                if !status.success() {
                    return Err(format!("'{target}' is not currently open"));
                }
                Ok(())
            }
        }

        ShortcutAction::OpenUrl { url } => {
            info!(target: "jarvis::shortcuts", url = %url.trim(), "opening URL shortcut");
            crate::os_util::open_url_in_default_browser(url)
        }

        ShortcutAction::ShellCommand { command } => {
            let trimmed = command.trim();
            if trimmed.is_empty() {
                return Err("Shell command is empty".to_string());
            }

            info!(target: "jarvis::shortcuts", command = trimmed, "running user shell shortcut");

            #[cfg(target_os = "windows")]
            let res = crate::os_util::command("cmd")
                .args(["/C", trimmed])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();

            #[cfg(not(target_os = "windows"))]
            let res = {
                let mut cmd = crate::os_util::command("sh");
                cmd.args(["-c", trimmed])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                if let Some(home) = dirs::home_dir() {
                    cmd.current_dir(home);
                }
                cmd.spawn()
            };

            res.map_err(|e| format!("Could not run command '{trimmed}': {e}"))?;
            Ok(())
        }
    }
}

/// Normalizes spoken text or shortcut phrases into lowercase alphanumeric words.
pub fn normalize_words(input: &str) -> Vec<String> {
    input
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// Classic Levenshtein edit distance between two short ASCII/UTF-8 words.
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];

    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1)
                .min(curr[j] + 1)
                .min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

fn words_fuzzy_equal(heard: &str, target: &str) -> bool {
    if heard == target {
        return true;
    }
    // Common STT phonetic homophones and multilingual (Arabic / German) script aliases
    // for "jarvis" and core built-in commands (`ADR-LV-11`).
    let phonetic_match = match target {
        "jarvis" => matches!(
            heard,
            "javis"
                | "jarvas"
                | "jarvus"
                | "jarves"
                | "jarvish"
                | "travis"
                | "drivers"
                | "driver"
                | "chavis"
                | "service"
                | "java"
                | "javas"
                | "charles"
                | "جارفس"
                | "جارفيس"
                | "جرفس"
                | "جارفز"
                | "جرفيس"
        ),
        "show" => matches!(
            heard,
            "sure" | "shaw" | "shoe" | "shu" | "shoo" | "chu" | "اظهر" | "اطلع" | "zeig" | "zeigen"
        ),
        "appear" => matches!(heard, "اظهر" | "اطلع" | "تعال" | "zeig" | "zeigen"),
        "hide" => matches!(
            heard,
            "high"
                | "height"
                | "hyde"
                | "hides"
                | "اخفي"
                | "اختفي"
                | "خبي"
                | "استخبى"
                | "versteck"
                | "verstecken"
        ),
        "sleep" => matches!(
            heard,
            "slip"
                | "asleep"
                | "standby"
                | "سليب"
                | "نام"
                | "استريح"
                | "ارتاح"
                | "اسكت"
                | "schlaf"
                | "schlafen"
        ),
        "off" => matches!(heard, "of" | "oft" | "اقفل" | "اطفي" | "قفل"),
        _ => false,
    };
    if phonetic_match {
        return true;
    }
    let max_len = heard.chars().count().max(target.chars().count());
    let dist = edit_distance(heard, target);
    match max_len {
        0..=2 => dist == 0,
        3 => dist <= 1 && heard.chars().next() == target.chars().next(),
        4..=5 => dist <= 1,
        _ => dist <= 2,
    }
}

/// Returns `true` when `transcript` matches `phrase` cleanly (exact, sliding-window
/// word-level fuzzy match, short 2-word filler-tolerant match like `"Jarvis go to sleep"`
/// or `"يا جارفيس روح نام"`, or spaceless compound match like `"a peer"` <-> `"appear"`).
pub fn matches_phrase_fuzzy(transcript: &str, phrase: &str) -> bool {
    let heard_words = normalize_words(transcript);
    let target_words = normalize_words(phrase);
    if heard_words.is_empty() || target_words.is_empty() {
        return false;
    }

    // 1. Sliding window word-by-word fuzzy match (tolerates minor accent/STT typos + extra filler words).
    if heard_words.len() >= target_words.len() {
        for window in heard_words.windows(target_words.len()) {
            if window
                .iter()
                .zip(target_words.iter())
                .all(|(h, t)| words_fuzzy_equal(h, t))
            {
                return true;
            }
        }
    }

    // 1b. Filler-tolerant 2-word command match (`ADR-LV-11`): catches natural phrasings like
    // `"Jarvis go to sleep"`, `"go to sleep Jarvis"`, or `"يا جارفيس روح نام"` within 4 words.
    if target_words.len() == 2 && heard_words.len() >= 2 {
        for (i, w) in heard_words.iter().enumerate() {
            if words_fuzzy_equal(w, &target_words[0]) {
                let start = i.saturating_sub(3);
                let end = (i + 4).min(heard_words.len());
                if (start..end).any(|j| j != i && words_fuzzy_equal(&heard_words[j], &target_words[1]))
                {
                    return true;
                }
            }
        }
    }

    // 2. Spaceless check over the full utterance (handles splits like "a peer" == "appear" or "turnoff" == "turn off").
    let heard_joined = heard_words.join("");
    let target_joined = target_words.join("");
    if target_joined.len() >= 5 {
        if heard_joined.contains(&target_joined) {
            return true;
        }
        // Only check whole-utterance edit distance when lengths are close so we never false-match long sentences.
        let len_diff = heard_joined.len().abs_diff(target_joined.len());
        if len_diff <= 2 {
            let max_edits = if target_joined.len() >= 12 {
                3
            } else if target_joined.len() >= 8 {
                2
            } else {
                1
            };
            if edit_distance(&heard_joined, &target_joined) <= max_edits {
                return true;
            }
        }
    }

    false
}

/// Matches an STT transcript against enabled `(shortcut_id, phrase)` pairs,
/// preferring longer/more-specific phrases first.
pub fn match_transcript_to_shortcut(
    transcript: &str,
    shortcuts: &[(String, String)],
) -> Option<String> {
    let mut ranked: Vec<&(String, String)> = shortcuts.iter().collect();
    ranked.sort_by(|a, b| b.1.len().cmp(&a.1.len()));

    for (id, phrase) in ranked {
        if matches_phrase_fuzzy(transcript, phrase) {
            return Some(id.clone());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_matcher_handles_accents_punctuation_and_splits() {
        let shortcuts = vec![
            ("builtin_appear".to_string(), "JARVIS APPEAR".to_string()),
            ("builtin_hide".to_string(), "JARVIS HIDE".to_string()),
            ("builtin_sleep".to_string(), "JARVIS SLEEP".to_string()),
            ("builtin_turn_off".to_string(), "JARVIS TURN OFF".to_string()),
            ("custom_terminal".to_string(), "TERMINAL ON".to_string()),
        ];

        assert_eq!(
            match_transcript_to_shortcut("Jarvis, appear!", &shortcuts).as_deref(),
            Some("builtin_appear")
        );
        assert_eq!(
            match_transcript_to_shortcut("Jarvus a peer", &shortcuts).as_deref(),
            Some("builtin_appear")
        );
        assert_eq!(
            match_transcript_to_shortcut("please terminal on", &shortcuts).as_deref(),
            Some("custom_terminal")
        );
        assert_eq!(
            match_transcript_to_shortcut("Jarvis turn off.", &shortcuts).as_deref(),
            Some("builtin_turn_off")
        );
        assert_eq!(
            match_transcript_to_shortcut("Drivers show", &vec![
                ("builtin_appear".to_string(), "JARVIS SHOW".to_string()),
            ])
            .as_deref(),
            Some("builtin_appear")
        );
        assert_eq!(
            match_transcript_to_shortcut("hello how is the weather", &shortcuts),
            None
        );
        // Multilingual (Arabic & natural English) sleep / hide / appear commands (`ADR-LV-11`).
        assert_eq!(
            match_transcript_to_shortcut("ماشي يا Jarvis سليب.", &shortcuts).as_deref(),
            Some("builtin_sleep")
        );
        assert_eq!(
            match_transcript_to_shortcut("يا جارفيس روح نام", &shortcuts).as_deref(),
            Some("builtin_sleep")
        );
        assert_eq!(
            match_transcript_to_shortcut("Jarvis, go to sleep please.", &shortcuts).as_deref(),
            Some("builtin_sleep")
        );
        assert_eq!(
            match_transcript_to_shortcut("جارفيس اخفي", &shortcuts).as_deref(),
            Some("builtin_hide")
        );
        assert_eq!(
            match_transcript_to_shortcut("جارفيس اظهر", &shortcuts).as_deref(),
            Some("builtin_appear")
        );
        // Casual Arabic sentence mentioning sleep without assistant name must NOT false-trigger.
        assert_eq!(
            match_transcript_to_shortcut("انا عايز انام بدري النهاردة", &shortcuts),
            None
        );
    }

    #[test]
    fn close_app_fails_truthfully_when_not_running() {
        let err = execute_external_action(&ShortcutAction::CloseApp {
            process_name: "jarvis_definitely_not_running_xyz".to_string(),
        })
        .err()
        .expect("closing non-running app must return truthful error");
        assert!(err.contains("jarvis_definitely_not_running_xyz"));
    }

    #[test]
    fn default_shortcuts_use_assistant_name_and_valid_ids() {
        let defaults = default_shortcuts("Ivy");
        assert_eq!(defaults.len(), 4);
        assert_eq!(defaults[0].id, BUILTIN_APPEAR_ID);
        assert_eq!(defaults[0].phrase, "IVY APPEAR");
        assert_eq!(defaults[1].phrase, "IVY HIDE");
        assert_eq!(defaults[2].phrase, "IVY SLEEP");
        assert_eq!(defaults[3].phrase, "IVY TURN OFF");
    }

    #[test]
    fn sync_builtin_phrases_updates_defaults_but_keeps_custom_edits() {
        let mut list = default_shortcuts("Jarvis");
        // User customized the Appear phrase, kept Turn Off default.
        list[0].phrase = "COME OUT".to_string();

        sync_builtin_phrases_on_rename(&mut list, "Jarvis", "Ivy");
        assert_eq!(list[0].phrase, "COME OUT");
        assert_eq!(list[3].phrase, "IVY TURN OFF");
    }

    #[test]
    fn open_app_fails_truthfully_for_nonexistent_binary() {
        let err = execute_external_action(&ShortcutAction::OpenApp {
            command: "jarvis_definitely_missing_binary_xyz".to_string(),
            args: Vec::new(),
        })
        .err()
        .expect("missing binary must return truthful error");
        assert!(err.contains("jarvis_definitely_missing_binary_xyz"));
    }
}
