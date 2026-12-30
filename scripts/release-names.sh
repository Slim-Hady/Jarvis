#!/usr/bin/env bash
# Renames Jarvis release installers so each file clearly states which system it is for,
# rewrites latest.json URLs to match the renamed files, verifies every URL resolves
# to an existing release asset with a matching signature, and writes the
# "Which file do I need?" table into the release body.
# Usage: bash scripts/release-names.sh <owner/repo> <tag>
# Self-test: bash scripts/release-names.sh --self-test
set -euo pipefail

name_for() {
  case "$1" in
    # Updater signatures follow their files' names.
    *.sig) local base; base=$(name_for "${1%.sig}"); [ -z "$base" ] || echo "$base.sig" ;;
    *-setup.exe) echo "Jarvis-Windows-Setup.exe" ;;
    *.msi) echo "Jarvis-Windows.msi" ;;
    *.AppImage) echo "Jarvis-Linux.AppImage" ;;
    *.deb) echo "Jarvis-Linux-Debian-Ubuntu.deb" ;;
    *) echo "" ;;
  esac
}

build_table() {
  local dl="$1" repo="$2"
  # Quoted heredoc prevents bash from executing Markdown backticks (`...`) as command
  # substitution. Placeholders are substituted afterwards.
  local raw
  raw=$(cat <<'EOF'
## Which file do I need?

| Your computer | Download | Notes |
|---|---|---|
| **Windows 10 / 11** (64-bit) | [Jarvis-Windows-Setup.exe](__DL__/Jarvis-Windows-Setup.exe) | **Recommended.** Graphical installer: per-user (no admin) or all-users, Start menu shortcut (desktop shortcut button on finish page), uninstaller in Settings › Apps |
| Windows (managed / IT PCs) | [Jarvis-Windows.msi](__DL__/Jarvis-Windows.msi) | Same app as an MSI package |
| **Linux** (any distro with glibc 2.35+), portable | [Jarvis-Linux.AppImage](__DL__/Jarvis-Linux.AppImage) | `chmod +x` and run. Supports built-in auto-updates |
| **Ubuntu 22.04+, Debian 12+, Pop!_OS 22.04+, Linux Mint 21+** | [Jarvis-Linux-Debian-Ubuntu.deb](__DL__/Jarvis-Linux-Debian-Ubuntu.deb) | Installs with `apt`, pulls in WebKitGTK, tray, and keyring helpers |

**First run after installing:**
1. **Zero-download cloud start:** Open **Settings → Models**, connect **Google Gemini** (or Groq / OpenCode / Ollama), and click the Home orb to talk immediately with **0 MB** downloaded!
2. **Optional hands-free wake word (`~12 MB` Linux / `~22 MB` Windows):** Click **Install (~12 MB)** on Home or in **Settings → Voice & Audio** to fetch the lightweight `"Hey Jarvis"` OpenWakeWord + ONNX Runtime + Silero VAD pack, then toggle **Wake Word** on.
3. **Optional 100% offline packs:** Only install **Offline Voice (Piper Ryan)**, **Offline Speech (Whisper tiny.en)**, or **Custom Wake Phrase (Sherpa KWS)** in **Settings → Voice & Audio** if you want fully offline operation without cloud APIs.

**Auto-updates:** signed updates work automatically from GitHub Releases on Windows (NSIS) and Linux AppImage. When installed from `.deb`, clicking **Update** downloads and upgrades cleanly via PolicyKit (or you can install the newer `.deb` directly from the [Releases](https://github.com/__REPO__/releases) page).

**Windows SmartScreen:** the installer is not Authenticode code-signed yet, so Windows may show *"Windows protected your PC"*. Click **More info**, then **Run anyway**.

The `.sig` files and `latest.json` belong to Jarvis's built-in updater — you do not need to download them yourself.
EOF
)
  # Escape '&' in URL for sed replacement safety, then substitute placeholders.
  local dl_esc
  dl_esc=$(printf '%s' "$dl" | sed 's/[&\\]/\\&/g')
  printf '%s\n' "$raw" | sed "s|__DL__|$dl_esc|g; s|__REPO__|$repo|g"
}

if [ "${1:-}" = "--self-test" ]; then
  [ "$(name_for Jarvis_0.1.0_x64-setup.exe)" = "Jarvis-Windows-Setup.exe" ]
  [ "$(name_for Jarvis_0.1.0_x64-setup.exe.sig)" = "Jarvis-Windows-Setup.exe.sig" ]
  [ "$(name_for Jarvis_0.1.0_x64_en-US.msi)" = "Jarvis-Windows.msi" ]
  [ "$(name_for Jarvis-0.1.0-1.x86_64.deb)" = "Jarvis-Linux-Debian-Ubuntu.deb" ]
  [ "$(name_for jarvis_0.1.0_amd64.deb)" = "Jarvis-Linux-Debian-Ubuntu.deb" ]
  [ "$(name_for Jarvis_0.1.0_amd64.AppImage)" = "Jarvis-Linux.AppImage" ]
  [ "$(name_for Jarvis_0.1.0_amd64.AppImage.sig)" = "Jarvis-Linux.AppImage.sig" ]
  [ -z "$(name_for latest.json)" ]

  # Verify backticks survive literally and URLs substitute cleanly.
  sample_table=$(build_table "https://example.test/dl/v0.1.0" "owner/repo")
  grep -qF '`chmod +x` and run' <<< "$sample_table"
  grep -qF 'installed from `.deb`' <<< "$sample_table"
  grep -qF 'The `.sig` files and `latest.json` belong' <<< "$sample_table"
  grep -qF 'https://example.test/dl/v0.1.0/Jarvis-Windows-Setup.exe' <<< "$sample_table"
  grep -qF 'https://github.com/owner/repo/releases' <<< "$sample_table"
  echo "release-names.sh self-test passed"
  exit 0
fi

REPO="${1:?Usage: release-names.sh <owner/repo> <tag>}"
TAG="${2:?Usage: release-names.sh <owner/repo> <tag>}"

# Find the release by tag_name (or name "Jarvis <tag>" because GitHub sometimes exposes
# drafts via a temporary untagged-<hash> tag_name label).
ID=$(gh api --paginate "repos/$REPO/releases?per_page=100" | jq -r --arg tag "$TAG" \
  '.[] | select(.tag_name == $tag or .name == ("Jarvis " + $tag)) | .id' | head -1 || true)
[ -n "$ID" ] || { echo "No release found for tag $TAG"; exit 1; }

assets() { gh api --paginate "repos/$REPO/releases/$ID/assets?per_page=100" -q '.[] | "\(.id) \(.name)"'; }

# Rename every asset that still has a Tauri-native filename.
gh api "repos/$REPO/releases/$ID/assets?per_page=100" -q '.[] | "\(.id) \(.name)"' | while read -r aid aname; do
  new=$(name_for "$aname")
  if [ -n "$new" ] && [ "$new" != "$aname" ]; then
    gh api -X PATCH "repos/$REPO/releases/assets/$aid" -f name="$new" -q '.name'
  fi
done

# latest.json must point to the renamed asset URLs or installed copies cannot update.
LATEST_ID=$(assets | awk '$2 == "latest.json" { print $1 }' | head -1 || true)
[ -n "$LATEST_ID" ] || { echo "No latest.json on $TAG — updater feed will not work"; exit 1; }
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
gh api -H "Accept: application/octet-stream" "repos/$REPO/releases/assets/$LATEST_ID" > "$WORK/latest.json"
cp "$WORK/latest.json" "$WORK/before.json"

jq -r '.platforms[].url' "$WORK/before.json" | sort -u | while read -r url; do
  new=$(name_for "${url##*/}")
  if [ -n "$new" ]; then
    jq --arg old "$url" --arg new "${url%/*}/$new" '(.platforms[] | select(.url == $old) | .url) |= $new' "$WORK/latest.json" > "$WORK/next.json"
    mv "$WORK/next.json" "$WORK/latest.json"
  fi
done

if ! cmp -s "$WORK/before.json" "$WORK/latest.json"; then
  # Upload new latest.json under temp name, swap names after upload succeeds so the
  # release is never left without a latest.json.
  up=$(curl -fsS -X POST -H "Authorization: Bearer $GH_TOKEN" -H "Content-Type: application/json" \
    --data-binary "@$WORK/latest.json" \
    "https://uploads.github.com/repos/$REPO/releases/$ID/assets?name=latest.json.uploading" | jq -r .id)
  { [ -n "$up" ] && [ "$up" != "null" ]; } || { echo "Upload of updated latest.json failed"; exit 1; }
  gh api -X DELETE "repos/$REPO/releases/assets/$LATEST_ID"
  gh api -X PATCH "repos/$REPO/releases/assets/$up" -f name="latest.json" > /dev/null
  echo "latest.json now points to the renamed installer files"
fi

# Authenticated verification that works for BOTH private and public repositories:
# - every platform entry has a signature and a matching release asset
# - the signature string equals the asset's own .sig file contents byte-for-byte
NAMES=$(assets | awk '{ print $2 }')
BAD=0
while read -r platform url sig; do
  fname="${url##*/}"
  if [ "$sig" = "-" ]; then echo "MISSING SIGNATURE for $platform"; BAD=1; continue; fi
  if ! grep -qxF "$fname" <<< "$NAMES"; then
    echo "MISSING ASSET $platform $url"; BAD=1; continue
  fi
  if [ "$fname.sig" ] && grep -qxF "$fname.sig" <<< "$NAMES"; then
    SIG_ID=$(gh api "repos/$REPO/releases/$ID/assets?per_page=100" | jq -r --arg n "$fname.sig" '.[] | select(.name == $n) | .id' | head -1)
    EXPECTED_SIG=$(gh api -H "Accept: application/octet-stream" "repos/$REPO/releases/assets/$SIG_ID")
    ACTUAL_SIG=$(jq -r --arg p "$platform" '.platforms[$p].signature' "$WORK/latest.json")
    if [ "$EXPECTED_SIG" != "$ACTUAL_SIG" ]; then
      echo "SIGNATURE MISMATCH for $platform ($fname)"; BAD=1
    fi
  fi
done < <(jq -r '.platforms | to_entries[] | "\(.key) \(.value.url) \(if (.value.signature // "") == "" then "-" else "ok" end)"' "$WORK/latest.json")
[ "$BAD" = 0 ] || { echo "latest.json failed asset or signature verification"; exit 1; }
echo "latest.json verified against release assets (signatures match)"

# Verify required desktop installers are present on the release.
for required in Jarvis-Windows-Setup.exe Jarvis-Linux-Debian-Ubuntu.deb Jarvis-Linux.AppImage; do
  grep -qxF "$required" <<< "$NAMES" || { echo "Required asset missing from release: $required"; exit 1; }
done

DL="https://github.com/$REPO/releases/download/$TAG"
TABLE=$(build_table "$DL" "$REPO")

NOTES=$(gh api "repos/$REPO/releases/$ID" -q .body)
# Compose JSON body safely via jq --rawfile (no shell quoting pitfalls), pin tag_name
# to the real release tag, and make re-running idempotent.
printf '%s' "$NOTES" > "$WORK/notes.md"
jq -n --arg tag "$TAG" --rawfile notes "$WORK/notes.md" --arg table "$TABLE" '
  ($notes | split("\n## Which file do I need?")[0] | sub("\\n+$"; "")) as $clean |
  { tag_name: $tag, body: (if ($clean | length) > 0 then ($clean + "\n\n" + $table) else $table end) }
' > "$WORK/body.json"

gh api -X PATCH "repos/$REPO/releases/$ID" --input "$WORK/body.json" -q '.html_url'
