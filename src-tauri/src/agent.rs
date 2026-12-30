//! Full Autonomous Multi-Step Agent Loop (up to 15 steps, `ADR-AA-01`–`ADR-AA-05`).
//!
//! Executes Browser CDP/Extension actions, Hybrid Screen Vision, Direct OS Mouse/Keyboard,
//! File System, Shell, Coding Agent Delegation, Web Research, Workspaces, and Desktop controls
//! INSIDE a live Act → Wait → Observe → Verify loop, streaming live `job:updated` step events
//! and non-blocking short spoken narration cues to the user.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tracing::{info, warn};

use crate::browser_bridge::{BrowserBridge, BrowserStateSnapshot};
use crate::computer_control::{
    capture_desktop_screen, capture_screen_luma_thumb, capture_verification_screen,
    capture_verification_screen_with_thumb, compute_frame_diff_pct, delegate_coding_task,
    edit_local_file, edit_video_with_ffmpeg,
    find_files_matching, list_directory, open_local_file_in_viewer, os_click, os_hotkey,
    os_scroll, os_type, run_shell_command, write_local_file,
};
use crate::config::{AgentAccessMode, AppConfig};
use crate::desktop::{
    close_app_smart, media_control, open_app_smart, open_browser_tab, read_local_file,
    read_system_info, url_encode_query, volume_control, DesktopContext,
};
use crate::jobs::{JobManager, JobStatus, JOB_UPDATED_EVENT};
use crate::providers::{
    build_autonomous_system_prompt, openai_tool_definitions, run_provider_agent_step,
    AssistantToolCall,
};
use crate::web_research::{fetch_url_text, format_search_results_for_agent, search_web};
use tauri::Manager;
use crate::window::show_main_window;
use crate::workspaces::{history_to_chat_messages, WorkspaceDetail, WorkspaceStore};

pub const MAX_AUTONOMOUS_STEPS: usize = 15;

/// Final verified outcome of a full autonomous multi-step agent job.
#[derive(Clone, Debug)]
pub struct AgentTurnOutcome {
    pub reply: String,
    pub executed_summaries: Vec<String>,
    pub errors: Vec<String>,
    pub dismiss_to_sleep: bool,
    pub cleared_memory: bool,
    pub cancelled: bool,
}

/// Callbacks injected by `AppRuntime` for parallel voice cues and live access-mode reads.
pub struct AgentHooks {
    pub app: AppHandle,
    pub jobs: JobManager,
    pub workspaces: WorkspaceStore,
    pub workspace_id: String,
    pub speak_cues: bool,
    pub narrate_cue: Arc<dyn Fn(String) + Send + Sync>,
    pub get_access_mode: Arc<dyn Fn() -> AgentAccessMode + Send + Sync>,
}

/// Anti-tab-spam & URL-hallucination guard shared across REST autonomous jobs and Gemini Live (`ADR-AA-05`).
#[derive(Default)]
pub struct TabSpamGuard {
    opened_hosts: HashSet<String>,
}

impl TabSpamGuard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset_turn(&mut self) {
        self.opened_hosts.clear();
    }

    /// Validates whether `open_browser_tab` / `open_url` should be allowed for this turn.
    pub fn check_open_url(&mut self, url: Option<&str>, user_text: &str) -> Result<(), String> {
        let user_l = user_text.to_ascii_lowercase();

        // 1. Respect explicit "same tab / same browser / don't open a new tab" instructions.
        if user_l.contains("same tab")
            || user_l.contains("same browser")
            || user_l.contains("don't open a new tab")
            || user_l.contains("dont open a new tab")
            || user_l.contains("do not open a new tab")
            || user_l.contains("don't add new tab")
            || user_l.contains("no new tab")
        {
            return Err(
                "BLOCKED: The user explicitly asked NOT to open a new tab. Use `capture_screen` + `os_input(action: \"click\")` (or `browser_control` if connected) on the tab that is already open."
                    .to_string(),
            );
        }

        let Some(raw_url) = url.map(str::trim).filter(|s| !s.is_empty()) else {
            return Ok(());
        };
        let url_l = raw_url.to_ascii_lowercase();

        // 2. Reject notorious hallucinated X/Twitter subpaths AND guessed personal handles!
        let is_x_host = url_l.contains("x.com") || url_l.contains("twitter.com");
        if is_x_host {
            let path_part = url_l
                .split("://")
                .nth(1)
                .unwrap_or(&url_l)
                .split_once('/')
                .map(|(_, p)| p.split(['?', '#']).next().unwrap_or(p).trim_matches('/'))
                .unwrap_or("");
            if path_part == "profile" {
                return Err(
                    "BLOCKED: `x.com/profile` is NOT a valid profile URL (it opens a suspended/wrong account). Open `https://x.com` once if not already open, then inspect the gridded screenshot and click the 'Profile' button in the left navigation bar — then verify 'Edit profile' appears."
                        .to_string(),
                );
            }
            if (path_part.starts_with("notifications") && !user_l.contains("notification"))
                || (path_part.starts_with("explore") && !user_l.contains("explore"))
            {
                return Err(format!(
                    "BLOCKED: Refused guessed URL `{raw_url}` — the user did NOT ask for /{path_part}. Inspect the open page with `capture_screen` instead."
                ));
            }
            // CRITICAL: If the user asked for "my profile" without naming a specific @handle,
            // NEVER allow guessing an unverified username URL like `x.com/SlimHady` (opens a stranger's profile!).
            let asks_own_profile = user_l.contains("my profile")
                || user_l.contains("my x profile")
                || user_l.contains("my twitter profile")
                || (user_l.contains("profile") && !user_l.contains('@'));
            let first_seg = path_part.split('/').next().unwrap_or("");
            let is_non_home_handle = !first_seg.is_empty()
                && !matches!(
                    first_seg,
                    "home" | "search" | "compose" | "messages" | "settings" | "i" | "notifications" | "explore"
                );
            if asks_own_profile && is_non_home_handle && !user_l.contains(first_seg) {
                return Err(format!(
                    "BLOCKED: NEVER guess a username URL like `{raw_url}` — you do NOT know the user's X handle and guessing opens a STRANGER's profile! Instead, use the already-open X tab (or open `https://x.com` once), inspect the coordinate-gridded screenshot, click the 'Profile' button in the left sidebar, and VERIFY that the resulting page shows an 'Edit profile' button (NOT 'Follow')."
                ));
            }
        }

        // 3. Enforce max 1 opened tab per normalized host in a single task/turn.
        if let Some(host) = extract_normalized_host(&url_l) {
            if self.opened_hosts.contains(&host) {
                return Err(format!(
                    "BLOCKED: You already opened a tab on `{host}` in this task. Do NOT spam duplicate tabs! Use `capture_screen` + `os_input(click)` (or `browser_control`) on the already-open tab."
                ));
            }
            self.opened_hosts.insert(host);
        }

        Ok(())
    }
}

