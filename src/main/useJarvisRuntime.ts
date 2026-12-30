import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  ASSISTANT_ACTIVITY_EVENT,
  ASSISTANT_STATE_EVENT,
  CONFIG_UPDATED_EVENT,
  DOWNLOAD_PROGRESS_EVENT,
  STT_TRANSCRIPT_EVENT,
  type AppConfig,
  type AppSnapshot,
  type AssetFolderKind,
  type AssetsInventory,
  type AssistantActivityEvent,
  type AssistantState,
  type ConfigPatch,
  type DownloadProgressEvent,
  type ProviderProfile,
  type ProviderTestResult,
  type SttTranscriptEvent,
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

  const reload = useCallback(async () => {
    try {
      const snap = await invoke<AppSnapshot>("get_snapshot");
      setSnapshot(snap);
      setDraft(snap.config);
    } catch (err) {
      setNotice({
        tone: "error",
        text: `Failed to load runtime state: ${String(err)}`,
      });
    }
  }, []);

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

    return () => {
      void unlistenState.then((fn) => fn());
      void unlistenConfig.then((fn) => fn());
      void unlistenDownload.then((fn) => fn());
      void unlistenTranscript.then((fn) => fn());
      void unlistenActivity.then((fn) => fn());
    };
  }, [reload]);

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

  const downloadDefaults = useCallback(async () => {
    setDownloading(true);
    setDownloadProgress({
      asset: "all",
      status: "starting",
      downloaded_bytes: 0,
      total_bytes: null,
      percent: 2,
      message: "Connecting to model releases...",
    });
    setNotice(null);

    try {
      const assets = await invoke<AssetsInventory>("download_default_assets");
      const fresh = await invoke<AppSnapshot>("get_snapshot");
      setSnapshot({ ...fresh, assets });
      setNotice({
        tone: "success",
        text: "Default Ryan voice and Sherpa-ONNX wake model downloaded.",
      });
    } catch (err) {
      setNotice({ tone: "error", text: String(err) });
    } finally {
      setDownloading(false);
    }
  }, []);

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

  const quitApp = useCallback(async () => {
    await invoke("quit_app");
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
    applyPatch,
    toggleWakeWord,
    triggerPushToTalk,
    stopAssistant,
    previewState,
    refreshAssets,
    openAssetsFolder,
    downloadDefaults,
    testGreeting,
    testShortcut,
    resetDefaultShortcuts,
    listProviderModels,
    saveProviderApiKey,
    clearProviderApiKey,
    testProviderConnection,
    clearConversation,
    openBrowserExtensionFolder,
    reload,
    quitApp,
  };
}
