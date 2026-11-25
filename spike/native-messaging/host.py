#!/usr/bin/env python3
"""Phase 0 stub native-messaging host. Echoes every message back and logs to a file.
Throwaway: the real host is a mode of the beeust binary."""
import json, os, struct, sys, time

LOG = os.path.expanduser("~/beeust-nm-spike.log")


def log(msg):
    with open(LOG, "a") as f:
        f.write(f"{time.strftime('%H:%M:%S')} pid={os.getpid()} {msg}\n")


def read():
    raw = sys.stdin.buffer.read(4)
    if len(raw) < 4:
        return None
    (n,) = struct.unpack("=I", raw)
    return json.loads(sys.stdin.buffer.read(n))


def send(obj):
    data = json.dumps(obj).encode()
    sys.stdout.buffer.write(struct.pack("=I", len(data)) + data)
    sys.stdout.buffer.flush()


log(f"started argv={sys.argv[1:]} sandbox_snap={os.environ.get('SNAP', 'no')}")
while (msg := read()) is not None:
    log(f"recv {msg}")
    send({"echo": msg, "host_pid": os.getpid(), "ok": True})
log("stdin closed, exiting")
