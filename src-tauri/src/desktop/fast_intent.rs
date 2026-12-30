//! Sub-millisecond local intent router (`< 1 ms`, zero AI round-trip).
//!
//! Handles clear, unambiguous desktop commands (including chained fast commands like
//! `"open x and open terminal"`) instantly without waiting 2-5 seconds for an LLM
//! round-trip. Any conversational question, ambiguous phrase, or unknown request
//! returns `None` and routes cleanly to the user's selected AI provider.

use crate::providers::AssistantToolCall;

/// Result of a locally resolved fast desktop intent (0 ms AI latency).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FastIntentPlan {
    pub reply: String,
    pub actions: Vec<AssistantToolCall>,
}

/// Popular websites mapped directly to canonical URLs so `"open x"`, `"open youtube"`,
/// `"open github"`, etc. open instantly as a new tab inside the user's running browser.
const KNOWN_SITES: &[(&str, &str, &str)] = &[
    ("x", "X", "https://x.com"),
    ("twitter", "X", "https://x.com"),
    ("youtube", "YouTube", "https://www.youtube.com"),
    ("github", "GitHub", "https://github.com"),
    ("gmail", "Gmail", "https://mail.google.com"),
    ("google", "Google", "https://www.google.com"),
    ("chatgpt", "ChatGPT", "https://chatgpt.com"),
    ("claude", "Claude", "https://claude.ai"),
    ("gemini", "Gemini", "https://gemini.google.com"),
    ("reddit", "Reddit", "https://www.reddit.com"),
    ("linkedin", "LinkedIn", "https://www.linkedin.com"),
    ("whatsapp", "WhatsApp", "https://web.whatsapp.com"),
    ("instagram", "Instagram", "https://www.instagram.com"),
    ("facebook", "Facebook", "https://www.facebook.com"),
    ("netflix", "Netflix", "https://www.netflix.com"),
    ("twitch", "Twitch", "https://www.twitch.tv"),
    ("notion", "Notion", "https://www.notion.so"),
    ("figma", "Figma", "https://www.figma.com"),
    ("stackoverflow", "Stack Overflow", "https://stackoverflow.com"),
    ("stack overflow", "Stack Overflow", "https://stackoverflow.com"),
    ("localhost", "localhost", "http://localhost:3000"),
];

/// Known desktop apps mapped to OS-neutral logical names (resolved cleanly per OS
/// in `desktop::resolve_app_alias` + XDG `.desktop` / Windows / macOS discovery).
const KNOWN_APPS: &[(&str, &str, &str)] = &[
    ("terminal", "terminal", "terminal"),
    ("console", "terminal", "terminal"),
    ("command prompt", "terminal", "terminal"),
    ("firefox", "Firefox", "firefox"),
    ("browser", "browser", "browser"),
    ("chrome", "Chrome", "google-chrome"),
    ("google chrome", "Chrome", "google-chrome"),
    ("edge", "Microsoft Edge", "msedge"),
    ("microsoft edge", "Microsoft Edge", "msedge"),
    ("vs code", "VS Code", "code"),
    ("vscode", "VS Code", "code"),
    ("visual studio code", "VS Code", "code"),
    ("code", "VS Code", "code"),
    ("files", "Files", "files"),
    ("file manager", "Files", "files"),
    ("explorer", "Files", "files"),
    ("finder", "Finder", "files"),
    ("discord", "Discord", "discord"),
    ("spotify", "Spotify", "spotify"),
    ("obsidian", "Obsidian", "obsidian"),
    ("vlc", "VLC", "vlc"),
    ("slack", "Slack", "slack"),
    ("telegram", "Telegram", "telegram"),
    ("calculator", "Calculator", "calculator"),
    ("camera", "Camera", "camera"),
    ("webcam", "Camera", "camera"),
    ("settings", "Settings", "settings"),
];

