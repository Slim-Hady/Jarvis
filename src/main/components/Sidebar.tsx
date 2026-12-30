import {
  stateDisplayLabel,
  type AssistantState,
  type UpdateStatusPayload,
} from "../../types";

export type NavTab = "home" | "workspaces" | "settings";

interface SidebarProps {
  assistantName: string;
  appVersion: string;
  activeWorkspaceName: string;
  state: AssistantState;
  micActive: boolean;
  activeTab: NavTab;
  updateStatus: UpdateStatusPayload | null;
  updateBusy: "check" | "install" | null;
  updateProgress: number | null;
  onSelectTab: (tab: NavTab) => void;
  onCloseSidebar: () => void;
  onInstallUpdate: () => void;
  onQuit: () => void;
}

export function Sidebar({
  assistantName,
  appVersion,
  activeWorkspaceName,
  state,
  micActive,
  activeTab,
  updateStatus,
  updateBusy,
  updateProgress,
  onSelectTab,
  onCloseSidebar,
  onInstallUpdate,
  onQuit,
}: SidebarProps) {
  return (
    <aside className="sidebar">
      <div className="sidebar-top">
        <div className="brand">
          <span className={`brand-dot state-dot-${state.kind}`} />
          <span className="brand-name">{assistantName}</span>
        </div>

        <button
          type="button"
          className="icon-btn"
          onClick={onCloseSidebar}
          title="Collapse sidebar"
          aria-label="Collapse sidebar"
        >
          <svg
            viewBox="0 0 24 24"
            width="15"
            height="15"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
          >
            <rect x="3" y="4" width="18" height="16" rx="2" />
            <line x1="9" y1="4" x2="9" y2="20" />
          </svg>
        </button>
      </div>

      <nav className="nav">
        <button
          type="button"
          className={`nav-item ${activeTab === "home" ? "active" : ""}`}
          onClick={() => onSelectTab("home")}
        >
          <svg
            viewBox="0 0 24 24"
            width="16"
            height="16"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
          >
            <circle cx="12" cy="12" r="9" />
            <circle cx="12" cy="12" r="3" />
          </svg>
          <span>Home</span>
        </button>

        <button
          type="button"
          className={`nav-item ${activeTab === "workspaces" ? "active" : ""}`}
          onClick={() => onSelectTab("workspaces")}
        >
          <svg
            viewBox="0 0 24 24"
            width="16"
            height="16"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
          >
            <path d="M4 5a2 2 0 0 1 2-2h5l2 2h5a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z" />
            <line x1="8" y1="11" x2="16" y2="11" />
            <line x1="8" y1="15" x2="13" y2="15" />
          </svg>
          <span>Workspaces</span>
        </button>

        <button
          type="button"
          className={`nav-item ${activeTab === "settings" ? "active" : ""}`}
          onClick={() => onSelectTab("settings")}
        >
          <svg
            viewBox="0 0 24 24"
            width="16"
            height="16"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
          >
            <circle cx="12" cy="12" r="3" />
            <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c.26.6.85 1 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
          </svg>
          <span>Settings</span>
        </button>
      </nav>

      <div className="sidebar-footer">
        <div className="sidebar-ws-pill" title="Active workspace for voice & text">
          <span>Workspace:</span>
          <strong>{activeWorkspaceName}</strong>
        </div>

        <div className="sidebar-meta">
          <span className="meta-line">
            <span className={`mini-dot ${micActive ? "on" : ""}`} />
            Mic {micActive ? "Live" : "Off"}
          </span>
          <span className="meta-line muted">{stateDisplayLabel(state)}</span>
        </div>

        {updateStatus?.available && (
          <button
            type="button"
            className="sidebar-update-btn"
            disabled={updateBusy !== null}
            onClick={onInstallUpdate}
            title={updateStatus.message}
          >
            <svg
              viewBox="0 0 24 24"
              width="14"
              height="14"
              fill="none"
              stroke="currentColor"
              strokeWidth="2"
              aria-hidden="true"
            >
              <path d="M12 3v12" />
              <path d="m7 10 5 5 5-5" />
              <path d="M5 20h14" />
            </svg>
            <span>
              {updateBusy === "install"
                ? `Updating${updateProgress !== null ? ` ${updateProgress}%` : "..."}`
                : `Update to v${updateStatus.version ?? "latest"}`}
            </span>
          </button>
        )}

        <div className="sidebar-bottom-row">
          <button type="button" className="quit-link" onClick={onQuit}>
            Quit {assistantName}
          </button>
          <span className="sidebar-version" title={`Installed version v${appVersion}`}>
            v{appVersion}
          </span>
        </div>
      </div>
    </aside>
  );
}
