import type {
  AssistantActivityEvent,
  AssistantState,
  DownloadProgressEvent,
  SttTranscriptEvent,
} from "../../types";
import { JarvisOrb } from "../../components/JarvisOrb";

interface HomeHudProps {
  state: AssistantState;
  wakeWordEnabled: boolean;
  wakePhrase: string;
  pushToTalkShortcut: string;
  showControls: boolean;
  needsModels: boolean;
  downloading: boolean;
  downloadProgress: DownloadProgressEvent | null;
  lastHeard: SttTranscriptEvent | null;
  lastActivity: AssistantActivityEvent | null;
  onTalk: () => void;
  onStop: () => void;
  onToggleWakeWord: (enabled: boolean) => void;
  onDownloadDefaults: () => void;
}

function getHudCopy(
  state: AssistantState,
  wakeWordEnabled: boolean,
  wakePhrase: string,
  shortcut: string
): { headline: string; subtitle: string } {
  switch (state.kind) {
    case "sleeping":
      return {
        headline: "STANDBY",
        subtitle: wakeWordEnabled
          ? `Say "${wakePhrase}" or click the core to wake`
          : `Click the core or press ${shortcut} to talk`,
      };
    case "listening":
      return { headline: "LISTENING", subtitle: state.greeting };
    case "thinking":
      return { headline: "PROCESSING", subtitle: state.note ?? "Thinking..." };
    case "idea":
      return { headline: "READY", subtitle: state.message };
    case "speaking":
      return { headline: "SPEAKING", subtitle: state.text };
    case "no_idea":
      return { headline: "ATTENTION", subtitle: state.reason };
    case "error":
      return { headline: "ATTENTION", subtitle: state.message };
  }
}

export function HomeHud({
  state,
  wakeWordEnabled,
  wakePhrase,
  pushToTalkShortcut,
  showControls,
  needsModels,
  downloading,
  downloadProgress,
  lastHeard,
  lastActivity,
  onTalk,
  onStop,
  onToggleWakeWord,
  onDownloadDefaults,
}: HomeHudProps) {
  const isActive = state.kind !== "sleeping";
  const { headline, subtitle } = getHudCopy(
    state,
    wakeWordEnabled,
    wakePhrase,
    pushToTalkShortcut
  );

  return (
    <section className="home-stage">
      <JarvisOrb
        state={state}
        size={272}
        onClick={isActive ? onStop : onTalk}
        title={isActive ? "Click to stop" : "Click to wake"}
      />

      <div className="hud-readout">
        <div className="hud-state">{headline}</div>
        <p className="hud-greeting">{subtitle}</p>
        {isActive && lastHeard && (
          <div className={`hud-heard ${lastHeard.matched ? "matched" : ""}`}>
            Heard: &ldquo;{lastHeard.text}&rdquo;
          </div>
        )}
        {isActive &&
          lastActivity &&
          (lastActivity.actions.length > 0 || lastActivity.errors.length > 0) && (
            <div className="hud-actions-list">
              {lastActivity.actions.map((act, i) => (
                <span key={`ok-${i}`} className="hud-action-chip ok">
                  ✓ {act}
                </span>
              ))}
              {lastActivity.errors.map((err, i) => (
                <span key={`err-${i}`} className="hud-action-chip err">
                  ✕ {err}
                </span>
              ))}
            </div>
          )}
      </div>

      {showControls && (
        <div className="home-controls">
          <button type="button" className="btn btn-primary" onClick={onTalk}>
            Talk · {pushToTalkShortcut}
          </button>

          {isActive && (
            <button type="button" className="btn btn-ghost" onClick={onStop}>
              Stop
            </button>
          )}

          <button
            type="button"
            className={`btn btn-pill ${wakeWordEnabled ? "pill-active" : ""}`}
            onClick={() => onToggleWakeWord(!wakeWordEnabled)}
          >
            <span className={`mini-dot ${wakeWordEnabled ? "on" : ""}`} />
            Wake Word: {wakeWordEnabled ? "On" : "Off"}
          </button>
        </div>
      )}

      {(needsModels || downloading) && (
        <div className="home-setup">
          <div className="home-setup-row">
            <div className="home-setup-info">
              <strong>Offline voice &amp; wake model needed</strong>
              <span>Download Ryan voice (~63 MB) &amp; CPU wake-word (~15 MB)</span>
            </div>
            <button
              type="button"
              className="btn btn-secondary"
              disabled={downloading}
              onClick={onDownloadDefaults}
            >
              {downloading ? "Downloading..." : "Download"}
            </button>
          </div>

          {downloading && downloadProgress && (
            <div className="home-setup-progress">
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
        </div>
      )}
    </section>
  );
}
