#!/usr/bin/env bash
# Renames Jarvis release installers so each file clearly states which system it is for,
# rewrites latest.json URLs to match the renamed files, verifies every URL resolves
# to an existing release asset, and writes the "Which file do I need?" table into
# the release body.
# Usage: bash scripts/release-names.sh <owner/repo> <tag>
set -euo pipefail

if [ "${1:-}" = "--self-test" ]; then
  # Pure name-mapping test (used in local checks; no GitHub API needed).
  name_for() {
    case "$1" in
      *.sig) local base; base=$(name_for "${1%.sig}"); [ -z "$base" ] || echo "$base.sig" ;;
      *-setup.exe) echo "Jarvis-Windows-Setup.exe" ;;
      *.msi) echo "Jarvis-Windows.msi" ;;
      *.AppImage) echo "Jarvis-Linux.AppImage" ;;
      *.deb) echo "Jarvis-Linux-Debian-Ubuntu.deb" ;;
      *) echo "" ;;
    esac
  }
  [ "$(name_for Jarvis_0.1.0_x64-setup.exe)" = "Jarvis-Windows-Setup.exe" ]
  [ "$(name_for Jarvis_0.1.0_x64-setup.exe.sig)" = "Jarvis-Windows-Setup.exe.sig" ]
  [ "$(name_for Jarvis_0.1.0_x64_en-US.msi)" = "Jarvis-Windows.msi" ]
  [ "$(name_for Jarvis-0.1.0-1.x86_64.deb)" = "Jarvis-Linux-Debian-Ubuntu.deb" ]
  [ "$(name_for jarvis_0.1.0_amd64.deb)" = "Jarvis-Linux-Debian-Ubuntu.deb" ]
  [ "$(name_for Jarvis_0.1.0_amd64.AppImage)" = "Jarvis-Linux.AppImage" ]
  [ "$(name_for Jarvis_0.1.0_amd64.AppImage.sig)" = "Jarvis-Linux.AppImage.sig" ]
  [ -z "$(name_for latest.json)" ]
  echo "release-names.sh self-test passed"
  exit 0
fi

REPO="${1:?Usage: release-names.sh <owner/repo> <tag>}"
TAG="${2:?Usage: release-names.sh <owner/repo> <tag>}"

# Drafts can't be looked up by tag via GET /releases/tags/<tag>, so list releases.
ID=$(gh api --paginate "repos/$REPO/releases" | jq -r --arg tag "$TAG" '.[] | select(.tag_name==$tag) | .id' | head -1 || true)
[ -n "$ID" ] || { echo "No release found for tag $TAG"; exit 1; }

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

assets() { gh api --paginate "repos/$REPO/releases/$ID/assets" -q '.[] | "\(.id) \(.name)"'; }

gh api "repos/$REPO/releases/$ID/assets" -q '.[] | "\(.id) \(.name)"' | while read -r aid aname; do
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

# Verify every platform entry in latest.json has a signature and a matching release asset.
DRAFT=$(gh api "repos/$REPO/releases/$ID" -q .draft)
NAMES=$(assets | awk '{ print $2 }')
BAD=0
while read -r platform url sig; do
  if [ "$sig" = "-" ]; then echo "MISSING SIGNATURE for $platform"; BAD=1; fi
  if [ "$DRAFT" = "true" ]; then
    grep -qxF "${url##*/}" <<< "$NAMES" || { echo "MISSING ASSET $platform $url"; BAD=1; }
  else
    code=$(curl -sIL -o /dev/null -w '%{http_code}' "$url")
    [ "$code" = "200" ] || { echo "HTTP $code for $platform $url"; BAD=1; }
  fi
done < <(jq -r '.platforms | to_entries[] | "\(.key) \(.value.url) \(if (.value.signature // "") == "" then "-" else "ok" end)"' "$WORK/latest.json")
[ "$BAD" = 0 ] || { echo "latest.json references missing files or unsigned artifacts"; exit 1; }

# Verify required desktop installers are present on the release.
for required in Jarvis-Windows-Setup.exe Jarvis-Linux-Debian-Ubuntu.deb Jarvis-Linux.AppImage; do
  grep -qxF "$required" <<< "$NAMES" || { echo "Required asset missing from release: $required"; exit 1; }
done

DL="https://github.com/$REPO/releases/download/$TAG"
TABLE=$(cat <<EOF
## Which file do I need?

| Your computer | Download | Notes |
|---|---|---|
| **Windows 10 / 11** (64-bit) | [Jarvis-Windows-Setup.exe]($DL/Jarvis-Windows-Setup.exe) | **Recommended.** Graphical installer: per-user (no admin) or all-users, Start menu shortcut (desktop shortcut button on finish page), uninstaller in Settings › Apps |
| Windows (managed / IT PCs) | [Jarvis-Windows.msi]($DL/Jarvis-Windows.msi) | Same app as an MSI package |
| **Linux** (any distro with glibc 2.35+), portable | [Jarvis-Linux.AppImage]($DL/Jarvis-Linux.AppImage) | \`chmod +x\` and run. Supports built-in auto-updates |
| **Ubuntu 22.04+, Debian 12+, Pop!_OS 22.04+, Linux Mint 21+** | [Jarvis-Linux-Debian-Ubuntu.deb]($DL/Jarvis-Linux-Debian-Ubuntu.deb) | Installs with \`apt\`, pulls in WebKitGTK, tray, and keyring helpers |

**First run after installing:**
1. Open **Settings → Voice & Audio** and click **Download Defaults** to fetch the Piper voice, Piper TTS runtime, wake-word model, and Whisper STT model (~185 MB into your user data folder).
2. Turn **Wake Word** on (opt-in — microphone stays closed when off) or click the mic button.
3. Open **Settings → Models** to pick your AI provider (OpenCode CLI, Groq API, local Ollama / OpenAI-compatible server, or custom endpoint).

**Updates and private repositories:** signed updates work automatically from GitHub Releases on public repositories (AppImage on Linux, NSIS on Windows). While the repository is private or when installed from `.deb`, download the newer installer from the [Releases](https://github.com/$REPO/releases) page.

**Windows SmartScreen:** the installer is not Authenticode code-signed yet, so Windows may show *"Windows protected your PC"*. Click **More info**, then **Run anyway**.

The \`.sig\` files and \`latest.json\` belong to Jarvis's built-in updater — you do not need to download them yourself.
EOF
)

NOTES=$(gh api "repos/$REPO/releases/$ID" -q .body)
# Compose JSON body safely via jq --rawfile (no shell quoting pitfalls), and make
# re-running workflow_dispatch on the same tag idempotent.
printf '%s' "$NOTES" > "$WORK/notes.md"
jq -n --rawfile notes "$WORK/notes.md" --arg table "$TABLE" '
  ($notes | split("\n## Which file do I need?")[0] | sub("\\n+$"; "")) as $clean |
  { body: (if ($clean | length) > 0 then ($clean + "\n\n" + $table) else $table end) }
' > "$WORK/body.json"

gh api -X PATCH "repos/$REPO/releases/$ID" --input "$WORK/body.json" -q '.html_url'
