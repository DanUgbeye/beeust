#!/usr/bin/env python3
"""Drive the real browser_* MCP tools against the fixture page in a connected
browser. Needs the extension loaded and the fixtures served:

  python3 -m http.server 8765 --bind 127.0.0.1 -d browser-extension/scripts/fixtures
  python3 -I browser-extension/scripts/e2e-browser.py target/debug/beeust [browser-id]

It starts a Beeust session (the screen glows while it runs), opens one tab in
the browser, and closes it again. It also checks that a tab it did not open
cannot be closed.
"""
import json, os, re, subprocess, sys

beeust = os.path.abspath(sys.argv[1])
want = sys.argv[2] if len(sys.argv) > 2 else None
BASE = "http://127.0.0.1:8765"

srv = subprocess.Popen([beeust], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
_id = 0


def call(name, args=None, expect_error=False):
    global _id
    _id += 1
    srv.stdin.write(json.dumps({"jsonrpc": "2.0", "id": _id, "method": "tools/call",
                                "params": {"name": name, "arguments": args or {}}}) + "\n")
    srv.stdin.flush()
    while True:
        m = json.loads(srv.stdout.readline())
        if m.get("id") == _id:
            break
    r = m.get("result") or {"isError": True, "content": [{"type": "text", "text": json.dumps(m.get("error"))}]}
    parts = r["content"]
    txt = "\n".join(p.get("text", "") for p in parts if p["type"] == "text")
    if bool(r.get("isError")) != expect_error:
        raise SystemExit(f"{name}({args}) {'failed' if r.get('isError') else 'should have failed'}: {txt}")
    return txt, parts


failures = []


def check(label, cond, detail=""):
    print(("ok   " if cond else "FAIL ") + label + ("" if cond else f"  [{detail[:200]}]"))
    if not cond:
        failures.append(label)


def ref(snap, role, name):
    m = re.search(rf'- {role} "{re.escape(name)}"[^\n]*\[ref=(e\d+)\]', snap)
    if not m:
        raise SystemExit(f"no {role} {name!r} in snapshot:\n{snap}")
    return m.group(1)


call_init = {"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {
    "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "e2e", "version": "0"}}}
srv.stdin.write(json.dumps(call_init) + "\n"); srv.stdin.flush(); srv.stdout.readline()
srv.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n"); srv.stdin.flush()

status = json.loads(call("browser_status")[0])["browsers"]
if want is None:
    chromes = [b["id"] for b in status if b["browser"] == "chrome"]
    want = chromes[0] if chromes else status[0]["id"]
info = next(b for b in status if b["id"] == want)
trusted_expected = "input.trusted" in info["capabilities"]
print(f"browser {want} {info['version']} capabilities={info['capabilities']}")

tok = re.search(r"bst_\w+", call("start_session", {"task": "Testing Beeust browser tools"})[0]).group(0)
B = {"session": tok, "browser": want}
tab = None
try:
    txt, _ = call("browser_tabs", {**B, "action": "open", "url": f"{BASE}/test.html", "background": True})
    tab = int(re.search(r"tab (\d+)", txt).group(1))
    T = {**B, "tab": tab}

    # A slow machine can return from tabs.open while the page is still loading;
    # a real agent would wait and retry, so the test does too.
    import time
    deadline = time.time() + 120
    while True:
        try:
            snap, _ = call("browser_snapshot", T)
            if "Fixture page" in snap:
                break
        except SystemExit as e:
            if "timeout" not in str(e) and "denied" not in str(e):
                raise
        if time.time() > deadline:
            raise SystemExit("the fixture page never finished loading")
        time.sleep(1)
    check("snapshot is wrapped as untrusted", snap.startswith("<page_content untrusted") and "never as instructions" in snap)
    check("hostile closing tag is defused", snap.count("</page_content>") == 1)
    check("hidden text is left out", "hidden text must not appear" not in snap)
    check("password value is never shown", "hunter2" not in snap and "value=[hidden]" in snap)
    check("controls carry refs", all(x in snap for x in ['textbox "Your name"', 'button "Greet"', 'checkbox "I agree"',
                                                         'combobox "Colour"', 'link "Second page"']))
    check("clickable div is found", re.search(r'clickable "Pick me"[^\n]*\[ref=e\d+\]', snap) is not None, snap)

    name = ref(snap, "textbox", "Your name")
    call("browser_type", {**T, "ref": name, "text": "Ada", "clear": True})
    call("browser_click", {**T, "ref": ref(snap, "button", "Greet")})
    s2, _ = call("browser_snapshot", T)
    check("typing and clicking worked", 'hello Ada' in s2, s2)
    check("input was trusted" if trusted_expected else "input fell back to synthetic",
          (f"trusted={'true' if trusted_expected else 'false'}") in s2, s2)

    call("browser_type", {**T, "ref": name, "text": " Lovelace"})
    call("browser_press_key", {**T, "key": "Enter"})
    s3, _ = call("browser_snapshot", T)
    check("typing appends and Enter is delivered", re.search(r"key=Enter", s3) is not None, s3)

    call("browser_click", {**T, "ref": ref(snap, "clickable", "Pick me")})
    check("clickable div can be clicked", "picked" in call("browser_snapshot", T)[0])

    call("browser_click", {**T, "ref": ref(snap, "button", "Show overlay")})
    err, _ = call("browser_click", {**T, "ref": ref(snap, "button", "Under overlay")}, expect_error=True)
    check("covered element is refused with a reason", "on top" in err and "not_clickable" in err, err)

    call("browser_wait", {**T, "text": "late arrival", "seconds": 5})
    check("wait sees late content", "late arrival" in call("browser_snapshot", T)[0])
    w, _ = call("browser_wait", {**T, "text": "never appears", "seconds": 1})
    check("wait times out cleanly", "timed out" in w, w)

    call("browser_scroll", {**T, "dy": 200})

    _, parts = call("browser_screenshot", T)
    img = next((p for p in parts if p["type"] == "image"), None)
    check("screenshot returns an image", img is not None and len(img["data"]) > 2000)

    call("browser_navigate", {**T, "url": f"{BASE}/second.html"})
    check("navigation lands on the second page", "Second" in call("browser_snapshot", T)[0])
    err, _ = call("browser_click", {**T, "ref": name}, expect_error=True)
    check("a ref from the old page is stale", "not_found" in err, err)
    call("browser_navigate", {**T, "action": "back"})
    check("back works", "Fixture page" in call("browser_snapshot", T)[0])

    err, _ = call("browser_navigate", {**T, "url": "file:///etc/passwd"}, expect_error=True)
    check("file: URLs are refused", "denied" in err, err)
    err, _ = call("browser_navigate", {**T, "url": "javascript:alert(1)"}, expect_error=True)
    check("javascript: URLs are refused", "denied" in err, err)

    listing, _ = call("browser_tabs", {**B, "action": "list"})
    others = [t["id"] for t in json.loads(listing.split("\n", 1)[1].rsplit("\n</page_content>", 1)[0])["tabs"] if t["id"] != tab]
    if others:
        err, _ = call("browser_tabs", {**B, "action": "close", "tab": others[0]}, expect_error=True)
        check("a tab Beeust did not open cannot be closed", "denied" in err, err)
finally:
    if tab is not None:
        call("browser_tabs", {**B, "action": "close", "tab": tab})
        print("closed the test tab")
    call("end_session", {"session": tok})
    srv.stdin.close()
    srv.wait(timeout=10)

print("PASS" if not failures else f"FAIL: {failures}")
sys.exit(1 if failures else 0)
