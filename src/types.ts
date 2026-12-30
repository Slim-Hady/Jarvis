/**
 * Shared TypeScript contracts mirroring the Rust backend state machine,
 * configuration schema, asset inventory, and IPC event payloads.
 */

export type ActivationSource = "wake_word" | "push_to_talk" | "preview";

export type ProviderKind =
  | "opencode"
  | "groq"
  | "gemini"
  | "local"
  | "openai_compatible";

export type SttEngineKind = "offline" | "groq_whisper";

export type TtsEngineKind = "piper_offline" | "gemini_tts";

export type AgentAccessMode = "review" | "full";

export type WorkspaceMode = "general" | "tutor" | "project";

export interface WorkspaceMeta {
  id: string;
  name: string;
  goal: string;
  mode: WorkspaceMode;
  language: string;
  updated_at_ms: number;
}

export interface WorkspaceSummary {
  meta: WorkspaceMeta;
  todo_done: number;
  todo_total: number;
  message_count: number;
}

export interface MemoryEntry {
  role: string;
  content: string;
  actions: string[];
}

export interface WorkspaceDetail {
  meta: WorkspaceMeta;
  plan_md: string;
  history: MemoryEntry[];
  todo_done: number;
  todo_total: number;
}

export interface ProviderProfile {
  id: string;
  name: string;
  kind: ProviderKind;
  base_url: string;
  model: string;
  remote: boolean;
}

export interface ProviderTestResult {
  ok: boolean;
  provider: string;
  model: string;
  latency_ms: number;
  reply: string;
  detail: string;
}

export type AssistantState =
  | { kind: "sleeping" }
  | { kind: "listening"; source: ActivationSource; greeting: string }
  | { kind: "thinking"; note: string | null }
  | { kind: "idea"; message: string }
  | { kind: "no_idea"; reason: string }
  | { kind: "speaking"; text: string }
  | { kind: "error"; message: string };

export type BuiltinAction =
  | "show_hud"
  | "hide_hud"
  | "open_main_window"
  | "sleep"
  | "turn_off";

export type ShortcutAction =
  | { type: "builtin"; action: BuiltinAction }
  | { type: "open_app"; command: string; args?: string[] }
  | { type: "close_app"; process_name: string }
  | { type: "open_url"; url: string }
  | { type: "shell_command"; command: string };

export interface VoiceShortcut {
  id: string;
  name: string;
  phrase: string;
  action: ShortcutAction;
  reply_template: string;
  enabled: boolean;
  builtin: boolean;
}

export interface AppConfig {
  assistant_name: string;
  wake_phrase: string;
  user_display_name: string;
  greeting_template: string;
  wake_word_enabled: boolean;
  run_in_background: boolean;
  start_on_login: boolean;
  push_to_talk_shortcut: string;
  active_voice: string;
  input_device: string;
  floating_orb_enabled: boolean;
  awake_reminder_minutes: number;
  orb_size: number;
  orb_x: number | null;
  orb_y: number | null;
  shortcuts: VoiceShortcut[];
  providers: ProviderProfile[];
  active_provider_id: string;
  stt_engine: SttEngineKind;
  stt_silence_ms: number;
  stt_language: string;
  active_workspace_id: string;
  speak_workspace_replies: boolean;
  agent_access_mode: AgentAccessMode;
  live_voice_enabled: boolean;
  live_voice_name: string;
  live_screen_vision: boolean;
  tts_engine: TtsEngineKind;
  listen_to_desktop_audio: boolean;
  last_seen_version: string;
  thinking_level: string;
}

export interface OrbGeometry {
  x: number;
  y: number;
  size: number;
  layer_shell: boolean;
}

export type ConfigPatch = Partial<AppConfig>;

export interface VoicePack {
  id: string;
  name: string;
  onnx_path: string;
  config_path: string;
  sample_rate: number;
}

export interface KwsModelStatus {
  ready: boolean;
  model_dir: string;
  missing_files: string[];
  runtime_available: boolean;
  detail: string;
}

