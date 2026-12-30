import { useState } from "react";
import type {
  AppConfig,
  AppSnapshot,
  AssetFolderKind,
  ConfigPatch,
  DownloadProgressEvent,
  VoiceShortcut,
} from "../../types";
import { ShortcutsTab } from "./ShortcutsTab";

type SettingsTab = "identity" | "voice" | "shortcuts" | "desktop";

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
  onTestGreeting: () => void;
  onTestShortcut: (id: string, name: string) => void;
  onResetShortcuts: () => void;
  onOpenFolder: (kind: AssetFolderKind) => void;
  onQuit: () => void;
}

const TABS: { id: SettingsTab; label: string }[] = [
  { id: "identity", label: "Identity" },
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
  onDownloadDefaults,
  onTestGreeting,
  onTestShortcut,
  onResetShortcuts,
  onOpenFolder,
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

  return (
    <div className="settings-page">
      <header className="page-header">
        <h1>Settings</h1>
        <p>Configure identity, offline voice, fast voice shortcuts, and power.</p>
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
                <label htmlFor="ptt-shortcut">Push-to-talk shortcut</label>
                <span>Works even when wake-word listening is off.</span>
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

      {/* TAB 2: Voice & Audio */}
      {activeTab === "voice" && (
        <section className="settings-section">
          <div className="section-title">Voice &amp; Audio</div>
          <div className="settings-list">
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
                <span>Choose which microphone listens for your voice.</span>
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
                      : "Using system default microphone."
                  )
                }
              >
                <option value="">System Default</option>
                {snapshot.input_devices.map((dev) => (
                  <option key={dev.id} value={dev.id}>
                    {dev.name}
                  </option>
                ))}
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
                <strong>Offline models</strong>
                <span>
                  Wake model:{" "}
                  <strong className={snapshot.kws_ready ? "status-ok" : "status-warn"}>
                    {snapshot.kws_ready ? "Ready" : "Not downloaded"}
                  </strong>{" "}
                  · {snapshot.assets.kws.detail}
                </span>
              </div>
              <div className="row-actions">
                <button
                  type="button"
                  className="btn btn-secondary"
                  disabled={downloading}
                  onClick={onDownloadDefaults}
                >
                  {downloading ? "Downloading..." : "Download Defaults"}
                </button>
                <button type="button" className="btn btn-ghost" onClick={onTestGreeting}>
                  Test Voice
                </button>
              </div>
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
                <strong>Run in background</strong>
                <span>Keep running in system tray when closing this window.</span>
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
        </section>
      )}
    </div>
  );
}