/// Attempts to resolve `transcript` into one or more instant local desktop actions.
///
/// Returns `None` if ANY clause requires AI reasoning (questions, chit-chat, unknown tasks),
/// ensuring complex or conversational sentences always go to the AI model cleanly.
pub fn try_route_fast_intent(
    transcript: &str,
    assistant_name: &str,
    user_name: &str,
) -> Option<FastIntentPlan> {
    let trimmed = transcript.trim();
    if trimmed.is_empty() {
        return None;
    }

    let cleaned = strip_leading_filler(trimmed, assistant_name);
    if cleaned.is_empty() {
        return None;
    }

    let lower_full = cleaned.to_ascii_lowercase();
    if let Some(info_plan) = try_single_system_info(&lower_full) {
        return Some(info_plan);
    }

    // Never hijack real conversational questions (but DO allow polite commands like
    // "Can you open a browser and open X?" where Whisper appends a trailing '?').
    let raw_lower = trimmed.to_ascii_lowercase();
    if raw_lower.starts_with("what ")
        || raw_lower.starts_with("what's ")
        || raw_lower.starts_with("why ")
        || raw_lower.starts_with("how ")
        || raw_lower.starts_with("who ")
        || raw_lower.starts_with("when ")
        || raw_lower.starts_with("where ")
        || lower_full.starts_with("how ")
        || lower_full.starts_with("why ")
        || lower_full.starts_with("who ")
        || lower_full.starts_with("explain ")
        || lower_full.starts_with("tell me ")
        || lower_full.starts_with("write ")
    {
        return None;
    }

    // Support chained fast commands like "open x and open terminal" or "can you open a browser and open X?".
    let clauses = split_fast_clauses(&cleaned);
    if clauses.is_empty() || clauses.len() > 4 {
        return None;
    }

    let mut actions = Vec::new();
    let mut spoken_parts = Vec::new();

    for clause in clauses {
        let sub = strip_leading_filler(&clause, assistant_name);
        let (action, label) = match_single_clause(&sub)?;
        actions.push(action);
        spoken_parts.push(label);
    }

    if actions.is_empty() {
        return None;
    }

    // Deduplicate redundant "open browser" + "open site" into just opening the site in a browser tab,
    // so "can you open a browser and open X?" opens X directly instead of spawning a second Firefox window!
    let has_browser_tab = actions
        .iter()
        .any(|a| matches!(a, AssistantToolCall::OpenBrowserTab { .. } | AssistantToolCall::WebSearch { .. }));
    if has_browser_tab && actions.len() > 1 {
        let mut filtered_actions = Vec::with_capacity(actions.len());
        let mut filtered_labels = Vec::with_capacity(spoken_parts.len());
        for (act, lbl) in actions.into_iter().zip(spoken_parts.into_iter()) {
            let is_redundant_browser_launch = matches!(
                &act,
                AssistantToolCall::OpenApp { command, .. }
                    if matches!(command.as_str(), "browser" | "firefox" | "google-chrome" | "msedge" | "chromium" | "brave")
            );
            if !is_redundant_browser_launch {
                filtered_actions.push(act);
                filtered_labels.push(lbl);
            }
        }
        actions = filtered_actions;
        spoken_parts = filtered_labels;
    }

    let user = user_name.trim();
    let user_suffix = if user.is_empty() {
        String::new()
    } else {
        format!(", {user}")
    };

    let reply = if spoken_parts.len() == 1 {
        format!("{}{user_suffix}.", spoken_parts[0])
    } else {
        let last = spoken_parts.pop().unwrap();
        format!("{} and {}{user_suffix}.", spoken_parts.join(", "), last)
    };

    Some(FastIntentPlan { reply, actions })
}

