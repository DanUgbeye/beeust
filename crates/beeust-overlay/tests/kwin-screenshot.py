#!/usr/bin/env python3
"""Save a screenshot of a test KWin session as PNG, through KWin's ScreenShot2
D-Bus API. Only for the headless test: KWin must run with
KWIN_SCREENSHOT_NO_PERMISSION_CHECKS=1. Needs python-gobject and ImageMagick.

usage: kwin-screenshot.py OUT.png
"""
import os
import subprocess
import sys
import tempfile

from gi.repository import Gio, GLib

out = sys.argv[1]
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
read_fd, write_fd = os.pipe()
fds = Gio.UnixFDList.new()
idx = fds.append(write_fd)
os.close(write_fd)

reply, _ = bus.call_with_unix_fd_list_sync(
    "org.kde.KWin", "/org/kde/KWin/ScreenShot2", "org.kde.KWin.ScreenShot2", "CaptureWorkspace",
    GLib.Variant("(a{sv}h)", ({"native-resolution": GLib.Variant("b", True)}, idx)),
    GLib.VariantType("(a{sv})"), Gio.DBusCallFlags.NONE, 10000, fds, None,
)
meta = reply.unpack()[0]
fds = None  # drop our copy of the write end so the read below sees EOF

data = b""
with os.fdopen(read_fd, "rb") as f:
    while chunk := f.read(1 << 20):
        data += chunk

w, h, stride = meta["width"], meta["height"], meta["stride"]
# KWin hands back RGBA8888: R, G, B, A bytes per pixel.
rows = b"".join(data[y * stride : y * stride + w * 4] for y in range(h))
with tempfile.NamedTemporaryFile(suffix=".rgba") as raw:
    raw.write(rows)
    raw.flush()
    subprocess.run(["magick", "-size", f"{w}x{h}", "-depth", "8", f"rgba:{raw.name}", "-alpha", "off", out], check=True)
