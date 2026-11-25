#!/usr/bin/env python3
"""End-to-end check without a browser: a fake extension speaks native messaging
to the real `beeust` host, then a real MCP client calls `browser_status`.
Uses a throwaway XDG_RUNTIME_DIR, so it touches nothing of the user's.

usage: e2e-fake-extension.py path/to/beeust
"""
import json, os, struct, subprocess, sys, tempfile, threading, time

beeust = os.path.abspath(sys.argv[1])
rt = tempfile.mkdtemp(prefix="beeust-e2e-")
env = {**os.environ, "XDG_RUNTIME_DIR": rt}


def nm_send(p, obj):
    d = json.dumps(obj).encode()
    p.stdin.write(struct.pack("=I", len(d)) + d)
    p.stdin.flush()


def nm_recv(p):
    raw = p.stdout.read(4)
    if len(raw) < 4:
        return None
    return json.loads(p.stdout.read(struct.unpack("=I", raw)[0]))


# 1. The browser launches the host exactly like Chrome does: origin as argv[1].
host = subprocess.Popen([beeust, "chrome-extension://opkofllfnbfhjfjmgojogmenedhphgch/"],
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env)
nm_send(host, {"type": "hello", "protocol": 1,
               "browser": {"name": "chrome", "version": "158.0.0.0"},
               "extension": {"id": "opkofllfnbfhjfjmgojogmenedhphgch", "version": "0.1.0"},
               "capabilities": ["ping"]})


def fake_extension():
    while (m := nm_recv(host)) is not None:
        if m.get("type") == "request" and m.get("method") == "ping":
            nm_send(host, {"type": "response", "id": m["id"], "result": {"pong": True, "time": int(time.time() * 1000)}})
        elif m.get("type") == "request":
            nm_send(host, {"type": "response", "id": m["id"], "error": {"code": "unsupported", "message": "x"}})


threading.Thread(target=fake_extension, daemon=True).start()

# 2. A normal MCP client (an agent) asks for browser_status.
srv = subprocess.Popen([beeust], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env, text=True)


def rpc(obj):
    srv.stdin.write(json.dumps(obj) + "\n")
    srv.stdin.flush()


def read_id(i):
    while True:
        line = srv.stdout.readline()
        if not line:
            raise SystemExit("MCP server exited early")
        m = json.loads(line)
        if m.get("id") == i:
            return m


rpc({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
    "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "0"}}})
read_id(1)
rpc({"jsonrpc": "2.0", "method": "notifications/initialized"})
time.sleep(0.5)  # the host needs a moment to bind its socket
rpc({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "browser_status", "arguments": {}}})
res = read_id(2)["result"]
text = res["content"][0]["text"]
print(text)
status = json.loads(text)

ok = (not res.get("isError") and len(status["browsers"]) == 1
      and status["browsers"][0]["browser"] == "chrome"
      and "ping_ms" in status["browsers"][0])

# 3. Closing the extension side must remove the socket.
host.stdin.close()
host.wait(timeout=5)
srv.stdin.close()
srv.wait(timeout=5)
left = os.listdir(os.path.join(rt, "beeust", "browser"))
ok = ok and not left
print("PASS" if ok else f"FAIL (leftover sockets: {left})")
sys.exit(0 if ok else 1)
