//! Real-Time Bidirectional Gemini Live Voice & Screen Vision Engine (`ADR-LV-01`–`ADR-LV-05`).
//!
//! Connects directly over `v1beta` `BidiGenerateContent` WebSocket to `models/gemini-live-1`
//! (available on both Free and Paid Gemini tiers):
//! - Streams 16 kHz mono s16le PCM mic audio directly from Rust (zero Whisper STT latency/RAM).
//! - Streams 24 kHz mono s16le PCM speech output directly into [`StreamingPcmOutput`] (~350 ms).
//! - Supports strictly opt-in 1 FPS desktop vision (`live_screen_vision`) AND on-demand
//!   `capture_screen` JPEG frame injection (`realtimeInput.video`).
//! - Executes every desktop/browser/file/coding/video tool asynchronously (`NON_BLOCKING`)
//!   through the shared verified `agent::execute_live_tool_call` + `JobManager` pipeline.
//! - Zero audio/video leaves the PC while `Sleeping`; zero API keys in logs or config (`FR-23`).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

use crate::agent::{execute_live_tool_call, AgentHooks, TabSpamGuard};
use crate::audio::capture::MicCaptureStream;
use crate::audio::desktop_audio::DesktopAudioGate;
use crate::audio::streaming_out::{f32_to_pcm16_le, StreamingPcmOutput};
use crate::audio::tts::PlaybackHandle;
use crate::computer_control::{capture_live_screen_jpeg_with_thumb, compute_frame_diff_pct};
use crate::config::AppConfig;
use crate::desktop::DesktopContext;
use crate::providers::keyring::get_provider_secret;
use crate::providers::{
    openai_tool_definitions, parse_tool_call_from_name_and_args, ProviderKind,
};
use crate::shortcuts::{
    match_transcript_to_shortcut, BUILTIN_APPEAR_ID, BUILTIN_HIDE_ID, BUILTIN_SLEEP_ID,
    BUILTIN_TURN_OFF_ID,
};
use crate::state::{AssistantState, FsmEvent};
use crate::workspaces::WorkspaceDetail;
use crate::{
    AppRuntime, AssistantActivityEvent, SttTranscriptEvent, ASSISTANT_ACTIVITY_EVENT,
    STT_TRANSCRIPT_EVENT, WORKSPACE_UPDATED_EVENT,
};

pub const LIVE_STATUS_EVENT: &str = "live:status";
pub const GEMINI_LIVE_MODEL: &str = "models/gemini-live-1";

const BIDI_WS_BASE: &str =
    "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

/// Live status payload surfaced on Home HUD and Settings.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveVoiceStatus {
    pub connected: bool,
    pub model: String,
    pub voice: String,
    pub screen_vision: bool,
    pub detail: String,
}

enum OutboundCmd {
    AudioPcm16(Vec<u8>),
    VideoJpeg(Vec<u8>),
    #[allow(dead_code)]
    Text(String),
    ToolResponse {
        id: String,
        name: String,
        result: Result<String, String>,
    },
    SleepAfterTurn,
    Shutdown,
}

/// Parsed subset of a `BidiGenerateContentServerMessage` frame.
#[derive(Clone, Debug, Default)]
pub struct ParsedLiveMessage {
    pub setup_complete: bool,
    pub audio_chunks: Vec<Vec<u8>>,
    pub input_transcript: Option<String>,
    pub output_transcript: Option<String>,
    pub interrupted: bool,
    pub turn_complete: bool,
    pub interaction_status: Option<String>,
    pub function_calls: Vec<LiveFunctionCall>,
    pub go_away_time_left: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LiveFunctionCall {
    pub id: String,
    pub name: String,
    pub args: Value,
}

struct ActiveLiveSession {
    session_id: u64,
    cmd_tx: mpsc::Sender<OutboundCmd>,
    stop_flag: Arc<AtomicBool>,
    screen_vision_flag: Arc<AtomicBool>,
    audio_out: Arc<StreamingPcmOutput>,
    standalone_mic_stop: Option<Arc<AtomicBool>>,
    status: LiveVoiceStatus,
}

/// Process-wide manager for the optional real-time Gemini Live Voice & Vision session.
pub struct LiveVoiceManager {
    session: Mutex<Option<ActiveLiveSession>>,
    connected: Arc<AtomicBool>,
    next_session_id: AtomicU64,
    desktop_audio: Arc<DesktopAudioGate>,
    tts_playback: Option<PlaybackHandle>,
}

impl Default for LiveVoiceManager {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveVoiceManager {
    pub fn new() -> Self {
        Self::with_gates(Arc::new(DesktopAudioGate::new(false)), None)
    }

    pub fn with_desktop_audio(desktop_audio: Arc<DesktopAudioGate>) -> Self {
        Self::with_gates(desktop_audio, None)
    }

    pub fn with_gates(
        desktop_audio: Arc<DesktopAudioGate>,
        tts_playback: Option<PlaybackHandle>,
    ) -> Self {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        Self {
            session: Mutex::new(None),
            connected: Arc::new(AtomicBool::new(false)),
            next_session_id: AtomicU64::new(1),
            desktop_audio,
            tts_playback,
        }
    }

    fn is_other_tts_playing(&self) -> bool {
        self.tts_playback
            .as_ref()
            .map(|p| p.is_playing_or_echo_tail())
            .unwrap_or(false)
    }

    /// Clears the stored session entry if it still matches `session_id` (prevents stale zombie sessions).
    pub fn clear_session_if_matching(&self, session_id: u64) {
        if let Ok(mut guard) = self.session.lock() {
            if guard.as_ref().map(|s| s.session_id) == Some(session_id) {
                if let Some(sess) = guard.take() {
                    sess.stop_flag.store(true, Ordering::SeqCst);
                    if let Some(mic_stop) = sess.standalone_mic_stop {
                        mic_stop.store(true, Ordering::SeqCst);
                    }
                    sess.audio_out.interrupt();
                }
                self.connected.store(false, Ordering::SeqCst);
            }
        }
    }

    /// Returns `true` when `config` should use real-time Gemini Live Voice on wake.
    pub fn should_use_live_mode(cfg: &AppConfig) -> bool {
        if !cfg.live_voice_enabled {
            return false;
        }
        let active = cfg.active_provider_profile();
        active.kind == ProviderKind::Gemini
            && crate::providers::keyring::has_provider_secret(&active.id)
    }

    /// Returns `true` while a live WebSocket session is open or connecting.
    pub fn is_active(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
            || self
                .session
                .lock()
                .map(|g| g.is_some())
                .unwrap_or(false)
    }

    pub fn status_snapshot(&self, cfg: &AppConfig) -> LiveVoiceStatus {
        if let Ok(guard) = self.session.lock() {
            if let Some(ref s) = *guard {
                return LiveVoiceStatus {
                    connected: self.connected.load(Ordering::SeqCst),
                    model: s.status.model.clone(),
                    voice: s.status.voice.clone(),
                    screen_vision: s.screen_vision_flag.load(Ordering::SeqCst),
                    detail: s.status.detail.clone(),
                };
            }
        }
        let ready = Self::should_use_live_mode(cfg);
        LiveVoiceStatus {
            connected: false,
            model: "gemini-live-1".to_string(),
            voice: cfg.live_voice_name.clone(),
            screen_vision: cfg.live_screen_vision,
            detail: if ready {
                "Ready (connects on wake)".to_string()
            } else {
                "Inactive (select Google Gemini + API key to enable)".to_string()
            },
        }
    }

