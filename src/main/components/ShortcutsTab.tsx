import { useState } from "react";
import type {
  BuiltinAction,
  ShortcutAction,
  VoiceShortcut,
} from "../../types";

interface ShortcutsTabProps {
  shortcuts: VoiceShortcut[];
  userDisplayName: string;
  saving: boolean;
  onSaveShortcuts: (next: VoiceShortcut[], successMsg?: string) => void;
  onTestShortcut: (id: string, name: string) => void;
  onResetDefaults: () => void;
}

type NewActionKind =
  | "open_app"
  | "close_app"
  | "open_url"
  | "shell_command"
  | "builtin";

function buildAction(
  kind: NewActionKind,
  target: string,
  builtinAction: BuiltinAction
): ShortcutAction {
  switch (kind) {
    case "open_app":
      return { type: "open_app", command: target.trim(), args: [] };
    case "close_app":
      return { type: "close_app", process_name: target.trim() };
    case "open_url":
      return { type: "open_url", url: target.trim() };
    case "shell_command":
      return { type: "shell_command", command: target.trim() };
    case "builtin":
      return { type: "builtin", action: builtinAction };
  }
}

function actionSummary(action: ShortcutAction): string {
  switch (action.type) {
    case "builtin":
      return `Built-in · ${action.action.replace(/_/g, " ")}`;
    case "open_app":
      return `Open App · ${action.command}`;
    case "close_app":
      return `Close App · ${action.process_name}`;
    case "open_url":
      return `Open URL · ${action.url}`;
    case "shell_command":
      return `Shell · ${action.command}`;
  }
}

