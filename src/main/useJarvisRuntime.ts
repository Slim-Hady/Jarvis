import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  ASSISTANT_ACTIVITY_EVENT,
  ASSISTANT_STATE_EVENT,
  CONFIG_UPDATED_EVENT,
  DOWNLOAD_PROGRESS_EVENT,
  JOB_UPDATED_EVENT,
  LIVE_STATUS_EVENT,
  STT_TRANSCRIPT_EVENT,
  UPDATE_AVAILABLE_EVENT,
  UPDATE_PROGRESS_EVENT,
  WORKSPACE_UPDATED_EVENT,
  type AppConfig,
  type AppSnapshot,
  type AssetFolderKind,
  type AssetPackKind,
  type AssetsInventory,
  type AssistantActivityEvent,
  type AssistantState,
  type ConfigPatch,
  type DownloadProgressEvent,
  type JobSnapshot,
  type LiveVoiceStatus,
  type ProviderProfile,
  type ProviderTestResult,
  type SttTranscriptEvent,
  type UpdateStatusPayload,
  type WorkspaceDetail,
  type WorkspaceMode,
  type WorkspaceSummary,
} from "../types";

export interface NoticeBanner {
  tone: "info" | "success" | "error";
  text: string;
}

/**
 * Centralizes all Tauri IPC commands and live Rust event subscriptions
 * for the `main` Control Workspace window.
 */
