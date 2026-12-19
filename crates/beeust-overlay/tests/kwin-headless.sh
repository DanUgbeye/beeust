#!/usr/bin/env bash
# End-to-end test of beeust-overlay inside a real KWin, with no screen at all:
# a headless kwin_wayland (--virtual), a foot terminal to give it a window, and
# org.beeust.Shell driven over D-Bus, with screenshots taken through KWin.
#
# Run in an Arch container with kwin, foot, ttf-dejavu, gtk4-layer-shell,
# imagemagick and python-gobject:
#
#   crates/beeust-overlay/tests/kwin-headless.sh path/to/beeust-overlay path/to/beeust [out-dir]
#
# In a container, kwin_wayland's cap_sys_nice file capability blocks it from
# starting: copy the binary (a copy has no capabilities, and it must keep the
# name kwin_wayland or KWin's Qt plugin won't load) and point KWIN at the copy.
#
# Never run it on a desktop with real work open; it starts its own session.
set -euo pipefail

here=$(dirname "$(realpath "$0")")
overlay=$(realpath "${1:?usage: kwin-headless.sh BEEUST_OVERLAY BEEUST [OUT_DIR]}")
beeust=$(realpath "${2:?usage: kwin-headless.sh BEEUST_OVERLAY BEEUST [OUT_DIR]}")
out=$(realpath -m "${3:-/tmp/beeust-kwin-test}")
mkdir -p "$out"
XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_RUNTIME_DIR HOME=${HOME:-/root}
chmod 700 "$XDG_RUNTIME_DIR"

export OVERLAY=$overlay BEEUST=$beeust OUT=$out SHOT="$here/kwin-screenshot.py"
# KWin needs a GPU render node even headless: run the container with
# --device /dev/dri/renderD128 (the render node only, not the display).
export QT_FORCE_STDERR_LOGGING=1 KWIN_SCREENSHOT_NO_PERMISSION_CHECKS=1
dbus-run-session -- bash -euo pipefail -c '
  "${KWIN:-kwin_wayland}" --virtual --width 1280 --height 800 --socket wayland-beeust --no-lockscreen \
    >"$OUT/kwin.log" 2>&1 &
  for _ in $(seq 50); do [ -S "$XDG_RUNTIME_DIR/wayland-beeust" ] && break; sleep 0.2; done
  export WAYLAND_DISPLAY=wayland-beeust XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=KDE GDK_BACKEND=wayland
  sleep 2

  foot --app-id=foot --title="Test terminal" >"$OUT/foot.log" 2>&1 &
  sleep 2
  "$OVERLAY" >"$OUT/overlay.log" 2>&1 &
  overlay=$!
  for _ in $(seq 50); do gdbus introspect --session --dest org.beeust.Shell --object-path /org/beeust/Shell >/dev/null 2>&1 && break; sleep 0.2; done

  call() { gdbus call --session --dest org.beeust.Shell --object-path /org/beeust/Shell --method "org.beeust.Shell.$@"; }
  shot() { python3 "$SHOT" "$OUT/$1"; }
  fail() { echo "FAIL: $*"; exit 1; }

  echo "--- windows"
  wins=$(call GetWindows) || fail "GetWindows"
  echo "$wins"
  echo "$wins" | grep -q "foot" || fail "foot window missing"
  echo "$wins" | grep -Eq "focused.{0,4}true" || fail "no focused window"

  echo "--- pointer"
  call GetPointer || fail "GetPointer"

  echo "--- layout generation"
  call GetLayoutGeneration || fail "GetLayoutGeneration"

  shot 0-before.png

  echo "--- glow, driven by beeust --border-test (session 4 s, acting 3 s, off)"
  "$BEEUST" --border-test >"$OUT/border-test.log" 2>&1 &
  bt=$!
  sleep 2
  shot 1-session.png
  sleep 3.5
  shot 2-acting.png
  wait $bt || fail "border test: $(cat "$OUT/border-test.log")"
  sleep 0.5
  shot 3-off.png

  echo "--- hint"
  call ShowHint 400.0 300.0 "Click Submit" >/dev/null
  sleep 0.4
  shot 4-hint.png

  echo "--- fail-dark: client leaves the bus, then the 30 s watchdog"
  python3 "$(dirname "$SHOT")/kwin-owner.py" "$SHOT" "$OUT" || fail "owner/watchdog script"

  echo "--- a forged report from a non-KWin client is refused"
  if gdbus call --session --dest org.beeust.Shell --object-path /org/beeust/KWinBridge \
      --method org.beeust.KWinBridge.Report "x" "[]" >/dev/null 2>&1; then fail "forged report accepted"; fi
  echo "refused"

  kill $overlay
  echo "PASS"
'
