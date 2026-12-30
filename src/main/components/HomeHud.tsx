import type {
  AgentAccessMode,
  AssistantActivityEvent,
  AssistantState,
  DownloadProgressEvent,
  JobSnapshot,
  LiveVoiceStatus,
  SttTranscriptEvent,
} from "../../types";
import { JarvisOrb } from "../../components/JarvisOrb";
import { JobActivityCard } from "./JobActivityCard";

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
  activeJob: JobSnapshot | null;
  liveVoice: LiveVoiceStatus | null;
  liveModeAvailable: boolean;
  liveScreenVision: boolean;
  accessMode: AgentAccessMode;
  onChangeAccessMode: (mode: AgentAccessMode) => void;
  onToggleScreenVision: (enabled: boolean) => void;
  onTalk: () => void;
  onStop: () => void;
  onApproveJobAction: (jobId: string, approved: boolean) => void;
  onCancelJob: () => void;
  onToggleWakeWord: (enabled: boolean) => void;
  onDownloadDefaults: () => void;
}

function getHudCopy(
  state: AssistantState,
  wakeWordEnabled: boolean,
  wakePhrase: string,
  _shortcut: string
): { headline: string; subtitle: string } {
  switch (state.kind) {
    case "sleeping":
      return {
        headline: "STANDBY",
        subtitle: wakeWordEnabled
          ? `Say "${wakePhrase}" or click the core to wake`
          : "Click the core to talk, or use Tray → Push-to-Talk",
      };
    case "listening":
      return { headline: "LISTENING", subtitle: state.greeting };
    case "thinking":
      return { headline: "PROCESSING", subtitle: "Working on your request..." };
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
  activeJob,
  liveVoice,
  liveModeAvailable,
  liveScreenVision,
  accessMode,
  onChangeAccessMode,
  onToggleScreenVision,
  onTalk,
  onStop,
  onApproveJobAction,
  onCancelJob,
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

  const jobCardVisible = Boolean(
    activeJob &&
      (activeJob.status === "running" ||
        activeJob.status === "waiting_approval" ||
        activeJob.steps.length > 0 ||
        activeJob.error)
  );
  const heardMatchesJob =
    jobCardVisible &&
    Boolean(
      lastHeard &&
        activeJob &&
        lastHeard.text.trim().toLowerCase() === activeJob.goal.trim().toLowerCase()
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
        {(liveModeAvailable || liveVoice?.connected) && (
          <div className="hud-live-bar">
            <span
              className={`live-pill ${liveVoice?.connected ? "live-connected" : ""}`}
              title={liveVoice?.detail || "Real-Time Gemini Live Voice"}
            >
              <span className={`mini-dot ${liveVoice?.connected ? "on" : ""}`} />
              {liveVoice?.connected
                ? `Gemini Live · ${liveVoice.voice}`
                : `Gemini Live Ready · ${liveVoice?.voice || "Fola"}`}
            </span>
            <button
              type="button"
              className={`live-screen-btn ${liveScreenVision ? "active" : ""}`}
              onClick={() => onToggleScreenVision(!liveScreenVision)}
              title="Low-power adaptive screen vision during Gemini Live (captures only when screen changes; off by default to keep CPU cool)"
            >
              <span className={`mini-dot ${liveScreenVision ? "on" : ""}`} />
              Screen Eyes: {liveScreenVision ? "Smart On" : "Off"}
            </button>
          </div>
        )}
        {isActive && lastHeard && !heardMatchesJob && (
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

      <JobActivityCard
        job={activeJob}
        accessMode={accessMode}
        onChangeAccessMode={onChangeAccessMode}
        onApprove={onApproveJobAction}
        onCancel={onCancelJob}
      />

      {showControls && (
        <div className="home-controls">
          <button type="button" className="btn btn-primary" onClick={onTalk}>
            Talk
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
              <strong>Optional: Hands-free Wake Word (&ldquo;Hey Jarvis&rdquo;)</strong>
              <span>
                Tiny ~12 MB wake pack — or just click the orb to talk right now with 0 MB download.
              </span>
            </div>
            <button
              type="button"
              className="btn btn-secondary"
              disabled={downloading}
              onClick={onDownloadDefaults}
            >
              {downloading ? "Downloading..." : "Install (~12 MB)"}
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
