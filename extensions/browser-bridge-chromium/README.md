# Jarvis Browser Bridge — Chrome / Edge / Brave / Chromium (Manifest V3)

Manifest V3 unpacked extension connecting Chromium-based browsers to your local Jarvis desktop app over loopback (`ws://127.0.0.1:47892`).

## Install in Chrome, Edge, or Brave (15 seconds)

1. In Jarvis, open **Settings → Desktop & Power → Extension Folder** and note the `chromium` subfolder path (`~/.local/share/jarvis/browser-bridge/chromium/` on Linux, `%APPDATA%\jarvis\browser-bridge\chromium\` on Windows).
2. Open `chrome://extensions` (or `edge://extensions` / `brave://extensions`).
3. Enable **Developer mode** (toggle in the top-right corner).
4. Click **Load unpacked** and select the `chromium` folder (the folder containing `manifest.json`).
5. In Jarvis, click **Refresh** next to Browser Bridge — status turns green (**Connected (Chromium)**).

## How MV3 keepalive works

This bundle uses a background service worker with a `chrome.alarms` keepalive every 30 seconds plus a lightweight WebSocket heartbeat every 20 seconds while connected, so Chromium's service-worker idle suspension does not silently drop Jarvis's connection.

## Privacy

- Loopback only (`127.0.0.1:47892`); rejects WebSocket Origins other than browser extensions.
- `content.js` never reads or types into password fields.
- Only `http://` and `https://` URLs can be opened or navigated by commands.
