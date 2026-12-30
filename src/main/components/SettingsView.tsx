import { useState } from "react";
import { parseReleaseBullets } from "../releaseNotes";
import type {
  AgentAccessMode,
  AppConfig,
  AppSnapshot,
  AssetFolderKind,
  AssetPackKind,
  ConfigPatch,
  DownloadProgressEvent,
  ProviderProfile,
  ProviderTestResult,
  SttEngineKind,
  TtsEngineKind,
  UpdateStatusPayload,
  VoiceShortcut,
} from "../../types";
import { ModelsTab } from "./ModelsTab";
import { ShortcutsTab } from "./ShortcutsTab";

type SettingsTab = "identity" | "models" | "voice" | "shortcuts" | "desktop";

interface SettingsViewProps {
  snapshot: AppSnapshot;
  draft: AppConfig;
  greetingPreview: string;
  showHomeControls: boolean;
  onToggleHomeControls: (show: boolean) => void;
  saving: boolean;
  downloading: boolean;
  downloadProgress: DownloadProgressEvent | null;
  onChangeDraft: (next: AppConfig) => void;
  onApplyPatch: (patch: ConfigPatch, successMsg?: string) => void;
  onToggleWakeWord: (enabled: boolean) => void;
  onDownloadDefaults: () => void;
  onDownloadPack: (pack: AssetPackKind) => void;
  onTestGreeting: () => void;
  onTestShortcut: (id: string, name: string) => void;
  onResetShortcuts: () => void;
  onListProviderModels: (
    providerId: string,
    profileOverride?: ProviderProfile
  ) => Promise<string[]>;
  onSaveProviderApiKey: (providerId: string, apiKey: string) => Promise<void>;
  onClearProviderApiKey: (providerId: string) => Promise<void>;
  onTestProviderConnection: (
    providerId?: string
  ) => Promise<ProviderTestResult>;
  onClearConversation: () => void;
  onOpenFolder: (kind: AssetFolderKind) => void;
  onOpenBrowserExtension: () => void;
  onLaunchJarvisBrowser: () => void;
  onRefreshSnapshot: () => void;
  updateStatus: UpdateStatusPayload | null;
  updateBusy: "check" | "install" | null;
  updateProgress: number | null;
  updateError: string | null;
  onCheckForUpdate: () => void;
  onInstallUpdate: () => void;
  onQuit: () => void;
}

const TABS: { id: SettingsTab; label: string }[] = [
  { id: "identity", label: "Identity" },
  { id: "models", label: "Models" },
  { id: "voice", label: "Voice & Audio" },
  { id: "shortcuts", label: "Shortcuts" },
  { id: "desktop", label: "Desktop & Power" },
];

