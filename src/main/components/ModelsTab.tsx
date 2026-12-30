import { useCallback, useEffect, useMemo, useState } from "react";
import type {
  AppSnapshot,
  ConfigPatch,
  ProviderKind,
  ProviderProfile,
  ProviderTestResult,
} from "../../types";

interface ModelsTabProps {
  snapshot: AppSnapshot;
  saving: boolean;
  onApplyPatch: (patch: ConfigPatch, successMsg?: string) => void;
  onListModels: (
    providerId: string,
    profileOverride?: ProviderProfile
  ) => Promise<string[]>;
  onSaveApiKey: (providerId: string, apiKey: string) => Promise<void>;
  onClearApiKey: (providerId: string) => Promise<void>;
  onTestConnection: (providerId?: string) => Promise<ProviderTestResult>;
  onClearConversation: () => void;
}

interface ProviderPreset {
  id: string;
  label: string;
  kind: ProviderKind;
  name: string;
  baseUrl: string;
  model: string;
  remote: boolean;
  hint: string;
}

const PRESETS: ProviderPreset[] = [
  {
    id: "opencode",
    label: "OpenCode",
    kind: "opencode",
    name: "OpenCode",
    baseUrl: "",
    model: "",
    remote: true,
    hint: "Uses your local signed-in OpenCode CLI (`opencode auth`).",
  },
  {
    id: "groq",
    label: "Groq API",
    kind: "groq",
    name: "Groq API",
    baseUrl: "https://api.groq.com/openai/v1",
    model: "llama-3.3-70b-versatile",
    remote: true,
    hint: "Ultra-fast Groq Cloud inference (~250 ms, key stored in OS Keyring).",
  },
  {
    id: "gemini",
    label: "Google Gemini",
    kind: "gemini",
    name: "Google Gemini",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    model: "gemini-2.5-flash",
    remote: true,
    hint: "Direct Google Gemini API (fast, free tier, key stored in OS Keyring).",
  },
  {
    id: "local",
    label: "Local (Ollama / llama.cpp)",
    kind: "local",
    name: "Ollama Local",
    baseUrl: "http://localhost:11434/v1",
    model: "qwen3.5:4b",
    remote: false,
    hint: "100% offline local OpenAI-compatible server.",
  },
  {
    id: "openrouter",
    label: "OpenRouter",
    kind: "openai_compatible",
    name: "OpenRouter",
    baseUrl: "https://openrouter.ai/api/v1",
    model: "openai/gpt-4o-mini",
    remote: true,
    hint: "Access 200+ models via one OpenAI-compatible endpoint.",
  },
  {
    id: "deepseek",
    label: "DeepSeek",
    kind: "openai_compatible",
    name: "DeepSeek",
    baseUrl: "https://api.deepseek.com/v1",
    model: "deepseek-chat",
    remote: true,
    hint: "DeepSeek API (key stored in OS Keyring).",
  },
  {
    id: "custom",
    label: "Custom Endpoint",
    kind: "openai_compatible",
    name: "Custom Provider",
    baseUrl: "http://localhost:1234/v1",
    model: "",
    remote: false,
    hint: "Any OpenAI-compatible API (LM Studio, vLLM, Together, Mistral, etc.).",
  },
];

function kindLabel(kind: ProviderKind): string {
  switch (kind) {
    case "opencode":
      return "OpenCode CLI";
    case "groq":
      return "Groq";
    case "gemini":
      return "Gemini";
    case "local":
      return "Local";
    case "openai_compatible":
      return "OpenAI-Compatible";
  }
}

/**
 * Searchable model picker (Orca-IDE style): live multi-token filtering,
 * clean provider prefix tags, and custom model ID entry.
 */
