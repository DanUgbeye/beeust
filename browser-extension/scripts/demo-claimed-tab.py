#!/usr/bin/env python3
"""Hold a claimed tab so you can see what a user sees: the glow, the label with
its Stop button, and the Beeust favicon. Press Stop in the tab and this prints
what the agent gets back. Needs the fixtures served (see e2e-browser.py).

  python3 -I browser-extension/scripts/demo-claimed-tab.py target/debug/beeust <browser-id>
"""
import json, re, subprocess, sys, time

beeust, browser = sys.argv[1], sys.argv[2]
p = subprocess.Popen([beeust], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
n = [0]


def rpc(method, params):
    n[0] += 1
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": n[0], "method": method, "params": params}) + "\n")
    p.stdin.flush()
    while True:
        r = json.loads(p.stdout.readline())
        if r.get("id") == n[0]:
            return r


def call(name, args):
    r = rpc("tools/call", {"name": name, "arguments": {**args, "browser": browser}})["result"]
    return r.get("isError"), "\n".join(c.get("text", "") for c in r["content"] if c["type"] == "text")


rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "demo-agent", "version": "0"}})
p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
p.stdin.flush()
err, t = call("browser_tabs", {"action": "open", "url": "http://127.0.0.1:8765/test.html"})
tab = int(re.search(r"tab (\d+)", t).group(1))
print("opened tab", tab, "(titled 'Beeust fixture'); press Stop in it, or wait 10 minutes", flush=True)
deadline = time.time() + 600
while time.time() < deadline:
    err, t = call("browser_snapshot", {"tab": tab})
    if err:
        print("THE AGENT GOT:", t, flush=True)
        break
    time.sleep(5)
else:
    print("no Stop pressed; closing", flush=True)
time.sleep(1)
call("browser_tabs", {"action": "close", "tab": tab})
