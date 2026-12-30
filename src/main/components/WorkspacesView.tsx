import { useEffect, useRef, useState } from "react";
import type {
  AgentAccessMode,
  AssistantState,
  JobSnapshot,
  WorkspaceDetail,
  WorkspaceMode,
  WorkspaceSummary,
} from "../../types";
import { JobActivityCard } from "./JobActivityCard";

interface WorkspacesViewProps {
  state: AssistantState;
  assistantName: string;
  workspaces: WorkspaceSummary[];
  activeWorkspace: WorkspaceDetail | null;
  activeJob: JobSnapshot | null;
  accessMode: AgentAccessMode;
  speakReplies: boolean;
  saving: boolean;
  onSelectWorkspace: (id: string) => void;
  onCreateWorkspace: (
    name: string,
    goal: string,
    mode: WorkspaceMode,
    language: string
  ) => Promise<WorkspaceDetail>;
  onUpdatePlan: (id: string, planMd: string) => void;
  onToggleTodo: (id: string, lineIndex: number) => void;
  onDeleteWorkspace: (id: string) => void;
  onClearHistory: (id: string) => void;
  onToggleSpeakReplies: (speak: boolean) => void;
  onSendMessage: (text: string, speakReply: boolean) => void;
  onChangeAccessMode: (mode: AgentAccessMode) => void;
  onApproveJobAction: (jobId: string, approved: boolean) => void;
  onCancelJob: () => void;
  onTalk: () => void;
  onStop: () => void;
}

function readStoredPx(key: string, fallback: number, min: number, max: number): number {
  try {
    const raw = window.localStorage.getItem(key);
    const parsed = raw ? Number.parseInt(raw, 10) : NaN;
    if (Number.isFinite(parsed)) {
      return Math.min(max, Math.max(min, parsed));
    }
  } catch {
    // Ignore storage unavailability
  }
  return fallback;
}

function renderInlineLinks(text: string) {
  const parts = text.split(/(https?:\/\/[^\s)]+)/g);
  return parts.map((part, idx) =>
    part.startsWith("http://") || part.startsWith("https://") ? (
      <a
        key={idx}
        href={part}
        target="_blank"
        rel="noreferrer"
        className="plan-link"
      >
        {part}
      </a>
    ) : (
      <span key={idx}>{part}</span>
    )
  );
}

/**
 * Living Markdown renderer with interactive `- [ ]` / `- [x]` checkboxes.
 */
function PlanMarkdownView({
  markdown,
  onToggleLine,
}: {
  markdown: string;
  onToggleLine: (lineIndex: number) => void;
}) {
  const lines = markdown.split("\n");
  if (!markdown.trim()) {
    return (
      <div className="plan-empty">
        No plan written yet. Ask Jarvis to research resources and build a deep step-by-step plan here.
      </div>
    );
  }

  return (
    <div className="plan-rendered">
      {lines.map((line, idx) => {
        const trimmed = line.trim();
        if (!trimmed) {
          return <div key={idx} className="plan-spacer" />;
        }
        if (trimmed.startsWith("### ")) {
          return <h4 key={idx}>{trimmed.slice(4)}</h4>;
        }
        if (trimmed.startsWith("## ")) {
          return <h3 key={idx}>{trimmed.slice(3)}</h3>;
        }
        if (trimmed.startsWith("# ")) {
          return <h2 key={idx}>{trimmed.slice(2)}</h2>;
        }
        if (
          trimmed.startsWith("- [ ] ") ||
          trimmed.startsWith("- [x] ") ||
          trimmed.startsWith("- [X] ")
        ) {
          const checked =
            trimmed.startsWith("- [x] ") || trimmed.startsWith("- [X] ");
          const label = trimmed.slice(6);
          return (
            <label
              key={idx}
              className={`plan-todo-row ${checked ? "done" : ""}`}
            >
              <input
                type="checkbox"
                checked={checked}
                onChange={() => onToggleLine(idx)}
              />
              <span>{renderInlineLinks(label)}</span>
            </label>
          );
        }
        if (trimmed.startsWith("- ") || trimmed.startsWith("* ")) {
          return (
            <div key={idx} className="plan-bullet">
              <span className="plan-dot">•</span>
              <span>{renderInlineLinks(trimmed.slice(2))}</span>
            </div>
          );
        }
        return (
          <p key={idx} className="plan-para">
            {renderInlineLinks(trimmed)}
          </p>
        );
      })}
    </div>
  );
}

