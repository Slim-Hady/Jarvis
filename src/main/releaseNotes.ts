export interface ReleaseHighlight {
  title: string;
  detail: string;
}

const VERSION_HIGHLIGHTS: Record<string, ReleaseHighlight[]> = {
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
  return VERSION_HIGHLIGHTS["0.2.4"];
}
