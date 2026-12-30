import { useState } from "react";
import { formatGreetingPreview } from "../types";
import { HomeHud } from "./components/HomeHud";
import { SettingsView } from "./components/SettingsView";
import { Sidebar, type NavTab } from "./components/Sidebar";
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

  return (
    <div className="app-shell">
      {sidebarOpen && (
        <Sidebar
          assistantName={rt.snapshot.config.assistant_name}
          state={rt.snapshot.state}
          micActive={rt.snapshot.mic_active}
          activeTab={activeTab}
          onSelectTab={setActiveTab}
          onCloseSidebar={() => setSidebarOpen(false)}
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
            needsModels={!rt.snapshot.kws_ready || !rt.snapshot.tts_ready}
            downloading={rt.downloading}
            downloadProgress={rt.downloadProgress}
            lastHeard={rt.lastHeard}
            lastActivity={rt.lastActivity}
            onTalk={() => void rt.triggerPushToTalk()}
            onStop={() => void rt.stopAssistant()}
            onToggleWakeWord={(enabled) => void rt.toggleWakeWord(enabled)}
            onDownloadDefaults={() => void rt.downloadDefaults()}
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
            onRefreshSnapshot={() => void rt.reload()}
            onQuit={() => void rt.quitApp()}
          />
        )}
      </main>
    </div>
  );
}