export function WorkspacesView({
  state,
  assistantName,
  workspaces,
  activeWorkspace,
  activeJob,
  accessMode,
  speakReplies,
  saving,
  onSelectWorkspace,
  onCreateWorkspace,
  onUpdatePlan,
  onToggleTodo,
  onDeleteWorkspace,
  onClearHistory,
  onToggleSpeakReplies,
  onSendMessage,
  onChangeAccessMode,
  onApproveJobAction,
  onCancelJob,
  onTalk,
  onStop,
}: WorkspacesViewProps) {
  const [creating, setCreating] = useState(false);
  const [newName, setNewName] = useState("");
  const [newDescription, setNewDescription] = useState("");

  const [editingPlan, setEditingPlan] = useState(false);
  const [planDraft, setPlanDraft] = useState("");
  const [inputText, setInputText] = useState("");
  const [showPlan, setShowPlan] = useState(true);

  const [railWidth, setRailWidth] = useState(() =>
    readStoredPx("jarvis_ws_rail_w", 220, 160, 400)
  );
  const [planWidth, setPlanWidth] = useState(() =>
    readStoredPx("jarvis_ws_plan_w", 360, 240, 720)
  );
  const [dragging, setDragging] = useState<"rail" | "plan" | null>(null);

  const chatEndRef = useRef<HTMLDivElement | null>(null);
  const dragStartRef = useRef<{ x: number; initial: number }>({ x: 0, initial: 0 });

  useEffect(() => {
    setPlanDraft(activeWorkspace?.plan_md ?? "");
    setEditingPlan(false);
  }, [activeWorkspace?.meta.id, activeWorkspace?.plan_md]);

  useEffect(() => {
    chatEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [activeWorkspace?.history.length, state.kind, activeJob?.steps.length]);

  useEffect(() => {
    if (!dragging) return;

    const handleMove = (e: MouseEvent) => {
      const dx = e.clientX - dragStartRef.current.x;
      if (dragging === "rail") {
        const next = Math.min(400, Math.max(160, dragStartRef.current.initial + dx));
        setRailWidth(next);
        try {
          window.localStorage.setItem("jarvis_ws_rail_w", String(Math.round(next)));
        } catch {
          // Ignore storage error
        }
      } else {
        // Dragging the handle left widens the right-side plan.md pane.
        const next = Math.min(720, Math.max(240, dragStartRef.current.initial - dx));
        setPlanWidth(next);
        try {
          window.localStorage.setItem("jarvis_ws_plan_w", String(Math.round(next)));
        } catch {
          // Ignore storage error
        }
      }
    };

    const handleUp = () => setDragging(null);

    window.addEventListener("mousemove", handleMove);
    window.addEventListener("mouseup", handleUp);
    return () => {
      window.removeEventListener("mousemove", handleMove);
      window.removeEventListener("mouseup", handleUp);
    };
  }, [dragging]);

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newName.trim()) return;
    try {
      await onCreateWorkspace(
        newName.trim(),
        newDescription.trim(),
        "general",
        "auto"
      );
      setNewName("");
      setNewDescription("");
      setCreating(false);
    } catch {
      // Notice handled by runtime hook
    }
  };

  const handleSend = (e: React.FormEvent) => {
    e.preventDefault();
    const clean = inputText.trim();
    if (!clean) return;
    setInputText("");
    onSendMessage(clean, speakReplies);
  };

  const isBusy = state.kind === "thinking" || state.kind === "speaking";

  return (
    <div className={`workspaces-page ${dragging ? "is-resizing" : ""}`}>
      {/* Left column: Resizable Workspace List */}
      <aside className="ws-rail" style={{ width: `${railWidth}px` }}>
        <div className="ws-rail-head">
          <strong>Workspaces</strong>
          <button
            type="button"
            className="btn btn-primary btn-sm"
            onClick={() => setCreating((v) => !v)}
          >
            {creating ? "Close" : "+ New"}
          </button>
        </div>

        {creating && (
          <form className="ws-create-card" onSubmit={handleCreate}>
            <input
              className="input input-full"
              type="text"
              required
              placeholder="Name (e.g. Learn German)"
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
            />
            <textarea
              className="input input-full ws-desc-input"
              rows={3}
              placeholder="Description (optional — custom prompt instructions injected into Jarvis for this workspace)"
              value={newDescription}
              onChange={(e) => setNewDescription(e.target.value)}
            />
            <button
              type="submit"
              className="btn btn-primary btn-sm"
              disabled={saving || !newName.trim()}
            >
              Create Workspace
            </button>
          </form>
        )}

        <div className="ws-list">
          {workspaces.map((ws) => {
            const isActive = activeWorkspace?.meta.id === ws.meta.id;
            return (
              <div
                key={ws.meta.id}
                className={`ws-item ${isActive ? "active" : ""}`}
              >
                <button
                  type="button"
                  className="ws-item-btn"
                  onClick={() => onSelectWorkspace(ws.meta.id)}
                >
                  <div className="ws-item-top">
                    <strong>{ws.meta.name}</strong>
                    {ws.todo_total > 0 && (
                      <span className="ws-progress-pill">
                        {ws.todo_done}/{ws.todo_total}
                      </span>
                    )}
                  </div>
                  {ws.meta.goal && (
                    <span className="ws-item-sub">{ws.meta.goal}</span>
                  )}
                </button>
                {ws.meta.id !== "general" && (
                  <button
                    type="button"
                    className="ws-del-btn"
                    title={`Delete ${ws.meta.name}`}
                    onClick={() => onDeleteWorkspace(ws.meta.id)}
                  >
                    ×
                  </button>
                )}
              </div>
            );
          })}
        </div>
      </aside>

      {/* Drag handle between Workspace rail & Main workspace */}
      <div
        className={`ws-resizer ${dragging === "rail" ? "active" : ""}`}
        title="Drag to resize Workspaces sidebar"
        onMouseDown={(e) => {
          e.preventDefault();
          dragStartRef.current = { x: e.clientX, initial: railWidth };
          setDragging("rail");
        }}
      />

      {/* Main Workspace Split: Conversation + Resizable plan.md */}
      {activeWorkspace ? (
        <div className="ws-main">
          <header className="ws-header">
            <div className="ws-header-info">
              <h1>{activeWorkspace.meta.name}</h1>
              <p>
                {activeWorkspace.meta.goal ||
                  "Talk by voice or type below — Jarvis remembers this workspace's context and updates plan.md."}
              </p>
            </div>
            <div className="row-actions">
              <label className="ws-speak-toggle">
                <input
                  type="checkbox"
                  checked={speakReplies}
                  onChange={(e) => onToggleSpeakReplies(e.target.checked)}
                />
                <span>Speak replies</span>
              </label>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => setShowPlan((v) => !v)}
              >
                {showPlan ? "Hide Plan" : "Show Plan"}
              </button>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => onClearHistory(activeWorkspace.meta.id)}
              >
                Clear Chat
              </button>
            </div>
          </header>

          <div className="ws-split">
            {/* Left pane: Conversation (Voice + Text) */}
            <section className="ws-chat-pane">
              <div className="ws-messages">
                {activeWorkspace.history.length === 0 ? (
                  <div className="ws-empty-chat">
                    <strong>Start {activeWorkspace.meta.name}</strong>
                    <p>
                      Say or type what you want — for example:{" "}
                      <em>
                        &ldquo;Research the best free resources for this goal and build me a deep step-by-step plan with links and a checklist.&rdquo;
                      </em>
                    </p>
                  </div>
                ) : (
                  activeWorkspace.history.map((msg, idx) => (
                    <div
                      key={idx}
                      className={`ws-msg ${msg.role === "user" ? "ws-msg-user" : "ws-msg-ai"}`}
                    >
                      <div className="ws-msg-author">
                        {msg.role === "user" ? "You" : assistantName}
                      </div>
                      <div className="ws-msg-body">{msg.content}</div>
                      {msg.actions && msg.actions.length > 0 && (
                        <div className="ws-msg-actions">
                          {msg.actions.map((act, i) => (
                            <span key={i} className="hud-action-chip ok">
                              ✓ {act}
                            </span>
                          ))}
                        </div>
                      )}
                    </div>
                  ))
                )}

                <JobActivityCard
                  job={activeJob}
                  accessMode={accessMode}
                  onChangeAccessMode={onChangeAccessMode}
                  onApprove={onApproveJobAction}
                  onCancel={onCancelJob}
                />

                {state.kind === "thinking" && !activeJob?.steps.length && (
                  <div className="ws-msg ws-msg-ai ws-msg-thinking">
                    <span className="loading-dot" />
                    <span>Working on it…</span>
                  </div>
                )}

                {state.kind === "error" && (
                  <div className="ws-msg ws-msg-error">{state.message}</div>
                )}
                <div ref={chatEndRef} />
              </div>

              <form className="ws-composer" onSubmit={handleSend}>
                <button
                  type="button"
                  className={`btn btn-sm ${isBusy ? "btn-danger" : "btn-secondary"}`}
                  onClick={isBusy ? onStop : onTalk}
                  title={isBusy ? "Stop" : "Talk by voice"}
                >
                  {isBusy ? "Stop" : "Voice"}
                </button>
                <input
                  type="text"
                  className="ws-composer-input"
                  placeholder={`Message ${assistantName} in ${activeWorkspace.meta.name}...`}
                  value={inputText}
                  onChange={(e) => setInputText(e.target.value)}
                />
                <button
                  type="submit"
                  className="btn btn-primary btn-sm"
                  disabled={!inputText.trim() || state.kind === "thinking"}
                >
                  Send
                </button>
              </form>
            </section>

            {/* Drag handle + Right pane: Living plan.md */}
            {showPlan && (
              <>
                <div
                  className={`ws-resizer ${dragging === "plan" ? "active" : ""}`}
                  title="Drag to resize plan.md panel"
                  onMouseDown={(e) => {
                    e.preventDefault();
                    dragStartRef.current = { x: e.clientX, initial: planWidth };
                    setDragging("plan");
                  }}
                />

                <section
                  className="ws-plan-pane"
                  style={{ width: `${planWidth}px` }}
                >
                  <div className="ws-plan-head">
                    <div className="ws-plan-title">
                      <strong>plan.md</strong>
                      {activeWorkspace.todo_total > 0 && (
                        <span className="ws-progress-pill">
                          {activeWorkspace.todo_done}/{activeWorkspace.todo_total} done
                        </span>
                      )}
                    </div>
                    <div className="row-actions">
                      {editingPlan ? (
                        <>
                          <button
                            type="button"
                            className="btn btn-primary btn-sm"
                            disabled={saving}
                            onClick={() => {
                              onUpdatePlan(activeWorkspace.meta.id, planDraft);
                              setEditingPlan(false);
                            }}
                          >
                            Save
                          </button>
                          <button
                            type="button"
                            className="btn btn-ghost btn-sm"
                            onClick={() => {
                              setPlanDraft(activeWorkspace.plan_md);
                              setEditingPlan(false);
                            }}
                          >
                            Cancel
                          </button>
                        </>
                      ) : (
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm"
                          onClick={() => setEditingPlan(true)}
                        >
                          Edit Markdown
                        </button>
                      )}
                    </div>
                  </div>

                  <div className="ws-plan-body">
                    {editingPlan ? (
                      <textarea
                        className="ws-plan-editor"
                        value={planDraft}
                        onChange={(e) => setPlanDraft(e.target.value)}
                      />
                    ) : (
                      <PlanMarkdownView
                        markdown={activeWorkspace.plan_md}
                        onToggleLine={(lineIdx) =>
                          onToggleTodo(activeWorkspace.meta.id, lineIdx)
                        }
                      />
                    )}
                  </div>
                </section>
              </>
            )}
          </div>
        </div>
      ) : (
        <div className="ws-main ws-empty-chat">Loading workspace…</div>
      )}
    </div>
  );
}
