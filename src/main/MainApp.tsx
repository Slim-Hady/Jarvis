import { useState } from "react";
import { formatGreetingPreview } from "../types";
import { HomeHud } from "./components/HomeHud";
import { SettingsView } from "./components/SettingsView";
import { Sidebar, type NavTab } from "./components/Sidebar";
import { WorkspacesView } from "./components/WorkspacesView";
import { getHighlightsForVersion, parseReleaseBullets } from "./releaseNotes";
import { useJarvisRuntime } from "./useJarvisRuntime";
import "./main.css";

/**
 * Control Workspace (`main` window) shell.
 * Supports collapsing the sidebar for a distraction-free Iron Man HUD view.
 */
export function MainApp() {
  const [activeTab, setActiveTab] = useState<NavTab>("home");
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [showHomeControls, setShowHomeControls] = useState(false);
  const [whatsNewDismissed, setWhatsNewDismissed] = useState(false);
  const rt = useJarvisRuntime();

  if (!rt.snapshot || !rt.draft) {
    return (
      <div className="loading-screen">
        <span className="loading-dot" />
        <span>Initializing...</span>
      </div>
    );
  }

  const greetingPreview = formatGreetingPreview(
    rt.draft.greeting_template,
    rt.draft.user_display_name,
    rt.draft.assistant_name
  );

  const activeProvider = rt.snapshot.config.providers.find(
    (p) => p.id === rt.snapshot?.config.active_provider_id
  );
  const liveModeAvailable = Boolean(
    rt.snapshot.config.live_voice_enabled &&
      activeProvider?.kind === "gemini" &&
      rt.snapshot.configured_provider_keys.includes(activeProvider.id)
  );
  const showWhatsNew =
    !whatsNewDismissed &&
    Boolean(rt.snapshot.app_version) &&
    rt.snapshot.config.last_seen_version !== rt.snapshot.app_version;
  const currentHighlights = getHighlightsForVersion(rt.snapshot.app_version);
  const pendingNotesBullets = parseReleaseBullets(rt.updateStatus?.notes, 3);

  const handleCloseWhatsNew = () => {
    setWhatsNewDismissed(true);
    if (rt.snapshot) {
      void rt.applyPatch({ last_seen_version: rt.snapshot.app_version });
    }
  };

  return (
    <div className="app-shell">
      {sidebarOpen && (
        <Sidebar
          assistantName={rt.snapshot.config.assistant_name}
          appVersion={rt.snapshot.app_version}
          activeWorkspaceName={rt.activeWorkspace?.meta.name ?? "General"}
          state={rt.snapshot.state}
          micActive={rt.snapshot.mic_active}
          activeTab={activeTab}
          updateStatus={rt.updateStatus}
          updateBusy={rt.updateBusy}
          updateProgress={rt.updateProgress}
          onSelectTab={setActiveTab}
          onCloseSidebar={() => setSidebarOpen(false)}
          onInstallUpdate={() => void rt.installUpdate()}
          onQuit={() => void rt.quitApp()}
        />
      )}

      <main className="content">
        {!sidebarOpen && (
          <div className="content-toolbar">
            <button
              type="button"
              className="icon-btn"
              onClick={() => setSidebarOpen(true)}
              title="Open sidebar"
              aria-label="Open sidebar"
            >
              <svg
                viewBox="0 0 24 24"
                width="16"
                height="16"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.8"
              >
                <rect x="3" y="4" width="18" height="16" rx="2" />
                <line x1="9" y1="4" x2="9" y2="20" />
              </svg>
            </button>
          </div>
        )}

        {rt.updateStatus?.available && !rt.updateBannerDismissed && (
          <div className="update-banner" role="status">
            <div className="update-banner-body">
              <div className="update-banner-text">
                <strong>
                  Update available: v{rt.updateStatus.version ?? "latest"}
                </strong>
                <span>
                  Installed v{rt.snapshot.app_version} — click Update to install and restart automatically.
                </span>
              </div>
              <div className="update-banner-actions">
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  disabled={rt.updateBusy !== null}
                  onClick={() => void rt.installUpdate()}
                >
                  {rt.updateBusy === "install"
                    ? `Updating${rt.updateProgress !== null ? ` ${rt.updateProgress}%` : "..."}`
                    : "Update & Restart"}
                </button>
                <button
                  type="button"
                  className="notice-close"
                  onClick={rt.dismissUpdateBanner}
                  aria-label="Dismiss update banner"
                >
                  ×
                </button>
              </div>
            </div>
            {pendingNotesBullets.length > 0 && (
              <ul className="update-banner-notes">
                {pendingNotesBullets.map((item, idx) => (
                  <li key={idx}>{item}</li>
                ))}
              </ul>
            )}
            {rt.updateBusy === "install" && rt.updateProgress !== null && (
              <div className="progress-track update-banner-progress">
                <div
                  className="progress-fill"
                  style={{ width: `${rt.updateProgress}%` }}
                />
              </div>
            )}
          </div>
        )}

        {rt.snapshot.config_warning && (
          <div className="notice notice-warn">{rt.snapshot.config_warning}</div>
        )}

        {rt.notice && (
          <div className={`notice notice-${rt.notice.tone}`}>
            <span>{rt.notice.text}</span>
            <button
              type="button"
              className="notice-close"
              onClick={rt.dismissNotice}
              aria-label="Dismiss"
            >
              ×
            </button>
          </div>
        )}

        {activeTab === "home" ? (
          <HomeHud
            state={rt.snapshot.state}
            wakeWordEnabled={rt.snapshot.config.wake_word_enabled}
            wakePhrase={rt.snapshot.config.wake_phrase}
            pushToTalkShortcut={rt.draft.push_to_talk_shortcut}
            showControls={showHomeControls}
            needsModels={!rt.snapshot.kws_ready}
            downloading={rt.downloading}
            downloadProgress={rt.downloadProgress}
            lastHeard={rt.lastHeard}
            lastActivity={rt.lastActivity}
            activeJob={rt.activeJob}
            liveVoice={rt.liveVoice}
            liveModeAvailable={liveModeAvailable}
            liveScreenVision={rt.snapshot.config.live_screen_vision}
            accessMode={rt.snapshot.config.agent_access_mode}
            onChangeAccessMode={(mode) =>
              void rt.applyPatch(
                { agent_access_mode: mode },
                mode === "full"
                  ? "Switched to Full Autonomous Access."
                  : "Switched to Review Access."
              )
            }
            onToggleScreenVision={(enabled) =>
              void rt.applyPatch(
                { live_screen_vision: enabled },
                enabled
                  ? "Smart Screen Eyes active — Jarvis watches only when your screen changes."
                  : "Screen Eyes turned off."
              )
            }
            onTalk={() => void rt.triggerPushToTalk()}
            onStop={() => void rt.stopAssistant()}
            onApproveJobAction={(jobId, approved) =>
              void rt.approveAgentAction(jobId, approved)
            }
            onCancelJob={() => void rt.cancelActiveJob()}
            onToggleWakeWord={(enabled) => void rt.toggleWakeWord(enabled)}
            onDownloadDefaults={() => void rt.downloadDefaults()}
          />
        ) : activeTab === "workspaces" ? (
          <WorkspacesView
            state={rt.snapshot.state}
            assistantName={rt.snapshot.config.assistant_name}
            workspaces={rt.workspaces}
            activeWorkspace={rt.activeWorkspace}
            activeJob={rt.activeJob}
            accessMode={rt.snapshot.config.agent_access_mode}
            speakReplies={rt.snapshot.config.speak_workspace_replies}
            saving={rt.saving}
            onSelectWorkspace={(id) => void rt.selectWorkspace(id)}
            onCreateWorkspace={rt.createWorkspace}
            onUpdatePlan={(id, md) => void rt.updateWorkspacePlan(id, md)}
            onToggleTodo={(id, idx) => void rt.toggleWorkspaceTodo(id, idx)}
            onDeleteWorkspace={(id) => void rt.deleteWorkspace(id)}
            onClearHistory={(id) => void rt.clearWorkspaceHistory(id)}
            onToggleSpeakReplies={(speak) =>
              void rt.applyPatch({ speak_workspace_replies: speak })
            }
            onSendMessage={(text, speak) =>
              void rt.sendUserMessage(text, speak)
            }
            onChangeAccessMode={(mode) =>
              void rt.applyPatch(
                { agent_access_mode: mode },
                mode === "full"
                  ? "Switched to Full Autonomous Access."
                  : "Switched to Review Access."
              )
            }
            onApproveJobAction={(jobId, approved) =>
              void rt.approveAgentAction(jobId, approved)
            }
            onCancelJob={() => void rt.cancelActiveJob()}
            onTalk={() => void rt.triggerPushToTalk()}
            onStop={() => void rt.stopAssistant()}
          />
        ) : (
          <SettingsView
            snapshot={rt.snapshot}
            draft={rt.draft}
            greetingPreview={greetingPreview}
            showHomeControls={showHomeControls}
            onToggleHomeControls={setShowHomeControls}
            saving={rt.saving}
            downloading={rt.downloading}
            downloadProgress={rt.downloadProgress}
            onChangeDraft={rt.setDraft}
            onApplyPatch={(patch, msg) => void rt.applyPatch(patch, msg)}
            onToggleWakeWord={(enabled) => void rt.toggleWakeWord(enabled)}
            onDownloadDefaults={() => void rt.downloadDefaults()}
            onDownloadPack={(pack) => void rt.downloadPack(pack)}
            onTestGreeting={() => void rt.testGreeting(greetingPreview)}
            onTestShortcut={(id, name) => void rt.testShortcut(id, name)}
            onResetShortcuts={() => void rt.resetDefaultShortcuts()}
            onListProviderModels={rt.listProviderModels}
            onSaveProviderApiKey={rt.saveProviderApiKey}
            onClearProviderApiKey={rt.clearProviderApiKey}
            onTestProviderConnection={rt.testProviderConnection}
            onClearConversation={() => void rt.clearConversation()}
            onOpenFolder={(kind) => void rt.openAssetsFolder(kind)}
            onOpenBrowserExtension={() => void rt.openBrowserExtensionFolder()}
            onLaunchJarvisBrowser={() => void rt.launchJarvisBrowser()}
            onRefreshSnapshot={() => void rt.reload()}
            updateStatus={rt.updateStatus}
            updateBusy={rt.updateBusy}
            updateProgress={rt.updateProgress}
            updateError={rt.updateError}
            onCheckForUpdate={() => void rt.checkForUpdate(true)}
            onInstallUpdate={() => void rt.installUpdate()}
            onQuit={() => void rt.quitApp()}
          />
        )}
      </main>

      {showWhatsNew && (
        <div className="whats-new-backdrop" role="dialog" aria-modal="true" aria-label={`What's new in Jarvis v${rt.snapshot.app_version}`}>
          <div className="whats-new-modal">
            <div className="whats-new-head">
              <div>
                <span className="whats-new-pill">UPDATED TO v{rt.snapshot.app_version}</span>
                <h2>What&apos;s New in {rt.snapshot.config.assistant_name}</h2>
              </div>
              <button
                type="button"
                className="notice-close"
                onClick={handleCloseWhatsNew}
                aria-label="Close what's new"
              >
                ×
              </button>
            </div>
            <ul className="whats-new-list">
              {currentHighlights.map((item, idx) => (
                <li key={idx}>
                  <strong>{item.title}</strong>
                  <span>{item.detail}</span>
                </li>
              ))}
            </ul>
            <div className="whats-new-footer">
              <button
                type="button"
                className="btn btn-primary"
                onClick={handleCloseWhatsNew}
              >
                Got it
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