fn extract_normalized_host(url_lower: &str) -> Option<String> {
    let rest = url_lower.split("://").nth(1).unwrap_or(url_lower);
    let host = rest.split(['/', '?', '#']).next()?.trim();
    let host = host.strip_prefix("www.").unwrap_or(host);
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

/// Public structured tool execution output shared with `live_voice.rs`.
pub struct ToolExecutionOutput {
    /// Short human badge shown in UI step row and Workspace history.
    pub summary: String,
    /// Full factual observation returned to the model for its next step.
    pub observation: String,
    /// Optional `(caption, data_url)` JPEG vision frame for multimodal follow-up.
    pub vision_frame: Option<(String, String)>,
}

/// Executes a single async `NON_BLOCKING` tool call coming from Gemini Live (`live_voice.rs`)
/// through the exact same `TabSpamGuard`, `JobManager`, `Review | Full Access` safety gate,
/// and truthful OS execution core as REST autonomous jobs!
pub async fn execute_live_tool_call(
    tool_call: &AssistantToolCall,
    user_text: &str,
    cfg: &AppConfig,
    desktop: &DesktopContext,
    browser_bridge: &BrowserBridge,
    hooks: &AgentHooks,
    tab_guard: &Arc<Mutex<TabSpamGuard>>,
) -> Result<ToolExecutionOutput, String> {
    if let AssistantToolCall::OpenBrowserTab { url, .. } = tool_call {
        if let Ok(mut guard) = tab_guard.lock() {
            guard.check_open_url(url.as_deref(), user_text)?;
        }
    } else if let AssistantToolCall::OpenUrl { url } = tool_call {
        if let Ok(mut guard) = tab_guard.lock() {
            guard.check_open_url(Some(url.as_str()), user_text)?;
        }
    }

    let label = tool_call.display_label();
    let goal = if user_text.trim().is_empty() {
        label.clone()
    } else {
        user_text.trim().to_string()
    };
    let (job_id, cancel_flag, init_snap) = hooks.jobs.start_job(&goal);
    let _ = hooks.app.emit(JOB_UPDATED_EVENT, &init_snap);

    let step_index = match hooks.jobs.begin_step(&job_id, &label) {
        Some((idx, snap)) => {
            let _ = hooks.app.emit(JOB_UPDATED_EVENT, &snap);
            idx
        }
        None => 1,
    };

    // Enforce Review vs Full Access safety gate identically for Gemini Live tool calls!
    if (hooks.get_access_mode)() == AgentAccessMode::Review {
        if let Some(approval_summary) = tool_call.requires_review_approval() {
            if let Some((rx, wait_snap)) =
                hooks
                    .jobs
                    .request_approval(&job_id, step_index, &approval_summary)
            {
                let _ = hooks.app.emit(JOB_UPDATED_EVENT, &wait_snap);
                let approved = rx.await.unwrap_or(false);
                if cancel_flag.load(Ordering::SeqCst) || !approved {
                    let msg = format!("User denied action: {approval_summary}");
                    if let Some(s) = hooks.jobs.finish_step(&job_id, step_index, "denied", &msg) {
                        let _ = hooks.app.emit(JOB_UPDATED_EVENT, &s);
                    }
                    if let Some(s) = hooks.jobs.finish_job(&job_id, JobStatus::Cancelled, None, Some(msg.clone())) {
                        let _ = hooks.app.emit(JOB_UPDATED_EVENT, &s);
                    }
                    return Err(msg);
                }
            }
        }
    }

    let mut dismiss_to_sleep = false;
    let mut cleared_memory = false;
    let res = execute_single_tool(
        tool_call,
        cfg,
        desktop,
        browser_bridge,
        hooks,
        &mut dismiss_to_sleep,
        &mut cleared_memory,
        &cancel_flag,
    )
    .await;

    match res {
        Ok(out) => {
            if let Some(s) = hooks
                .jobs
                .finish_step(&job_id, step_index, "done", &out.summary)
            {
                let _ = hooks.app.emit(JOB_UPDATED_EVENT, &s);
            }
            if let Some(s) = hooks.jobs.finish_job(
                &job_id,
                JobStatus::Completed,
                Some(out.summary.clone()),
                None,
            ) {
                let _ = hooks.app.emit(JOB_UPDATED_EVENT, &s);
            }
            Ok(out)
        }
        Err(err) => {
            if let Some(s) = hooks.jobs.finish_step(&job_id, step_index, "error", &err) {
                let _ = hooks.app.emit(JOB_UPDATED_EVENT, &s);
            }
            if let Some(s) = hooks
                .jobs
                .finish_job(&job_id, JobStatus::Failed, None, Some(err.clone()))
            {
                let _ = hooks.app.emit(JOB_UPDATED_EVENT, &s);
            }
            Err(err)
        }
    }
}

/// Runs a full autonomous multi-step job (`1..=15` tool steps) end-to-end until the
/// goal is verified complete, cancelled by Stop, or capped.
pub async fn run_autonomous_job(
    cfg: &AppConfig,
    workspace: &WorkspaceDetail,
    user_text: &str,
    desktop: &DesktopContext,
    initial_browser_state: Option<&BrowserStateSnapshot>,
    browser_bridge: &BrowserBridge,
    work_dir: &Path,
    hooks: AgentHooks,
) -> Result<AgentTurnOutcome, String> {
    let (job_id, cancel_flag, initial_snap) = hooks.jobs.start_job(user_text);
    let _ = hooks.app.emit(JOB_UPDATED_EVENT, &initial_snap);

    let use_native_tools = cfg.active_provider_profile().kind.supports_native_tools();
    let system_prompt = build_autonomous_system_prompt(
        cfg,
        workspace,
        desktop,
        initial_browser_state,
        use_native_tools,
    );
    let tool_defs = openai_tool_definitions();

    let mut messages: Vec<Value> = history_to_chat_messages(&workspace.history, 10)
        .into_iter()
        .map(|m| json!({ "role": m.role, "content": m.content }))
        .collect();
    messages.push(json!({ "role": "user", "content": user_text }));

    let mut executed_summaries = Vec::new();
    let mut errors = Vec::new();
    let mut dismiss_to_sleep = false;
    let mut cleared_memory = false;
    let mut last_cue_at: Option<Instant> = None;
    let mut nudged_hallucinated_action = false;
    let mut nudged_false_click_claim = false;
    let mut total_tool_steps = 0usize;
    let mut screen_capture_count = 0usize;
    let mut tab_guard = TabSpamGuard::new();
    let mut had_click_error = false;
    let mut had_click_success = false;

    let emit_job = |snap: Option<crate::jobs::JobSnapshot>| {
        if let Some(s) = snap {
            let _ = hooks.app.emit(JOB_UPDATED_EVENT, &s);
        }
    };

    for loop_iter in 0..MAX_AUTONOMOUS_STEPS {
        if cancel_flag.load(Ordering::SeqCst) {
            emit_job(hooks.jobs.finish_job(
                &job_id,
                JobStatus::Cancelled,
                Some("Stopped.".to_string()),
                None,
            ));
            return Ok(AgentTurnOutcome {
                reply: "Stopped.".to_string(),
                executed_summaries,
                errors,
                dismiss_to_sleep: false,
                cleared_memory: false,
                cancelled: true,
            });
        }

        let step_resp = match run_provider_agent_step(
            cfg,
            &system_prompt,
            &messages,
            &tool_defs,
            work_dir,
        )
        .await
        {
            Ok(r) => r,
            Err(err) => {
                emit_job(hooks.jobs.finish_job(
                    &job_id,
                    JobStatus::Failed,
                    None,
                    Some(err.clone()),
                ));
                return Err(err);
            }
        };

        if cancel_flag.load(Ordering::SeqCst) {
            emit_job(hooks.jobs.finish_job(
                &job_id,
                JobStatus::Cancelled,
                Some("Stopped.".to_string()),
                None,
            ));
            return Ok(AgentTurnOutcome {
                reply: "Stopped.".to_string(),
                executed_summaries,
                errors,
                dismiss_to_sleep: false,
                cleared_memory: false,
                cancelled: true,
            });
        }

        // Anti-hallucination guard (`FR-13`): if on step 0 the model claims "I am opening X..."
        // without calling ANY tool at all, nudge it once to actually call the tool!
        if step_resp.tool_calls.is_empty() {
            if loop_iter == 0
                && !nudged_hallucinated_action
                && looks_like_hallucinated_action(&step_resp.reply_text, user_text)
            {
                nudged_hallucinated_action = true;
                warn!(
                    target: "jarvis::agent",
                    reply = %step_resp.reply_text,
                    "detected action claim with zero tool calls; forcing real tool execution"
                );
                messages.push(json!({ "role": "assistant", "content": step_resp.reply_text }));
                messages.push(json!({
                    "role": "user",
                    "content": "You spoke as if you are doing an action, but you called ZERO tools! Do NOT just talk about doing it — actually CALL the tool right now (e.g. `open_browser_tab`, `open_app`, `capture_screen`, `run_shell`, `web_search_fetch`)."
                }));
                continue;
            }

            // Post-failure honesty guard (`FR-13`): if click(s) failed and ZERO clicks succeeded,
            // forbid falsely claiming "I clicked your profile" / "I opened your profile".
            if had_click_error
                && !had_click_success
                && !nudged_false_click_claim
                && looks_like_false_click_success(&step_resp.reply_text)
            {
                nudged_false_click_claim = true;
                warn!(
                    target: "jarvis::agent",
                    reply = %step_resp.reply_text,
                    "blocked false success claim after failed OS/browser click"
                );
                messages.push(json!({ "role": "assistant", "content": step_resp.reply_text }));
                messages.push(json!({
                    "role": "user",
                    "content": "STOP! Your click action FAILED and ZERO clicks succeeded! Do NOT claim you clicked or opened it. Report the exact tool error honestly and concisely."
                }));
                continue;
            }

            let final_reply = if step_resp.reply_text.is_empty() && !executed_summaries.is_empty() {
                format!("Done: {}.", executed_summaries.join(". "))
            } else {
                step_resp.reply_text
            };

            emit_job(hooks.jobs.finish_job(
                &job_id,
                JobStatus::Completed,
                Some(final_reply.clone()),
                None,
            ));

            return Ok(AgentTurnOutcome {
                reply: final_reply,
                executed_summaries,
                errors,
                dismiss_to_sleep,
                cleared_memory,
                cancelled: false,
            });
        }

        // Append the assistant's tool-call message verbatim so tool_call_id matching stays valid.
        if step_resp.used_native_tools {
            messages.push(step_resp.raw_assistant_message.clone());
        } else {
            messages.push(json!({ "role": "assistant", "content": step_resp.reply_text }));
        }

        let mut pending_vision_frames: Vec<(String, String)> = Vec::new();
        let mut fallback_text_obs: Vec<String> = Vec::new();

        for (call_id, tool_call) in step_resp.tool_calls {
            if cancel_flag.load(Ordering::SeqCst) {
                break;
            }
            if total_tool_steps >= MAX_AUTONOMOUS_STEPS {
                break;
            }
            total_tool_steps += 1;

            let label = tool_call.display_label();
            let step_index = match hooks.jobs.begin_step(&job_id, &label) {
                Some((idx, snap)) => {
                    let _ = hooks.app.emit(JOB_UPDATED_EVENT, &snap);
                    idx
                }
                None => total_tool_steps,
            };

            // Safety Gate: check LIVE access mode so flipping to Full Access mid-job takes effect immediately!
            if (hooks.get_access_mode)() == AgentAccessMode::Review {
                if let Some(approval_summary) = tool_call.requires_review_approval() {
                    if let Some((rx, wait_snap)) =
                        hooks
                            .jobs
                            .request_approval(&job_id, step_index, &approval_summary)
                    {
                        let _ = hooks.app.emit(JOB_UPDATED_EVENT, &wait_snap);
                        if hooks.speak_cues {
                            (hooks.narrate_cue)(format!(
                                "I need your okay to {approval_summary}. Click Approve or Deny."
                            ));
                        }
                        let approved = rx.await.unwrap_or(false);
                        if cancel_flag.load(Ordering::SeqCst) {
                            break;
                        }
                        if !approved {
                            let denial_msg = format!("User denied action: {approval_summary}");
                            emit_job(hooks.jobs.finish_step(
                                &job_id,
                                step_index,
                                "denied",
                                &denial_msg,
                            ));
                            errors.push(denial_msg.clone());
                            if step_resp.used_native_tools {
                                messages.push(json!({
                                    "role": "tool",
                                    "tool_call_id": call_id,
                                    "content": denial_msg,
                                }));
                            } else {
                                fallback_text_obs.push(denial_msg);
                            }
                            continue;
                        }
                    }
                }
            }

            // Non-blocking short parallel voice cue (`ADR-AA-05`) so user hears live progress without slowing down.
            if hooks.speak_cues {
                let can_speak = last_cue_at
                    .map(|t| t.elapsed() >= Duration::from_millis(2200))
                    .unwrap_or(true);
                if can_speak {
                    if let Some(cue) = tool_call.short_narration() {
                        last_cue_at = Some(Instant::now());
                        (hooks.narrate_cue)(cue);
                    }
                }
            }

            info!(
                target: "jarvis::agent",
                step = step_index,
                tool = %label,
                "executing autonomous step"
            );

            let tab_block = match &tool_call {
                AssistantToolCall::OpenBrowserTab { url, .. } => {
                    tab_guard.check_open_url(url.as_deref(), user_text).err()
                }
                AssistantToolCall::OpenUrl { url } => {
                    tab_guard.check_open_url(Some(url.as_str()), user_text).err()
                }
                _ => None,
            };

            let is_click_tool = matches!(
                tool_call,
                AssistantToolCall::OsClick { .. } | AssistantToolCall::BrowserClick { .. }
            );

            let exec = if let Some(blocked_reason) = tab_block {
                Err(blocked_reason)
            } else if matches!(tool_call, AssistantToolCall::CaptureScreen) {
                screen_capture_count += 1;
                if screen_capture_count > 5 {
                    Err("Screenshot limit reached (5). Report truthfully to the user what you observed and what still needs their help.".to_string())
                } else {
                    execute_single_tool(
                        &tool_call,
                        cfg,
                        desktop,
                        browser_bridge,
                        &hooks,
                        &mut dismiss_to_sleep,
                        &mut cleared_memory,
                        &cancel_flag,
                    )
                    .await
                }
            } else {
                execute_single_tool(
                    &tool_call,
                    cfg,
                    desktop,
                    browser_bridge,
                    &hooks,
                    &mut dismiss_to_sleep,
                    &mut cleared_memory,
                    &cancel_flag,
                )
                .await
            };

            match exec {
                Ok(tool_out) => {
                    if is_click_tool {
                        had_click_success = true;
                    }
                    executed_summaries.push(tool_out.summary.clone());
                    emit_job(hooks.jobs.finish_step(
                        &job_id,
                        step_index,
                        "done",
                        &tool_out.summary,
                    ));
                    if let Some((caption, data_url)) = tool_out.vision_frame {
                        pending_vision_frames.push((caption, data_url));
                    }
                    if step_resp.used_native_tools {
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": call_id,
                            "content": tool_out.observation,
                        }));
                    } else {
                        fallback_text_obs.push(tool_out.observation);
                    }
                }
                Err(err) => {
                    if is_click_tool {
                        had_click_error = true;
                    }
                    warn!(target: "jarvis::agent", step = step_index, error = %err, "autonomous tool failed");
                    errors.push(err.clone());
                    emit_job(hooks.jobs.finish_step(&job_id, step_index, "error", &err));
                    let err_obs = format!("ERROR: {err}");
                    if step_resp.used_native_tools {
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": call_id,
                            "content": err_obs,
                        }));
                    } else {
                        fallback_text_obs.push(err_obs);
                    }
                }
            }
        }

        // Inject captured JPEG screenshots cleanly as multimodal user content for the next reasoning step!
        for (caption, data_url) in pending_vision_frames {
            messages.push(json!({
                "role": "user",
                "content": [
                    { "type": "text", "text": caption },
                    { "type": "image_url", "image_url": { "url": data_url } }
                ]
            }));
        }

        if !step_resp.used_native_tools && !fallback_text_obs.is_empty() {
            messages.push(json!({
                "role": "user",
                "content": format!(
                    "Tool results:\n{}\n\nContinue with the next tool step if the user's goal isn't completely done yet, OR reply cleanly with actions: [] when finished.",
                    fallback_text_obs.join("\n---\n")
                )
            }));
        }
    }

    let summary_reply = if executed_summaries.is_empty() {
        "I reached the maximum number of steps before finishing. Tell me if you want me to keep going."
            .to_string()
    } else {
        format!(
            "I finished {} steps, including: {}. Tell me if you want me to keep going.",
            executed_summaries.len(),
            executed_summaries
                .iter()
                .rev()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    emit_job(hooks.jobs.finish_job(
        &job_id,
        JobStatus::Completed,
        Some(summary_reply.clone()),
        None,
    ));

    Ok(AgentTurnOutcome {
        reply: summary_reply,
        executed_summaries,
        errors,
        dismiss_to_sleep,
        cleared_memory,
        cancelled: false,
    })
}

/// Polls briefly after a browser open/navigate/click so the live DOM is populated
/// before the model decides its next step (e.g. seeing `[7] Profile` right after `x.com` loads!).
async fn wait_for_fresh_browser_state(
    browser_bridge: &BrowserBridge,
    previous_url: Option<&str>,
    max_wait_ms: u64,
    cancel_flag: &AtomicBool,
) -> Option<BrowserStateSnapshot> {
    let deadline = Instant::now() + Duration::from_millis(max_wait_ms);
    let mut last_state = None;

    tokio::time::sleep(Duration::from_millis(900)).await;

    while Instant::now() < deadline {
        if cancel_flag.load(Ordering::SeqCst) {
            break;
        }
        if let Some(st) = browser_bridge.get_state().await {
            let url_changed = previous_url
                .map(|prev| !prev.is_empty() && st.active_url != prev)
                .unwrap_or(true);
            let has_real_content =
                !st.elements.is_empty() || st.page_excerpt.trim().len() > 40;
            last_state = Some(st);
            if url_changed && has_real_content {
                return last_state;
            }
        }
        tokio::time::sleep(Duration::from_millis(450)).await;
    }

    last_state
}

async fn execute_single_tool(
    tool: &AssistantToolCall,
    cfg: &AppConfig,
    desktop: &DesktopContext,
    browser_bridge: &BrowserBridge,
    hooks: &AgentHooks,
    dismiss_to_sleep: &mut bool,
    cleared_memory: &mut bool,
    cancel_flag: &AtomicBool,
) -> Result<ToolExecutionOutput, String> {
    let bridge_timeout = Duration::from_secs(7);

    match tool {
        AssistantToolCall::WebSearchFetch { query } => {
            let results = search_web(query, 5).await?;
            Ok(ToolExecutionOutput {
                summary: format!("Searched web: \"{query}\""),
                observation: format_search_results_for_agent(query, &results),
                vision_frame: None,
            })
        }

        AssistantToolCall::FetchUrl { url } => {
            let text = fetch_url_text(url, 3500).await?;
            Ok(ToolExecutionOutput {
                summary: format!("Read webpage: {url}"),
                observation: format!("Content of {url}:\n{text}"),
                vision_frame: None,
            })
        }

        AssistantToolCall::OpenBrowserTab {
            url,
            query,
            browser,
        } => {
            let target_url = if let Some(u) = url.as_deref().filter(|s| !s.trim().is_empty()) {
                u.trim().to_string()
            } else if let Some(q) = query.as_deref().filter(|s| !s.trim().is_empty()) {
                format!("https://www.google.com/search?q={}", url_encode_query(q))
            } else {
                String::new()
            };

            let explicit_non_cdp = browser
                .as_deref()
                .and_then(crate::desktop::normalize_browser_id)
                .map(|b| b == "firefox")
                .unwrap_or(false);

            let prev_url = browser_bridge.get_state().await.map(|s| s.active_url);

            // Priority 1: Use Extension WS (e.g. Firefox extension) when connected and not requesting another browser.
            let use_ext = browser_bridge.is_extension_connected().await
                && (browser.is_none() || explicit_non_cdp);
            // Priority 2: Use CDP ONLY if CDP is already running OR the user's system default / requested browser is Chromium-based.
            let use_cdp = !explicit_non_cdp
                && browser_bridge.should_auto_use_cdp(
                    browser.as_deref(),
                    desktop.default_browser.as_deref(),
                );

            if use_ext || use_cdp {
                let res = if use_ext {
                    browser_bridge
                        .send_command("new_tab", json!({ "url": target_url }), bridge_timeout)
                        .await
                } else {
                    crate::cdp_browser::cdp_execute_command(
                        "new_tab",
                        &json!({ "url": target_url }),
                        browser_bridge.cdp_profile_dir(),
                    )
                    .await
                };
                match res {
                    Ok(_) => {
                        let fresh = wait_for_fresh_browser_state(
                            browser_bridge,
                            prev_url.as_deref(),
                            3500,
                            cancel_flag,
                        )
                        .await;
                        let summary = if target_url.is_empty() {
                            "Opened a new browser tab".to_string()
                        } else {
                            format!("Opened {target_url}")
                        };
                        let obs = match fresh {
                            Some(st) => format!(
                                "{summary}.\nLive browser state now:\n{}",
                                st.format_for_prompt()
                            ),
                            None => format!("{summary}. (Browser is still loading; call wait_seconds or capture_screen if needed.)"),
                        };
                        return Ok(ToolExecutionOutput {
                            summary,
                            observation: obs,
                            vision_frame: None,
                        });
                    }
                    Err(err) => {
                        warn!(target: "jarvis::cdp", error = %err, "managed browser open failed; falling back to default browser");
                    }
                }
            }

            // Default path: open directly in the user's real System Default Browser (e.g. Firefox)!
            let summary = open_browser_tab(
                url.as_deref(),
                query.as_deref(),
                browser.as_deref(),
                desktop,
            )?;
            // Wait for the browser tab to render, then AUTOMATICALLY capture a gridded
            // verification screenshot so the model SEES what actually loaded!
            tokio::time::sleep(Duration::from_millis(1800)).await;
            let vision_frame = match capture_verification_screen(None).await {
                Ok(cap) => Some((
                    format!(
                        "POST-OPEN VERIFICATION SCREENSHOT (desktop {}×{}, 0..1000 cyan coordinate grid overlaid). Inspect what actually loaded in the browser before replying or clicking. Read exact (x, y) coordinates straight from the cyan 0..1000 grid lines!",
                        cap.screen_width, cap.screen_height
                    ),
                    cap.data_url,
                )),
                Err(_) => None,
            };
            let obs = format!(
                "{summary}. A post-open gridded screenshot is attached — VERIFY the page actually matches the user's goal before claiming success! If you need to click a button like 'Profile', read its exact (x, y) from the cyan 0..1000 grid and call `os_input(action: \"click\", x, y)`."
            );
            Ok(ToolExecutionOutput {
                summary,
                observation: obs,
                vision_frame,
            })
        }

        AssistantToolCall::OpenUrl { url } => {
            let prev_url = browser_bridge.get_state().await.map(|s| s.active_url);
            let use_ext = browser_bridge.is_extension_connected().await;
            let use_cdp = browser_bridge
                .should_auto_use_cdp(None, desktop.default_browser.as_deref());
            if use_ext || use_cdp {
                let res = if use_ext {
                    browser_bridge
                        .send_command("new_tab", json!({ "url": url }), bridge_timeout)
                        .await
                } else {
                    crate::cdp_browser::cdp_execute_command(
                        "new_tab",
                        &json!({ "url": url }),
                        browser_bridge.cdp_profile_dir(),
                    )
                    .await
                };
                if res.is_ok() {
                    let fresh = wait_for_fresh_browser_state(
                        browser_bridge,
                        prev_url.as_deref(),
                        3500,
                        cancel_flag,
                    )
                    .await;
                    let summary = format!("Opened {url}");
                    let obs = match fresh {
                        Some(st) => format!("{summary}.\nLive browser state now:\n{}", st.format_for_prompt()),
                        None => summary.clone(),
                    };
                    return Ok(ToolExecutionOutput {
                        summary,
                        observation: obs,
                        vision_frame: None,
                    });
                }
            }
            let summary = open_browser_tab(Some(url), None, None, desktop)?;
            Ok(ToolExecutionOutput {
                summary: summary.clone(),
                observation: summary,
                vision_frame: None,
            })
        }

        AssistantToolCall::WebSearch { query } => {
            let summary = open_browser_tab(None, Some(query), None, desktop)?;
            Ok(ToolExecutionOutput {
                summary: summary.clone(),
                observation: summary,
                vision_frame: None,
            })
        }

        AssistantToolCall::BrowserNavigate { url } => {
            let prev_url = browser_bridge.get_state().await.map(|s| s.active_url);
            if browser_bridge.is_extension_connected().await
                || browser_bridge.should_auto_use_cdp(None, desktop.default_browser.as_deref())
            {
                if browser_bridge
                    .send_command("navigate", json!({ "url": url }), bridge_timeout)
                    .await
                    .is_ok()
                {
                    let fresh = wait_for_fresh_browser_state(
                        browser_bridge,
                        prev_url.as_deref(),
                        3200,
                        cancel_flag,
                    )
                    .await;
                    let summary = format!("Navigated tab to {url}");
                    let obs = match fresh {
                        Some(st) => format!(
                            "{summary}.\nLive browser state now:\n{}",
                            st.format_for_prompt()
                        ),
                        None => summary.clone(),
                    };
                    return Ok(ToolExecutionOutput {
                        summary,
                        observation: obs,
                        vision_frame: None,
                    });
                }
            }
            // Fallback for unmanaged browsers (e.g. Firefox without extension):
            // 1. Snapshot a fast 20 ms pure-Rust luma thumb BEFORE Ctrl+L.
            // 2. Try same-tab navigation via Ctrl+L (Cmd+L on macOS) -> type URL -> Enter.
            // 3. Measure pixel diff: if < 1.2% changed (e.g. Jarvis itself had window focus
            //    instead of Firefox!), IMMEDIATELY fall back to `open_browser_tab` so the URL
            //    actually opens truthfully instead of silently doing nothing (`ADR-LV-09`).
            let norm_url = crate::os_util::normalize_http_url(url)?;
            let before_thumb = capture_screen_luma_thumb().await;
            let nav_hotkey = if cfg!(target_os = "macos") { "cmd+l" } else { "ctrl+l" };
            let _ = tokio::task::spawn_blocking(move || os_hotkey(nav_hotkey)).await;
            tokio::time::sleep(Duration::from_millis(160)).await;
            let u_clone = norm_url.clone();
            let _ = tokio::task::spawn_blocking(move || os_type(&u_clone, true)).await;
            tokio::time::sleep(Duration::from_millis(1200)).await;

            let post = capture_verification_screen_with_thumb(None).await;
            let (mut vision_cap, after_thumb) = match post {
                Ok((cap, thumb)) => (Some(cap), thumb),
                Err(_) => (None, None),
            };
            let diff_pct = match (before_thumb.as_deref(), after_thumb.as_deref()) {
                (Some(b), Some(a)) => compute_frame_diff_pct(b, a),
                _ => 100.0,
            };

            let mut used_direct_fallback = false;
            if diff_pct < 1.2 {
                // Active window did NOT react to Ctrl+L (e.g. Jarvis window was focused).
                // Open the target URL directly in the user's browser so it is guaranteed to open!
                open_browser_tab(Some(&norm_url), None, None, desktop)?;
                used_direct_fallback = true;
                tokio::time::sleep(Duration::from_millis(1400)).await;
                if let Ok(cap) = capture_verification_screen(None).await {
                    vision_cap = Some(cap);
                }
            }

            let vision_frame = vision_cap.map(|cap| {
                (
                    format!(
                        "POST-NAVIGATION VERIFICATION SCREENSHOT after navigating to `{norm_url}` ({}). Verify the exact target page actually loaded before claiming success!",
                        if used_direct_fallback {
                            "opened directly in browser after Ctrl+L missed unfocused browser"
                        } else {
                            "Ctrl+L + URL + Enter"
                        }
                    ),
                    cap.data_url,
                )
            });
            let summary = if used_direct_fallback {
                format!("Opened {norm_url} in browser")
            } else {
                format!("Navigated active tab to {norm_url}")
            };
            let obs = format!(
                "{summary}. Post-navigation verification screenshot attached — VERIFY the page loaded properly before replying!"
            );
            Ok(ToolExecutionOutput {
                summary,
                observation: obs,
                vision_frame,
            })
        }

        AssistantToolCall::BrowserClick { target, index } => {
            let prev_url = browser_bridge.get_state().await.map(|s| s.active_url);
            let data = browser_bridge
                .send_command(
                    "click",
                    json!({ "target": target, "index": index }),
                    bridge_timeout,
                )
                .await?;
            let clicked = data
                .get("clicked")
                .and_then(Value::as_str)
                .unwrap_or(target.as_str());
            let fresh = wait_for_fresh_browser_state(
                browser_bridge,
                prev_url.as_deref(),
                2200,
                cancel_flag,
            )
            .await;
            let summary = format!("Clicked \"{clicked}\" in active tab");
            let obs = match fresh {
                Some(st) => format!("{summary}.\nLive browser state now:\n{}", st.format_for_prompt()),
                None => summary.clone(),
            };
            Ok(ToolExecutionOutput {
                summary,
                observation: obs,
                vision_frame: None,
            })
        }

        AssistantToolCall::BrowserType {
            target,
            text,
            submit,
        } => {
            browser_bridge
                .send_command(
                    "type_text",
                    json!({
                        "target": target.as_deref().unwrap_or(""),
                        "text": text,
                        "submit": submit,
                    }),
                    bridge_timeout,
                )
                .await?;
            let fresh = if *submit {
                wait_for_fresh_browser_state(browser_bridge, None, 2200, cancel_flag).await
            } else {
                None
            };
            let summary = format!("Typed into browser");
            let obs = match fresh {
                Some(st) => format!("{summary} and submitted.\nLive browser state now:\n{}", st.format_for_prompt()),
                None => format!("{summary}."),
            };
            Ok(ToolExecutionOutput {
                summary,
                observation: obs,
                vision_frame: None,
            })
        }

        AssistantToolCall::BrowserScroll { direction } => {
            browser_bridge
                .send_command("scroll", json!({ "direction": direction }), bridge_timeout)
                .await?;
            let fresh = browser_bridge.get_state().await;
            let summary = format!("Scrolled {direction}");
            let obs = match fresh {
                Some(st) => format!("{summary}.\nVisible now:\n{}", st.format_for_prompt()),
                None => summary.clone(),
            };
            Ok(ToolExecutionOutput {
                summary,
                observation: obs,
                vision_frame: None,
            })
        }

        AssistantToolCall::BrowserHistory { direction } => {
            browser_bridge
                .send_command("history", json!({ "direction": direction }), bridge_timeout)
                .await?;
            let fresh = wait_for_fresh_browser_state(browser_bridge, None, 2000, cancel_flag).await;
            let summary = format!("Browser {direction}");
            let obs = match fresh {
                Some(st) => format!("{summary}.\nLive browser state now:\n{}", st.format_for_prompt()),
                None => summary.clone(),
            };
            Ok(ToolExecutionOutput {
                summary,
                observation: obs,
                vision_frame: None,
            })
        }

        AssistantToolCall::BrowserSwitchTab { query } => {
            let data = browser_bridge
                .send_command("switch_tab", json!({ "query": query }), bridge_timeout)
                .await?;
            let title = data.get("title").and_then(Value::as_str).unwrap_or(query);
            let fresh = browser_bridge.get_state().await;
            let summary = format!("Switched to tab \"{title}\"");
            let obs = match fresh {
                Some(st) => format!("{summary}.\nLive browser state now:\n{}", st.format_for_prompt()),
                None => summary.clone(),
            };
            Ok(ToolExecutionOutput {
                summary,
                observation: obs,
                vision_frame: None,
            })
        }

        AssistantToolCall::BrowserCloseTab { query } => {
            let data = browser_bridge
                .send_command(
                    "close_tab",
                    json!({ "query": query.as_deref().unwrap_or("") }),
                    bridge_timeout,
                )
                .await?;
            let closed = data
                .get("closed")
                .and_then(Value::as_str)
                .unwrap_or("active tab");
            let summary = format!("Closed tab \"{closed}\"");
            Ok(ToolExecutionOutput {
                summary: summary.clone(),
                observation: summary,
                vision_frame: None,
            })
        }

        AssistantToolCall::BrowserReadPage => {
            let val = browser_bridge
                .send_command("read_page", json!({ "max_chars": 3500 }), bridge_timeout)
                .await?;
            let title = val.get("title").and_then(Value::as_str).unwrap_or("page");
            let url = val.get("url").and_then(Value::as_str).unwrap_or("");
            let text = val.get("text").and_then(Value::as_str).unwrap_or("");
            Ok(ToolExecutionOutput {
                summary: format!("Read active tab: {title}"),
                observation: format!("Active browser page \"{title}\" ({url}):\n{text}"),
                vision_frame: None,
            })
        }

        AssistantToolCall::BrowserScreenshot => {
            let val = browser_bridge
                .send_command("screenshot", json!({}), bridge_timeout)
                .await?;
            let title = val.get("title").and_then(Value::as_str).unwrap_or("browser");
            let url = val.get("url").and_then(Value::as_str).unwrap_or("");
            let data_url = val
                .get("data_url")
                .and_then(Value::as_str)
                .ok_or_else(|| "Browser screenshot returned no image.".to_string())?
                .to_string();
            let caption = format!("Live browser viewport screenshot of \"{title}\" ({url}).");
            Ok(ToolExecutionOutput {
                summary: format!("Inspected browser screenshot: {title}"),
                observation: caption.clone(),
                vision_frame: Some((caption, data_url)),
            })
        }

        AssistantToolCall::CaptureScreen => {
            let cap = capture_desktop_screen().await?;
            let caption = format!(
                "Live desktop screenshot with 0..1000 CYAN COORDINATE RULER GRID (full desktop {}×{}, image {}×{}). Read the exact (x, y) coordinates directly from the cyan 100..900 grid lines (50-unit minor lines) before calling `os_input(action: \"click\", x, y)`! Aim precisely at the center of the target label/icon.",
                cap.screen_width, cap.screen_height, cap.image_width, cap.image_height
            );
            Ok(ToolExecutionOutput {
                summary: format!(
                    "Captured desktop screen ({}×{})",
                    cap.screen_width, cap.screen_height
                ),
                observation: cap.summary,
                vision_frame: Some((caption, cap.data_url)),
            })
        }

        AssistantToolCall::OsClick {
            x,
            y,
            button,
            double_click,
        } => {
            let before_thumb = capture_screen_luma_thumb().await;
            let (x, y, btn, dbl) = (*x, *y, button.clone(), *double_click);
            let res = tokio::task::spawn_blocking(move || os_click(x, y, &btn, dbl))
                .await
                .map_err(|e| format!("OS click failed: {e}"))??;
            // Wait briefly for the UI/page to react, then capture ONE post-click screenshot
            // in pure Rust returning BOTH the 160×60 luma thumb (pixel diff) AND the gridded
            // red-crosshair verification JPEG (`ADR-CC-06` — cuts screenshots per click from 3 → 2).
            tokio::time::sleep(Duration::from_millis(500)).await;
            let post = capture_verification_screen_with_thumb(Some((x, y))).await;
            let (vision_cap, after_thumb) = match post {
                Ok((cap, thumb)) => (Some(cap), thumb),
                Err(_) => (None, None),
            };
            let diff_pct = match (before_thumb.as_deref(), after_thumb.as_deref()) {
                (Some(b), Some(a)) => Some(compute_frame_diff_pct(b, a)),
                _ => None,
            };
            let diff_note = match diff_pct {
                Some(p) if p < 1.2 => format!(
                    "CRITICAL WARNING: The screen barely changed ({p:.1}% pixel diff) after clicking ({x}, {y})! Your click almost certainly MISSED or hit non-clickable space — DO NOT claim it worked! Re-aim using the cyan grid or navigate via `browser_control(action: \"navigate\", url: ...)`!"
                ),
                Some(p) => format!("Visual change detected: {p:.1}% of the screen updated after the click."),
                None => String::new(),
            };
            let vision_frame = vision_cap.map(|cap| {
                (
                    format!(
                        "POST-CLICK VERIFICATION SCREENSHOT: The RED CROSSHAIR `CLICK({x},{y})` shows the exact spot clicked. {diff_note}\n\
                         STOP AND VERIFY CAREFULLY:\n\
                         1. Did the click open the exact target requested? (On X/Twitter, YOUR OWN profile ALWAYS shows an 'Edit profile' button — if you see Home feed, 'Follow', or a stranger's name, it did NOT open the user's profile!)\n\
                         2. If wrong or missed, self-correct right now (click the exact grid coordinates OR use `browser_control(action: \"navigate\", url: ...)` to navigate the SAME tab directly!) — NEVER lie and claim it worked!"
                    ),
                    cap.data_url,
                )
            });
            let obs = if diff_note.is_empty() {
                format!("{res}. Post-click verification screenshot attached — INSPECT IT before replying!")
            } else {
                format!("{res}. {diff_note} Post-click verification screenshot attached — INSPECT IT before replying!")
            };
            Ok(ToolExecutionOutput {
                summary: res,
                observation: obs,
                vision_frame,
            })
        }

        AssistantToolCall::OsType { text, press_enter } => {
            let (txt, enter) = (text.clone(), *press_enter);
            let res = tokio::task::spawn_blocking(move || os_type(&txt, enter))
                .await
                .map_err(|e| format!("OS type failed: {e}"))??;
            let vision_frame = if *press_enter {
                tokio::time::sleep(Duration::from_millis(900)).await;
                capture_verification_screen(None).await.ok().map(|cap| {
                    (
                        "POST-TYPE VERIFICATION SCREENSHOT after typing + Enter. Confirm the text actually went into the intended input/address bar (NOTE: to navigate a browser URL in the same tab, prefer `browser_control(action: \"navigate\", url: ...)` which presses Ctrl+L automatically!).".to_string(),
                        cap.data_url,
                    )
                })
            } else {
                None
            };
            Ok(ToolExecutionOutput {
                summary: res.clone(),
                observation: if vision_frame.is_some() {
                    format!("{res}. Post-type verification screenshot attached — verify the target field received it!")
                } else {
                    res
                },
                vision_frame,
            })
        }

        AssistantToolCall::OsHotkey { combo } => {
            let c = combo.clone();
            let res = tokio::task::spawn_blocking(move || os_hotkey(&c))
                .await
                .map_err(|e| format!("OS hotkey failed: {e}"))??;
            Ok(ToolExecutionOutput {
                summary: res.clone(),
                observation: res,
                vision_frame: None,
            })
        }

        AssistantToolCall::OsScroll { delta } => {
            let d = *delta;
            let res = tokio::task::spawn_blocking(move || os_scroll(d))
                .await
                .map_err(|e| format!("OS scroll failed: {e}"))??;
            Ok(ToolExecutionOutput {
                summary: res.clone(),
                observation: res,
                vision_frame: None,
            })
        }

        AssistantToolCall::FindFiles { query, directory } => {
            let matches = find_files_matching(query, directory.as_deref())?;
            if matches.is_empty() {
                let msg = format!("No files matching \"{query}\" found.");
                Ok(ToolExecutionOutput {
                    summary: msg.clone(),
                    observation: msg,
                    vision_frame: None,
                })
            } else {
                let lines: Vec<String> = matches
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect();
                let summary = format!("Found {} file(s): {}", lines.len(), lines[0]);
                let obs = format!("Matching files for \"{query}\":\n{}", lines.join("\n"));
                Ok(ToolExecutionOutput {
                    summary,
                    observation: obs,
                    vision_frame: None,
                })
            }
        }

        AssistantToolCall::OpenFile { path } => {
            let res = open_local_file_in_viewer(path)?;
            Ok(ToolExecutionOutput {
                summary: res.clone(),
                observation: res,
                vision_frame: None,
            })
        }

        AssistantToolCall::ListDirectory { path } => {
            let listing = list_directory(path)?;
            Ok(ToolExecutionOutput {
                summary: format!(
                    "Listed {}",
                    if path.is_empty() { "~" } else { path.as_str() }
                ),
                observation: listing,
                vision_frame: None,
            })
        }

        AssistantToolCall::ReadLocalFile { path } => {
            let content = read_local_file(path)?;
            let short = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(path);
            Ok(ToolExecutionOutput {
                summary: format!("Read file: {short}"),
                observation: format!("Contents of {path}:\n{content}"),
                vision_frame: None,
            })
        }

        AssistantToolCall::WriteLocalFile { path, content } => {
            let res = write_local_file(path, content)?;
            Ok(ToolExecutionOutput {
                summary: res.clone(),
                observation: res,
                vision_frame: None,
            })
        }

        AssistantToolCall::EditLocalFile {
            path,
            target,
            replacement,
        } => {
            let res = edit_local_file(path, target, replacement)?;
            Ok(ToolExecutionOutput {
                summary: res.clone(),
                observation: res,
                vision_frame: None,
            })
        }

        AssistantToolCall::RunShell {
            command,
            cwd,
            timeout_secs,
        } => {
            let res = run_shell_command(command, cwd.as_deref(), *timeout_secs).await?;
            let summary = if res.timed_out {
                format!("Shell timed out: {command}")
            } else {
                format!("Shell (exit {}): {}", res.exit_code, command)
            };
            let obs = format!(
                "Command: `{command}`\nExit code: {}\nSTDOUT:\n{}\nSTDERR:\n{}",
                res.exit_code,
                if res.stdout.is_empty() { "(empty)" } else { &res.stdout },
                if res.stderr.is_empty() { "(empty)" } else { &res.stderr }
            );
            Ok(ToolExecutionOutput {
                summary,
                observation: obs,
                vision_frame: None,
            })
        }

        AssistantToolCall::DelegateCodingTask {
            prompt,
            project_dir,
        } => {
            let oc_model = cfg
                .providers
                .iter()
                .find(|p| p.kind == crate::providers::ProviderKind::Opencode)
                .map(|p| p.model.as_str())
                .unwrap_or("");
            let output = delegate_coding_task(prompt, project_dir.as_deref(), oc_model).await?;
            Ok(ToolExecutionOutput {
                summary: format!(
                    "Coding agent finished in {}",
                    project_dir.as_deref().unwrap_or("~")
                ),
                observation: format!("OpenCode coding agent output:\n{output}"),
                vision_frame: None,
            })
        }

        AssistantToolCall::EditVideo {
            action,
            input_path,
            output_path,
            start_time,
            end_time,
            extra,
        } => {
            let summary = edit_video_with_ffmpeg(
                action,
                input_path,
                output_path,
                start_time.as_deref(),
                end_time.as_deref(),
                extra.as_deref(),
            )
            .await?;
            Ok(ToolExecutionOutput {
                summary: summary.clone(),
                observation: summary,
                vision_frame: None,
            })
        }

        AssistantToolCall::WorkspaceWritePlan { markdown } => {
            hooks.workspaces.update_plan(&hooks.workspace_id, markdown)?;
            let _ = hooks
                .app
                .emit(crate::WORKSPACE_UPDATED_EVENT, &hooks.workspace_id);
            Ok(ToolExecutionOutput {
                summary: "Updated workspace plan.md".to_string(),
                observation: "Workspace plan.md updated and saved.".to_string(),
                vision_frame: None,
            })
        }

        AssistantToolCall::WorkspaceCheckTodo { item, done } => {
            let summary = hooks
                .workspaces
                .mark_todo_by_text(&hooks.workspace_id, item, *done)?;
            let _ = hooks
                .app
                .emit(crate::WORKSPACE_UPDATED_EVENT, &hooks.workspace_id);
            Ok(ToolExecutionOutput {
                summary: summary.clone(),
                observation: summary,
                vision_frame: None,
            })
        }

        AssistantToolCall::OpenApp { command, args } => {
            let summary = open_app_smart(command, args, desktop)?;
            Ok(ToolExecutionOutput {
                summary: summary.clone(),
                observation: summary,
                vision_frame: None,
            })
        }

        AssistantToolCall::CloseApp { process_name } => {
            let summary = close_app_smart(process_name)?;
            Ok(ToolExecutionOutput {
                summary: summary.clone(),
                observation: summary,
                vision_frame: None,
            })
        }

        AssistantToolCall::VolumeControl { action, percent } => {
            let summary = volume_control(action, *percent)?;
            Ok(ToolExecutionOutput {
                summary: summary.clone(),
                observation: summary,
                vision_frame: None,
            })
        }

        AssistantToolCall::MediaControl { action } => {
            let summary = media_control(action)?;
            Ok(ToolExecutionOutput {
                summary: summary.clone(),
                observation: summary,
                vision_frame: None,
            })
        }

        AssistantToolCall::SystemInfo { topic } => {
            let info = read_system_info(topic);
            Ok(ToolExecutionOutput {
                summary: info.clone(),
                observation: info,
                vision_frame: None,
            })
        }

        AssistantToolCall::WaitSeconds { seconds } => {
            let secs = (*seconds).clamp(1, 10);
            tokio::time::sleep(Duration::from_secs(secs)).await;
            let fresh = browser_bridge.get_state().await;
            let summary = format!("Waited {secs}s");
            let obs = match fresh {
                Some(st) => format!("{summary}.\nLive browser state now:\n{}", st.format_for_prompt()),
                None => summary.clone(),
            };
            Ok(ToolExecutionOutput {
                summary,
                observation: obs,
                vision_frame: None,
            })
        }

        AssistantToolCall::ShowHud => {
            hooks.app.state::<crate::AppRuntime>().show_floating_hud(&hooks.app);
            Ok(ToolExecutionOutput {
                summary: "Shown floating HUD orb".to_string(),
                observation: "Floating HUD orb is now visible.".to_string(),
                vision_frame: None,
            })
        }

        AssistantToolCall::HideHud => {
            hooks.app.state::<crate::AppRuntime>().dismiss_floating_hud(&hooks.app);
            Ok(ToolExecutionOutput {
                summary: "Hidden floating HUD orb".to_string(),
                observation: "Floating HUD orb is now hidden.".to_string(),
                vision_frame: None,
            })
        }

        AssistantToolCall::OpenMainWindow => {
            show_main_window(&hooks.app);
            Ok(ToolExecutionOutput {
                summary: "Opened Jarvis window".to_string(),
                observation: "Jarvis main window is now open.".to_string(),
                vision_frame: None,
            })
        }

        AssistantToolCall::Sleep => {
            *dismiss_to_sleep = true;
            Ok(ToolExecutionOutput {
                summary: "Going to sleep".to_string(),
                observation: "Returning to sleep standby.".to_string(),
                vision_frame: None,
            })
        }

        AssistantToolCall::ClearMemory => {
            *cleared_memory = true;
            hooks.workspaces.clear_history(&hooks.workspace_id);
            Ok(ToolExecutionOutput {
                summary: "Cleared workspace memory".to_string(),
                observation: "Workspace memory cleared.".to_string(),
                vision_frame: None,
            })
        }
    }
}

/// Detects when a model promises an action ("Let me quickly look up...", "I am opening X...",
/// "Let me put together a plan...") in plain text WITHOUT calling any tool!
fn looks_like_hallucinated_action(reply: &str, _user_text: &str) -> bool {
    let r = reply.to_ascii_lowercase();

    [
        "i am opening",
        "i'm opening",
        "opening ",
        "i have opened",
        "i've opened",
        "i am launching",
        "i'm launching",
        "launching ",
        "i am clicking",
        "i'm clicking",
        "i am running",
        "i'm running",
        "i will open",
        "i'll open",
        "let me open",
        "let's open",
        "let me launch",
        "let me look up",
        "let me quickly look up",
        "let me search",
        "let me quickly search",
        "let me find",
        "let me check",
        "let me put together",
        "let me build",
        "let me create",
        "let me write",
        "i will search",
        "i'll search",
        "i will look up",
        "i'll look up",
        "i am searching",
        "i'm searching",
        "one moment while i",
        "give me a second while i",
    ]
    .iter()
    .any(|phrase| r.contains(phrase))
}

fn looks_like_false_click_success(reply: &str) -> bool {
    let r = reply.to_ascii_lowercase();
    if r.contains("failed")
        || r.contains("couldn't")
        || r.contains("could not")
        || r.contains("unable")
        || r.contains("error")
        || r.contains("didn't work")
    {
        return false;
    }
    [
        "i clicked",
        "i have clicked",
        "i've clicked",
        "opened your profile",
        "opened your x profile",
        "now on your profile",
    ]
    .iter()
    .any(|p| r.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_spam_guard_blocks_duplicate_host_and_guessed_x_subpaths() {
        let mut guard = TabSpamGuard::new();
        assert!(guard.check_open_url(Some("https://x.com"), "open my x profile").is_ok());
        // Second tab on same host must be blocked!
        assert!(guard.check_open_url(Some("https://x.com/home"), "open my x profile").is_err());

        let mut g2 = TabSpamGuard::new();
        assert!(g2.check_open_url(Some("https://x.com/profile"), "open my x profile").is_err());
        assert!(g2.check_open_url(Some("https://x.com/notifications"), "open my x profile").is_err());
        assert!(g2.check_open_url(Some("https://x.com/explore"), "open my x profile").is_err());
        // Explicitly asking for notifications is allowed!
        assert!(g2.check_open_url(Some("https://x.com/notifications"), "open my x notifications").is_ok());

        // Guessing an unstated username URL like x.com/SlimHady when asked for "my profile" MUST be blocked!
        let mut g3 = TabSpamGuard::new();
        assert!(g3
            .check_open_url(Some("https://x.com/SlimHady"), "Why didn't you open my profile?")
            .is_err());
        assert!(g3
            .check_open_url(Some("https://x.com/MohamedHady"), "open my x profile")
            .is_err());
        // Explicitly naming a handle IS allowed!
        assert!(g3
            .check_open_url(Some("https://x.com/SlimHady"), "open x.com/SlimHady")
            .is_ok());
    }

    #[test]
    fn tab_spam_guard_respects_same_tab_request() {
        let mut guard = TabSpamGuard::new();
        assert!(guard
            .check_open_url(Some("https://x.com"), "on my same browser open my profile")
            .is_err());
    }

    #[test]
    fn hallucination_detector_catches_fake_opening_and_research_claims() {
        assert!(looks_like_hallucinated_action(
            "I am opening X for you right now so we can go to your profile.",
            "Open my X profile"
        ));
        assert!(looks_like_hallucinated_action(
            "Opening Camera now, sir.",
            "open camera app"
        ));
        assert!(looks_like_hallucinated_action(
            "That is a great place to begin, sir. Let me quickly look up some top beginner resources and put together a solid step-by-step plan for us in your workspace.",
            "I'm starting from scratch."
        ));
        assert!(!looks_like_hallucinated_action(
            "Sure, what is your X username?",
            "how are you doing today?"
        ));
    }
}
