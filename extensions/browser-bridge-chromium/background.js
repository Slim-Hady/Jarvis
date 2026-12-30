/**
 * Jarvis Browser Bridge — Unified Firefox (MV2) & Chromium (MV3) Background Script
 * Maintains a WebSocket connection to ws://127.0.0.1:47892 and executes tab and
 * in-page commands requested by your local Jarvis runtime.
 *
 * Security invariants:
 * - Connects only to loopback 127.0.0.1:47892.
 * - Never reads, types, or stores passwords (content.js excludes type="password").
 * - Only navigates tabs to http:// or https:// URLs (rejects javascript:, file:, data:).
 */
const api = typeof browser !== "undefined" ? browser : chrome;
const BRIDGE_URL = "ws://127.0.0.1:47892";
const BROWSER_NAME = navigator.userAgent.includes("Firefox") ? "Firefox" : "Chromium";
const KEEPALIVE_ALARM = "jarvis-bridge-keepalive";

let ws = null;
let reconnectTimer = null;
let pingTimer = null;

function scheduleReconnect() {
  if (reconnectTimer) return;
  reconnectTimer = setTimeout(() => {
    reconnectTimer = null;
    connect();
  }, 2500);
}

function connect() {
  if (ws && (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING)) {
    return;
  }
  if (ws) {
    try {
      ws.onclose = null;
      ws.close();
    } catch {
      // ignore stale socket
    }
    ws = null;
  }

  try {
    ws = new WebSocket(BRIDGE_URL);
  } catch {
    scheduleReconnect();
    return;
  }

  ws.onopen = () => {
    ws.send(JSON.stringify({ type: "hello", browser: BROWSER_NAME }));
    // Keep MV3 service worker active while WebSocket traffic is flowing.
    if (pingTimer) clearInterval(pingTimer);
    pingTimer = setInterval(() => {
      if (ws && ws.readyState === WebSocket.OPEN) {
        ws.send(JSON.stringify({ type: "ping", ts: Date.now() }));
      } else if (pingTimer) {
        clearInterval(pingTimer);
        pingTimer = null;
      }
    }, 20000);
  };

  ws.onmessage = async (event) => {
    let req;
    try {
      req = JSON.parse(event.data);
    } catch {
      return;
    }
    if (!req || !req.id || !req.cmd) return;

    try {
      const data = await dispatchCommand(req.cmd, req.args || {});
      sendSafe({ id: req.id, ok: true, data });
    } catch (err) {
      sendSafe({
        id: req.id,
        ok: false,
        error: err instanceof Error ? err.message : String(err)
      });
    }
  };

  ws.onclose = () => {
    ws = null;
    if (pingTimer) {
      clearInterval(pingTimer);
      pingTimer = null;
    }
    scheduleReconnect();
  };

  ws.onerror = () => {
    try {
      ws && ws.close();
    } catch {
      // ignore
    }
  };
}

// MV3 service workers can be suspended by Chromium when idle or offline. An alarm
// wakes the worker periodically and reconnects if the socket dropped.
if (api.alarms) {
  try {
    api.alarms.create(KEEPALIVE_ALARM, { periodInMinutes: 0.5 });
    api.alarms.onAlarm.addListener((alarm) => {
      if (alarm && alarm.name === KEEPALIVE_ALARM) {
        if (!ws || ws.readyState !== WebSocket.OPEN) {
          connect();
        } else {
          // Extension API activity also resets Chromium's service-worker idle timer.
          api.runtime.getPlatformInfo(() => {});
        }
      }
    });
  } catch {
    // Firefox MV2 without alarms permission simply relies on persistent script + setTimeout.
  }
}

function sendSafe(obj) {
  if (ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify(obj));
  }
}

function safeHttpUrl(rawValue, { allowEmpty = false } = {}) {
  const raw = String(rawValue || "").trim();
  if (!raw) {
    if (allowEmpty) return null;
    throw new Error("Navigation URL is empty.");
  }
  const lower = raw.toLowerCase();
  let url;
  if (lower.startsWith("http://") || lower.startsWith("https://")) {
    url = raw;
  } else if (raw.includes(":") && !/^localhost:\d+/i.test(raw) && !/^127\.0\.0\.1:\d+/i.test(raw)) {
    throw new Error("Only http:// and https:// URLs are allowed.");
  } else {
    url = (/^localhost:\d+/i.test(raw) || /^127\.0\.0\.1:\d+/i.test(raw) ? "http://" : "https://") + raw;
  }
  if (!/^https?:\/\/[^\s]+$/i.test(url)) {
    throw new Error("Invalid http(s) URL.");
  }
  return url;
}

