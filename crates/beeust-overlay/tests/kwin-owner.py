#!/usr/bin/env python3
"""The glow's two fail-dark rules, with a client that holds its own bus
connection (gdbus exits at once, so it can't show the "lit" half):
  1. it goes dark as soon as the client that lit it leaves the bus;
  2. it goes dark 30 s after the last SetState (no heartbeats).

usage: kwin-owner.py SHOT_SCRIPT OUT_DIR
"""
import subprocess
import sys
import time

from gi.repository import Gio, GLib

shot, out = sys.argv[1], sys.argv[2]


def set_state(conn, state, label):
    conn.call_sync("org.beeust.Shell", "/org/beeust/Shell", "org.beeust.Shell", "SetState",
                   GLib.Variant("(usus)", (state, "#22c55e", 6, label)),
                   None, Gio.DBusCallFlags.NONE, 5000, None)


def snap(name):
    subprocess.run([sys.executable, shot, f"{out}/{name}"], check=True)


def connect():
    addr = Gio.dbus_address_get_for_bus_sync(Gio.BusType.SESSION, None)
    flags = Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION
    return Gio.DBusConnection.new_for_address_sync(addr, flags, None, None)


conn = connect()
set_state(conn, 1, "Client still connected")
time.sleep(1)
snap("5-owner-connected.png")
conn.close_sync(None)
time.sleep(1)
snap("6-owner-gone.png")

conn = connect()
set_state(conn, 2, "Watchdog test")
time.sleep(1)
snap("7-watchdog-before.png")
print("waiting 31 s with no heartbeat...", flush=True)
time.sleep(31)
snap("8-watchdog-after.png")
conn.close_sync(None)