export function useJarvisRuntime() {
  const [snapshot, setSnapshot] = useState<AppSnapshot | null>(null);
  const [draft, setDraft] = useState<AppConfig | null>(null);
  const [notice, setNotice] = useState<NoticeBanner | null>(null);
  const [saving, setSaving] = useState(false);
  const [downloading, setDownloading] = useState(false);
  const [downloadProgress, setDownloadProgress] =
    useState<DownloadProgressEvent | null>(null);
  const [lastHeard, setLastHeard] = useState<SttTranscriptEvent | null>(null);
  const [lastActivity, setLastActivity] =
    useState<AssistantActivityEvent | null>(null);
  const [workspaces, setWorkspaces] = useState<WorkspaceSummary[]>([]);
  const [activeWorkspace, setActiveWorkspace] =
    useState<WorkspaceDetail | null>(null);
  const [activeJob, setActiveJob] = useState<JobSnapshot | null>(null);
  const [liveVoice, setLiveVoice] = useState<LiveVoiceStatus | null>(null);
  const [updateStatus, setUpdateStatus] = useState<UpdateStatusPayload | null>(
    null
  );
  const [updateBusy, setUpdateBusy] = useState<"check" | "install" | null>(null);
  const [updateProgress, setUpdateProgress] = useState<number | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [updateBannerDismissed, setUpdateBannerDismissed] = useState(false);

  const loadWorkspaces = useCallback(async (preferredId?: string) => {
    try {
      const list = await invoke<WorkspaceSummary[]>("list_workspaces");
      setWorkspaces(list);
      const targetId =
        preferredId || list[0]?.meta.id || "general";
      const detail = await invoke<WorkspaceDetail>("get_workspace", {
        id: targetId,
      });
      setActiveWorkspace(detail);
    } catch {
      // Ignore transient startup race
    }
  }, []);

  const reload = useCallback(async () => {
    try {
      const snap = await invoke<AppSnapshot>("get_snapshot");
      setSnapshot(snap);
      setDraft(snap.config);
      setActiveJob(snap.active_job ?? null);
      setLiveVoice(snap.live_voice ?? null);
      if (snap.pending_update) {
        setUpdateStatus(snap.pending_update);
      }
      await loadWorkspaces(snap.config.active_workspace_id);
    } catch (err) {
      setNotice({
        tone: "error",
        text: `Failed to load runtime state: ${String(err)}`,
      });
    }
  }, [loadWorkspaces]);

  useEffect(() => {
    void reload();

    const unlistenState = listen<AssistantState>(
      ASSISTANT_STATE_EVENT,
      (event) => {
        setSnapshot((prev) =>
          prev ? { ...prev, state: event.payload } : prev
        );
      }
    );

    const unlistenConfig = listen<AppConfig>(CONFIG_UPDATED_EVENT, (event) => {
      setSnapshot((prev) =>
        prev ? { ...prev, config: event.payload } : prev
      );
      setDraft(event.payload);
    });

    const unlistenDownload = listen<DownloadProgressEvent>(
      DOWNLOAD_PROGRESS_EVENT,
      (event) => {
        setDownloadProgress(event.payload);
      }
    );

    const unlistenTranscript = listen<SttTranscriptEvent>(
      STT_TRANSCRIPT_EVENT,
      (event) => {
        setLastHeard(event.payload);
      }
    );

    const unlistenActivity = listen<AssistantActivityEvent>(
      ASSISTANT_ACTIVITY_EVENT,
      (event) => {
        setLastActivity(event.payload);
      }
    );

    const unlistenWorkspace = listen<string>(
      WORKSPACE_UPDATED_EVENT,
      (event) => {
        void loadWorkspaces(event.payload);
      }
    );

    const unlistenJob = listen<JobSnapshot>(JOB_UPDATED_EVENT, (event) => {
      setActiveJob(event.payload);
    });

    const unlistenLive = listen<LiveVoiceStatus>(LIVE_STATUS_EVENT, (event) => {
      setLiveVoice(event.payload);
    });

    const unlistenUpdateAvailable = listen<UpdateStatusPayload>(
      UPDATE_AVAILABLE_EVENT,
      (event) => {
        setUpdateStatus(event.payload);
        if (event.payload.available) {
          setUpdateBannerDismissed(false);
        }
      }
    );

    const unlistenUpdateProgress = listen<{ percent: number }>(
      UPDATE_PROGRESS_EVENT,
      (event) => {
        setUpdateProgress(event.payload.percent);
      }
    );

    return () => {
      void unlistenState.then((fn) => fn());
      void unlistenConfig.then((fn) => fn());
      void unlistenDownload.then((fn) => fn());
      void unlistenTranscript.then((fn) => fn());
      void unlistenActivity.then((fn) => fn());
      void unlistenWorkspace.then((fn) => fn());
      void unlistenJob.then((fn) => fn());
      void unlistenLive.then((fn) => fn());
      void unlistenUpdateAvailable.then((fn) => fn());
      void unlistenUpdateProgress.then((fn) => fn());
    };
  }, [reload, loadWorkspaces]);

  const applyPatch = useCallback(
    async (patch: ConfigPatch, successMsg?: string) => {
      setSaving(true);
      try {
        const updated = await invoke<AppConfig>("update_config", { patch });
        setDraft(updated);
        const fresh = await invoke<AppSnapshot>("get_snapshot");
        setSnapshot(fresh);
        if (successMsg) {
          setNotice({ tone: "success", text: successMsg });
        }
      } catch (err) {
        setNotice({ tone: "error", text: String(err) });
      } finally {
        setSaving(false);
      }
    },
    []
  );

  const toggleWakeWord = useCallback(async (enabled: boolean) => {
    setNotice(null);
    try {
      await invoke<boolean>("set_wake_word_enabled", { enabled });
      const fresh = await invoke<AppSnapshot>("get_snapshot");
      setSnapshot(fresh);
      setDraft(fresh.config);
      setNotice({
        tone: "success",
        text: enabled
          ? `Wake-word listening enabled for "${fresh.config.wake_phrase}".`
          : "Wake-word listening disabled. Microphone closed.",
      });
    } catch (err) {
      const fresh = await invoke<AppSnapshot>("get_snapshot").catch(() => null);
      if (fresh) {
        setSnapshot(fresh);
        setDraft(fresh.config);
      }
      setNotice({ tone: "error", text: String(err) });
    }
  }, []);

  const triggerPushToTalk = useCallback(async () => {
    setNotice(null);
    try {
      await invoke("trigger_push_to_talk");
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    }
  }, []);

  const stopAssistant = useCallback(async () => {
    await invoke("stop_assistant");
  }, []);

  const previewState = useCallback(async (target: AssistantState) => {
    setNotice(null);
    await invoke("preview_state", { target });
  }, []);

  const refreshAssets = useCallback(async () => {
    try {
      const assets = await invoke<AssetsInventory>("refresh_assets");
      setSnapshot((prev) =>
        prev
          ? {
              ...prev,
              assets,
              kws_ready: assets.kws.ready,
              tts_ready: assets.voices.some(
                (v) => v.id === prev.config.active_voice
              ),
            }
          : prev
      );
      setNotice({
        tone: "info",
        text: `Discovered ${assets.voices.length} offline voice(s).`,
      });
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    }
  }, []);

  const openAssetsFolder = useCallback(async (kind: AssetFolderKind) => {
    try {
      await invoke("open_assets_folder", { kind });
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    }
  }, []);

  const downloadPack = useCallback(async (pack: AssetPackKind) => {
    const labels: Record<AssetPackKind, string> = {
      wake_lite: "Wake Word pack ('Hey Jarvis' + VAD) installed.",
      offline_voice: "Offline Piper voice (Ryan) installed.",
      offline_stt: "Offline Whisper tiny.en STT installed.",
      custom_wake: "Custom wake-phrase spotter installed.",
    };
    setDownloading(true);
    setDownloadProgress({
      asset: pack,
      status: "starting",
      downloaded_bytes: 0,
      total_bytes: null,
      percent: 2,
      message: "Connecting to model releases...",
    });
    setNotice(null);

    try {
      const assets = await invoke<AssetsInventory>("download_asset_pack", {
        pack,
      });
      const fresh = await invoke<AppSnapshot>("get_snapshot");
      setSnapshot({ ...fresh, assets });
      setNotice({
        tone: "success",
        text: labels[pack],
      });
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    } finally {
      setDownloading(false);
    }
  }, []);

  const downloadDefaults = useCallback(async () => {
    await downloadPack("wake_lite");
  }, [downloadPack]);

  const testGreeting = useCallback(async (previewText: string) => {
    setNotice(null);
    try {
      await invoke("test_greeting");
      setNotice({ tone: "info", text: `Speaking: "${previewText}"` });
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    }
  }, []);

  const testShortcut = useCallback(async (id: string, name: string) => {
    setNotice(null);
    try {
      await invoke("test_shortcut", { id });
      setNotice({ tone: "success", text: `Ran shortcut "${name}".` });
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    }
  }, []);

  const resetDefaultShortcuts = useCallback(async () => {
    setSaving(true);
    setNotice(null);
    try {
      const updated = await invoke<AppConfig>("reset_default_shortcuts");
      setDraft(updated);
      const fresh = await invoke<AppSnapshot>("get_snapshot");
      setSnapshot(fresh);
      setNotice({ tone: "success", text: "Built-in voice commands reset to defaults." });
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    } finally {
      setSaving(false);
    }
  }, []);

  const listProviderModels = useCallback(
    async (
      providerId: string,
      profileOverride?: ProviderProfile
    ): Promise<string[]> => {
      return await invoke<string[]>("list_provider_models", {
        providerId,
        profileOverride: profileOverride ?? null,
      });
    },
    []
  );

  const saveProviderApiKey = useCallback(
    async (providerId: string, apiKey: string) => {
      setSaving(true);
      setNotice(null);
      try {
        await invoke("set_provider_api_key", { providerId, apiKey });
        const fresh = await invoke<AppSnapshot>("get_snapshot");
        setSnapshot(fresh);
        setNotice({
          tone: "success",
          text: "API key saved securely in your OS Keyring.",
        });
      } catch (err) {
        setNotice({ tone: "error", text: String(err) });
        throw err;
      } finally {
        setSaving(false);
      }
    },
    []
  );

  const clearProviderApiKey = useCallback(async (providerId: string) => {
    setSaving(true);
    setNotice(null);
    try {
      await invoke("clear_provider_api_key", { providerId });
      const fresh = await invoke<AppSnapshot>("get_snapshot");
      setSnapshot(fresh);
      setNotice({
        tone: "info",
        text: "API key removed from your OS Keyring.",
      });
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    } finally {
      setSaving(false);
    }
  }, []);

  const testProviderConnection = useCallback(
    async (providerId?: string): Promise<ProviderTestResult> => {
      setNotice(null);
      const res = await invoke<ProviderTestResult>("test_provider_connection", {
        providerId: providerId ?? null,
      });
      setNotice({
        tone: res.ok ? "success" : "error",
        text: res.detail,
      });
      return res;
    },
    []
  );

  const clearConversation = useCallback(async () => {
    await invoke("clear_conversation");
    setNotice({ tone: "info", text: "Active voice conversation memory cleared." });
  }, []);

  const openBrowserExtensionFolder = useCallback(async () => {
    try {
      await invoke("open_browser_extension_folder");
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    }
  }, []);

  const launchJarvisBrowser = useCallback(async () => {
    setNotice({ tone: "info", text: "Launching Jarvis-managed browser..." });
    try {
      const browserName = await invoke<string>("launch_jarvis_browser");
      const fresh = await invoke<AppSnapshot>("get_snapshot");
      setSnapshot(fresh);
      setNotice({
        tone: "success",
        text: `Connected to ${browserName}. Sign in once and your logins stay saved.`,
      });
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    }
  }, []);

  const selectWorkspace = useCallback(
    async (id: string) => {
      try {
        const detail = await invoke<WorkspaceDetail>("set_active_workspace", {
          id,
        });
        setActiveWorkspace(detail);
        await loadWorkspaces(detail.meta.id);
      } catch (err) {
        setNotice({ tone: "error", text: String(err) });
      }
    },
    [loadWorkspaces]
  );

  const createWorkspace = useCallback(
    async (
      name: string,
      goal: string,
      mode: WorkspaceMode,
      language: string
    ) => {
      setSaving(true);
      try {
        const detail = await invoke<WorkspaceDetail>("create_workspace", {
          name,
          goal,
          mode,
          language,
        });
        setActiveWorkspace(detail);
        await loadWorkspaces(detail.meta.id);
        setNotice({
          tone: "success",
          text: `Created workspace "${detail.meta.name}".`,
        });
        return detail;
      } catch (err) {
        setNotice({ tone: "error", text: String(err) });
        throw err;
      } finally {
        setSaving(false);
      }
    },
    [loadWorkspaces]
  );

  const updateWorkspacePlan = useCallback(
    async (id: string, planMd: string) => {
      setSaving(true);
      try {
        const detail = await invoke<WorkspaceDetail>("update_workspace_plan", {
          id,
          planMd,
        });
        setActiveWorkspace(detail);
        await loadWorkspaces(id);
        setNotice({ tone: "success", text: "Saved plan.md." });
      } catch (err) {
        setNotice({ tone: "error", text: String(err) });
      } finally {
        setSaving(false);
      }
    },
    [loadWorkspaces]
  );

  const toggleWorkspaceTodo = useCallback(
    async (id: string, lineIndex: number) => {
      try {
        const detail = await invoke<WorkspaceDetail>("toggle_workspace_todo", {
          id,
          lineIndex,
        });
        setActiveWorkspace(detail);
        await loadWorkspaces(id);
      } catch (err) {
        setNotice({ tone: "error", text: String(err) });
      }
    },
    [loadWorkspaces]
  );

  const deleteWorkspace = useCallback(
    async (id: string) => {
      try {
        await invoke("delete_workspace", { id });
        await loadWorkspaces("general");
        setNotice({ tone: "info", text: "Workspace removed." });
      } catch (err) {
        setNotice({ tone: "error", text: String(err) });
      }
    },
    [loadWorkspaces]
  );

  const clearWorkspaceHistory = useCallback(
    async (id: string) => {
      await invoke("clear_workspace_history", { id });
      await loadWorkspaces(id);
      setNotice({ tone: "info", text: "Workspace conversation cleared." });
    },
    [loadWorkspaces]
  );

  const sendUserMessage = useCallback(
    async (text: string, speakReply?: boolean) => {
      const clean = text.trim();
      if (!clean) return;
      await invoke("send_user_message", {
        text: clean,
        speakReply: speakReply ?? null,
      });
    },
    []
  );

  const quitApp = useCallback(async () => {
    await invoke("quit_app");
  }, []);

  const approveAgentAction = useCallback(
    async (jobId: string, approved: boolean) => {
      try {
        const updated = await invoke<JobSnapshot>("approve_agent_action", {
          jobId,
          approved,
        });
        setActiveJob(updated);
      } catch (err) {
        setNotice({ tone: "error", text: String(err) });
      }
    },
    []
  );

  const cancelActiveJob = useCallback(async () => {
    try {
      await invoke("cancel_active_job");
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    }
  }, []);

  const checkForUpdate = useCallback(async (manual = true) => {
    setUpdateBusy("check");
    setUpdateError(null);
    try {
      const result = await invoke<UpdateStatusPayload>("check_for_update", {
        manual,
      });
      setUpdateStatus(result);
      if (result.available) {
        setUpdateBannerDismissed(false);
      } else if (manual && result.message) {
        setNotice({ tone: "info", text: result.message });
      }
    } catch (err) {
      setUpdateError(String(err));
    } finally {
      setUpdateBusy(null);
    }
  }, []);

  const installUpdate = useCallback(async () => {
    setUpdateBusy("install");
    setUpdateError(null);
    setUpdateProgress(0);
    try {
      const msg = await invoke<string>("install_update");
      if (msg) {
        setNotice({ tone: "success", text: msg });
      }
      setUpdateBusy(null);
      setUpdateProgress(null);
    } catch (err) {
      setUpdateError(String(err));
      setNotice({ tone: "error", text: String(err) });
      setUpdateBusy(null);
      setUpdateProgress(null);
    }
  }, []);

  return {
    snapshot,
    draft,
    setDraft,
    notice,
    dismissNotice: () => setNotice(null),
    saving,
    downloading,
    downloadProgress,
    lastHeard,
    lastActivity,
    workspaces,
    activeWorkspace,
    activeJob,
    liveVoice,
    updateStatus,
    updateBusy,
    updateProgress,
    updateError,
    updateBannerDismissed,
    dismissUpdateBanner: () => setUpdateBannerDismissed(true),
    checkForUpdate,
    installUpdate,
    applyPatch,
    toggleWakeWord,
    triggerPushToTalk,
    stopAssistant,
    previewState,
    refreshAssets,
    openAssetsFolder,
    downloadDefaults,
    downloadPack,
    testGreeting,
    testShortcut,
    resetDefaultShortcuts,
    listProviderModels,
    saveProviderApiKey,
    clearProviderApiKey,
    testProviderConnection,
    clearConversation,
    openBrowserExtensionFolder,
    launchJarvisBrowser,
    selectWorkspace,
    createWorkspace,
    updateWorkspacePlan,
    toggleWorkspaceTodo,
    deleteWorkspace,
    clearWorkspaceHistory,
    sendUserMessage,
    approveAgentAction,
    cancelActiveJob,
    reload,
    quitApp,
  };
}
