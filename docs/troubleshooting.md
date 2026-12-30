# Troubleshooting

## "Wake-word model not downloaded" or Piper runtime not found

Open **Settings → Voice & Audio → Offline models** and click **Download Defaults**. It downloads, into your user data folder:

1. Piper `en_US-ryan-medium` voice (~63 MB `.onnx` + config) and the Piper standalone runtime (~20 MB Linux, ~22 MB Windows),
2. Sherpa-ONNX Zipformer KWS model (~15 MB) and Sherpa-ONNX shared runtime (~18 MB),
3. Silero VAD (~640 KB) and Whisper `base.en` int8 STT (~85 MB, fp32 copies removed after extraction so ~85 MB remain on disk).

Downloading is idempotent and skips components that are already present. Downloads write to `.part` files and rename atomically only when complete. Check **Voices Folder** and **Models Folder** buttons in the same Settings page to inspect the folders directly.

On Windows, if `piper.exe` or `sherpa-onnx-c-api.dll` fails to load with a missing DLL error, install [Visual C++ Redistributable (x64)](https://aka.ms/vs/17/release/vc_redist.x64.exe) and click **Download Defaults** again.

## Microphone isn't hearing or wake-word turns itself off

- **Windows:** check **Settings → Privacy & security → Microphone** and make sure **Microphone access** and **Let desktop apps access your microphone** are ON. If you selected a specific USB mic in Jarvis and unplugged it, Jarvis falls back to the default Windows input endpoint.
- **Linux:** Jarvis looks for `pw-record` (PipeWire), `parec` (PulseAudio / `pipewire-pulse`), or `arecord` (ALSA). `.deb` installs `pulseaudio-utils` automatically; on minimal PipeWire systems install `pipewire-bin` (`sudo apt install pipewire-bin`). Confirm `pactl list sources short` shows an input source that is not `.monitor`.
- If Jarvis fails to open the mic at boot, `wake_word_enabled` is automatically set back to `false` in `config.json` and the UI shows the real fault message instead of pretending to listen.
- For quiet USB microphones, Jarvis applies an 80 Hz high-pass filter and speech-adaptive gain; you can also adjust **End-of-speech pause** in Settings → Voice & Audio (default `0.85s` / `850` ms) if sentences are cut early or take too long to finalize.

## Jarvis opens apps/URLs but an action says it failed

That is intentional (`FR-13` truthful reporting): Jarvis verifies external results rather than assuming success.

- **Open App:** pass an app installed on your machine or edit the shortcut in **Settings → Shortcuts**. On Windows Jarvis tries direct `PATH` launch, `.cmd` shims via `where.exe`, then Windows App Paths (`.exe`).
- **Close App:** if an app has unsaved work or refuses WM_CLOSE, Jarvis reports that it could not close it instead of force-killing (`taskkill` without `/F`).
- **Media control on Linux:** install `playerctl` (`sudo apt install playerctl`) and make sure a media player (Firefox, Chrome, Spotify, VLC) is playing something. On Windows Jarvis sends global media keys and reports `"Sent ... media key"` because global keys cannot confirm which player received them.

## Browser Bridge won't connect

1. Open **Settings → Desktop & Power → Extension Folder**. It opens `<data_dir>/browser-bridge/` containing `firefox/` and `chromium/` (copied into your persistent data folder on startup).
2. **Firefox:** `about:debugging#/runtime/this-firefox` → **Load Temporary Add-on…** → select `firefox/manifest.json`. Temporary add-ons unload when Firefox restarts — load it again after restarting Firefox. For permanent unsigned installation you need Firefox Developer Edition/Nightly with `xpinstall.signatures.required` set to `false`, or a Mozilla-signed add-on.
3. **Chrome, Edge, Brave, Chromium:** open `chrome://extensions` (or `edge://extensions` / `brave://extensions`), turn on **Developer mode** (top right), click **Load unpacked**, and select the `chromium/` folder.
4. Click **Refresh** in Jarvis — status should show **Connected (Firefox)** or **Connected (Chromium)** on `127.0.0.1:47892`.
5. If another Jarvis instance or process is already bound to port `47892`, quit the other instance from its system tray icon.

## Windows SmartScreen says "Windows protected your PC"

Jarvis's Windows installers are not Authenticode code-signed. Click **More info → Run anyway**. Always download installers from this repository's [Releases](https://github.com/Slim-Hady/Jarvis/releases) page.

## `.deb` install fails or AppImage won't run on Linux

- **`.deb` dependency errors:** run `sudo apt install ./Jarvis-Linux-Debian-Ubuntu.deb` from the folder containing the file (letting `apt` resolve dependencies), not `dpkg -i` alone. If you already used `dpkg -i`, run `sudo apt --fix-broken install`.
- **AppImage not executable:** `chmod +x Jarvis-Linux.AppImage`.
- **AppImage FUSE error:** install `libfuse2` (Ubuntu 22.04) or `libfuse2t64` (Ubuntu 24.04+), or run `./Jarvis-Linux.AppImage --appimage-extract-and-run`.
- **Black or blank WebView window on Linux with NVIDIA drivers:** launch once with `WEBKIT_DISABLE_DMABUF_RENDERER=1 ./Jarvis-Linux.AppImage` to work around WebKitGTK GBM/DMABUF driver issues.
- **Settings → Models: "secret-tool is unavailable" on Linux:** install `libsecret-tools` (`sudo apt install libsecret-tools`) and make sure your desktop's Secret Service keyring is unlocked in your current session.

## Updates aren't installing automatically

- Built-in signed updates require reaching GitHub's release feed for this repository. **While `Slim-Hady/Jarvis` is private, GitHub returns 404 for unauthenticated release downloads** — Jarvis intentionally skips silently on startup and explains this when you click **Check for updates**. Download the latest installer from [Releases](https://github.com/Slim-Hady/Jarvis/releases) while private, or make the repository public.
- On Linux, built-in updates apply to the **AppImage** (it updates itself in place). If you installed `.deb`, download and install the newer `.deb` instead.

## Quitting completely vs running in the background

When **Run in background (low-RAM tray mode)** is ON (default), closing the main window hides/destroys its WebView to free RAM while the tray icon and (if enabled) wake-word keep running. To exit completely with **zero** background process and mic closed:

- Say **"Jarvis turn off"** while awake, or
- Click **Turn Off / Quit** in **Settings → Desktop & Power**, or
- Right-click the system tray icon → **Quit**.