async function getActiveTab() {
  const tabs = await api.tabs.query({ active: true, currentWindow: true });
  if (tabs && tabs.length > 0) return tabs[0];
  const anyActive = await api.tabs.query({ active: true });
  if (anyActive && anyActive.length > 0) return anyActive[0];
  throw new Error("No active browser tab found.");
}

async function injectContentScript(tabId) {
  if (api.scripting && typeof api.scripting.executeScript === "function") {
    await api.scripting.executeScript({
      target: { tabId },
      files: ["content.js"]
    });
  } else {
    await api.tabs.executeScript(tabId, { file: "content.js" });
  }
}

async function sendToTabContent(tabId, cmd, args) {
  try {
    const res = await api.tabs.sendMessage(tabId, { cmd, args });
    if (res && res.ok) return res.data;
    throw new Error((res && res.error) || `In-page action '${cmd}' failed.`);
  } catch (err) {
    // Attempt on-demand script injection if the tab was opened before extension loaded.
    try {
      await injectContentScript(tabId);
      const retry = await api.tabs.sendMessage(tabId, { cmd, args });
      if (retry && retry.ok) return retry.data;
      throw new Error((retry && retry.error) || `In-page action '${cmd}' failed.`);
    } catch {
      throw new Error(
        `Cannot inspect or click inside this page (${err instanceof Error ? err.message : String(err)}).`
      );
    }
  }
}

async function dispatchCommand(cmd, args) {
  if (cmd === "get_state") {
    const allTabs = await api.tabs.query({});
    let active = null;
    try {
      active = await getActiveTab();
    } catch {
      active = allTabs.find((t) => t.active) || allTabs[0] || null;
    }
    let elements = [];
    let page_excerpt = "";

    if (active && active.id && active.url && /^https?:/i.test(active.url)) {
      try {
        const dom = await sendToTabContent(active.id, "inspect_dom", {});
        elements = dom.elements || [];
        page_excerpt = dom.page_excerpt || "";
      } catch {
        // Privileged or loading page — still return open tabs cleanly.
      }
    }

    return {
      tabs: allTabs.map((t) => ({
        id: t.id || 0,
        title: t.title || "",
        url: t.url || "",
        active: Boolean(t.active)
      })),
      active_url: (active && active.url) || "",
      active_title: (active && active.title) || "",
      elements,
      page_excerpt
    };
  }

  if (cmd === "click" || cmd === "type_text" || cmd === "scroll" || cmd === "read_page") {
    const tab = await getActiveTab();
    return await sendToTabContent(tab.id, cmd, args);
  }

  if (cmd === "navigate") {
    const tab = await getActiveTab();
    const url = safeHttpUrl(args.url);
    await api.tabs.update(tab.id, { url });
    return { url, title: tab.title || url };
  }

  if (cmd === "new_tab") {
    const url = safeHttpUrl(args.url, { allowEmpty: true });
    const createProps = { active: true };
    if (url) createProps.url = url;
    const created = await api.tabs.create(createProps);
    return { id: created.id, url: createProps.url || "about:newtab" };
  }

  if (cmd === "switch_tab") {
    const q = String(args.query || "").trim().toLowerCase();
    if (!q) throw new Error("Tab search query is empty.");
    const allTabs = await api.tabs.query({});
    const match = allTabs.find(
      (t) =>
        (t.title || "").toLowerCase().includes(q) ||
        (t.url || "").toLowerCase().includes(q)
    );
    if (!match) throw new Error(`No open tab matches "${args.query}".`);
    await api.tabs.update(match.id, { active: true });
    if (match.windowId && api.windows) {
      const p = api.windows.update(match.windowId, { focused: true });
      if (p && typeof p.catch === "function") p.catch(() => {});
    }
    return { id: match.id, title: match.title, url: match.url };
  }

  if (cmd === "close_tab") {
    const q = String(args.query || "").trim().toLowerCase();
    if (!q) {
      const tab = await getActiveTab();
      await api.tabs.remove(tab.id);
      return { closed: tab.title || tab.url || "active tab" };
    }
    const allTabs = await api.tabs.query({});
    const match = allTabs.find(
      (t) =>
        (t.title || "").toLowerCase().includes(q) ||
        (t.url || "").toLowerCase().includes(q)
    );
    if (!match) throw new Error(`No open tab matches "${args.query}".`);
    await api.tabs.remove(match.id);
    return { closed: match.title || match.url };
  }

  if (cmd === "history") {
    const tab = await getActiveTab();
    const dir = String(args.direction || "back").toLowerCase();
    if (dir === "forward") {
      await api.tabs.goForward(tab.id);
    } else if (dir === "reload") {
      await api.tabs.reload(tab.id);
    } else {
      await api.tabs.goBack(tab.id);
    }
    return { direction: dir };
  }

  throw new Error(`Unsupported browser command: ${cmd}`);
}

connect();