    /// Forwards a 100 ms 16 kHz mono `f32` mic slice from `AudioService` into the active Live session.
    /// Returns `true` if the Live session consumed the chunk (so local Whisper/Groq STT is skipped).
    pub fn push_mic_chunk(&self, samples: &[f32]) -> bool {
        let Ok(guard) = self.session.lock() else {
            return false;
        };
        let Some(ref sess) = *guard else {
            return false;
        };
        // Pause outbound mic forwarding during Jarvis's OWN speaker playback (+ 750 ms echo decay,
        // ALWAYS enforced even when `listen_to_desktop_audio == true`!) OR while another desktop
        // app/recording is playing audio and `listen_to_desktop_audio == false` (`ADR-LV-10`).
        if sess.audio_out.is_playing_or_echo_tail()
            || self.is_other_tts_playing()
            || self.desktop_audio.should_suppress_mic()
        {
            return true;
        }
        if self.connected.load(Ordering::SeqCst) {
            let pcm = f32_to_pcm16_le(samples);
            let _ = sess.cmd_tx.try_send(OutboundCmd::AudioPcm16(pcm));
        }
        true
    }

    /// Toggles live 1 FPS desktop screen streaming immediately without reconnecting.
    pub fn set_screen_vision(&self, app: &AppHandle, enabled: bool) {
        let mut status_to_emit = None;
        if let Ok(guard) = self.session.lock() {
            if let Some(ref sess) = *guard {
                sess.screen_vision_flag.store(enabled, Ordering::SeqCst);
                status_to_emit = Some(LiveVoiceStatus {
                    connected: self.connected.load(Ordering::SeqCst),
                    model: sess.status.model.clone(),
                    voice: sess.status.voice.clone(),
                    screen_vision: enabled,
                    detail: if enabled {
                        "Live voice + Smart Screen Eyes active".to_string()
                    } else {
                        "Live voice active".to_string()
                    },
                });
            }
        }
        if let Some(st) = status_to_emit {
            let _ = app.emit(LIVE_STATUS_EVENT, &st);
        }
    }

    /// Immediately flushes active 24 kHz audio playback (barge-in / Stop).
    pub fn interrupt_playback(&self) {
        if let Ok(guard) = self.session.lock() {
            if let Some(ref sess) = *guard {
                sess.audio_out.interrupt();
            }
        }
    }

    /// Starts a real-time `gemini-live-1` WebSocket session for the awake assistant.
    pub fn start_session(
        &self,
        app: AppHandle,
        cfg: AppConfig,
        workspace: WorkspaceDetail,
        desktop: DesktopContext,
        audio_mic_already_running: bool,
    ) -> Result<(), String> {
        self.stop_session(&app);

        let profile = cfg.active_provider_profile();
        if profile.kind != ProviderKind::Gemini {
            return Err("Live Voice Mode requires Google Gemini as the active provider.".to_string());
        }
        let api_key = get_provider_secret(&profile.id)?.ok_or_else(|| {
            "Google Gemini API key is not saved yet. Add it in Settings → Models.".to_string()
        })?;

        let audio_out = Arc::new(StreamingPcmOutput::start()?);
        let (cmd_tx, cmd_rx) = mpsc::channel::<OutboundCmd>(64);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let screen_vision_flag = Arc::new(AtomicBool::new(cfg.live_screen_vision));
        let connected_flag = Arc::clone(&self.connected);

        // If user clicked Talk while wake-word mic was OFF, open a temporary standalone
        // 16 kHz mic stream owned solely by this Live session (closed on stop_session).
        let standalone_mic_stop = if !audio_mic_already_running {
            let mic_stop = Arc::new(AtomicBool::new(false));
            let input_dev = if cfg.input_device.trim().is_empty() {
                None
            } else {
                Some(cfg.input_device.as_str())
            };
            let (mut capture, mic_rx) = MicCaptureStream::start(Arc::clone(&mic_stop), input_dev)?;
            let tx_clone = cmd_tx.clone();
            let stop_clone = Arc::clone(&mic_stop);
            let conn_clone = Arc::clone(&connected_flag);
            let out_clone = Arc::clone(&audio_out);
            let desktop_audio_clone = Arc::clone(&self.desktop_audio);
            let tts_clone = self.tts_playback.clone();

            let _ = std::thread::Builder::new()
                .name("jarvis-live-ptt-mic".to_string())
                .spawn(move || {
                    while !stop_clone.load(Ordering::SeqCst) {
                        match mic_rx.recv_timeout(Duration::from_millis(120)) {
                            Ok(chunk) => {
                                let other_tts = tts_clone
                                    .as_ref()
                                    .map(|p| p.is_playing_or_echo_tail())
                                    .unwrap_or(false);
                                if conn_clone.load(Ordering::SeqCst)
                                    && !out_clone.is_playing_or_echo_tail()
                                    && !other_tts
                                    && !desktop_audio_clone.should_suppress_mic()
                                {
                                    let pcm = f32_to_pcm16_le(&chunk);
                                    let _ = tx_clone.try_send(OutboundCmd::AudioPcm16(pcm));
                                }
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    capture.stop();
                });
            Some(mic_stop)
        } else {
            None
        };

        let session_id = self.next_session_id.fetch_add(1, Ordering::SeqCst);
        let status = LiveVoiceStatus {
            connected: false,
            model: "gemini-live-1".to_string(),
            voice: cfg.live_voice_name.clone(),
            screen_vision: cfg.live_screen_vision,
            detail: "Connecting to Gemini Live...".to_string(),
        };

        {
            let mut guard = self
                .session
                .lock()
                .map_err(|_| "LiveVoiceManager lock poisoned".to_string())?;
            *guard = Some(ActiveLiveSession {
                session_id,
                cmd_tx: cmd_tx.clone(),
                stop_flag: Arc::clone(&stop_flag),
                screen_vision_flag: Arc::clone(&screen_vision_flag),
                audio_out: Arc::clone(&audio_out),
                standalone_mic_stop,
                status: status.clone(),
            });
        }

        let _ = app.emit(LIVE_STATUS_EVENT, &status);

        // Spawn opt-in low-power adaptive Screen Eyes feeder task (`ADR-LV-08`):
        // - 0 CPU & 0 tokens when `screen_vision_flag == false` (default on launch).
        // - When enabled, captures at most every 3.0s using pure-Rust fast JPEG encoding
        //   and skips identical frames (< 1.5% pixel change) so static screens cost 0 video tokens.
        let screen_tx = cmd_tx.clone();
        let screen_stop = Arc::clone(&stop_flag);
        let screen_flag = Arc::clone(&screen_vision_flag);
        let screen_conn = Arc::clone(&connected_flag);
        tauri::async_runtime::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(3000));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last_thumb: Option<Vec<u8>> = None;
            while !screen_stop.load(Ordering::SeqCst) {
                tick.tick().await;
                if screen_stop.load(Ordering::SeqCst) {
                    break;
                }
                if !screen_conn.load(Ordering::SeqCst) || !screen_flag.load(Ordering::SeqCst) {
                    last_thumb = None;
                    continue;
                }
                match capture_live_screen_jpeg_with_thumb().await {
                    Ok((bytes, thumb, _w, _h)) if !bytes.is_empty() => {
                        let changed = match (&last_thumb, &thumb) {
                            (Some(prev), Some(curr)) => compute_frame_diff_pct(prev, curr) >= 1.5,
                            _ => true,
                        };
                        if changed {
                            last_thumb = thumb;
                            let _ = screen_tx.try_send(OutboundCmd::VideoJpeg(bytes));
                        }
                    }
                    Ok(_) => {}
                    Err(err) => {
                        debug!(target: "jarvis::live", error = %err, "live smart screen capture skipped");
                    }
                }
            }
        });

        // Spawn main bidirectional WebSocket session loop.
        let ws_cmd_tx = cmd_tx;
        let ws_desktop_audio = Arc::clone(&self.desktop_audio);
        let ws_tts_playback = self.tts_playback.clone();
        tauri::async_runtime::spawn(async move {
            let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
            run_live_ws_session(
                app,
                session_id,
                api_key,
                cfg,
                workspace,
                desktop,
                cmd_rx,
                ws_cmd_tx,
                stop_flag,
                screen_vision_flag,
                connected_flag,
                audio_out,
                ws_desktop_audio,
                ws_tts_playback,
            )
            .await;
        });

        Ok(())
    }

