export interface ReleaseHighlight {
  title: string;
  detail: string;
}

const VERSION_HIGHLIGHTS: Record<string, ReleaseHighlight[]> = {
  "0.2.8": [
    {
      title: "Pure-Rust Extraction (Fixes Windows Wake Word & Offline Pack Downloads)",
      detail:
        "No more `tar.exe` / `bzip2 -d` errors on Windows: `.tar.bz2`, `.tar.gz`, and `.zip` packs now extract cleanly in pure Rust on both Windows and Linux.",
    },
    {
      title: "Native Win32 Screen Capture (Zero Hidden PowerShell)",
      detail:
        "Replaced hidden PowerShell screenshots on Windows with `< 15 ms` native Win32 GDI BitBlt capture — far faster and eliminates PowerShell antivirus false positives.",
    },
    {
      title: "Fixed Windows ONNX/Sherpa DLL Loading & Startup Diagnostics",
      detail:
        "Properly registers extracted Windows DLL folders via `SetDefaultDllDirectories` + `AddDllDirectory`, restores full 1 MB Windows thread stacks for COM/Winsock, logs startup details to `%APPDATA%\\jarvis\\jarvis.log`, and embeds the visible WebView2 bootstrapper.",
    },
  ],
  "0.2.7": [
    {
      title: "AppImage Visual Clicking & Host App Fix (Wayland + All Linux Distros)",
      detail:
        "Strips AppImage-injected library/Python/GTK paths before running host tools so Wayland RemoteDesktop visual clicks inside Firefox and host apps work cleanly on Pop!_OS, Ubuntu 24.04+, Fedora, and Arch.",
    },
    {
      title: "Real Speaker Loudness Metering on Linux (Windows WASAPI Parity)",
      detail:
        "Checks actual speaker audio energy before muting your mic when Screen Audio Listening is Off — silent open audio streams (like opencode or idle tabs) can no longer silence Jarvis.",
    },
    {
      title: "Multilingual Sleep / Hide / Appear + Real Live Sleep Tool",
      detail:
        "Understands Arabic, English, and German commands ('Jarvis سليب', 'جارفيس نام', 'Jarvis go to sleep', 'جارفيس اخفي') and properly disconnects Gemini Live into Standby when the sleep tool runs.",
    },
  ],
  "0.2.6": [
    {
      title: "Strict Single-Instance Guard (No More Duplicate Jarvis or Double Voices)",
      detail:
        "Only one Jarvis instance can ever run at a time on Windows and Linux. Re-launching focuses the existing window instead of spawning a second floating HUD or second voice, and Update & Restart hands over cleanly.",
    },
    {
      title: "Zero Self-Echo Feedback Loop (Even with Screen Audio Listening On)",
      detail:
        "Jarvis now tracks actual OS speaker drain completion plus a 750 ms acoustic echo tail and blocks queued mic frames while speaking — so Jarvis never hears or replies to its own voice, even with open speakers or Screen Audio Listening enabled.",
    },
    {
      title: "Floating HUD Stays Hidden & Instant Sleep/Hide Shortcuts",
      detail:
        "Errors no longer re-spawn a dismissed red floating HUD, clicking × or saying 'Jarvis, hide' unmaps the orb immediately and keeps it hidden, and 'Jarvis, sleep' works right after 'Jarvis, hide'.",
    },
    {
      title: "Single-Voice Exclusivity & Better Quiet-Mic Wake Sensitivity",
      detail:
        "Built-in shortcuts and reminders never play a second competing TTS stream while Gemini Live is active, and OpenWakeWord wakes reliably even at ~40% OS mic gain while keeping standby CPU under 0.5%.",
    },
  ],
  "0.2.5": [
    {
      title: "Model Thinking Level Control (Minimal / Low / Medium / High)",
      detail:
        "Pick your preferred speed-vs-reasoning tradeoff right in Settings → Models for both real-time Gemini Live and REST models.",
    },
    {
      title: "Seamless Live Auto-Reconnect & Reliable Browser Navigation",
      detail:
        "Gemini Live now silently reconnects on server GoAway or brief socket drops instead of flashing a red stop error, and browser navigation automatically opens URLs directly if Firefox wasn't focused.",
    },
    {
      title: "Follows Your OS Default Mic + Wake Word On by Default",
      detail:
        "Jarvis automatically tracks the microphone or headset selected in your OS Sound Settings (and displays its active name in Settings), defaults Wake Word to On, and auto-starts listening as soon as the ~12 MB wake pack installs.",
    },
    {
      title: "Ultra-Low Standby CPU (<0.5%)",
      detail:
        "Added a Siri-style silence energy gate to OpenWakeWord so quiet-room standby CPU drops from ~3.3% down to near zero while keeping instant 'Hey Jarvis' wake-up.",
    },
  ],
  "0.2.4": [
    {
      title: "Up to ~60% Smaller App Binary",
      detail:
        "Enabled size optimization, symbol stripping, and thin LTO in release builds so Windows (.exe/.msi) and Linux (.deb/.AppImage) downloads are much lighter with zero speed loss.",
    },
    {
      title: "Tiny ~12 MB Wake-Word Pack (95% Smaller First Run!)",
      detail:
        "First launch no longer forces a ~360 MB offline download. Talk immediately with Gemini Live (0 MB), or install just the ~12 MB 'Hey Jarvis' wake pack — with Offline Piper Voice, Whisper tiny.en STT, and Custom Wake Phrase strictly optional in Settings → Voice & Audio.",
    },
    {
      title: "Automatic Stale Download Cleanup",
      detail:
        "Automatically clears abandoned .part temp files from prior interrupted downloads to reclaim disk space.",
    },
  ],
  "0.2.3": [
    {
      title: "Listen to Screen / Recording Audio Control",
      detail:
        "Off by default in Settings → Voice & Audio so Jarvis automatically pauses listening while videos, recordings, or media play on your speakers — turn it On whenever you want Jarvis to hear a recording and answer it.",
    },
    {
      title: "Top-Right Settings Updater & Release Badge",
      detail:
        "See your installed release number right in the top-right corner of Settings, click Check for Updates (with clear 'No update available' feedback), and Update & Restart in one click across Windows and Linux.",
    },
    {
      title: "What's New Feature Guide",
      detail:
        "Preview upcoming features directly inside the update banner before upgrading, and get a clean summary of everything new right after each update.",
    },
    {
      title: "Low-CPU Pure-Rust Vision & Strict Language Mirroring",
      detail:
        "20 ms pure-Rust screen vision (zero Python/Pillow needed on Windows & Linux), fast low-latency Gemini Live thinking, and strict per-turn language mirroring so English never stays stuck in Arabic.",
    },
  ],
  "0.2.2": [
    {
      title: "Always-Visible Update Button & Banner",
      detail:
        "Automatic release checks on Windows, Linux AppImage, and Linux .deb with a glowing Sidebar update button and top banner.",
    },
    {
      title: "Pure-Rust Screen Vision & Cool CPU Mode",
      detail:
        "Replaced Python/Pillow vision with a ~20 ms pure-Rust engine, lightweight orb animations, and adaptive Screen Eyes off by default.",
    },
  ],
};

/**
 * Extracts crisp plain-text bullet items from GitHub Release markdown notes (`latest.json`).
 */
export function parseReleaseBullets(
  notes: string | null | undefined,
  maxItems = 4
): string[] {
  if (!notes) return [];
  const items: string[] = [];
  for (const rawLine of notes.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (!trimmed.startsWith("- ") && !trimmed.startsWith("* ")) continue;
    const clean = trimmed
      .slice(2)
      .replace(/\*\*/g, "")
      .replace(/`/g, "")
      .trim();
    if (clean) {
      items.push(clean);
      if (items.length >= maxItems) break;
    }
  }
  return items;
}

/**
 * Returns user-friendly feature explanations for the currently running app version
 * (shown once right after upgrading in the post-update "What's New" modal).
 */
export function getHighlightsForVersion(version: string): ReleaseHighlight[] {
  const clean = version.trim().replace(/^v/i, "");
  if (VERSION_HIGHLIGHTS[clean]) {
    return VERSION_HIGHLIGHTS[clean];
  }
  return VERSION_HIGHLIGHTS["0.2.5"];
}
