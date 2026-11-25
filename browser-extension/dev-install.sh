#!/usr/bin/env bash
# Development only: register the Beeust native-messaging host with the browsers
# found in $HOME, pointing at this checkout's beeust binary.
# (The real installer arrives with Phase 6.)
#
#   ./dev-install.sh [debug|release]   register
#   ./dev-install.sh uninstall         remove
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
name="dev.beeust.browser"
chrome_id="opkofllfnbfhjfjmgojogmenedhphgch" # pinned by DEV_KEY in scripts/build.mjs
firefox_id="browser@beeust.dev"

chromium_dirs=(
  "$HOME/.config/google-chrome"
  "$HOME/.config/chromium"
  "$HOME/.config/microsoft-edge"
  "$HOME/.config/BraveSoftware/Brave-Browser"
)
firefox_dirs=("$HOME/.mozilla")

if [[ "${1:-}" == "uninstall" ]]; then
  for d in "${chromium_dirs[@]}"; do rm -f "$d/NativeMessagingHosts/$name.json"; done
  for d in "${firefox_dirs[@]}"; do rm -f "$d/native-messaging-hosts/$name.json"; done
  echo "removed"
  exit 0
fi

profile="${1:-debug}"
bin="$here/../target/$profile/beeust"
[[ -x "$bin" ]] || { echo "build first: cargo build ${profile/debug/}" >&2; exit 1; }
bin="$(readlink -f "$bin")"

for d in "${chromium_dirs[@]}"; do
  [[ -d "$d" ]] || continue
  mkdir -p "$d/NativeMessagingHosts"
  cat >"$d/NativeMessagingHosts/$name.json" <<EOF
{"name":"$name","description":"Beeust browser control","path":"$bin","type":"stdio","allowed_origins":["chrome-extension://$chrome_id/"]}
EOF
  echo "registered for $d"
done

for d in "${firefox_dirs[@]}"; do
  mkdir -p "$d/native-messaging-hosts"
  cat >"$d/native-messaging-hosts/$name.json" <<EOF
{"name":"$name","description":"Beeust browser control","path":"$bin","type":"stdio","allowed_extensions":["$firefox_id"]}
EOF
  echo "registered for $d"
done