export function SettingsView({
  snapshot,
  draft,
  greetingPreview,
  showHomeControls,
  onToggleHomeControls,
  saving,
  downloading,
  downloadProgress,
  onChangeDraft,
  onApplyPatch,
  onToggleWakeWord,
  onDownloadDefaults: _onDownloadDefaults,
  onDownloadPack,
  onTestGreeting,
  onTestShortcut,
  onResetShortcuts,
  onListProviderModels,
  onSaveProviderApiKey,
  onClearProviderApiKey,
  onTestProviderConnection,
  onClearConversation,
  onOpenFolder,
  onOpenBrowserExtension,
  onLaunchJarvisBrowser,
  onRefreshSnapshot,
  updateStatus,
  updateBusy,
  updateProgress,
  updateError,
  onCheckForUpdate,
  onInstallUpdate,
  onQuit,
}: SettingsViewProps) {
  const [activeTab, setActiveTab] = useState<SettingsTab>("identity");

  const handleSaveIdentity = (event: React.FormEvent) => {
    event.preventDefault();
    onApplyPatch(
      {
        assistant_name: draft.assistant_name,
        wake_phrase: draft.wake_phrase,
        user_display_name: draft.user_display_name,
        greeting_template: draft.greeting_template,
        push_to_talk_shortcut: draft.push_to_talk_shortcut,
      },
      "Identity settings saved."
    );
  };

  const turnOffShortcut = snapshot.config.shortcuts.find(
    (s) => s.id === "builtin_turn_off"
  );
  const turnOffLabel =
    turnOffShortcut?.phrase || `${draft.assistant_name || "Jarvis"}, turn off`;

  const releaseBullets = parseReleaseBullets(updateStatus?.notes, 4);

  return (
    <div className="settings-page">
      <header className="page-header settings-page-header">
        <div>
          <h1>Settings</h1>
          <p>Configure identity, AI model providers, offline voice, shortcuts, and power.</p>
        </div>

        <div className="settings-header-updater">
          <div className="settings-header-updater-row">
            <span
              className="version-badge"
              title={`Installed release v${snapshot.app_version}`}
            >
              v{snapshot.app_version}
            </span>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={updateBusy !== null}
              onClick={onCheckForUpdate}
            >
              {updateBusy === "check" ? "Checking..." : "Check for Updates"}
            </button>
            {updateStatus?.available && (
              <button
                type="button"
                className="btn btn-primary btn-sm"
                disabled={updateBusy !== null}
                onClick={onInstallUpdate}
              >
                {updateBusy === "install"
                  ? `Updating${updateProgress !== null ? ` ${updateProgress}%` : "..."}`
                  : `Update to v${updateStatus.version ?? "latest"}`}
              </button>
            )}
          </div>
          {updateBusy === "install" && updateProgress !== null ? (
            <div className="settings-header-progress">
              <div className="progress-track">
                <div
                  className="progress-fill"
                  style={{ width: `${updateProgress}%` }}
                />
              </div>
              <span>Updating {updateProgress}%...</span>
            </div>
          ) : updateError ? (
            <span className="update-inline-status warn">{updateError}</span>
          ) : updateStatus?.message ? (
            <span
              className={`update-inline-status ${updateStatus.available ? "ready" : ""}`}
            >
              {updateStatus.message}
            </span>
          ) : null}
        </div>
      </header>

      <nav className="settings-tabs" aria-label="Settings categories">
        {TABS.map((tab) => (
          <button
            key={tab.id}
            type="button"
            className={`settings-tab ${activeTab === tab.id ? "active" : ""}`}
            onClick={() => setActiveTab(tab.id)}
          >
            {tab.label}
          </button>
        ))}
      </nav>

      {/* TAB 1: Identity */}
      {activeTab === "identity" && (
        <form className="settings-section" onSubmit={handleSaveIdentity}>
          <div className="section-title">Assistant Identity</div>
          <div className="settings-list">
            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="assistant-name">Assistant name</label>
                <span>Displayed across the app, tray, and built-in commands.</span>
              </div>
              <input
                id="assistant-name"
                className="input"
                type="text"
                value={draft.assistant_name}
                onChange={(e) =>
                  onChangeDraft({ ...draft, assistant_name: e.target.value })
                }
              />
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="wake-phrase">Wake phrase</label>
                <span>Detected offline on CPU to wake Jarvis from standby.</span>
              </div>
              <input
                id="wake-phrase"
                className="input"
                type="text"
                value={draft.wake_phrase}
                onChange={(e) =>
                  onChangeDraft({ ...draft, wake_phrase: e.target.value })
                }
              />
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="user-name">Your name</label>
                <span>Used in greetings and replies (e.g., Sir or Hady).</span>
              </div>
              <input
                id="user-name"
                className="input"
                type="text"
                value={draft.user_display_name}
                onChange={(e) =>
                  onChangeDraft({ ...draft, user_display_name: e.target.value })
                }
              />
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="greeting-template">Greeting template</label>
                <span>Preview: “{greetingPreview}”</span>
              </div>
              <input
                id="greeting-template"
                className="input input-wide"
                type="text"
                value={draft.greeting_template}
                onChange={(e) =>
                  onChangeDraft({ ...draft, greeting_template: e.target.value })
                }
              />
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="ptt-shortcut">Push-to-talk shortcut label</label>
                <span>
                  Display label only — no global key is bound yet. Trigger manually via the Home core button or system tray → Push-to-Talk (works even when wake-word listening is off).
                </span>
              </div>
              <input
                id="ptt-shortcut"
                className="input"
                type="text"
                value={draft.push_to_talk_shortcut}
                onChange={(e) =>
                  onChangeDraft({
                    ...draft,
                    push_to_talk_shortcut: e.target.value,
                  })
                }
              />
            </div>

            <div className="setting-footer">
              <button type="submit" className="btn btn-primary" disabled={saving}>
                {saving ? "Saving..." : "Save Identity"}
              </button>
            </div>
          </div>
        </form>
      )}

      {/* TAB 2: Models */}
      {activeTab === "models" && (
        <ModelsTab
          snapshot={snapshot}
          saving={saving}
          onApplyPatch={onApplyPatch}
          onListModels={onListProviderModels}
          onSaveApiKey={onSaveProviderApiKey}
          onClearApiKey={onClearProviderApiKey}
          onTestConnection={onTestProviderConnection}
          onClearConversation={onClearConversation}
        />
      )}

      {/* TAB 3: Voice & Audio */}
      {activeTab === "voice" && (
        <section className="settings-section">
          <div className="section-title">Voice &amp; Audio</div>
          <div className="settings-list">
            <div className="setting-row">
              <div className="setting-info">
                <strong>Real-Time Gemini Live Mode (gemini-live-1)</strong>
                <span>
                  Streams 16 kHz mic directly to Google Gemini Live and plays natural 24 kHz human voice (~350 ms latency, 70+ languages, built-in Google Search, async tools, 0 MB local Whisper RAM). Activates automatically whenever Google Gemini is your active provider.
                </span>
              </div>
              <label className="switch">
                <input
                  type="checkbox"
                  checked={draft.live_voice_enabled}
                  onChange={(e) =>
                    onApplyPatch(
                      { live_voice_enabled: e.target.checked },
                      e.target.checked
                        ? "Real-Time Gemini Live Voice enabled."
                        : "Real-Time Gemini Live Voice disabled (using REST + Piper)."
                    )
                  }
                />
                <span className="slider" />
              </label>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="tts-engine-select">Voice engine (All models &amp; Workspaces)</label>
                <span>
                  Choose between Gemini Neural TTS (Fola &amp; 70+ languages including Arabic/German/English — works even when using Groq, OpenCode, or Local Ollama!) or 100% offline Piper (Ryan).
                </span>
              </div>
              <select
                id="tts-engine-select"
                className="select input-wide"
                value={draft.tts_engine}
                onChange={(e) =>
                  onApplyPatch(
                    { tts_engine: e.target.value as TtsEngineKind },
                    e.target.value === "gemini_tts"
                      ? `Switched all models to Gemini Neural Voice (${draft.live_voice_name}).`
                      : "Switched to 100% Offline Piper voice."
                  )
                }
              >
                <option value="gemini_tts">
                  Gemini Neural TTS (Fola · Arabic/EN/DE · All Models)
                </option>
                <option value="piper_offline">
                  Offline Piper (Ryan · 100% Local · No Internet)
                </option>
              </select>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="live-voice-select">Gemini neural voice (Live + All Models)</label>
                <span>Natural neural voice used in Gemini Live Mode AND when Gemini Neural TTS is selected for other models.</span>
              </div>
              <select
                id="live-voice-select"
                className="select"
                value={draft.live_voice_name}
                onChange={(e) =>
                  onApplyPatch(
                    { live_voice_name: e.target.value },
                    `Gemini Live voice set to ${e.target.value}.`
                  )
                }
              >
                {[
                  "Fola",
                  "Puck",
                  "Charon",
                  "Kore",
                  "Fenrir",
                  "Aoede",
                  "Leda",
                  "Orus",
                  "Zephyr",
                ].map((v) => (
                  <option key={v} value={v}>
                    {v === "Fola" ? "Fola (Default)" : v}
                  </option>
                ))}
              </select>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Live Screen Eyes (1 FPS Vision)</strong>
                <span>
                  Opt-in. Streams compact screen frames while Gemini Live is awake so Jarvis can explain or guide you on screen continuously. You can also toggle it anytime from Home.
                </span>
              </div>
              <label className="switch">
                <input
                  type="checkbox"
                  checked={draft.live_screen_vision}
                  onChange={(e) =>
                    onApplyPatch(
                      { live_screen_vision: e.target.checked },
                      e.target.checked
                        ? "Live 1 FPS Screen Eyes enabled."
                        : "Live Screen Eyes turned off."
                    )
                  }
                />
                <span className="slider" />
              </label>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Wake-word listening</strong>
                <span>Opt-in. Microphone stays closed while off.</span>
              </div>
              <label className="switch">
                <input
                  type="checkbox"
                  checked={snapshot.config.wake_word_enabled}
                  onChange={(e) => onToggleWakeWord(e.target.checked)}
                />
                <span className="slider" />
              </label>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="mic-select">Input microphone</label>
                <span>
                  Default automatically follows whatever mic, headset, or input you set in your OS Sound Settings. Pick a device below to override.
                </span>
              </div>
              <select
                id="mic-select"
                className="select"
                value={draft.input_device}
                onChange={(e) =>
                  onApplyPatch(
                    { input_device: e.target.value },
                    e.target.value
                      ? "Switched input microphone."
                      : "Following your OS default input device."
                  )
                }
              >
                <option value="">
                  Follow System Default
                  {snapshot.default_input_device
                    ? ` (${snapshot.default_input_device})`
                    : ""}
                </option>
                {snapshot.input_devices.map((dev) => (
                  <option key={dev.id} value={dev.id}>
                    {dev.name}
                  </option>
                ))}
              </select>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Listen to screen / recording audio</strong>
                <span>
                  Off (recommended): automatically pauses listening while videos, recordings, or media play on your speakers so Jarvis never answers your recordings. Turn On to let Jarvis hear recordings and answer them.
                </span>
              </div>
              <label className="switch">
                <input
                  type="checkbox"
                  checked={snapshot.config.listen_to_desktop_audio}
                  onChange={(e) =>
                    onApplyPatch(
                      { listen_to_desktop_audio: e.target.checked },
                      e.target.checked
                        ? "Jarvis will now listen to screen / recording audio when awake."
                        : "Jarvis will now ignore desktop videos & recordings while awake."
                    )
                  }
                />
                <span className="slider" />
              </label>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="stt-engine-select">Speech recognition (STT)</label>
                <span>
                  Offline Whisper runs locally (uses ~450 MB RAM while awake). Groq Whisper Large v3 Turbo uses 0 MB local STT RAM with much higher English, German &amp; Arabic accuracy
                  {draft.stt_engine === "groq_whisper" &&
                  !snapshot.configured_provider_keys.some((id) =>
                    snapshot.config.providers.some(
                      (p) => p.id === id && p.kind === "groq"
                    )
                  ) ? (
                    <>
                      {" · "}
                      <strong className="status-warn">
                        Add a Groq API key in Settings → Models first
                      </strong>
                    </>
                  ) : (
                    "."
                  )}
                </span>
              </div>
              <select
                id="stt-engine-select"
                className="select input-wide"
                value={draft.stt_engine}
                onChange={(e) =>
                  onApplyPatch(
                    { stt_engine: e.target.value as SttEngineKind },
                    e.target.value === "groq_whisper"
                      ? "Switched STT to Groq Whisper Large v3 Turbo (0 MB local STT RAM)."
                      : "Switched STT to Offline Whisper (100% local)."
                  )
                }
              >
                <option value="offline">Offline Whisper (100% Local)</option>
                <option value="groq_whisper">
                  Groq Whisper Large v3 Turbo (Fast · 0 MB RAM)
                </option>
              </select>
            </div>

            {draft.stt_engine === "offline" &&
              snapshot.configured_provider_keys.some((id) =>
                snapshot.config.providers.some(
                  (p) => p.id === id && p.kind === "groq"
                )
              ) && (
                <div className="setting-row">
                  <div className="setting-info">
                    <strong className="status-ok">
                      Faster &amp; more accurate STT ready (0 MB RAM)
                    </strong>
                    <span>
                      Your Groq API key is already saved. Switching to Groq Whisper frees ~450 MB RAM and fixes most misheard words.
                    </span>
                  </div>
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    disabled={saving}
                    onClick={() =>
                      onApplyPatch(
                        { stt_engine: "groq_whisper" },
                        "Switched to Groq Whisper Large v3 Turbo (0 MB local STT RAM)."
                      )
                    }
                  >
                    Switch to Groq Whisper
                  </button>
                </div>
              )}

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="stt-lang-select">Speech language (STT)</label>
                <span>
                  Auto-detect supports English, German, Arabic &amp; 99 languages on Groq Whisper (offline uses Distil-Whisper small.en).
                </span>
              </div>
              <select
                id="stt-lang-select"
                className="select"
                value={draft.stt_language}
                onChange={(e) =>
                  onApplyPatch(
                    { stt_language: e.target.value },
                    `Speech recognition language set to ${e.target.value === "auto" ? "Auto-detect" : e.target.value.toUpperCase()}.`
                  )
                }
              >
                <option value="auto">Auto-detect (EN + DE + 99 langs)</option>
                <option value="en">English only (en)</option>
                <option value="de">German (de)</option>
                <option value="ar">Arabic (ar)</option>
              </select>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="stt-silence-select">End-of-speech pause</label>
                <span>
                  How long Jarvis waits after you pause before processing (increase if speaking multi-step requests).
                </span>
              </div>
              <select
                id="stt-silence-select"
                className="select"
                value={draft.stt_silence_ms}
                onChange={(e) => {
                  const ms = Number.parseInt(e.target.value, 10) || 1200;
                  onApplyPatch(
                    { stt_silence_ms: ms },
                    `Speech pause timeout set to ${(ms / 1000).toFixed(1)}s.`
                  );
                }}
              >
                <option value={650}>0.65s (Ultra-fast commands)</option>
                <option value={850}>0.85s (Snappy · Default)</option>
                <option value={1200}>1.2s (Balanced multi-task)</option>
                <option value={1600}>1.6s (Long thinking pauses)</option>
              </select>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="voice-select">Offline voice (Piper)</label>
                <span>Auto-discovered from your local voices folder.</span>
              </div>
              <select
                id="voice-select"
                className="select"
                value={draft.active_voice}
                disabled={snapshot.assets.voices.length === 0}
                onChange={(e) =>
                  onApplyPatch(
                    { active_voice: e.target.value },
                    `Selected voice ${e.target.value}.`
                  )
                }
              >
                {snapshot.assets.voices.length === 0 ? (
                  <option value={draft.active_voice}>
                    Not downloaded ({draft.active_voice})
                  </option>
                ) : (
                  snapshot.assets.voices.map((voice) => (
                    <option key={voice.id} value={voice.id}>
                      {voice.name}
                    </option>
                  ))
                )}
              </select>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Wake Word pack (&ldquo;Hey Jarvis&rdquo; · ~12 MB)</strong>
                <span>
                  Status:{" "}
                  <strong className={snapshot.kws_ready ? "status-ok" : "status-warn"}>
                    {snapshot.kws_ready ? "Installed" : "Not installed"}
                  </strong>{" "}
                  · Lightweight OpenWakeWord + ONNX Runtime + Silero VAD (0 MB needed if you only click the orb).
                </span>
              </div>
              <div className="row-actions">
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={downloading}
                  onClick={() => onDownloadPack("wake_lite")}
                >
                  {downloading
                    ? "Downloading..."
                    : snapshot.kws_ready
                      ? "Reinstall"
                      : "Install (~12 MB)"}
                </button>
                <button type="button" className="btn btn-ghost btn-sm" onClick={onTestGreeting}>
                  Test Voice
                </button>
              </div>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Offline Voice pack (Piper Ryan · ~82 MB, optional)</strong>
                <span>
                  Status:{" "}
                  <strong className={snapshot.tts_ready ? "status-ok" : "muted"}>
                    {snapshot.tts_ready ? "Installed" : "Not installed"}
                  </strong>{" "}
                  · Only needed if you want 100% offline speech instead of Gemini Live / Fola Neural TTS.
                </span>
              </div>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={downloading}
                onClick={() => onDownloadPack("offline_voice")}
              >
                {downloading
                  ? "Downloading..."
                  : snapshot.tts_ready
                    ? "Installed"
                    : "Install (~82 MB)"}
              </button>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Offline Speech pack (Whisper tiny.en · ~40 MB on disk, optional)</strong>
                <span>
                  Status:{" "}
                  <strong className={snapshot.assets.stt_ready ? "status-ok" : "muted"}>
                    {snapshot.assets.stt_ready ? "Installed" : "Not installed"}
                  </strong>{" "}
                  · Only needed for 100% offline speech recognition (Gemini Live &amp; Groq Whisper need 0 MB).
                </span>
              </div>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={downloading}
                onClick={() => onDownloadPack("offline_stt")}
              >
                {downloading
                  ? "Downloading..."
                  : snapshot.assets.stt_ready
                    ? "Installed"
                    : "Install"}
              </button>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Custom Wake Phrase pack (Sherpa KWS · optional)</strong>
                <span>
                  Status:{" "}
                  <strong className={snapshot.assets.sherpa_kws_ready ? "status-ok" : "muted"}>
                    {snapshot.assets.sherpa_kws_ready ? "Installed" : "Not installed"}
                  </strong>{" "}
                  · Only needed if you rename &ldquo;Hey Jarvis&rdquo; to a custom wake phrase.
                </span>
              </div>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={downloading}
                onClick={() => onDownloadPack("custom_wake")}
              >
                {downloading
                  ? "Downloading..."
                  : snapshot.assets.sherpa_kws_ready
                    ? "Installed"
                    : "Install"}
              </button>
            </div>

            {downloadProgress && (
              <div className="progress-row">
                <div className="progress-head">
                  <span>{downloadProgress.message}</span>
                  <span>{downloadProgress.percent}%</span>
                </div>
                <div className="progress-track">
                  <div
                    className="progress-fill"
                    style={{ width: `${downloadProgress.percent}%` }}
                  />
                </div>
              </div>
            )}

            <div className="setting-row">
              <div className="setting-info">
                <strong>Asset folders</strong>
                <span>Add custom Piper voices or wake models manually.</span>
              </div>
              <div className="row-actions">
                <button
                  type="button"
                  className="btn btn-ghost"
                  onClick={() => onOpenFolder("voices")}
                >
                  Voices Folder
                </button>
                <button
                  type="button"
                  className="btn btn-ghost"
                  onClick={() => onOpenFolder("models")}
                >
                  Models Folder
                </button>
              </div>
            </div>
          </div>
        </section>
      )}

      {/* TAB 3: Voice Shortcuts */}
      {activeTab === "shortcuts" && (
        <ShortcutsTab
          shortcuts={snapshot.config.shortcuts}
          userDisplayName={draft.user_display_name}
          saving={saving}
          onSaveShortcuts={(next: VoiceShortcut[], msg?: string) =>
            onApplyPatch({ shortcuts: next }, msg)
          }
          onTestShortcut={onTestShortcut}
          onResetDefaults={onResetShortcuts}
        />
      )}

      {/* TAB 4: Desktop & Power */}
      {activeTab === "desktop" && (
        <section className="settings-section">
          <div className="section-title">Autonomous Agent Access &amp; Vision</div>
          <div className="settings-list">
            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="access-mode-select">Agent Access Mode</label>
                <span>
                  {draft.agent_access_mode === "full"
                    ? "Full Access: Jarvis executes browser, files, shell commands, coding, and OS mouse/keyboard steps directly with zero prompts (secrets stay protected; Stop halts anytime)."
                    : "Review Access: Safe browsing, reading, research, and plans run automatically; Jarvis pauses once for approval before editing files, running mutating commands, or posting."}
                </span>
              </div>
              <select
                id="access-mode-select"
                className="select input-wide"
                value={draft.agent_access_mode}
                onChange={(e) =>
                  onApplyPatch(
                    { agent_access_mode: e.target.value as AgentAccessMode },
                    e.target.value === "full"
                      ? "Switched to Full Autonomous Access."
                      : "Switched to Review Access (confirm sensitive actions once)."
                  )
                }
              >
                <option value="review">Review Access (Confirm sensitive steps)</option>
                <option value="full">Full Access (Full PC autonomy)</option>
              </select>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Screen Vision &amp; OS Control</strong>
                <span>
                  Status:{" "}
                  <strong
                    className={
                      snapshot.computer_control.screen_vision_ready &&
                      snapshot.computer_control.os_input_ready
                        ? "status-ok"
                        : "status-warn"
                    }
                  >
                    {snapshot.computer_control.screen_vision_ready &&
                    snapshot.computer_control.os_input_ready
                      ? "Full Vision & OS Control Ready"
                      : "Partial"}
                  </strong>{" "}
                  · {snapshot.computer_control.detail}
                </span>
              </div>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={onRefreshSnapshot}
              >
                Re-check
              </button>
            </div>
          </div>

          <div className="section-title">Browser Eyes &amp; Control</div>
          <div className="settings-list">
            <div className="setting-row">
              <div className="setting-info">
                <strong>Automatic Browser Control (Zero Setup)</strong>
                <span>
                  Status:{" "}
                  <strong
                    className={
                      snapshot.browser_bridge.connected ||
                      snapshot.browser_bridge.cdp_browser_installed
                        ? "status-ok"
                        : "status-warn"
                    }
                  >
                    {snapshot.browser_bridge.connected
                      ? `Connected (${snapshot.browser_bridge.browser ?? "Browser"})`
                      : snapshot.browser_bridge.cdp_browser_installed
                        ? `Auto-ready (${snapshot.browser_bridge.cdp_browser_installed})`
                        : "No Chromium browser found"}
                  </strong>{" "}
                  ·{" "}
                  {snapshot.browser_bridge.cdp_browser_installed
                    ? `No extension needed. Jarvis automatically launches ${snapshot.browser_bridge.cdp_browser_installed} with a persistent Jarvis profile so your logins stay saved and Jarvis can see tabs and click buttons in the same tab.`
                    : "Install Microsoft Edge, Google Chrome, Chromium, or Brave for automatic zero-setup browser control."}
                </span>
              </div>
              <div className="row-actions">
                {snapshot.browser_bridge.cdp_browser_installed && (
                  <button
                    type="button"
                    className="btn btn-primary btn-sm"
                    onClick={onLaunchJarvisBrowser}
                  >
                    {snapshot.browser_bridge.mode === "cdp"
                      ? "Browser Active"
                      : "Launch Browser"}
                  </button>
                )}
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  onClick={onRefreshSnapshot}
                >
                  Refresh
                </button>
              </div>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Optional Firefox Extension</strong>
                <span>
                  Only needed if you prefer controlling Firefox instead of automatic{" "}
                  {snapshot.browser_bridge.cdp_browser_installed ?? "Edge/Chrome"} control (local bridge port{" "}
                  <code>{snapshot.browser_bridge.port}</code>).
                </span>
              </div>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={onOpenBrowserExtension}
              >
                Extension Folder
              </button>
            </div>
          </div>

          <div className="section-title">Desktop &amp; Power</div>
          <div className="settings-list">
            <div className="setting-row">
              <div className="setting-info">
                <strong>Auto-show floating HUD orb on wake</strong>
                <span>
                  Off by default. You can always summon it while awake with your Appear voice command.
                </span>
              </div>
              <label className="switch">
                <input
                  type="checkbox"
                  checked={snapshot.config.floating_orb_enabled}
                  onChange={(e) =>
                    onApplyPatch(
                      { floating_orb_enabled: e.target.checked },
                      e.target.checked
                        ? "Floating HUD orb auto-show enabled."
                        : "Floating HUD orb auto-show turned off."
                    )
                  }
                />
                <span className="slider" />
              </label>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Show quick buttons on Home</strong>
                <span>Off by default for a clean Jarvis HUD.</span>
              </div>
              <label className="switch">
                <input
                  type="checkbox"
                  checked={showHomeControls}
                  onChange={(e) => onToggleHomeControls(e.target.checked)}
                />
                <span className="slider" />
              </label>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <label htmlFor="awake-reminder">Awake reminder (minutes)</label>
                <span>
                  Reminds you to put Jarvis to sleep after staying awake this long (0 = off).
                </span>
              </div>
              <div className="row-actions">
                <input
                  id="awake-reminder"
                  className="input input-small"
                  type="number"
                  min={0}
                  max={720}
                  value={draft.awake_reminder_minutes}
                  onChange={(e) =>
                    onChangeDraft({
                      ...draft,
                      awake_reminder_minutes: Math.max(
                        0,
                        Number.parseInt(e.target.value || "0", 10) || 0
                      ),
                    })
                  }
                />
                <button
                  type="button"
                  className="btn btn-secondary"
                  disabled={saving}
                  onClick={() =>
                    onApplyPatch(
                      { awake_reminder_minutes: draft.awake_reminder_minutes },
                      draft.awake_reminder_minutes === 0
                        ? "Awake reminder disabled."
                        : `Awake reminder set to ${draft.awake_reminder_minutes} minute(s).`
                    )
                  }
                >
                  Save
                </button>
              </div>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Run in background (low-RAM tray mode)</strong>
                <span>
                  Closes the UI WebView completely (~300 MB RAM freed) while keeping voice wake-word and system tray active.
                </span>
              </div>
              <label className="switch">
                <input
                  type="checkbox"
                  checked={snapshot.config.run_in_background}
                  onChange={(e) =>
                    onApplyPatch({ run_in_background: e.target.checked })
                  }
                />
                <span className="slider" />
              </label>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Start on login</strong>
                <span>Launch automatically when you sign in.</span>
              </div>
              <label className="switch">
                <input
                  type="checkbox"
                  checked={snapshot.config.start_on_login}
                  onChange={(e) =>
                    onApplyPatch({ start_on_login: e.target.checked })
                  }
                />
                <span className="slider" />
              </label>
            </div>

            <div className="setting-row">
              <div className="setting-info">
                <strong>Turn off completely</strong>
                <span>
                  Say &ldquo;{turnOffLabel}&rdquo; while awake or click here to exit with zero background process.
                </span>
              </div>
              <button type="button" className="btn btn-danger" onClick={onQuit}>
                Turn Off / Quit
              </button>
            </div>
          </div>

          <div className="section-title">Updates</div>
          <UpdatesSection
            appVersion={snapshot.app_version}
            status={updateStatus}
            releaseBullets={releaseBullets}
            busy={updateBusy}
            progress={updateProgress}
            error={updateError}
            onCheck={onCheckForUpdate}
            onInstall={onInstallUpdate}
          />
        </section>
      )}
    </div>
  );
}

