# Jarvis Browser Bridge — Firefox (Manifest V2)

Connects your real logged-in Firefox directly to your local Jarvis desktop app over loopback (`ws://127.0.0.1:47892`) — never reads or types passwords.

For **Chrome, Edge, Brave, or Chromium**, use the sibling Manifest V3 bundle in [`../browser-bridge-chromium/`](../browser-bridge-chromium/) instead (Chromium browsers have disabled MV2).

## Install in Firefox (10 seconds)

Jarvis automatically syncs a persistent copy of this folder to your user data directory (`~/.local/share/jarvis/browser-bridge/firefox/` on Linux, `%APPDATA%\jarvis\browser-bridge\firefox\` on Windows) so it does not depend on an AppImage mount path.

1. In Jarvis, open **Settings → Desktop & Power → Extension Folder** (or open the folder above directly).
2. In Firefox, open `about:debugging#/runtime/this-firefox`.
3. Click **Load Temporary Add-on…** and select `manifest.json` from the `firefox` folder.
4. Check **Settings → Desktop & Power** in Jarvis — **Browser Bridge** turns green (**Connected (Firefox)**).

> **Note on temporary add-ons:** Firefox unloads temporary unpacked add-ons when the browser restarts. After restarting Firefox, reload it from the same `about:debugging` page (3 seconds) or click **Reload** on the temporary add-on.

## Privacy

- Loopback only (`127.0.0.1:47892`); the server rejects WebSocket clients without a `moz-extension://` or `chrome-extension://` Origin header.
- `content.js` never inspects or types into `<input type="password">` fields.
- Only `http://` and `https://` URLs are navigated via extension commands.
