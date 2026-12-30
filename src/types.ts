/**
 * Shared TypeScript contracts mirroring the Rust backend state machine,
 * configuration schema, asset inventory, and IPC event payloads.
 */

export type ActivationSource = "wake_word" | "push_to_talk" | "preview";

export type ProviderKind = "opencode" | "groq" | "local" | "openai_compatible";

export type SttEngineKind = "offline" | "groq_whisper";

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
  configured_provider_keys: string[];
  browser_bridge: BrowserBridgeStatus;
}

export type AssetFolderKind = "voices" | "models";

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