fn try_single_system_info(lower: &str) -> Option<FastIntentPlan> {
    let stripped = lower.trim_end_matches(['.', '!', '?']).trim();
    if matches!(
        stripped,
        "what time is it" | "what is the time" | "whats the time" | "current time" | "time"
    ) {
        return Some(FastIntentPlan {
            reply: String::new(),
            actions: vec![AssistantToolCall::SystemInfo {
                topic: "time".to_string(),
            }],
        });
    }
    if stripped.contains("battery") && stripped.len() < 48 {
        return Some(FastIntentPlan {
            reply: String::new(),
            actions: vec![AssistantToolCall::SystemInfo {
                topic: "battery".to_string(),
            }],
        });
    }
    if (stripped.contains("ram") || stripped.contains("memory"))
        && (stripped.contains("usage")
            || stripped.contains("using")
            || stripped.contains("taking")
            || stripped.contains("check")
            || stripped.contains("how much"))
    {
        return Some(FastIntentPlan {
            reply: String::new(),
            actions: vec![AssistantToolCall::SystemInfo {
                topic: "ram".to_string(),
            }],
        });
    }
    // Real System Eyes: "what is taking so much usage on my laptop?", "why is my fan loud?", "cpu usage"
    let asks_usage = stripped.contains("usage")
        || stripped.contains("cpu")
        || stripped.contains("fan")
        || stripped.contains("heaviest")
        || stripped.contains("slow")
        || stripped.contains("resources")
        || stripped.contains("temperature");
    let mentions_machine = stripped.contains("laptop")
        || stripped.contains("computer")
        || stripped.contains("pc")
        || stripped.contains("system")
        || stripped.contains("cpu")
        || stripped.contains("fan")
        || stripped.contains("usage")
        || stripped.contains("temperature");
    if asks_usage && mentions_machine && stripped.len() < 90 {
        return Some(FastIntentPlan {
            reply: String::new(),
            actions: vec![AssistantToolCall::SystemInfo {
                topic: "usage".to_string(),
            }],
        });
    }
    None
}

fn strip_leading_filler(input: &str, assistant_name: &str) -> String {
    let mut s = input
        .trim()
        .trim_end_matches(['.', '!', ',', '?'])
        .trim()
        .to_string();

    let assistant_lower = assistant_name.trim().to_ascii_lowercase();
    let prefixes = [
        format!("hey {assistant_lower}"),
        assistant_lower,
        "okay".to_string(),
        "ok".to_string(),
        "no".to_string(),
        "actually".to_string(),
        "i said".to_string(),
        "i see it".to_string(),
        "please".to_string(),
        "can you please".to_string(),
        "could you please".to_string(),
        "can you".to_string(),
        "could you".to_string(),
        "would you".to_string(),
        "go ahead and".to_string(),
        "now".to_string(),
    ];

    loop {
        let lower = s.to_ascii_lowercase();
        let mut stripped_any = false;
        for p in &prefixes {
            if p.is_empty() {
                continue;
            }
            if let Some(rest) = lower.strip_prefix(p.as_str()) {
                if rest.is_empty()
                    || rest.starts_with(' ')
                    || rest.starts_with(',')
                    || rest.starts_with('.')
                {
                    let cut = p.len();
                    s = s[cut..].trim_start_matches([' ', ',', '.']).to_string();
                    stripped_any = true;
                    break;
                }
            }
        }
        if !stripped_any {
            break;
        }
    }

    s.trim().to_string()
}