function ModelSearchPicker({
  models,
  selectedModel,
  allowEmptyDefault,
  loading,
  error,
  onSelect,
  onRefresh,
}: {
  models: string[];
  selectedModel: string;
  allowEmptyDefault: boolean;
  loading: boolean;
  error: string | null;
  onSelect: (model: string) => void;
  onRefresh: () => void;
}) {
  const [query, setQuery] = useState("");

  const filtered = useMemo(() => {
    const tokens = query
      .trim()
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean);
    if (tokens.length === 0) return models;
    return models.filter((m) => {
      const lower = m.toLowerCase();
      return tokens.every((tok) => lower.includes(tok));
    });
  }, [models, query]);

  const trimmedQuery = query.trim();
  const exactInList = models.some(
    (m) => m.toLowerCase() === trimmedQuery.toLowerCase()
  );

  return (
    <div className="model-picker">
      <div className="model-picker-bar">
        <div className="model-search-wrap">
          <svg
            className="search-icon"
            viewBox="0 0 24 24"
            width="14"
            height="14"
            fill="none"
            stroke="currentColor"
            strokeWidth="2"
          >
            <circle cx="11" cy="11" r="7" />
            <line x1="20" y1="20" x2="16.2" y2="16.2" />
          </svg>
          <input
            type="text"
            className="model-search-input"
            placeholder={
              models.length > 0
                ? `Search ${models.length} models (e.g. ember, flash, llama, qwen)...`
                : "Type a model name or refresh list..."
            }
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          {query && (
            <button
              type="button"
              className="model-search-clear"
              onClick={() => setQuery("")}
              aria-label="Clear search"
            >
              ×
            </button>
          )}
        </div>
        <button
          type="button"
          className="btn btn-ghost btn-sm"
          disabled={loading}
          onClick={onRefresh}
        >
          {loading ? "Loading..." : "Refresh"}
        </button>
      </div>

      {error && <div className="picker-error">{error}</div>}

      <div className="model-list" role="listbox" aria-label="Available models">
        {allowEmptyDefault && !trimmedQuery && (
          <button
            type="button"
            role="option"
            aria-selected={selectedModel === ""}
            className={`model-option ${selectedModel === "" ? "selected" : ""}`}
            onClick={() => onSelect("")}
          >
            <span className="model-option-name">Default OpenCode Model</span>
            {selectedModel === "" && <span className="model-check">✓</span>}
          </button>
        )}

        {trimmedQuery && !exactInList && (
          <button
            type="button"
            className="model-option model-option-custom"
            onClick={() => {
              onSelect(trimmedQuery);
              setQuery("");
            }}
          >
            <span className="model-option-name">
              Use custom model <code>{trimmedQuery}</code>
            </span>
            <span className="model-custom-tag">Custom</span>
          </button>
        )}

        {filtered.length === 0 && !trimmedQuery && !loading && (
          <div className="model-empty">
            No models listed yet. Type a model ID above or click Refresh.
          </div>
        )}

        {filtered.length === 0 && trimmedQuery && (
          <div className="model-empty">
            No listed models match &ldquo;{trimmedQuery}&rdquo;. Click above to use it directly.
          </div>
        )}

        {filtered.map((m) => {
          const isSelected = m === selectedModel;
          const slashIdx = m.indexOf("/");
          const prefix = slashIdx > 0 ? m.slice(0, slashIdx) : null;
          const shortName = slashIdx > 0 ? m.slice(slashIdx + 1) : m;

          return (
            <button
              key={m}
              type="button"
              role="option"
              aria-selected={isSelected}
              className={`model-option ${isSelected ? "selected" : ""}`}
              onClick={() => onSelect(m)}
            >
              <span className="model-option-main">
                {prefix && <span className="model-prefix">{prefix}</span>}
                <span className="model-option-name">{shortName}</span>
              </span>
              {isSelected && <span className="model-check">✓</span>}
            </button>
          );
        })}
      </div>
    </div>
  );
}