export interface AssetsInventory {
  voices: VoicePack[];
  kws: KwsModelStatus;
  oww_ready: boolean;
  sherpa_kws_ready: boolean;
  stt_ready: boolean;
  vad_ready: boolean;
  voices_dir: string;
  models_dir: string;
}

export interface InputDevice {
  id: string;
  name: string;
}

export interface BrowserBridgeStatus {
  connected: boolean;
  browser: string | null;
  port: number;
  extension_dir: string;
  mode: string;
  cdp_browser_installed: string | null;
}

export interface ComputerControlStatus {
  screen_vision_ready: boolean;
  os_input_ready: boolean;
  screen_width: number;
  screen_height: number;
  detail: string;
}

export type JobStatus =
  | "running"
  | "waiting_approval"
  | "completed"
  | "failed"
  | "cancelled";

export interface JobStep {
  index: number;
  label: string;
  status: string;
  detail: string;
  elapsed_ms: number;
}

export interface PendingApproval {
  job_id: string;
  step_index: number;
  summary: string;
}

export interface JobSnapshot {
  id: string;
  goal: string;
  status: JobStatus;
  steps: JobStep[];
  pending_approval: PendingApproval | null;
  final_reply: string | null;
  error: string | null;
  started_at_ms: number;
  elapsed_ms: number;
}

export interface LiveVoiceStatus {
  connected: boolean;
  model: string;
  voice: string;
  screen_vision: boolean;
  detail: string;
}

export interface UpdateStatusPayload {
  available: boolean;
  version: string | null;
  current_version: string;
  notes: string | null;
  message: string;
  can_auto_install: boolean;
  download_url: string | null;
}

export interface AppSnapshot {
  state: AssistantState;
  config: AppConfig;
  assets: AssetsInventory;
  config_warning: string | null;
  mic_active: boolean;
  tts_ready: boolean;
  kws_ready: boolean;
  input_devices: InputDevice[];
  default_input_device: string | null;
  configured_provider_keys: string[];
  browser_bridge: BrowserBridgeStatus;
  computer_control: ComputerControlStatus;
  active_job: JobSnapshot | null;
  live_voice: LiveVoiceStatus;
  app_version: string;
  pending_update: UpdateStatusPayload | null;
}

export type AssetFolderKind = "voices" | "models";
export type AssetPackKind =
  | "wake_lite"
  | "offline_voice"
  | "offline_stt"
  | "custom_wake";

export interface DownloadProgressEvent {
  asset: string;
  status: string;
  downloaded_bytes: number;
  total_bytes: number | null;
  percent: number;
  message: string;
}

export interface SttTranscriptEvent {
  text: string;
  matched: boolean;
}

export interface AssistantActivityEvent {
  heard: string;
  reply: string;
  actions: string[];
  errors: string[];
}

export const ASSISTANT_STATE_EVENT = "assistant:state";
export const CONFIG_UPDATED_EVENT = "config:updated";
export const DOWNLOAD_PROGRESS_EVENT = "assets:download-progress";
export const STT_TRANSCRIPT_EVENT = "stt:transcript";
export const ASSISTANT_ACTIVITY_EVENT = "assistant:activity";
export const WORKSPACE_UPDATED_EVENT = "workspace:updated";
export const JOB_UPDATED_EVENT = "job:updated";
export const LIVE_STATUS_EVENT = "live:status";
export const UPDATE_AVAILABLE_EVENT = "update:available";
export const UPDATE_PROGRESS_EVENT = "update:progress";

export function formatGreetingPreview(
  template: string,
  userDisplayName: string,
  assistantName: string
): string {
  const user = userDisplayName.trim() || "Sir";
  const assistant = assistantName.trim() || "Jarvis";
  return template.replace("{user}", user).replace("{assistant}", assistant);
}

export function stateDisplayLabel(state: AssistantState): string {
  switch (state.kind) {
    case "sleeping":
      return "Standby";
    case "listening":
      return "Listening";
    case "thinking":
      return "Processing";
    case "idea":
      return "Ready";
    case "no_idea":
      return "Attention";
    case "speaking":
      return "Speaking";
    case "error":
      return "Error";
  }
}
