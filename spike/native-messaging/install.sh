#!/usr/bin/env bash
# Phase 0 spike: register the stub host with a browser.
# usage: install.sh chrome <extension-id> | firefox
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
host="$here/host.py"
chmod +x "$host"
name="dev.beeust.spike"

case "${1:-}" in
  chrome)
    id="${2:?extension id required (see chrome://extensions after Load unpacked)}"
    dir="$HOME/.config/google-chrome/NativeMessagingHosts"
    mkdir -p "$dir"
    cat >"$dir/$name.json" <<EOF
{"name":"$name","description":"Beeust spike","path":"$host","type":"stdio","allowed_origins":["chrome-extension://$id/"]}
EOF
    echo "wrote $dir/$name.json" ;;
  firefox)
    dir="$HOME/.mozilla/native-messaging-hosts"
    mkdir -p "$dir"
    cat >"$dir/$name.json" <<EOF
{"name":"$name","description":"Beeust spike","path":"$host","type":"stdio","allowed_extensions":["beeust-spike@example.invalid"]}
EOF
    echo "wrote $dir/$name.json" ;;
  uninstall)
    rm -f "$HOME/.config/google-chrome/NativeMessagingHosts/$name.json" "$HOME/.mozilla/native-messaging-hosts/$name.json"
    echo removed ;;
  *) echo "usage: $0 chrome <ext-id> | firefox | uninstall"; exit 2 ;;
esac