export function ModelsTab({
  snapshot,
  saving,
  onApplyPatch,
  onListModels,
  onSaveApiKey,
  onClearApiKey,
  onTestConnection,
  onClearConversation,
}: ModelsTabProps) {
  const providers = snapshot.config.providers;
  const activeId = snapshot.config.active_provider_id;
  const activeProvider =
    providers.find((p) => p.id === activeId) ?? providers[0];

  const [expandedId, setExpandedId] = useState<string | null>(
    activeProvider?.id ?? null
  );
  const [modelsByProvider, setModelsByProvider] = useState<
    Record<string, string[]>
  >({});
  const [loadingProviderId, setLoadingProviderId] = useState<string | null>(
    null
  );
  const [errorByProvider, setErrorByProvider] = useState<
    Record<string, string | null>
  >({});

  // Local edits for expanded provider's base URL & API key
  const [urlDrafts, setUrlDrafts] = useState<Record<string, string>>({});
  const [keyDrafts, setKeyDrafts] = useState<Record<string, string>>({});

  // Live Test Connection state (always rendered inline!)
  const [testingId, setTestingId] = useState<string | null>(null);
  const [testResult, setTestResult] = useState<ProviderTestResult | null>(null);

  // Orca-style "+ Add Provider" composer
  const [adding, setAdding] = useState(false);
  const [presetId, setPresetId] = useState("openrouter");
  const [newName, setNewName] = useState("OpenRouter");
  const [newKind, setNewKind] = useState<ProviderKind>("openai_compatible");
  const [newBaseUrl, setNewBaseUrl] = useState("https://openrouter.ai/api/v1");
  const [newModel, setNewModel] = useState("openai/gpt-4o-mini");
  const [newApiKey, setNewApiKey] = useState("");

  const fetchModels = useCallback(
    async (profile: ProviderProfile) => {
      setLoadingProviderId(profile.id);
      setErrorByProvider((prev) => ({ ...prev, [profile.id]: null }));
      try {
        const list = await onListModels(profile.id, profile);
        setModelsByProvider((prev) => ({ ...prev, [profile.id]: list }));
      } catch (err) {
        setErrorByProvider((prev) => ({
          ...prev,
          [profile.id]: String(err),
        }));
      } finally {
        setLoadingProviderId((curr) => (curr === profile.id ? null : curr));
      }
    },
    [onListModels]
  );

  // Auto-load models when expanding a provider if not fetched yet
  useEffect(() => {
    if (!expandedId) return;
    const profile = providers.find((p) => p.id === expandedId);
    if (!profile) return;
    if (!modelsByProvider[profile.id]) {
      void fetchModels(profile);
    }
  }, [expandedId, providers, modelsByProvider, fetchModels]);

  const handleRunTest = async (profile: ProviderProfile) => {
    setTestingId(profile.id);
    setTestResult(null);
    try {
      const res = await onTestConnection(profile.id);
      setTestResult(res);
    } catch (err) {
      setTestResult({
        ok: false,
        provider: profile.name,
        model: profile.model || "default",
        latency_ms: 0,
        reply: "",
        detail: String(err),
      });
    } finally {
      setTestingId(null);
    }
  };

  const handleSelectActive = (id: string, name: string) => {
    setTestResult(null);
    onApplyPatch({ active_provider_id: id }, `Active AI provider set to ${name}.`);
  };

  const handleUpdateProfile = (
    id: string,
    updater: (p: ProviderProfile) => ProviderProfile,
    msg?: string
  ) => {
    const next = providers.map((p) => (p.id === id ? updater(p) : p));
    onApplyPatch({ providers: next }, msg);
  };

  const handleRemoveProfile = (profile: ProviderProfile) => {
    if (providers.length <= 1) return;
    const next = providers.filter((p) => p.id !== profile.id);
    const nextActive =
      activeId === profile.id ? next[0].id : activeId;
    if (expandedId === profile.id) {
      setExpandedId(nextActive);
    }
    onApplyPatch(
      { providers: next, active_provider_id: nextActive },
      `Removed provider "${profile.name}".`
    );
  };

  const applyPreset = (p: ProviderPreset) => {
    setPresetId(p.id);
    setNewKind(p.kind);
    setNewName(p.name);
    setNewBaseUrl(p.baseUrl);
    setNewModel(p.model);
    setNewApiKey("");
  };

  const handleAddProvider = async (event: React.FormEvent) => {
    event.preventDefault();
    const cleanName = newName.trim() || kindLabel(newKind);
    const slug = cleanName
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "_")
      .replace(/^_|_$/g, "");
    const uniqueId = providers.some((p) => p.id === slug)
      ? `${slug || "provider"}_${Date.now().toString(36).slice(-4)}`
      : slug || `provider_${Date.now().toString(36).slice(-4)}`;

    const lowerUrl = newBaseUrl.trim().toLowerCase();
    const remote =
      newKind === "local"
        ? false
        : newKind === "openai_compatible"
          ? !(
              lowerUrl.startsWith("http://localhost") ||
              lowerUrl.startsWith("http://127.0.0.1")
            )
          : true;

    const created: ProviderProfile = {
      id: uniqueId,
      name: cleanName,
      kind: newKind,
      base_url: newKind === "opencode" ? "" : newBaseUrl.trim(),
      model: newModel.trim(),
      remote,
    };

    if (newApiKey.trim() && newKind !== "opencode") {
      try {
        await onSaveApiKey(uniqueId, newApiKey.trim());
      } catch {
        return;
      }
    }

    onApplyPatch(
      {
        providers: [...providers, created],
        active_provider_id: uniqueId,
      },
      `Added and activated "${cleanName}".`
    );
    setExpandedId(uniqueId);
    setAdding(false);
    setNewApiKey("");
  };

  if (!activeProvider) return null;

  const hasGemini = providers.some((p) => p.kind === "gemini");

  const handleQuickAddGemini = () => {
    const id = providers.some((p) => p.id === "gemini")
      ? `gemini_${Date.now().toString(36).slice(-4)}`
      : "gemini";
    const created: ProviderProfile = {
      id,
      name: "Google Gemini",
      kind: "gemini",
      base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
      model: "gemini-2.5-flash",
      remote: true,
    };
    onApplyPatch(
      { providers: [...providers, created], active_provider_id: id },
      'Added Google Gemini (gemini-2.5-flash). Paste your Google AI Studio API key below.'
    );
    setExpandedId(id);
  };

  return (
    <div className="shortcuts-stack">
      {/* Active Provider Bar + Live Test Result */}
      <div className="active-provider-card">
        <div className="active-provider-top">
          <div className="active-provider-meta">
            <div className="active-provider-title">
              <span className="mini-dot on" />
              <strong>{activeProvider.name}</strong>
              <span
                className={`privacy-pill ${
                  activeProvider.remote ? "pill-remote" : "pill-local"
                }`}
              >
                {activeProvider.remote ? "Remote" : "Local Only"}
              </span>
            </div>
            <span className="active-model-sub">
              Model:{" "}
              <code>{activeProvider.model || "Default OpenCode Model"}</code>
            </span>
          </div>
          <div className="row-actions">
            {!hasGemini && (
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={saving}
                onClick={handleQuickAddGemini}
              >
                + Google Gemini
              </button>
            )}
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={testingId !== null}
              onClick={() => void handleRunTest(activeProvider)}
            >
              {testingId === activeProvider.id ? "Testing..." : "Test Connection"}
            </button>
            <button
              type="button"
              className="btn btn-primary btn-sm"
              onClick={() => setAdding((v) => !v)}
            >
              {adding ? "Cancel" : "+ Add Provider"}
            </button>
          </div>
        </div>

        {/* Thinking level selector — controls Gemini Live & REST reasoning effort (`ADR-LV-09`) */}
        <div className="setting-row" style={{ marginTop: 12, paddingTop: 12, borderTop: "1px solid var(--border)" }}>
          <div className="setting-info">
            <label htmlFor="thinking-level-select">Model thinking level</label>
            <span>
              Balances response speed vs deep reasoning for Gemini Live and reasoning-capable models.
            </span>
          </div>
          <select
            id="thinking-level-select"
            className="select"
            value={snapshot.config.thinking_level || "low"}
            disabled={saving}
            onChange={(e) =>
              onApplyPatch(
                { thinking_level: e.target.value },
                `Thinking level set to ${e.target.value.toUpperCase()} (applies on next turn / Live reconnect).`
              )
            }
          >
            <option value="minimal">Minimal (Fastest voice · ~250ms)</option>
            <option value="low">Low (Fast &amp; smart · Default)</option>
            <option value="medium">Medium (Deeper reasoning)</option>
            <option value="high">High (Maximum thinking)</option>
          </select>
        </div>

        {/* Live Test Connection Progress & Result — Always Visible Inline */}
        {testingId !== null && (
          <div className="test-result-box testing">
            <span className="loading-dot" />
            <span>
              Sending live test prompt to{" "}
              <strong>
                {providers.find((p) => p.id === testingId)?.name ?? "provider"}
              </strong>
              ...
            </span>
          </div>
        )}

        {testResult && testingId === null && (
          <div
            className={`test-result-box ${testResult.ok ? "ok" : "err"}`}
            role="status"
          >
            <div className="test-result-head">
              <strong>
                {testResult.ok ? "✓ Connection verified" : "✕ Connection failed"}
              </strong>
              <span className="test-result-meta">
                {testResult.provider} · {testResult.model}
                {testResult.latency_ms > 0 ? ` · ${testResult.latency_ms} ms` : ""}
              </span>
            </div>
            <div className="test-result-body">
              {testResult.ok ? (
                <>
                  Reply: <code>{testResult.reply}</code>
                </>
              ) : (
                testResult.detail
              )}
            </div>
          </div>
        )}
      </div>

      {/* Orca-style "+ Add Provider" Panel */}
      {adding && (
        <section className="settings-section">
          <div className="section-title">Add AI Provider</div>
          <form className="settings-list add-provider-panel" onSubmit={handleAddProvider}>
            <div className="preset-chips">
              {PRESETS.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  className={`preset-chip ${presetId === p.id ? "active" : ""}`}
                  onClick={() => applyPreset(p)}
                >
                  {p.label}
                </button>
              ))}
            </div>
            <p className="preset-hint">
              {PRESETS.find((p) => p.id === presetId)?.hint}
            </p>

            <div className="shortcut-fields">
              <label className="field-inline">
                <span>Provider Name</span>
                <input
                  className="input input-full"
                  type="text"
                  required
                  value={newName}
                  onChange={(e) => setNewName(e.target.value)}
                />
              </label>

              <label className="field-inline">
                <span>Model ID (optional — searchable after adding)</span>
                <input
                  className="input input-full"
                  type="text"
                  placeholder="e.g. llama-3.3-70b-versatile or qwen3.5:4b"
                  value={newModel}
                  onChange={(e) => setNewModel(e.target.value)}
                />
              </label>

              {newKind !== "opencode" && (
                <label className="field-inline field-span-2">
                  <span>OpenAI-Compatible Base URL</span>
                  <input
                    className="input input-full"
                    type="text"
                    required
                    placeholder="https://api.example.com/v1"
                    value={newBaseUrl}
                    onChange={(e) => setNewBaseUrl(e.target.value)}
                  />
                </label>
              )}

              {(newKind === "groq" ||
                newKind === "gemini" ||
                newKind === "openai_compatible") && (
                <label className="field-inline field-span-2">
                  <span>
                    API Key (stored strictly in OS Secure Keyring — optional for local endpoints)
                  </span>
                  <input
                    className="input input-full"
                    type="password"
                    autoComplete="off"
                    placeholder="sk-... or gsk_..."
                    value={newApiKey}
                    onChange={(e) => setNewApiKey(e.target.value)}
                  />
                </label>
              )}
            </div>

            <div className="setting-footer">
              <button
                type="submit"
                className="btn btn-primary btn-sm"
                disabled={saving}
              >
                Add &amp; Activate Provider
              </button>
            </div>
          </form>
        </section>
      )}

      {/* Orca-style Provider List with Expandable Inline Configuration & Searchable Model Picker */}
      <section className="settings-section">
        <div className="section-title">Configured Providers ({providers.length})</div>
        <div className="settings-list">
          {providers.map((profile) => {
            const isActive = profile.id === activeId;
            const isExpanded = expandedId === profile.id;
            const hasKey = snapshot.configured_provider_keys.includes(profile.id);
            const urlDraft = urlDrafts[profile.id] ?? profile.base_url;
            const keyDraft = keyDrafts[profile.id] ?? "";
            const discovered = modelsByProvider[profile.id] ?? [];

            return (
              <div
                key={profile.id}
                className={`orca-provider-item ${isActive ? "is-active" : ""}`}
              >
                <div className="orca-provider-row">
                  <button
                    type="button"
                    className="orca-provider-toggle"
                    onClick={() =>
                      setExpandedId(isExpanded ? null : profile.id)
                    }
                  >
                    <span className={`mini-dot ${isActive ? "on" : ""}`} />
                    <div className="orca-provider-info">
                      <div className="orca-provider-name-line">
                        <strong>{profile.name}</strong>
                        <span className="orca-kind-badge">
                          {kindLabel(profile.kind)}
                        </span>
                        <span
                          className={`provider-tag ${
                            profile.remote ? "tag-remote" : "tag-local"
                          }`}
                        >
                          {profile.remote ? "Remote" : "Local"}
                        </span>
                      </div>
                      <span className="orca-provider-model-line">
                        {profile.model ||
                          (profile.kind === "opencode"
                            ? "Default OpenCode Model"
                            : "No model selected")}
                        {(profile.kind === "groq" ||
                          profile.kind === "gemini" ||
                          profile.kind === "openai_compatible") && (
                          <>
                            {" · "}
                            <span
                              className={hasKey ? "status-ok" : "status-warn"}
                            >
                              {hasKey ? "Keyring saved" : "No API key"}
                            </span>
                          </>
                        )}
                      </span>
                    </div>
                  </button>

                  <div className="row-actions">
                    {isActive ? (
                      <span className="active-pill">Active</span>
                    ) : (
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        onClick={() =>
                          handleSelectActive(profile.id, profile.name)
                        }
                      >
                        Use
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() =>
                        setExpandedId(isExpanded ? null : profile.id)
                      }
                    >
                      {isExpanded ? "Done" : "Configure"}
                    </button>
                    {providers.length > 1 && (
                      <button
                        type="button"
                        className="btn btn-ghost btn-sm btn-danger-text"
                        title={`Remove ${profile.name}`}
                        onClick={() => handleRemoveProfile(profile)}
                      >
                        ×
                      </button>
                    )}
                  </div>
                </div>

                {isExpanded && (
                  <div className="orca-provider-drawer">
                    {/* Base URL for Local / Custom */}
                    {(profile.kind === "local" ||
                      profile.kind === "openai_compatible") && (
                      <div className="drawer-row">
                        <label className="field-inline field-grow">
                          <span>Server Base URL</span>
                          <input
                            className="input input-full"
                            type="text"
                            value={urlDraft}
                            onChange={(e) =>
                              setUrlDrafts((prev) => ({
                                ...prev,
                                [profile.id]: e.target.value,
                              }))
                            }
                          />
                        </label>
                        <button
                          type="button"
                          className="btn btn-secondary btn-sm"
                          disabled={saving || urlDraft.trim() === profile.base_url}
                          onClick={() => {
                            const updated = {
                              ...profile,
                              base_url: urlDraft.trim(),
                            };
                            handleUpdateProfile(
                              profile.id,
                              () => updated,
                              `Updated ${profile.name} URL.`
                            );
                            void fetchModels(updated);
                          }}
                        >
                          Save URL
                        </button>
                      </div>
                    )}

                    {/* OS Secure Keyring API Key for Groq / Custom */}
                    {(profile.kind === "groq" ||
                      profile.kind === "gemini" ||
                      profile.kind === "openai_compatible") && (
                      <div className="drawer-row">
                        <label className="field-inline field-grow">
                          <span>
                            API Key (OS Secure Keyring ·{" "}
                            <strong
                              className={hasKey ? "status-ok" : "status-warn"}
                            >
                              {hasKey ? "Saved" : "Not saved"}
                            </strong>
                            )
                          </span>
                          <input
                            className="input input-full"
                            type="password"
                            autoComplete="off"
                            placeholder={
                              hasKey
                                ? "Enter new key to replace..."
                                : profile.kind === "gemini"
                                  ? "Paste Google AI Studio key (AIza...)..."
                                  : profile.kind === "groq"
                                    ? "Paste Groq API key (gsk_...)..."
                                    : "Paste API key..."
                            }
                            value={keyDraft}
                            onChange={(e) =>
                              setKeyDrafts((prev) => ({
                                ...prev,
                                [profile.id]: e.target.value,
                              }))
                            }
                          />
                        </label>
                        <button
                          type="button"
                          className="btn btn-primary btn-sm"
                          disabled={saving || !keyDraft.trim()}
                          onClick={async () => {
                            try {
                              await onSaveApiKey(profile.id, keyDraft.trim());
                              setKeyDrafts((prev) => ({
                                ...prev,
                                [profile.id]: "",
                              }));
                              void fetchModels(profile);
                            } catch {
                              // Error shown by hook
                            }
                          }}
                        >
                          Save Key
                        </button>
                        {hasKey && (
                          <button
                            type="button"
                            className="btn btn-ghost btn-sm btn-danger-text"
                            disabled={saving}
                            onClick={() => void onClearApiKey(profile.id)}
                          >
                            Clear
                          </button>
                        )}
                      </div>
                    )}

                    {/* Searchable Model Picker */}
                    <div className="drawer-section">
                      <span className="drawer-label">
                        Choose Model (searchable)
                      </span>
                      <ModelSearchPicker
                        models={discovered}
                        selectedModel={profile.model}
                        allowEmptyDefault={profile.kind === "opencode"}
                        loading={loadingProviderId === profile.id}
                        error={errorByProvider[profile.id] ?? null}
                        onSelect={(model) =>
                          handleUpdateProfile(
                            profile.id,
                            (p) => ({ ...p, model }),
                            model
                              ? `${profile.name} model set to ${model}.`
                              : `${profile.name} using default model.`
                          )
                        }
                        onRefresh={() =>
                          void fetchModels({
                            ...profile,
                            base_url: urlDraft.trim() || profile.base_url,
                          })
                        }
                      />
                    </div>

                    <div className="drawer-actions">
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        disabled={testingId !== null}
                        onClick={() => void handleRunTest(profile)}
                      >
                        {testingId === profile.id
                          ? "Sending test prompt..."
                          : `Test ${profile.name}`}
                      </button>
                    </div>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </section>

      {/* Voice Session Memory */}
      <section className="settings-section">
        <div className="section-title">Voice Memory</div>
        <div className="settings-list">
          <div className="setting-row">
            <div className="setting-info">
              <strong>Conversation memory</strong>
              <span>
                Reset active multi-turn voice context and OpenCode session.
              </span>
            </div>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={onClearConversation}
            >
              Clear Memory
            </button>
          </div>
        </div>
      </section>
    </div>
  );
}