fn split_fast_clauses(input: &str) -> Vec<String> {
    // Do NOT split "search for cats and dogs" on "and"!
    let lower = input.to_ascii_lowercase();
    if lower.starts_with("search ") || lower.starts_with("google ") {
        return vec![input.to_string()];
    }

    let mut out = Vec::new();
    let mut current = String::new();
    let words: Vec<&str> = input.split_whitespace().collect();
    let mut i = 0;
    while i < words.len() {
        let w = words[i].to_ascii_lowercase();
        let clean_w = w.trim_matches([',', '.']);
        if (clean_w == "and" || clean_w == "then")
            && !current.trim().is_empty()
            && i + 1 < words.len()
        {
            // Check if the next word starts a new action verb so we don't split app names.
            let next = words[i + 1].to_ascii_lowercase();
            let next_clean = next.trim_matches([',', '.']);
            let is_verb = matches!(
                next_clean,
                "open"
                    | "launch"
                    | "start"
                    | "close"
                    | "quit"
                    | "search"
                    | "google"
                    | "mute"
                    | "unmute"
                    | "volume"
                    | "turn"
                    | "pause"
                    | "play"
                    | "resume"
                    | "next"
                    | "previous"
                    | "show"
                    | "hide"
                    | "sleep"
                    | "new"
            );
            if is_verb {
                out.push(current.trim().to_string());
                current.clear();
                i += 1;
                continue;
            }
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(words[i]);
        i += 1;
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

fn match_single_clause(clause: &str) -> Option<(AssistantToolCall, String)> {
    let lower = clause
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .trim()
        .to_ascii_lowercase();

    // 0. Real Browser Bridge in-tab controls (execute inside the SAME open browser tab!)
    if matches!(
        lower.as_str(),
        "open my profile"
            | "go to my profile"
            | "go into my profile"
            | "my profile"
            | "click profile"
            | "open profile"
    ) {
        return Some((
            AssistantToolCall::BrowserClick {
                target: "Profile".to_string(),
                index: None,
            },
            "Opening your profile".to_string(),
        ));
    }
    if let Some(target) = lower.strip_prefix("click ").or_else(|| lower.strip_prefix("press ")) {
        let clean = target.trim().trim_start_matches("on ").trim_start_matches("the ").trim();
        if !clean.is_empty() && clean.len() <= 40 {
            return Some((
                AssistantToolCall::BrowserClick {
                    target: clean.to_string(),
                    index: None,
                },
                format!("Clicked {clean}"),
            ));
        }
    }
    if matches!(lower.as_str(), "scroll down" | "page down") {
        return Some((
            AssistantToolCall::BrowserScroll {
                direction: "down".to_string(),
            },
            "Scrolled down".to_string(),
        ));
    }
    if matches!(lower.as_str(), "scroll up" | "page up") {
        return Some((
            AssistantToolCall::BrowserScroll {
                direction: "up".to_string(),
            },
            "Scrolled up".to_string(),
        ));
    }
    if matches!(lower.as_str(), "scroll to top" | "scroll to the top" | "top of page") {
        return Some((
            AssistantToolCall::BrowserScroll {
                direction: "top".to_string(),
            },
            "Scrolled to the top".to_string(),
        ));
    }
    if matches!(lower.as_str(), "scroll to bottom" | "scroll to the bottom") {
        return Some((
            AssistantToolCall::BrowserScroll {
                direction: "bottom".to_string(),
            },
            "Scrolled to the bottom".to_string(),
        ));
    }
    if matches!(lower.as_str(), "go back" | "back" | "previous page") {
        return Some((
            AssistantToolCall::BrowserHistory {
                direction: "back".to_string(),
            },
            "Going back".to_string(),
        ));
    }
    if matches!(lower.as_str(), "go forward" | "forward" | "next page") {
        return Some((
            AssistantToolCall::BrowserHistory {
                direction: "forward".to_string(),
            },
            "Going forward".to_string(),
        ));
    }
    if matches!(lower.as_str(), "reload" | "reload page" | "refresh" | "refresh page" | "refresh tab") {
        return Some((
            AssistantToolCall::BrowserHistory {
                direction: "reload".to_string(),
            },
            "Reloading page".to_string(),
        ));
    }
    if matches!(lower.as_str(), "close tab" | "close this tab" | "close current tab") {
        return Some((
            AssistantToolCall::BrowserCloseTab { query: None },
            "Closed this tab".to_string(),
        ));
    }
    if let Some(rest) = lower
        .strip_prefix("switch to ")
        .or_else(|| lower.strip_prefix("switch tab to "))
    {
        let target = rest.trim().trim_start_matches("the ").trim_end_matches(" tab").trim();
        if !target.is_empty() && target.len() <= 40 {
            return Some((
                AssistantToolCall::BrowserSwitchTab {
                    query: target.to_string(),
                },
                format!("Switched to {target}"),
            ));
        }
    }

    // 1. Browser new tab (MUST come before generic "open" so it never launches a new browser!)
    if matches!(
        lower.as_str(),
        "new tab"
            | "open new tab"
            | "open a new tab"
            | "open another tab"
            | "open a tab"
            | "open new browser tab"
            | "open a new browser tab"
            | "open a new tab in browser"
            | "open a new tab on browser"
            | "open a new tab in firefox"
            | "open new tab in firefox"
            | "open a new tab in the browser"
    ) {
        return Some((
            AssistantToolCall::OpenBrowserTab {
                url: None,
                query: None,
                browser: None,
            },
            "Opening a new tab".to_string(),
        ));
    }

    // 2. Volume controls (Note: "search for ..." intentionally routes to the autonomous
    // ReAct web-research agent instead of blindly opening a browser tab!)
    if matches!(lower.as_str(), "mute" | "mute volume" | "mute audio" | "mute sound") {
        return Some((
            AssistantToolCall::VolumeControl {
                action: "mute".to_string(),
                percent: None,
            },
            "Muted audio".to_string(),
        ));
    }
    if matches!(lower.as_str(), "unmute" | "unmute volume" | "unmute audio" | "unmute sound") {
        return Some((
            AssistantToolCall::VolumeControl {
                action: "unmute".to_string(),
                percent: None,
            },
            "Unmuted audio".to_string(),
        ));
    }
    if matches!(
        lower.as_str(),
        "volume up" | "turn volume up" | "turn up the volume" | "increase volume" | "louder"
    ) {
        return Some((
            AssistantToolCall::VolumeControl {
                action: "up".to_string(),
                percent: Some(10),
            },
            "Turning volume up".to_string(),
        ));
    }
    if matches!(
        lower.as_str(),
        "volume down" | "turn volume down" | "turn down the volume" | "decrease volume" | "quieter"
    ) {
        return Some((
            AssistantToolCall::VolumeControl {
                action: "down".to_string(),
                percent: Some(10),
            },
            "Turning volume down".to_string(),
        ));
    }
    if let Some(rest) = lower
        .strip_prefix("set volume to ")
        .or_else(|| lower.strip_prefix("volume "))
    {
        let num_str = rest.trim().trim_end_matches('%').trim();
        if let Ok(pct) = num_str.parse::<u8>() {
            if pct <= 100 {
                return Some((
                    AssistantToolCall::VolumeControl {
                        action: "set".to_string(),
                        percent: Some(pct),
                    },
                    format!("Setting volume to {pct} percent"),
                ));
            }
        }
    }

    // 4. Media controls
    if matches!(
        lower.as_str(),
        "pause" | "pause music" | "pause media" | "play" | "resume" | "resume music"
    ) {
        return Some((
            AssistantToolCall::MediaControl {
                action: "play_pause".to_string(),
            },
            "Toggled playback".to_string(),
        ));
    }
    if matches!(lower.as_str(), "next track" | "next song" | "skip track" | "skip song") {
        return Some((
            AssistantToolCall::MediaControl {
                action: "next".to_string(),
            },
            "Skipped to next track".to_string(),
        ));
    }
    if matches!(lower.as_str(), "previous track" | "previous song" | "last song") {
        return Some((
            AssistantToolCall::MediaControl {
                action: "previous".to_string(),
            },
            "Going to previous track".to_string(),
        ));
    }

    // 5. Open site / URL / known desktop app: "open <target>", "launch <target>"
    for prefix in ["open ", "launch ", "start ", "go to "] {
        if let Some(raw_target) = lower.strip_prefix(prefix) {
            let mut explicit_browser: Option<String> = None;
            let mut stripped = raw_target.trim();
            for (suffix, bid) in [
                (" in firefox", "firefox"),
                (" on firefox", "firefox"),
                (" in edge", "msedge"),
                (" on edge", "msedge"),
                (" in microsoft edge", "msedge"),
                (" in chrome", "google-chrome"),
                (" on chrome", "google-chrome"),
                (" in google chrome", "google-chrome"),
                (" in brave", "brave"),
            ] {
                if let Some(rest) = stripped.strip_suffix(suffix) {
                    explicit_browser = Some(bid.to_string());
                    stripped = rest.trim();
                    break;
                }
            }

            let target = stripped
                .trim_start_matches("the ")
                .trim_start_matches("a ")
                .trim_end_matches(" app")
                .trim_end_matches(" website")
                .trim_end_matches(" site")
                .trim_end_matches(" in a new tab")
                .trim_end_matches(" in new tab")
                .trim_end_matches(" in browser")
                .trim();

            if target.is_empty() {
                return None;
            }

            // Check well-known websites first ("open x", "open youtube", "open github"...)
            for &(key, label, url) in KNOWN_SITES {
                if target == key {
                    return Some((
                        AssistantToolCall::OpenBrowserTab {
                            url: Some(url.to_string()),
                            query: None,
                            browser: explicit_browser,
                        },
                        format!("Opening {label}"),
                    ));
                }
            }

            // Check explicit domains like "open hackernews.com" or "open docs.rs"
            if !target.contains(' ') && target.contains('.') && target.len() >= 4 {
                let url = if target.contains("://") {
                    target.to_string()
                } else {
                    format!("https://{target}")
                };
                return Some((
                    AssistantToolCall::OpenBrowserTab {
                        url: Some(url),
                        query: None,
                        browser: explicit_browser,
                    },
                    format!("Opening {target}"),
                ));
            }

            // Check known desktop apps ("open terminal", "open my camera", "open vs code"...)
            let app_target = target.strip_prefix("my ").unwrap_or(target).trim();
            for &(key, label, bin) in KNOWN_APPS {
                if target == key || app_target == key {
                    return Some((
                        AssistantToolCall::OpenApp {
                            command: bin.to_string(),
                            args: Vec::new(),
                        },
                        format!("Opening {label}"),
                    ));
                }
            }

            // Fast local personal file lookup ("open my cv", "open my resume", "open report.pdf")
            // Opens matching file in < 15 ms with ZERO AI round-trips!
            let personal_file_query = target
                .strip_prefix("my ")
                .map(str::trim)
                .filter(|q| {
                    !q.is_empty()
                        && !q.contains("profile")
                        && !q.contains("browser")
                        && !q.contains("camera")
                        && !q.contains("x ")
                        && *q != "x"
                        && q.split_whitespace().count() <= 3
                })
                .or_else(|| {
                    let has_doc_ext = [
                        ".pdf", ".docx", ".doc", ".xlsx", ".pptx", ".txt", ".md", ".png", ".jpg",
                    ]
                    .iter()
                    .any(|ext| target.ends_with(ext));
                    if has_doc_ext { Some(target) } else { None }
                });

            if let Some(file_q) = personal_file_query {
                if let Ok(matches) = crate::computer_control::find_files_matching(file_q, None) {
                    if let Some(first) = matches.first() {
                        let fname = first
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(file_q)
                            .to_string();
                        return Some((
                            AssistantToolCall::OpenFile {
                                path: first.to_string_lossy().to_string(),
                            },
                            format!("Opening {fname}"),
                        ));
                    }
                }
            }
        }
    }

    // 6. Close known desktop app: "close <app>", "quit <app>"
    for prefix in ["close ", "quit ", "exit "] {
        if let Some(raw_target) = lower.strip_prefix(prefix) {
            let target = raw_target
                .trim()
                .trim_start_matches("the ")
                .trim_end_matches(" app")
                .trim();
            for &(key, label, bin) in KNOWN_APPS {
                if target == key {
                    return Some((
                        AssistantToolCall::CloseApp {
                            process_name: bin.to_string(),
                        },
                        format!("Closing {label}"),
                    ));
                }
            }
        }
    }

    // 7. Memory reset
    if matches!(
        lower.as_str(),
        "clear memory" | "forget everything" | "reset memory" | "clear conversation"
    ) {
        return Some((
            AssistantToolCall::ClearMemory,
            "Memory cleared".to_string(),
        ));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_intent_routes_open_x_instantly_as_browser_tab() {
        let plan = try_route_fast_intent("open x", "Jarvis", "Sir").unwrap();
        assert_eq!(plan.reply, "Opening X, Sir.");
        assert_eq!(
            plan.actions,
            vec![AssistantToolCall::OpenBrowserTab {
                url: Some("https://x.com".to_string()),
                query: None,
                browser: None,
            }]
        );
    }

    #[test]
    fn fast_intent_routes_new_tab_and_chained_commands() {
        let plan = try_route_fast_intent(
            "Jarvis please open a new tab and open terminal",
            "Jarvis",
            "Sir",
        )
        .unwrap();
        assert_eq!(plan.actions.len(), 2);
        assert_eq!(
            plan.actions[0],
            AssistantToolCall::OpenBrowserTab {
                url: None,
                query: None,
                browser: None,
            }
        );
        assert_eq!(
            plan.actions[1],
            AssistantToolCall::OpenApp {
                command: "terminal".to_string(),
                args: Vec::new(),
            }
        );
    }

    #[test]
    fn fast_intent_routes_volume_and_defers_search_to_agent() {
        // "search for ..." must go to the autonomous web-research agent, NEVER blindly open a browser tab!
        assert!(try_route_fast_intent("search for rust and tauri", "Jarvis", "Sir").is_none());

        let vol = try_route_fast_intent("set volume to 65%", "Jarvis", "Sir").unwrap();
        assert_eq!(
            vol.actions,
            vec![AssistantToolCall::VolumeControl {
                action: "set".to_string(),
                percent: Some(65),
            }]
        );
    }

    #[test]
    fn fast_intent_routes_polite_browser_and_x_question_mark_directly() {
        let plan =
            try_route_fast_intent("Can you open a browser and open X?", "Jarvis", "Sir").unwrap();
        assert_eq!(plan.reply, "Opening X, Sir.");
        assert_eq!(
            plan.actions,
            vec![AssistantToolCall::OpenBrowserTab {
                url: Some("https://x.com".to_string()),
                query: None,
                browser: None,
            }]
        );

        let retry = try_route_fast_intent("Okay, I said open X", "Jarvis", "Sir").unwrap();
        assert_eq!(
            retry.actions,
            vec![AssistantToolCall::OpenBrowserTab {
                url: Some("https://x.com".to_string()),
                query: None,
                browser: None,
            }]
        );

        let in_ff = try_route_fast_intent("open x in firefox", "Jarvis", "Sir").unwrap();
        assert_eq!(
            in_ff.actions,
            vec![AssistantToolCall::OpenBrowserTab {
                url: Some("https://x.com".to_string()),
                query: None,
                browser: Some("firefox".to_string()),
            }]
        );
    }

    #[test]
    fn fast_intent_routes_profile_click_and_laptop_usage_instantly() {
        let prof = try_route_fast_intent("Okay now go into my profile", "Jarvis", "Sir").unwrap();
        assert_eq!(
            prof.actions,
            vec![AssistantToolCall::BrowserClick {
                target: "Profile".to_string(),
                index: None,
            }]
        );

        let usage =
            try_route_fast_intent("What is taking so much usage on my laptop?", "Jarvis", "Sir")
                .unwrap();
        assert_eq!(
            usage.actions,
            vec![AssistantToolCall::SystemInfo {
                topic: "usage".to_string(),
            }]
        );
    }

    #[test]
    fn fast_intent_defers_conversational_and_unknown_requests_to_ai() {
        assert!(try_route_fast_intent("how are you doing today", "Jarvis", "Sir").is_none());
        assert!(try_route_fast_intent("open x and tell me a joke", "Jarvis", "Sir").is_none());
        assert!(try_route_fast_intent("explain quantum computing", "Jarvis", "Sir").is_none());
    }
}
