#!/usr/bin/env python3
"""Drives `beeust` over MCP (stdio) on a throwaway X11 display: start a
session, look, click into the test terminal, type, press Return, end.
Used by x11-headless.sh; never point it at a real desktop.

usage: x11-mcp.py BEEUST OUT_DIR
"""
import base64
import json
import subprocess
import sys

beeust, out = sys.argv[1], sys.argv[2]
p = subprocess.Popen([beeust], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
seq = 0


def rpc(method, params=None, notify=False):
    global seq
    msg = {"jsonrpc": "2.0", "method": method}
    if params is not None:
        msg["params"] = params
    if not notify:
        seq += 1
        msg["id"] = seq
    p.stdin.write(json.dumps(msg) + "\n")
    p.stdin.flush()
    if notify:
        return None
    while True:
        line = p.stdout.readline()
        if not line:
            sys.exit("FAIL: beeust exited")
        r = json.loads(line)
        if r.get("id") == seq:
            if "error" in r:
                sys.exit(f"FAIL: {method}: {r['error']}")
            return r["result"]


def tool(name, **args):
    print(f"> {name}", flush=True)
    r = rpc("tools/call", {"name": name, "arguments": args})
    text = "\n".join(c.get("text", "") for c in r["content"] if c["type"] == "text")
    if r.get("isError"):
        sys.exit(f"FAIL: {name}: {text}")
    return r, text


def shot(name):
    subprocess.run(f"xwd -root -silent | magick xwd:- {out}/{name}", shell=True, check=True)


rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "x11-test", "version": "0"}})
rpc("notifications/initialized", notify=True)

_, info = tool("screen_info")
print("--- screen_info (before)\n" + info)

r, text = tool("start_session", task="Typing into the test terminal")
print("--- start_session\n" + text)
token = next(l.split(":", 1)[1].strip() for l in text.splitlines() if l.startswith("session token:"))

_, info = tool("screen_info")
print("--- screen_info\n" + info)

_, wins = tool("list_windows", session=token)
print("--- list_windows\n" + wins)

r, _ = tool("screenshot", session=token)
img = next(c for c in r["content"] if c["type"] == "image")
open(f"{out}/mcp-screenshot.png", "wb").write(base64.b64decode(img["data"]))

tool("click", session=token, x=300, y=200)
tool("type_text", session=token, text="Hello, World! ~`@#$%^&*()_+{}|:\"<>? ünïcødé €")
shot("x5-acting.png")
tool("key", session=token, combo="Return")
tool("scroll", session=token, x=300, y=200, dy=2)
_, done = tool("end_session", session=token)
print("--- end_session\n" + done)
p.stdin.close()
p.wait(timeout=10)
print("MCP OK")
