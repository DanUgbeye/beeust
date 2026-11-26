#!/usr/bin/env python3
"""Development only: reload the extension in every connected browser after a
rebuild (`node scripts/build.mjs`), using the dev build's extension.reload
method, then list the browsers that reconnected.

  python3 -I browser-extension/scripts/reload-dev.py
"""
import glob, json, os, socket, time

d = os.environ["XDG_RUNTIME_DIR"] + "/beeust/browser"


def each(method=None):
    for path in sorted(glob.glob(d + "/*.sock")):
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(3)
        try:
            s.connect(path)
            f = s.makefile("rw")
            hello = json.loads(f.readline())
            if method:
                f.write(json.dumps({"type": "request", "id": 1, "method": method}) + "\n")
                f.flush()
                f.readline()
            yield os.path.basename(path), hello
        except (OSError, ValueError):
            continue


old = {name for name, _ in each("extension.reload")}
print("reloading:", ", ".join(sorted(old)) or "nothing connected")
time.sleep(1)
for _ in range(40):
    time.sleep(0.5)
    now = {name: h for name, h in each()}
    fresh = {n: h for n, h in now.items() if n not in old}
    if len(fresh) >= len(old):
        break
for name, h in sorted(fresh.items()):
    print(f"  {name}: {h['browser']['name']} {h['browser']['version']}, extension {h['extension']['version']}")