export function ShortcutsTab({
  shortcuts,
  userDisplayName,
  saving,
  onSaveShortcuts,
  onTestShortcut,
  onResetDefaults,
}: ShortcutsTabProps) {
  const [editingList, setEditingList] = useState<VoiceShortcut[]>(shortcuts);
  const [lastSyncedRef, setLastSyncedRef] = useState<VoiceShortcut[]>(shortcuts);

  // Sync local draft whenever saved config shortcuts change from backend.
  if (shortcuts !== lastSyncedRef) {
    setLastSyncedRef(shortcuts);
    setEditingList(shortcuts);
  }

  // Add-new-shortcut form state
  const [showAddForm, setShowAddForm] = useState(false);
  const [newName, setNewName] = useState("");
  const [newPhrase, setNewPhrase] = useState("");
  const [newKind, setNewKind] = useState<NewActionKind>("open_app");
  const [newTarget, setNewTarget] = useState("");
  const [newBuiltin, setNewBuiltin] = useState<BuiltinAction>("open_main_window");
  const [newReply, setNewReply] = useState("");

  const user = userDisplayName.trim() || "Sir";
  const builtins = editingList.filter((s) => s.builtin);
  const customs = editingList.filter((s) => !s.builtin);

  const updateItem = (id: string, patch: Partial<VoiceShortcut>) => {
    setEditingList((prev) =>
      prev.map((item) => (item.id === id ? { ...item, ...patch } : item))
    );
  };

  const updateExternalTarget = (id: string, value: string) => {
    setEditingList((prev) =>
      prev.map((item) => {
        if (item.id !== id) return item;
        if (item.action.type === "open_app") {
          return { ...item, action: { ...item.action, command: value } };
        }
        if (item.action.type === "close_app") {
          return { ...item, action: { ...item.action, process_name: value } };
        }
        if (item.action.type === "open_url") {
          return { ...item, action: { ...item.action, url: value } };
        }
        if (item.action.type === "shell_command") {
          return { ...item, action: { ...item.action, command: value } };
        }
        return item;
      })
    );
  };

  const handleSaveAll = (event: React.FormEvent) => {
    event.preventDefault();
    onSaveShortcuts(editingList, "Voice shortcuts saved and reloaded on CPU.");
  };

  const handleAddShortcut = (event: React.FormEvent) => {
    event.preventDefault();
    const phrase = newPhrase.trim().toUpperCase();
    if (!phrase) return;
    if (newKind !== "builtin" && !newTarget.trim()) return;

    const id = `custom_${Date.now()}`;
    const created: VoiceShortcut = {
      id,
      name: newName.trim() || phrase,
      phrase,
      action: buildAction(newKind, newTarget, newBuiltin),
      reply_template: newReply.trim(),
      enabled: true,
      builtin: false,
    };

    const next = [...editingList, created];
    setEditingList(next);
    onSaveShortcuts(next, `Added shortcut "${created.name}".`);

    setNewName("");
    setNewPhrase("");
    setNewTarget("");
    setNewReply("");
    setShowAddForm(false);
  };

  const handleDelete = (id: string, name: string) => {
    const next = editingList.filter((s) => s.id !== id);
    setEditingList(next);
    onSaveShortcuts(next, `Removed shortcut "${name}".`);
  };

  const targetPlaceholder =
    newKind === "open_app" || newKind === "close_app"
      ? "cosmic-term, firefox, code..."
      : newKind === "open_url"
        ? "https://github.com"
        : "notify-send 'Hello'";

  return (
    <div className="shortcuts-stack">
      <div className="shortcuts-intro">
        <span>
          Detected locally on CPU in &lt; 300 ms while Jarvis is awake — no AI
          model wait. Edit any spoken phrase or add your own custom shortcuts.
        </span>
      </div>

      {/* Built-in editable commands */}
      <form className="settings-section" onSubmit={handleSaveAll}>
        <div className="section-head-row">
          <div className="section-title">Built-in Voice Commands</div>
          <button
            type="button"
            className="btn btn-ghost btn-sm"
            disabled={saving}
            onClick={onResetDefaults}
          >
            Reset Defaults
          </button>
        </div>

        <div className="settings-list">
          {builtins.map((item) => (
            <div className="shortcut-row" key={item.id}>
              <div className="shortcut-row-top">
                <div className="shortcut-title-group">
                  <strong>{item.name}</strong>
                  <span className="shortcut-meta">{actionSummary(item.action)}</span>
                </div>
                <div className="row-actions">
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => onTestShortcut(item.id, item.name)}
                  >
                    Test
                  </button>
                  <label className="switch">
                    <input
                      type="checkbox"
                      checked={item.enabled}
                      onChange={(e) =>
                        updateItem(item.id, { enabled: e.target.checked })
                      }
                    />
                    <span className="slider" />
                  </label>
                </div>
              </div>

              <div className="shortcut-fields">
                <label className="field-inline">
                  <span>Spoken phrase</span>
                  <input
                    className="input input-full"
                    type="text"
                    value={item.phrase}
                    onChange={(e) =>
                      updateItem(item.id, { phrase: e.target.value })
                    }
                  />
                </label>
                <label className="field-inline">
                  <span>Spoken reply (optional)</span>
                  <input
                    className="input input-full"
                    type="text"
                    placeholder="Silent if empty"
                    value={item.reply_template}
                    onChange={(e) =>
                      updateItem(item.id, { reply_template: e.target.value })
                    }
                  />
                </label>
              </div>
            </div>
          ))}

          <div className="setting-footer">
            <button type="submit" className="btn btn-primary" disabled={saving}>
              {saving ? "Saving..." : "Save Commands"}
            </button>
          </div>
        </div>
      </form>

      {/* Custom user shortcuts */}
      <section className="settings-section">
        <div className="section-head-row">
          <div className="section-title">Custom Voice Shortcuts</div>
          <button
            type="button"
            className="btn btn-secondary btn-sm"
            onClick={() => setShowAddForm((v) => !v)}
          >
            {showAddForm ? "Cancel" : "+ Add Shortcut"}
          </button>
        </div>

        {showAddForm && (
          <form className="settings-list add-shortcut-form" onSubmit={handleAddShortcut}>
            <div className="shortcut-fields">
              <label className="field-inline">
                <span>Shortcut name</span>
                <input
                  className="input input-full"
                  type="text"
                  placeholder="Open Terminal"
                  value={newName}
                  onChange={(e) => setNewName(e.target.value)}
                  required
                />
              </label>

              <label className="field-inline">
                <span>Spoken phrase (while awake)</span>
                <input
                  className="input input-full"
                  type="text"
                  placeholder="terminal on"
                  value={newPhrase}
                  onChange={(e) => setNewPhrase(e.target.value)}
                  required
                />
              </label>

              <label className="field-inline">
                <span>Action type</span>
                <select
                  className="select input-full"
                  value={newKind}
                  onChange={(e) => setNewKind(e.target.value as NewActionKind)}
                >
                  <option value="open_app">Open Application</option>
                  <option value="close_app">Close Application</option>
                  <option value="open_url">Open URL</option>
                  <option value="shell_command">Run Shell Command</option>
                  <option value="builtin">Built-in Jarvis Action</option>
                </select>
              </label>

              {newKind === "builtin" ? (
                <label className="field-inline">
                  <span>Built-in action</span>
                  <select
                    className="select input-full"
                    value={newBuiltin}
                    onChange={(e) =>
                      setNewBuiltin(e.target.value as BuiltinAction)
                    }
                  >
                    <option value="show_hud">Show HUD Orb</option>
                    <option value="hide_hud">Hide HUD Orb</option>
                    <option value="open_main_window">Open Main App</option>
                    <option value="sleep">Go to Sleep</option>
                    <option value="turn_off">Turn Off Completely</option>
                  </select>
                </label>
              ) : (
                <label className="field-inline">
                  <span>
                    {newKind === "open_app"
                      ? "App binary / command"
                      : newKind === "close_app"
                        ? "App process name"
                        : newKind === "open_url"
                          ? "Website URL"
                          : "Shell command"}
                  </span>
                  <input
                    className="input input-full"
                    type="text"
                    placeholder={targetPlaceholder}
                    value={newTarget}
                    onChange={(e) => setNewTarget(e.target.value)}
                    required
                  />
                </label>
              )}

              <label className="field-inline field-span-2">
                <span>Spoken reply after success (optional — use {"{user}"})</span>
                <input
                  className="input input-full"
                  type="text"
                  placeholder={`Terminal opened, {user}.  (speaks: "Terminal opened, ${user}.")`}
                  value={newReply}
                  onChange={(e) => setNewReply(e.target.value)}
                />
              </label>
            </div>

            <div className="setting-footer">
              <button type="submit" className="btn btn-primary" disabled={saving}>
                Add Shortcut
              </button>
            </div>
          </form>
        )}

        <form className="settings-list" onSubmit={handleSaveAll}>
          {customs.length === 0 ? (
            <div className="empty-shortcuts">
              No custom shortcuts yet. Click <strong>+ Add Shortcut</strong> to
              bind phrases like <code>terminal on</code> → <code>cosmic-term</code>.
            </div>
          ) : (
            <>
              {customs.map((item) => {
                const targetVal =
                  item.action.type === "open_app"
                    ? item.action.command
                    : item.action.type === "close_app"
                      ? item.action.process_name
                      : item.action.type === "open_url"
                        ? item.action.url
                        : item.action.type === "shell_command"
                          ? item.action.command
                          : "";

                return (
                  <div className="shortcut-row" key={item.id}>
                    <div className="shortcut-row-top">
                      <div className="shortcut-title-group">
                        <strong>{item.name}</strong>
                        <span className="shortcut-meta">{actionSummary(item.action)}</span>
                      </div>
                      <div className="row-actions">
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm"
                          onClick={() => onTestShortcut(item.id, item.name)}
                        >
                          Test
                        </button>
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm btn-danger-text"
                          onClick={() => handleDelete(item.id, item.name)}
                        >
                          Delete
                        </button>
                        <label className="switch">
                          <input
                            type="checkbox"
                            checked={item.enabled}
                            onChange={(e) =>
                              updateItem(item.id, { enabled: e.target.checked })
                            }
                          />
                          <span className="slider" />
                        </label>
                      </div>
                    </div>

                    <div className="shortcut-fields">
                      <label className="field-inline">
                        <span>Spoken phrase</span>
                        <input
                          className="input input-full"
                          type="text"
                          value={item.phrase}
                          onChange={(e) =>
                            updateItem(item.id, { phrase: e.target.value })
                          }
                        />
                      </label>

                      {item.action.type !== "builtin" && (
                        <label className="field-inline">
                          <span>Target</span>
                          <input
                            className="input input-full"
                            type="text"
                            value={targetVal}
                            onChange={(e) =>
                              updateExternalTarget(item.id, e.target.value)
                            }
                          />
                        </label>
                      )}

                      <label className="field-inline field-span-2">
                        <span>Spoken reply (optional)</span>
                        <input
                          className="input input-full"
                          type="text"
                          placeholder={`Terminal opened, {user}.`}
                          value={item.reply_template}
                          onChange={(e) =>
                            updateItem(item.id, {
                              reply_template: e.target.value,
                            })
                          }
                        />
                      </label>
                    </div>
                  </div>
                );
              })}

              <div className="setting-footer">
                <button type="submit" className="btn btn-primary" disabled={saving}>
                  {saving ? "Saving..." : "Save Custom Shortcuts"}
                </button>
              </div>
            </>
          )}
        </form>
      </section>
    </div>
  );
}
