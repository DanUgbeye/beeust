#!/usr/bin/env bash
# End-to-end test of Beeust on X11 with no screen at all: Xvfb, Openbox (any
# EWMH window manager will do), an xterm that saves what's typed into it,
# beeust-overlay serving org.beeust.Shell, and beeust driven over MCP.
#
# Run in a container with xorg-server-xvfb, openbox, xterm, xorg-xwd,
# imagemagick, python and gdbus:
#
#   crates/beeust-overlay/tests/x11-headless.sh path/to/beeust-overlay path/to/beeust [out-dir]
#
# Never run it on a desktop with real work open: it types and clicks.
set -euo pipefail

here=$(dirname "$(realpath "$0")")
export OVERLAY=$(realpath "${1:?usage: x11-headless.sh BEEUST_OVERLAY BEEUST [OUT_DIR]}")
export BEEUST=$(realpath "${2:?usage: x11-headless.sh BEEUST_OVERLAY BEEUST [OUT_DIR]}")
export OUT=$(realpath -m "${3:-/tmp/beeust-x11-test}") HERE=$here
mkdir -p "$OUT"
rm -f "$OUT"/*.png /tmp/beeust-typed
XDG_RUNTIME_DIR=$(mktemp -d)
XDG_CONFIG_HOME=$(mktemp -d)
export XDG_RUNTIME_DIR XDG_CONFIG_HOME HOME=${HOME:-/root}
chmod 700 "$XDG_RUNTIME_DIR"

dbus-run-session -- bash -euo pipefail -c '
  trap "kill \$(jobs -p) 2>/dev/null || true" EXIT
  Xvfb :57 -screen 0 1280x800x24 -nolisten tcp >"$OUT/xvfb.log" 2>&1 &
  export DISPLAY=:57 XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP=Openbox
  for _ in $(seq 50); do [ -S /tmp/.X11-unix/X57 ] && break; sleep 0.2; done
  openbox >"$OUT/openbox.log" 2>&1 &
  sleep 1
  xterm -geometry 80x20+100+100 -title "Test terminal" -e sh -c "cat > /tmp/beeust-typed" &
  sleep 1

  call() { gdbus call --session --dest org.beeust.Shell --object-path /org/beeust/Shell --method "org.beeust.Shell.$@"; }
  shot() { xwd -root -silent | magick xwd:- "$OUT/$1"; }
  fail() { echo "FAIL: $*"; exit 1; }

  echo "--- without consent, beeust must refuse X11"
  "$BEEUST" --border-test 2>&1 | head -3 || true

  "$OVERLAY" >"$OUT/overlay.log" 2>&1 &
  for _ in $(seq 50); do gdbus introspect --session --dest org.beeust.Shell --object-path /org/beeust/Shell >/dev/null 2>&1 && break; sleep 0.2; done

  echo "--- windows"
  wins=$(call GetWindows) || fail "GetWindows"
  echo "$wins"
  echo "$wins" | grep -q "Test terminal" || fail "xterm window missing"
  echo "$wins" | grep -Eq "focused.{0,4}true" || fail "no focused window"
  echo "--- pointer"; call GetPointer || fail "GetPointer"
  echo "--- layout generation"; call GetLayoutGeneration || fail "GetLayoutGeneration"
  shot x0-before.png

  echo "--- border test (glow drawn by the overlay)"
  "$BEEUST" --border-test &
  bt=$!
  sleep 1.5; shot x1-session.png
  sleep 1; shot x1b-session-pulse.png
  sleep 3; shot x2-acting.png
  wait $bt
  sleep 0.5; shot x3-off.png

  echo "--- hint"
  call ShowHint 1200.0 760.0 "Click Submit" >/dev/null
  sleep 0.3; shot x4-hint.png

  echo "--- MCP without consent"
  python3 -u "$HERE/x11-mcp.py" "$BEEUST" "$OUT" 2>&1 | grep -E "FAIL|Allow" | head -2 || true
  echo "--- MCP with consent"
  mkdir -p "$XDG_CONFIG_HOME/beeust"
  echo "allow_x11 = true" >"$XDG_CONFIG_HOME/beeust/config.toml"
  python3 -u "$HERE/x11-mcp.py" "$BEEUST" "$OUT" || fail "MCP run"
  sleep 0.5
  echo "--- typed: $(cat /tmp/beeust-typed)"
  echo PASS
'