    /// Cleanly terminates the live WebSocket, screen loop, standalone mic, and 24 kHz audio sink.
    pub fn stop_session(&self, app: &AppHandle) {
        self.connected.store(false, Ordering::SeqCst);
        let prev = self.session.lock().ok().and_then(|mut g| g.take());
        if let Some(sess) = prev {
            sess.stop_flag.store(true, Ordering::SeqCst);
            if let Some(mic_stop) = sess.standalone_mic_stop {
                mic_stop.store(true, Ordering::SeqCst);
            }
            sess.audio_out.interrupt();
            let _ = sess.cmd_tx.try_send(OutboundCmd::Shutdown);
            info!(target: "jarvis::live", "stopped Gemini Live session cleanly");
            let _ = app.emit(
                LIVE_STATUS_EVENT,
                LiveVoiceStatus {
                    connected: false,
                    model: sess.status.model,
                    voice: sess.status.voice,
                    screen_vision: false,
                    detail: "Standby".to_string(),
                },
            );
            crate::os_util::trim_process_heap();
        }
    }
}

/// Builds the exact `v1beta` `BidiGenerateContentSetup` payload for `models/gemini-live-1`.
pub fn build_live_setup_payload(
    cfg: &AppConfig,
    workspace: &WorkspaceDetail,
    desktop: &DesktopContext,
) -> Value {
    let system_text = build_live_system_instruction(cfg, workspace, desktop);
    let voice_name = if cfg.live_voice_name.trim().is_empty() {
        "Fola"
    } else {
        cfg.live_voice_name.trim()
    };
    let thinking_level = match cfg.thinking_level.trim().to_ascii_lowercase().as_str() {
        "minimal" => "MINIMAL",
        "medium" => "MEDIUM",
        "high" => "HIGH",
        _ => "LOW",
    };

    let func_decls = build_live_function_declarations();

    json!({
        "setup": {
            "model": GEMINI_LIVE_MODEL,
            "generationConfig": {
                "responseModalities": ["AUDIO"],
                "speechConfig": {
                    "voiceConfig": {
                        "prebuiltVoiceConfig": {
                            "voiceName": voice_name
                        }
                    }
                },
                "thinkingConfig": {
                    "thinkingLevel": thinking_level
                }
            },
            "inputAudioTranscription": {},
            "outputAudioTranscription": {},
            "systemInstruction": {
                "parts": [{ "text": system_text }]
            },
            "tools": [
                { "googleSearch": {} },
                { "functionDeclarations": func_decls }
            ]
        }
    })
}

/// Converts Jarvis's compact OpenAI tool definitions into Gemini Live `functionDeclarations`
/// with `"behavior": "NON_BLOCKING"` (required for `thinkingLevel: "LOW"` on `gemini-live-1`).
pub fn build_live_function_declarations() -> Vec<Value> {
    let mut decls = Vec::new();
    for item in openai_tool_definitions() {
        let Some(func) = item.get("function") else {
            continue;
        };
        let Some(name) = func.get("name").and_then(Value::as_str) else {
            continue;
        };
        let description = func
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("");
        let mut decl = json!({
            "name": name,
            "description": description,
            "behavior": "NON_BLOCKING"
        });
        if let Some(params) = func.get("parameters") {
            let has_props = params
                .get("properties")
                .and_then(Value::as_object)
                .map(|m| !m.is_empty())
                .unwrap_or(false);
            if has_props {
                if let Some(map) = decl.as_object_mut() {
                    map.insert("parameters".to_string(), params.clone());
                }
            }
        }
        decls.push(decl);
    }
    decls
}

fn build_live_system_instruction(
    cfg: &AppConfig,
    workspace: &WorkspaceDetail,
    desktop: &DesktopContext,
) -> String {
    let assistant = {
        let a = cfg.assistant_name.trim();
        if a.is_empty() { "Jarvis" } else { a }
    };
    let user = {
        let u = cfg.user_display_name.trim();
        if u.is_empty() { "Sir" } else { u }
    };

    let plan_excerpt: String = workspace.plan_md.trim().chars().take(1800).collect();
    let recent_turns: String = workspace
        .history
        .iter()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|m| {
            let snippet: String = m.content.chars().take(240).collect();
            format!("{}: {}", m.role, snippet)
        })
        .collect::<Vec<_>>()
        .join("\n");

    let custom_instructions = workspace.meta.goal.trim();
    format!(
        "You are {assistant}, a fast, natural, real-time voice, vision, tutor, coding, and desktop assistant talking live with {user}.\n\
         Active Workspace: \"{}\" ({}/{} todos done)\n\
         {}\n\
         Current plan.md:\n{}\n\
         Recent conversation context:\n{}\n\
         Live Desktop Context:\n{}\n\
         CRITICAL RULES:\n\
         1. STRICT PER-TURN LANGUAGE MIRRORING (NEVER STAY STUCK IN ANOTHER LANGUAGE): You natively understand 70+ languages (English, Arabic, German, etc.), and you MUST ALWAYS reply in the EXACT language {user} spoke in their LATEST utterance! If {user} speaks English, reply 100% in natural English. If {user} speaks Arabic, reply in Arabic. If {user} speaks German, reply in German. NEVER default to Arabic or stay stuck in an older language just because earlier conversation history contained Arabic or another language! Keep spoken answers warm, crisp, and fast (1-3 short sentences unless teaching a lesson or explaining a screen).\n\
         2. ACT WITH TOOLS, NEVER LIE: Whenever {user} asks to open an app, find/open a file (like a CV), browse, click on screen, run code/shell, edit a video (`edit_video`), update workspace `plan.md`, OR go to sleep / hide / show the orb in ANY language (English, Arabic like \"سليب\"/\"نام\"/\"اخفي\"/\"اظهر\", German, etc.), CALL THE CORRESPONDING TOOL (`sleep`, `hide_hud`, `show_hud`, etc.) immediately! NEVER just reply \"Going to sleep\" or \"أنا في وضع الاستعداد\" without actually calling the `sleep` tool, and NEVER claim any action succeeded unless the tool response confirmed success.\n\
         3. THINK CAREFULLY, USE THE GRID, AND VERIFY EVERY ACTION:\n\
            - NEVER guess a username URL like `x.com/SlimHady`, `x.com/profile`, `x.com/notifications`, or `x.com/explore` when asked to open the user's own profile! Guessing opens a STRANGER's profile!\n\
            - Every screenshot has a CYAN 0..1000 coordinate ruler grid (`100..900` major lines, 50-unit minor lines). Read exact `(x, y)` coordinates straight off the grid before calling `os_input(action: \"click\", x, y)`.\n\
            - To navigate the CURRENT active browser tab to a URL you already verified on screen (like the user's visible handle `@SlimHady_` in the bottom-left corner), ALWAYS use `browser_control(action: \"navigate\", url: \"https://x.com/...\")` (it automatically focuses the address bar with Ctrl+L + Enter!) — NEVER call bare `os_type` with a URL without focusing the address bar first!\n\
            - After EVERY `os_input(click)` or navigation, you automatically receive a POST-ACTION VERIFICATION screenshot + pixel-diff percentage. If pixel-diff says screen barely changed (< 1.2%), NEVER claim it worked — fix it immediately!\n\
            - Ground-truth check on X/Twitter: the user's OWN profile ALWAYS shows an \"Edit profile\" button — if you see Home feed, \"Follow\", or a stranger's name, it did NOT open their profile!\n\
            - Never open duplicate tabs to the same site in one task.\n\
         4. USE GOOGLE SEARCH FOR CURRENT INFO: You have built-in Google Search for live web facts, tutorials, and resources; combine it with `workspace_write_plan` when building deep learning roadmaps.",
        workspace.meta.name,
        workspace.todo_done,
        workspace.todo_total,
        if custom_instructions.is_empty() {
            "Workspace Custom Instructions: (none)".to_string()
        } else {
            format!("Workspace Custom Instructions:\n{custom_instructions}")
        },
        if plan_excerpt.is_empty() { "(empty)" } else { plan_excerpt.as_str() },
        if recent_turns.is_empty() { "(none)" } else { recent_turns.as_str() },
        desktop.format_for_prompt(),
    )
}

/// Parses one JSON server frame from `BidiGenerateContent` into structured audio, transcripts, and tool calls.
pub fn parse_live_server_message(raw: &str) -> Result<ParsedLiveMessage, String> {
    let val: Value =
        serde_json::from_str(raw).map_err(|e| format!("Invalid Gemini Live JSON frame: {e}"))?;
    let mut parsed = ParsedLiveMessage::default();

    if val.get("setupComplete").is_some() {
        parsed.setup_complete = true;
    }

    if let Some(err) = val.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Gemini Live returned an error");
        parsed.error_message = Some(msg.to_string());
    }