interface UpdatesSectionProps {
  appVersion: string;
  status: UpdateStatusPayload | null;
  releaseBullets: string[];
  busy: "check" | "install" | null;
  progress: number | null;
  error: string | null;
  onCheck: () => void;
  onInstall: () => void;
}

function UpdatesSection({
  appVersion,
  status,
  releaseBullets,
  busy,
  progress,
  error,
  onCheck,
  onInstall,
}: UpdatesSectionProps) {
  return (
    <div className="settings-list">
      <div className="setting-row">
        <div className="setting-info">
          <strong>
            {status?.available
              ? `Update available: v${status.version}`
              : `Jarvis v${appVersion}`}
          </strong>
          <span>
            {status?.message ||
              `Installed v${appVersion}. Jarvis automatically checks GitHub Releases on startup.`}
          </span>
          {error && <span className="status-warn">{error}</span>}
        </div>
        <div className="row-actions">
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            disabled={busy !== null}
            onClick={onCheck}
          >
            {busy === "check" ? "Checking..." : "Check for Updates"}
          </button>
          {status?.available && (
            <button
              type="button"
              className="btn btn-primary btn-sm"
              disabled={busy !== null}
              onClick={onInstall}
            >
              {busy === "install"
                ? `Updating${progress !== null ? ` ${progress}%` : "..."}`
                : "Update & Restart"}
            </button>
          )}
        </div>
      </div>
      {status?.available && releaseBullets.length > 0 && (
        <div className="update-notes-box">
          <strong>What&apos;s new in v{status.version}</strong>
          <ul>
            {releaseBullets.map((item, idx) => (
              <li key={idx}>{item}</li>
            ))}
          </ul>
        </div>
      )}
      {busy === "install" && progress !== null && (
        <div className="progress-row">
          <div className="progress-head">
            <span>Downloading and installing update...</span>
            <span>{progress}%</span>
          </div>
          <div className="progress-track">
            <div className="progress-fill" style={{ width: `${progress}%` }} />
          </div>
        </div>
      )}
    </div>
  );
}
