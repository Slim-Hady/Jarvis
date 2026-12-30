/**
 * Jarvis Browser Bridge — Persistent Background Script
 * Maintains a lightweight WebSocket connection to ws://127.0.0.1:47892
 * and executes tab & in-page commands requested by your local Jarvis runtime.
 */
const api = typeof browser !== "undefined" ? browser : chrome;
const BRIDGE_URL = "ws://127.0.0.1:47892";
const BROWSER_NAME = navigator.userAgent.includes("Firefox") ? "Firefox" : "Chromium";

let ws = null;
let reconnectTimer = null;

function scheduleReconnect() {
  if (reconnectTimer) return;
  reconnectTimer = setTimeout(() => {
    reconnectTimer = null;
    connect();
  }, 2500);
}

function connect() {
  try {
    ws = new WebSocket(BRIDGE_URL);
  } catch {
    scheduleReconnect();
    return;
  }

  ws.onopen = () => {
    ws.send(JSON.stringify({ type: "hello", browser: BROWSER_NAME }));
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

function sendSafe(obj) {
  if (ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify(obj));
  }
}

async function getActiveTab() {
  const tabs = await api.tabs.query({ active: true, currentWindow: true });
  if (tabs && tabs.length > 0) return tabs[0];
  const anyActive = await api.tabs.query({ active: true });
  if (anyActive && anyActive.length > 0) return anyActive[0];
  throw new Error("No active browser tab found.");
}

async function sendToTabContent(tabId, cmd, args) {
  try {
    const res = await api.tabs.sendMessage(tabId, { cmd, args });
    if (res && res.ok) return res.data;
    throw new Error((res && res.error) || `In-page action '${cmd}' failed.`);
  } catch (err) {
    // Attempt on-demand script injection if the tab was opened before extension loaded.
    try {
      await api.tabs.executeScript(tabId, { file: "content.js" });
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
    const active = allTabs.find((t) => t.active) || allTabs[0] || null;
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
    const raw = String(args.url || "").trim();
    if (!raw) throw new Error("Navigation URL is empty.");
    const url = raw.includes("://") || raw.startsWith("about:") ? raw : `https://${raw}`;
    await api.tabs.update(tab.id, { url });
    return { url, title: tab.title || url };
  }

  if (cmd === "new_tab") {
    const raw = String(args.url || "").trim();
    const createProps = { active: true };
    if (raw) {
      createProps.url = raw.includes("://") || raw.startsWith("about:") ? raw : `https://${raw}`;
    }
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
    if (match.windowId) {
      await api.windows.update(match.windowId, { focused: true }).catch(() => {});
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