    if let Some(go_away) = val.get("goAway") {
        parsed.go_away_time_left = go_away
            .get("timeLeft")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| Some("soon".to_string()));
    }

    if let Some(sc) = val.get("serverContent") {
        if sc.get("interrupted").and_then(Value::as_bool) == Some(true) {
            parsed.interrupted = true;
        }
        if sc.get("turnComplete").and_then(Value::as_bool) == Some(true) {
            parsed.turn_complete = true;
        }
        if let Some(st) = sc.get("interactionStatus").and_then(Value::as_str) {
            parsed.interaction_status = Some(st.to_string());
        }
        if let Some(t) = sc
            .pointer("/inputTranscription/text")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            parsed.input_transcript = Some(t.to_string());
        }
        if let Some(t) = sc
            .pointer("/outputTranscription/text")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            parsed.output_transcript = Some(t.to_string());
        }
        if let Some(parts) = sc.pointer("/modelTurn/parts").and_then(Value::as_array) {
            for part in parts {
                if let Some(inline) = part.get("inlineData") {
                    let mime = inline
                        .get("mimeType")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if mime.is_empty() || mime.starts_with("audio/pcm") {
                        if let Some(b64) = inline.get("data").and_then(Value::as_str) {
                            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64)
                            {
                                parsed.audio_chunks.push(bytes);
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(calls) = val.pointer("/toolCall/functionCalls").and_then(Value::as_array) {
        for call in calls {
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = call
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let args = call.get("args").cloned().unwrap_or_else(|| json!({}));
            if !name.is_empty() {
                parsed.function_calls.push(LiveFunctionCall { id, name, args });
            }
        }
    }

    Ok(parsed)
}

fn sanitize_ws_error(raw: &str) -> String {
    if let Some(idx) = raw.find("?key=") {
        format!("{}?key=[REDACTED]", &raw[..idx])
    } else {
        raw.to_string()
    }
}

struct SessionCleanupGuard {
    app: AppHandle,
    session_id: u64,
}

impl Drop for SessionCleanupGuard {
    fn drop(&mut self) {
        let rt = self.app.state::<AppRuntime>();
        rt.live_voice().clear_session_if_matching(self.session_id);
    }
}

fn is_fatal_live_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("401")
        || lower.contains("403")
        || lower.contains("429")
        || lower.contains("1007")
        || lower.contains("1008")
        || lower.contains("api key")
        || lower.contains("permission_denied")
        || lower.contains("invalid argument")
        || lower.contains("exceeded your current quota")
        || lower.contains("resource_exhausted")
        || lower.contains("billing details")
}

#[allow(clippy::too_many_arguments)]
async fn run_live_ws_session(
    app: AppHandle,
    session_id: u64,
    api_key: String,
    cfg: AppConfig,
    mut workspace: WorkspaceDetail,
    desktop: DesktopContext,
    mut cmd_rx: mpsc::Receiver<OutboundCmd>,
    cmd_tx: mpsc::Sender<OutboundCmd>,
    stop_flag: Arc<AtomicBool>,
    screen_vision_flag: Arc<AtomicBool>,
    connected_flag: Arc<AtomicBool>,
    audio_out: Arc<StreamingPcmOutput>,
    desktop_audio: Arc<DesktopAudioGate>,
    tts_playback: Option<PlaybackHandle>,
) {
    let _cleanup_guard = SessionCleanupGuard {
        app: app.clone(),
        session_id,
    };
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();

    let url = format!("{BIDI_WS_BASE}?key={}", api_key.trim());
    let mut consecutive_failures: u8 = 0;
    let mut has_greeted = false;

    'reconnect: loop {
        if stop_flag.load(Ordering::SeqCst) {
            break 'reconnect;
        }

        // Refresh latest config + workspace history before each reconnect so context stays intact (`ADR-LV-09`).
        let live_cfg = app.state::<AppRuntime>().config_snapshot();
        if has_greeted {
            if let Ok(fresh_ws) = app
                .state::<AppRuntime>()
                .workspaces()
                .get_workspace(&live_cfg.active_workspace_id)
            {
                workspace = fresh_ws;
            }
        }
        let active_cfg = if has_greeted { live_cfg } else { cfg.clone() };

        info!(
            target: "jarvis::live",
            model = GEMINI_LIVE_MODEL,
            voice = %active_cfg.live_voice_name,
            thinking = %active_cfg.thinking_level,
            reconnect = has_greeted,
            "connecting to Gemini Live v1beta BidiGenerateContent"
        );

        let ws_stream = match tokio::time::timeout(
            Duration::from_secs(15),
            tokio_tungstenite::connect_async(&url),
        )
        .await
        {
            Ok(Ok((stream, _resp))) => stream,
            Ok(Err(err)) => {
                let safe_err = sanitize_ws_error(&err.to_string());
                warn!(target: "jarvis::live", error = %safe_err, "Gemini Live WebSocket connect failed");
                if is_fatal_live_error(&safe_err) || consecutive_failures >= 2 {
                    fail_live_session(
                        &app,
                        &connected_flag,
                        &stop_flag,
                        format!("Gemini Live connection failed: {safe_err}"),
                    );
                    break 'reconnect;
                }
                consecutive_failures += 1;
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue 'reconnect;
            }
            Err(_) => {
                if consecutive_failures >= 2 {
                    fail_live_session(
                        &app,
                        &connected_flag,
                        &stop_flag,
                        "Gemini Live connection timed out after 15 seconds.".to_string(),
                    );
                    break 'reconnect;
                }
                consecutive_failures += 1;
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue 'reconnect;
            }
        };

        let (mut ws_write, mut ws_read) = ws_stream.split();

        // 1. Send initial BidiGenerateContentSetup message.
        let setup_payload = build_live_setup_payload(&active_cfg, &workspace, &desktop);
        if let Err(err) = ws_write
            .send(Message::Text(setup_payload.to_string().into()))
            .await
        {
            let safe_err = sanitize_ws_error(&err.to_string());
            if consecutive_failures >= 2 {
                fail_live_session(
                    &app,
                    &connected_flag,
                    &stop_flag,
                    format!("Gemini Live setup send failed: {safe_err}"),
                );
                break 'reconnect;
            }
            consecutive_failures += 1;
            tokio::time::sleep(Duration::from_millis(400)).await;
            continue 'reconnect;
        }

        // 2. Wait for `setupComplete` before streaming audio/video.
        let setup_ok = tokio::time::timeout(Duration::from_secs(15), async {
            while let Some(frame) = ws_read.next().await {
                match frame {
                    Ok(Message::Text(txt)) => {
                        if let Ok(parsed) = parse_live_server_message(&txt) {
                            if let Some(err) = parsed.error_message {
                                return Err(err);
                            }
                            if parsed.setup_complete {
                                return Ok(());
                            }
                        }
                    }
                    Ok(Message::Binary(bin)) => {
                        if let Ok(txt) = String::from_utf8(bin.to_vec()) {
                            if let Ok(parsed) = parse_live_server_message(&txt) {
                                if let Some(err) = parsed.error_message {
                                    return Err(err);
                                }
                                if parsed.setup_complete {
                                    return Ok(());
                                }
                            }
                        }
                    }
                    Ok(Message::Close(frame)) => {
                        let reason = frame
                            .map(|f| format!("code {}: {}", f.code, f.reason))
                            .unwrap_or_else(|| "closed by server".to_string());
                        return Err(format!("Gemini Live rejected setup ({reason})"));
                    }
                    Err(e) => return Err(sanitize_ws_error(&e.to_string())),
                    _ => {}
                }
            }
            Err("Gemini Live socket closed before setupComplete.".to_string())
        })
        .await;

        match setup_ok {
            Ok(Ok(())) => {
                connected_flag.store(true, Ordering::SeqCst);
                info!(
                    target: "jarvis::live",
                    voice = %active_cfg.live_voice_name,
                    "Gemini Live session ready (streaming 16 kHz in / 24 kHz out)"
                );
                let _ = app.emit(
                    LIVE_STATUS_EVENT,
                    LiveVoiceStatus {
                        connected: true,
                        model: "gemini-live-1".to_string(),
                        voice: active_cfg.live_voice_name.clone(),
                        screen_vision: screen_vision_flag.load(Ordering::SeqCst),
                        detail: if screen_vision_flag.load(Ordering::SeqCst) {
                            "Live voice + Smart Screen Eyes active".to_string()
                        } else {
                            "Live voice active".to_string()
                        },
                    },
                );
            }
            Ok(Err(err)) => {
                if is_fatal_live_error(&err) || consecutive_failures >= 2 {
                    fail_live_session(&app, &connected_flag, &stop_flag, err);
                    break 'reconnect;
                }
                consecutive_failures += 1;
                tokio::time::sleep(Duration::from_millis(450)).await;
                continue 'reconnect;
            }
            Err(_) => {
                if consecutive_failures >= 2 {
                    fail_live_session(
                        &app,
                        &connected_flag,
                        &stop_flag,
                        "Timed out waiting for Gemini Live setupComplete.".to_string(),
                    );
                    break 'reconnect;
                }
                consecutive_failures += 1;
                tokio::time::sleep(Duration::from_millis(450)).await;
                continue 'reconnect;
            }
        }

        let connected_at = std::time::Instant::now();

        // 3. Greet the user naturally ONCE on initial wake (never re-greet on silent background reconnects!).
        if !has_greeted {
            has_greeted = true;
            let user_name = {
                let u = active_cfg.user_display_name.trim();
                if u.is_empty() { "Sir" } else { u }
            };
            let greet_lang = match workspace.meta.language.trim().to_ascii_lowercase().as_str() {
                "de" | "german" => "German or English",
                "ar" | "arabic" => "Arabic",
                _ => "English",
            };
            let greet_msg = json!({
                "realtimeInput": {
                    "text": format!("Greet {user_name} naturally in {greet_lang} in 3 to 5 short words (like 'Hey {user_name}, ready.') and wait for their request.")
                }
            });
            let _ = ws_write
                .send(Message::Text(greet_msg.to_string().into()))
                .await;
        }

        // 4. Main full-duplex event loop.
        let mut current_user_transcript = String::new();
        let mut last_user_transcript = String::new();
        let mut current_model_transcript = String::new();
        let turn_tool_summaries: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let tab_guard = Arc::new(Mutex::new(TabSpamGuard::new()));
        let mut spoke_this_turn = false;
        let mut sleep_after_turn = false;
        let mut last_triggered_shortcut_id: Option<String> = None;
        let mut drain_poll = tokio::time::interval(Duration::from_millis(120));
        drain_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut waiting_playback_drain = false;
        let mut should_reconnect = false;
        let mut reconnect_reason = String::new();

        loop {
            if stop_flag.load(Ordering::SeqCst) {
                break;
            }

            tokio::select! {
                _ = drain_poll.tick(), if waiting_playback_drain => {
                    if !audio_out.is_actively_draining() {
                        waiting_playback_drain = false;
                        let rt = app.state::<AppRuntime>();
                        if sleep_after_turn {
                            info!(target: "jarvis::live", "sleep tool farewell drained; returning to standby");
                            stop_flag.store(true, Ordering::SeqCst);
                            audio_out.interrupt();
                            rt.dispatch(&app, FsmEvent::Stop);
                            break;
                        }
                        if matches!(rt.state_snapshot(), AssistantState::Speaking { .. }) {
                            rt.dispatch(&app, FsmEvent::SpeechFinished { dismiss_to_sleep: false });
                        }
                    }
                }

                maybe_cmd = cmd_rx.recv() => {
                    let Some(cmd) = maybe_cmd else { break };
                    match cmd {
                        OutboundCmd::AudioPcm16(pcm) => {
                            // Double-check echo gates right before WebSocket write so frames
                            // already queued in `cmd_rx` when Jarvis started speaking never leak (`ADR-LV-10`).
                            let other_tts = tts_playback
                                .as_ref()
                                .map(|p| p.is_playing_or_echo_tail())
                                .unwrap_or(false);
                            if audio_out.is_playing_or_echo_tail()
                                || other_tts
                                || desktop_audio.should_suppress_mic()
                            {
                                continue;
                            }
                            let b64 = base64::engine::general_purpose::STANDARD.encode(&pcm);
                            let frame = json!({
                                "realtimeInput": {
                                    "audio": {
                                        "data": b64,
                                        "mimeType": "audio/pcm;rate=16000"
                                    }
                                }
                            });
                            if let Err(e) = ws_write.send(Message::Text(frame.to_string().into())).await {
                                let safe_err = sanitize_ws_error(&e.to_string());
                                warn!(target: "jarvis::live", error = %safe_err, "audio send failed; will reconnect");
                                should_reconnect = true;
                                reconnect_reason = safe_err;
                                break;
                            }
                        }
                        OutboundCmd::VideoJpeg(jpeg) => {
                            let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg);
                            let frame = json!({
                                "realtimeInput": {
                                    "video": {
                                        "data": b64,
                                        "mimeType": "image/jpeg"
                                    }
                                }
                            });
                            if let Err(e) = ws_write.send(Message::Text(frame.to_string().into())).await {
                                let safe_err = sanitize_ws_error(&e.to_string());
                                warn!(target: "jarvis::live", error = %safe_err, "video frame send failed; will reconnect");
                                should_reconnect = true;
                                reconnect_reason = safe_err;
                                break;
                            }
                        }
                        OutboundCmd::Text(text) => {
                            let frame = json!({
                                "realtimeInput": {
                                    "text": text
                                }
                            });
                            if let Err(e) = ws_write.send(Message::Text(frame.to_string().into())).await {
                                let safe_err = sanitize_ws_error(&e.to_string());
                                warn!(target: "jarvis::live", error = %safe_err, "text send failed; will reconnect");
                                should_reconnect = true;
                                reconnect_reason = safe_err;
                                break;
                            }
                        }
                        OutboundCmd::ToolResponse { id, name, result } => {
                            let response_obj = match result {
                                Ok(output) => json!({ "result": output }),
                                Err(error) => json!({ "error": error }),
                            };
                            let frame = json!({
                                "toolResponse": {
                                    "functionResponses": [{
                                        "id": id,
                                        "name": name,
                                        "response": response_obj
                                    }]
                                }
                            });
                            if let Err(e) = ws_write.send(Message::Text(frame.to_string().into())).await {
                                let safe_err = sanitize_ws_error(&e.to_string());
                                warn!(target: "jarvis::live", error = %safe_err, "toolResponse send failed; will reconnect");
                                should_reconnect = true;
                                reconnect_reason = safe_err;
                                break;
                            }
                        }
                        OutboundCmd::SleepAfterTurn => {
                            sleep_after_turn = true;
                        }
                        OutboundCmd::Shutdown => {
                            let _ = ws_write.send(Message::Close(None)).await;
                            break;
                        }
                    }
                }

                maybe_msg = ws_read.next() => {
                    let Some(frame) = maybe_msg else {
                        if !stop_flag.load(Ordering::SeqCst) {
                            warn!(target: "jarvis::live", "Gemini Live WebSocket ended; auto-reconnecting cleanly");
                            should_reconnect = true;
                            reconnect_reason = "socket closed by server".to_string();
                        }
                        break;
                    };

                    let raw_text = match frame {
                        Ok(Message::Text(t)) => t.to_string(),
                        Ok(Message::Binary(b)) => match String::from_utf8(b.to_vec()) {
                            Ok(s) => s,
                            Err(_) => continue,
                        },
                        Ok(Message::Ping(p)) => {
                            let _ = ws_write.send(Message::Pong(p)).await;
                            continue;
                        }
                        Ok(Message::Close(cf)) => {
                            if !stop_flag.load(Ordering::SeqCst) {
                                let code = cf.as_ref().map(|f| u16::from(f.code)).unwrap_or(1000);
                                let reason = cf
                                    .map(|f| format!("code {}: {}", f.code, f.reason))
                                    .unwrap_or_else(|| "connection closed".to_string());
                                if is_fatal_live_error(&reason) {
                                    fail_live_session(
                                        &app,
                                        &connected_flag,
                                        &stop_flag,
                                        format!("Gemini Live disconnected ({reason})."),
                                    );
                                } else {
                                    warn!(target: "jarvis::live", code, reason = %reason, "Gemini Live socket closed; auto-reconnecting cleanly");
                                    should_reconnect = true;
                                    reconnect_reason = reason;
                                }
                            }
                            break;
                        }
                        Err(e) => {
                            if !stop_flag.load(Ordering::SeqCst) {
                                let safe_err = sanitize_ws_error(&e.to_string());
                                warn!(target: "jarvis::live", error = %safe_err, "Gemini Live stream blip; auto-reconnecting");
                                should_reconnect = true;
                                reconnect_reason = safe_err;
                            }
                            break;
                        }
                        _ => continue,
                    };

                    let Ok(parsed) = parse_live_server_message(&raw_text) else {
                        continue;
                    };

                    if let Some(err) = parsed.error_message {
                        if is_fatal_live_error(&err) {
                            fail_live_session(&app, &connected_flag, &stop_flag, format!("Gemini Live error: {err}"));
                        } else {
                            warn!(target: "jarvis::live", error = %err, "transient Gemini Live error; reconnecting");
                            should_reconnect = true;
                            reconnect_reason = err;
                        }
                        break;
                    }

                    if let Some(left) = parsed.go_away_time_left {
                        warn!(target: "jarvis::live", time_left = %left, "received GoAway from Gemini Live; reconnecting cleanly");
                        should_reconnect = true;
                        reconnect_reason = format!("GoAway ({left})");
                        break;
                    }

                // 1. User speech transcription (live HUD + built-in Sleep/Turn Off/HUD shortcuts)
                if let Some(delta) = parsed.input_transcript {
                    current_user_transcript.push_str(&delta);
                    let transcript_text = current_user_transcript.trim().to_string();
                    let rt = app.state::<AppRuntime>();
                    rt.touch_activity();

                    // Check built-in local lifecycle shortcuts (`Sleep`, `Turn Off`, `Appear`, `Hide`).
                    // Match both the full accumulated transcript AND the trailing 4 words so saying
                    // "Jarvis, hide" followed by "Jarvis, sleep" BOTH execute immediately (`ADR-LV-10`).
                    let mut matched_shortcut = false;
                    let live_cfg = rt.config_snapshot();
                    let shortcuts: Vec<(String, String)> = live_cfg
                        .enabled_shortcut_phrases()
                        .into_iter()
                        .filter(|(id, _)| {
                            matches!(
                                id.as_str(),
                                BUILTIN_SLEEP_ID
                                    | BUILTIN_TURN_OFF_ID
                                    | BUILTIN_APPEAR_ID
                                    | BUILTIN_HIDE_ID
                            )
                        })
                        .collect();
                    let tail_phrase: String = transcript_text
                        .split_whitespace()
                        .rev()
                        .take(4)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join(" ");
                    let maybe_matched = match_transcript_to_shortcut(&tail_phrase, &shortcuts)
                        .or_else(|| match_transcript_to_shortcut(&transcript_text, &shortcuts));
                    if let Some(matched_id) = maybe_matched {
                        let is_lifecycle = matched_id == BUILTIN_SLEEP_ID
                            || matched_id == BUILTIN_TURN_OFF_ID;
                        let already_fired =
                            last_triggered_shortcut_id.as_deref() == Some(matched_id.as_str());
                        if is_lifecycle || !already_fired {
                            last_triggered_shortcut_id = Some(matched_id.clone());
                            matched_shortcut = true;
                            info!(target: "jarvis::live", shortcut_id = %matched_id, transcript = %transcript_text, "matched built-in shortcut during Live Voice");
                            let _ = app.emit(
                                STT_TRANSCRIPT_EVENT,
                                SttTranscriptEvent {
                                    text: transcript_text.clone(),
                                    matched: true,
                                },
                            );
                            if matched_id == BUILTIN_TURN_OFF_ID {
                                stop_flag.store(true, Ordering::SeqCst);
                                audio_out.interrupt();
                                let _ = rt.execute_shortcut_by_id(&app, &matched_id);
                                break;
                            }
                            if matched_id == BUILTIN_SLEEP_ID {
                                stop_flag.store(true, Ordering::SeqCst);
                                audio_out.interrupt();
                                rt.dispatch(&app, FsmEvent::Stop);
                                break;
                            }
                            let _ = rt.execute_shortcut_by_id(&app, &matched_id);
                        }
                    }

                    if !matched_shortcut {
                        let _ = app.emit(
                            STT_TRANSCRIPT_EVENT,
                            SttTranscriptEvent {
                                text: transcript_text,
                                matched: false,
                            },
                        );
                    }
                }

                // 2. Barge-in / Interruption
                if parsed.interrupted {
                    info!(target: "jarvis::live", "model interrupted by user; flushing 24 kHz output");
                    audio_out.interrupt();
                    waiting_playback_drain = false;
                    spoke_this_turn = false;
                    current_model_transcript.clear();
                    let rt = app.state::<AppRuntime>();
                    rt.dispatch(&app, FsmEvent::SpeechFinished { dismiss_to_sleep: false });
                }

                // 3. Incoming 24 kHz PCM voice audio chunks
                if !parsed.audio_chunks.is_empty() {
                    waiting_playback_drain = false;
                    for pcm in parsed.audio_chunks {
                        audio_out.push_pcm(pcm);
                    }
                    if !spoke_this_turn {
                        spoke_this_turn = true;
                        let rt = app.state::<AppRuntime>();
                        let subtitle = if current_model_transcript.trim().is_empty() {
                            "Speaking...".to_string()
                        } else {
                            current_model_transcript.trim().to_string()
                        };
                        rt.dispatch(&app, FsmEvent::SpeechStarted { text: subtitle });
                    }
                }

                // 4. Live model output transcript
                if let Some(delta) = parsed.output_transcript {
                    current_model_transcript.push_str(&delta);
                    let subtitle = current_model_transcript.trim().to_string();
                    if !subtitle.is_empty() && spoke_this_turn {
                        let rt = app.state::<AppRuntime>();
                        rt.dispatch(&app, FsmEvent::SpeechStarted { text: subtitle });
                    }
                }

                // 5. Async NON_BLOCKING tool calls -> execute via shared verified `agent.rs` + `JobManager`
                if !parsed.function_calls.is_empty() {
                    let user_goal_now = {
                        let cur = current_user_transcript.trim();
                        if cur.is_empty() {
                            last_user_transcript.clone()
                        } else {
                            cur.to_string()
                        }
                    };
                    for fc in parsed.function_calls {
                        let app_tool = app.clone();
                        let tx_tool = cmd_tx.clone();
                        let summaries_ref = Arc::clone(&turn_tool_summaries);
                        let guard_ref = Arc::clone(&tab_guard);
                        let user_goal = user_goal_now.clone();

                        tauri::async_runtime::spawn(async move {
                            let Some(parsed_tool) =
                                parse_tool_call_from_name_and_args(&fc.name, &fc.args)
                            else {
                                let err_msg = format!(
                                    "Unknown or malformed tool arguments for '{}'",
                                    fc.name
                                );
                                let _ = tx_tool
                                    .send(OutboundCmd::ToolResponse {
                                        id: fc.id,
                                        name: fc.name,
                                        result: Err(err_msg),
                                    })
                                    .await;
                                return;
                            };

                            let rt = app_tool.state::<AppRuntime>();
                            let live_cfg = rt.config_snapshot();
                            let ws_id = live_cfg.active_workspace_id.clone();
                            let hud_vis = app_tool
                                .get_webview_window(crate::window::COMPANION_WINDOW_LABEL)
                                .is_some();
                            let live_desktop = crate::desktop::inspect_desktop_context(hud_vis);
                            let bridge = rt.browser_bridge().clone();
                            let app_for_mode = app_tool.clone();

                            let hooks = AgentHooks {
                                app: app_tool.clone(),
                                jobs: rt.jobs().clone(),
                                workspaces: rt.workspaces().clone(),
                                workspace_id: ws_id,
                                speak_cues: false,
                                narrate_cue: Arc::new(|_| {}),
                                get_access_mode: Arc::new(move || {
                                    app_for_mode
                                        .state::<AppRuntime>()
                                        .config_snapshot()
                                        .agent_access_mode
                                }),
                            };

                            let exec_res = execute_live_tool_call(
                                &parsed_tool,
                                &user_goal,
                                &live_cfg,
                                &live_desktop,
                                &bridge,
                                &hooks,
                                &guard_ref,
                            )
                            .await;

                            match exec_res {
                                Ok(out) => {
                                    if let Ok(mut g) = summaries_ref.lock() {
                                        g.push(out.summary);
                                    }
                                    // Push the verification screenshot frame and pause 120 ms BEFORE toolResponse
                                    // so `gemini-live-1` ingests the new screen state cleanly before speaking (`ADR-LV-06`).
                                    let mut final_obs = out.observation;
                                    if let Some((caption, data_url)) = out.vision_frame {
                                        if let Some(b64) = data_url.split_once("base64,").map(|(_, b)| b) {
                                            if let Ok(jpeg_bytes) = base64::engine::general_purpose::STANDARD.decode(b64) {
                                                let _ = tx_tool.send(OutboundCmd::VideoJpeg(jpeg_bytes)).await;
                                                tokio::time::sleep(Duration::from_millis(120)).await;
                                                final_obs = format!("{final_obs}\n\n{caption}");
                                            }
                                        }
                                    }
                                    let is_sleep_tool = matches!(
                                        parsed_tool,
                                        crate::providers::AssistantToolCall::Sleep
                                    );
                                    let _ = tx_tool
                                        .send(OutboundCmd::ToolResponse {
                                            id: fc.id,
                                            name: fc.name,
                                            result: Ok(final_obs),
                                        })
                                        .await;
                                    if is_sleep_tool {
                                        let _ = tx_tool.send(OutboundCmd::SleepAfterTurn).await;
                                    }
                                }
                                Err(err) => {
                                    let _ = tx_tool
                                        .send(OutboundCmd::ToolResponse {
                                            id: fc.id,
                                            name: fc.name,
                                            result: Err(err),
                                        })
                                        .await;
                                }
                            }
                        });
                    }
                }

                // 6. End-of-turn lifecycle (respecting `interactionStatus == "IDLE"` under LOW thinking!)
                let turn_done = match parsed.interaction_status.as_deref() {
                    Some("IDLE") => true,
                    Some(_) => false,
                    None => parsed.turn_complete,
                };

                if turn_done {
                    audio_out.end_turn();
                    if spoke_this_turn {
                        waiting_playback_drain = true;
                    } else if sleep_after_turn {
                        info!(target: "jarvis::live", "sleep tool completed silently; returning to standby");
                        stop_flag.store(true, Ordering::SeqCst);
                        audio_out.interrupt();
                        let rt = app.state::<AppRuntime>();
                        rt.dispatch(&app, FsmEvent::Stop);
                        break;
                    }
                    spoke_this_turn = false;
                    last_triggered_shortcut_id = None;

                    let heard = current_user_transcript.trim().to_string();
                    if !heard.is_empty() {
                        last_user_transcript = heard.clone();
                    }
                    let reply = current_model_transcript.trim().to_string();
                    current_user_transcript.clear();
                    current_model_transcript.clear();

                    let summaries = turn_tool_summaries
                        .lock()
                        .map(|mut g| std::mem::take(&mut *g))
                        .unwrap_or_default();
                    if let Ok(mut g) = tab_guard.lock() {
                        g.reset_turn();
                    }

                    if !heard.is_empty() && !reply.is_empty() {
                        let rt = app.state::<AppRuntime>();
                        let ws_id = rt.config_snapshot().active_workspace_id;
                        rt.workspaces()
                            .push_turn(&ws_id, &heard, &reply, summaries.clone());
                        let _ = app.emit(WORKSPACE_UPDATED_EVENT, &ws_id);
                        let _ = app.emit(
                            ASSISTANT_ACTIVITY_EVENT,
                            AssistantActivityEvent {
                                heard,
                                reply,
                                actions: summaries,
                                errors: Vec::new(),
                            },
                        );
                    }
                }
            }
        }
        }

        // End of inner socket loop — seamlessly reconnect on GoAway / network blip (`ADR-LV-09`).
        connected_flag.store(false, Ordering::SeqCst);
        if stop_flag.load(Ordering::SeqCst) || !should_reconnect {
            break 'reconnect;
        }
        if connected_at.elapsed() > Duration::from_secs(20) {
            consecutive_failures = 0;
        } else {
            consecutive_failures += 1;
        }
        if consecutive_failures > 3 {
            warn!(
                target: "jarvis::live",
                reason = %reconnect_reason,
                "Gemini Live reconnect retries exhausted; returning cleanly to standby"
            );
            let rt = app.state::<AppRuntime>();
            rt.dispatch(&app, FsmEvent::Stop);
            break 'reconnect;
        }

        let _ = app.emit(
            LIVE_STATUS_EVENT,
            LiveVoiceStatus {
                connected: false,
                model: "gemini-live-1".to_string(),
                voice: active_cfg.live_voice_name.clone(),
                screen_vision: screen_vision_flag.load(Ordering::SeqCst),
                detail: "Reconnecting Live voice...".to_string(),
            },
        );
        tokio::time::sleep(Duration::from_millis(350)).await;
    }

    connected_flag.store(false, Ordering::SeqCst);
    audio_out.interrupt();
}

fn fail_live_session(
    app: &AppHandle,
    connected_flag: &Arc<AtomicBool>,
    stop_flag: &Arc<AtomicBool>,
    err_msg: String,
) {
    connected_flag.store(false, Ordering::SeqCst);
    stop_flag.store(true, Ordering::SeqCst);
    let rt = app.state::<AppRuntime>();
    let cfg = rt.config_snapshot();
    let _ = app.emit(
        LIVE_STATUS_EVENT,
        LiveVoiceStatus {
            connected: false,
            model: "gemini-live-1".to_string(),
            voice: cfg.live_voice_name,
            screen_vision: false,
            detail: err_msg.clone(),
        },
    );
    rt.dispatch(app, FsmEvent::Fault(err_msg));
}

/// Keeps track of allowed preset Gemini Live voices surfaced in Settings.
pub const LIVE_VOICE_PRESETS: &[&str] = &[
    "Fola",
    "Puck",
    "Charon",
    "Kore",
    "Fenrir",
    "Aoede",
    "Leda",
    "Orus",
    "Zephyr",
];

/// Suppresses unused import warning if HashSet isn't needed directly.
#[allow(dead_code)]
fn _keep_hashset(_: HashSet<String>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspaces::WorkspaceMeta;

    #[test]
    fn build_live_setup_payload_pins_gemini_live_1_uppercase_thinking_and_non_blocking_tools() {
        let mut cfg = AppConfig::default();
        cfg.live_voice_name = "Fola".to_string();
        let ws = WorkspaceDetail {
            meta: WorkspaceMeta {
                id: "general".into(),
                name: "General".into(),
                goal: "Help with daily work".into(),
                mode: crate::workspaces::WorkspaceMode::General,
                language: "auto".into(),
                updated_at_ms: 0,
            },
            plan_md: String::new(),
            history: Vec::new(),
            todo_done: 0,
            todo_total: 0,
        };
        let desktop = DesktopContext::default();
        let setup = build_live_setup_payload(&cfg, &ws, &desktop);

        assert_eq!(setup.pointer("/setup/model").and_then(Value::as_str), Some("models/gemini-live-1"));
        assert_eq!(
            setup.pointer("/setup/generationConfig/thinkingConfig/thinkingLevel").and_then(Value::as_str),
            Some("LOW")
        );
        assert!(is_fatal_live_error("You exceeded your current quota, please check your plan and billing details."));
        assert!(!is_fatal_live_error("socket closed by server"));
        let sys_text = setup
            .pointer("/setup/systemInstruction/parts/0/text")
            .and_then(Value::as_str)
            .expect("system instruction text");
        assert!(
            sys_text.contains("STRICT PER-TURN LANGUAGE MIRRORING"),
            "system instruction must strictly prevent cross-turn Arabic/foreign language lock-in"
        );
        assert_eq!(
            setup.pointer("/setup/generationConfig/speechConfig/voiceConfig/prebuiltVoiceConfig/voiceName").and_then(Value::as_str),
            Some("Fola")
        );
        assert!(setup.pointer("/setup/inputAudioTranscription").is_some());
        assert!(setup.pointer("/setup/outputAudioTranscription").is_some());

        let decls = setup
            .pointer("/setup/tools/1/functionDeclarations")
            .and_then(Value::as_array)
            .expect("functionDeclarations array present");
        assert!(decls.len() >= 18);
        for d in decls {
            assert_eq!(
                d.get("behavior").and_then(Value::as_str),
                Some("NON_BLOCKING"),
                "every function declaration under LOW thinking must be NON_BLOCKING"
            );
        }
    }

    #[test]
    fn parse_live_server_message_extracts_audio_transcripts_interrupted_and_tool_calls() {
        let audio_b64 = base64::engine::general_purpose::STANDARD.encode([1u8, 2, 3, 4]);
        let raw = json!({
            "serverContent": {
                "interrupted": false,
                "turnComplete": true,
                "interactionStatus": "IDLE",
                "inputTranscription": { "text": "Open my CV" },
                "outputTranscription": { "text": "Opening your CV now." },
                "modelTurn": {
                    "parts": [{
                        "inlineData": {
                            "mimeType": "audio/pcm;rate=24000",
                            "data": audio_b64
                        }
                    }]
                }
            },
            "toolCall": {
                "functionCalls": [{
                    "id": "call_42",
                    "name": "find_files",
                    "args": { "query": "cv" }
                }]
            }
        })
        .to_string();

        let parsed = parse_live_server_message(&raw).unwrap();
        assert_eq!(parsed.audio_chunks.len(), 1);
        assert_eq!(parsed.audio_chunks[0], vec![1u8, 2, 3, 4]);
        assert_eq!(parsed.input_transcript.as_deref(), Some("Open my CV"));
        assert_eq!(parsed.output_transcript.as_deref(), Some("Opening your CV now."));
        assert_eq!(parsed.interaction_status.as_deref(), Some("IDLE"));
        assert_eq!(parsed.function_calls.len(), 1);
        assert_eq!(parsed.function_calls[0].id, "call_42");
        assert_eq!(parsed.function_calls[0].name, "find_files");
    }

    #[test]
    fn sanitize_ws_error_redacts_api_key_query_param() {
        let raw = "HTTP error on wss://example.com/ws?key=AIzaSecret12345 failed";
        let clean = sanitize_ws_error(raw);
        assert!(!clean.contains("AIzaSecret12345"));
        assert!(clean.contains("[REDACTED]"));
    }

    #[test]
    #[ignore = "Requires live network + saved Gemini API key in OS Keyring"]
    fn live_probe_setup_handshake_when_key_present() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let key = crate::providers::keyring::get_provider_secret("gemini")
            .expect("keyring read")
            .expect("gemini key present in keyring");
        let cfg = AppConfig::default();
        let ws = WorkspaceDetail {
            meta: WorkspaceMeta {
                id: "general".into(),
                name: "General".into(),
                goal: String::new(),
                mode: crate::workspaces::WorkspaceMode::General,
                language: "auto".into(),
                updated_at_ms: 0,
            },
            plan_md: String::new(),
            history: Vec::new(),
            todo_done: 0,
            todo_total: 0,
        };
        let desktop = DesktopContext::default();
        let setup = build_live_setup_payload(&cfg, &ws, &desktop);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let url = format!("{BIDI_WS_BASE}?key={}", key.trim());
            let (mut stream, resp) = tokio_tungstenite::connect_async(&url)
                .await
                .map_err(|e| sanitize_ws_error(&e.to_string()))
                .expect("WS connect succeeded");
            println!("WS connected HTTP status: {}", resp.status());
            stream
                .send(Message::Text(setup.to_string().into()))
                .await
                .expect("send setup");
            let frame = tokio::time::timeout(Duration::from_secs(12), stream.next())
                .await
                .expect("setup response timeout")
                .expect("stream yielded frame")
                .expect("ws frame ok");
            match frame {
                Message::Text(t) => {
                    println!("Server Text frame: {t}");
                    let parsed = parse_live_server_message(&t).unwrap();
                    assert!(parsed.setup_complete, "Expected setupComplete, got: {t}");
                }
                Message::Binary(b) => {
                    let s = String::from_utf8_lossy(&b);
                    println!("Server Binary frame: {s}");
                    let parsed = parse_live_server_message(&s).unwrap();
                    assert!(parsed.setup_complete, "Expected setupComplete, got: {s}");
                }
                Message::Close(cf) => {
                    panic!("Server rejected setup with Close frame: {cf:?}");
                }
                other => panic!("Unexpected frame: {other:?}"),
            }
            // Ask a question that triggers a real toolCall -> toolResponse roundtrip and verify
            // gemini-live-1 accepts our toolResponse with zero 1007 disconnect and speaks the result!
            let ask_tool = json!({
                "realtimeInput": { "text": "Use the system_control tool with kind info and topic time, then tell me the time." }
            });
            stream.send(Message::Text(ask_tool.to_string().into())).await.unwrap();
            let mut got_audio = 0usize;
            let mut got_tool_call = false;
            let mut transcript = String::new();
            let deadline = tokio::time::Instant::now() + Duration::from_secs(18);
            while tokio::time::Instant::now() < deadline {
                let Ok(Some(Ok(msg))) = tokio::time::timeout(Duration::from_secs(6), stream.next()).await else {
                    break;
                };
                let txt = match msg {
                    Message::Text(t) => t.to_string(),
                    Message::Binary(b) => String::from_utf8_lossy(&b).to_string(),
                    Message::Close(cf) => panic!("Closed during tool roundtrip: {cf:?}"),
                    _ => continue,
                };
                if let Ok(p) = parse_live_server_message(&txt) {
                    if !p.function_calls.is_empty() {
                        got_tool_call = true;
                        for fc in p.function_calls {
                            println!("Tool call received: {} ({})", fc.name, fc.id);
                            let resp_frame = json!({
                                "toolResponse": {
                                    "functionResponses": [{
                                        "id": fc.id,
                                        "name": fc.name,
                                        "response": { "result": "It is currently 3:18 PM." }
                                    }]
                                }
                            });
                            stream.send(Message::Text(resp_frame.to_string().into())).await.unwrap();
                        }
                    }
                    got_audio += p.audio_chunks.iter().map(|c| c.len()).sum::<usize>();
                    if let Some(t) = p.output_transcript {
                        transcript.push_str(&t);
                    }
                    if got_tool_call && got_audio > 0 && (p.interaction_status.as_deref() == Some("IDLE") || (p.interaction_status.is_none() && p.turn_complete)) {
                        break;
                    }
                }
            }
            println!("Live tool roundtrip ok={got_tool_call}, audio_bytes={got_audio}, transcript={transcript:?}");
            assert!(got_tool_call, "Expected model to invoke tool");
            assert!(got_audio > 0, "Expected real 24 kHz PCM audio bytes after toolResponse");
        });
    }
}
