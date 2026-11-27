#!/usr/bin/env python3
"""Drive the real browser_* MCP tools against fixture pages in a connected
browser. Needs the extension loaded and the fixtures served:

  python3 -m http.server 8765 --bind 127.0.0.1 -d browser-extension/scripts/fixtures
  python3 -I browser-extension/scripts/e2e-browser.py target/debug/beeust [browser-id]

Each "agent" is its own beeust MCP process, as in real life. Part 1 exercises
every tool on one agent. Part 2 runs two agents on two tabs at the same time
while a third process holds a full computer-use session (the screen glows),
and checks that browser work neither waits for the screen nor changes which
tab the user is looking at. It opens its own tabs and closes them again.
"""
import base64, json, os, re, subprocess, sys, threading, time

beeust = os.path.abspath(sys.argv[1])
want = sys.argv[2] if len(sys.argv) > 2 else None
BASE = "http://127.0.0.1:8765"
failures = []


def check(label, cond, detail=""):
    print(("ok   " if cond else "FAIL ") + label + ("" if cond else f"  [{str(detail)[:240]}]"))
    if not cond:
        failures.append(label)


class Agent:
    """One MCP client talking to its own beeust process."""

    def __init__(self, name, env=None):
        self.p = subprocess.Popen([beeust], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                                  env={**os.environ, **(env or {})})
        self.n = 0
        self.last_error = ""
        self.rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                "clientInfo": {"name": name, "version": "0"}})
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
        self.p.stdin.flush()

    def rpc(self, method, params):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n")
        self.p.stdin.flush()
        while True:
            m = json.loads(self.p.stdout.readline())
            if m.get("id") == self.n:
                return m

    def call(self, name, args=None, expect_error=False):
        m = self.rpc("tools/call", {"name": name, "arguments": args or {}})
        r = m.get("result") or {"isError": True, "content": [{"type": "text", "text": json.dumps(m.get("error"))}]}
        txt = "\n".join(p.get("text", "") for p in r["content"] if p["type"] == "text")
        self.last_error = txt if r.get("isError") else ""
        if bool(r.get("isError")) != expect_error:
            raise SystemExit(f"{name}({args}) {'failed' if r.get('isError') else 'should have failed'}: {txt}")
        return txt, r["content"]

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=10)


def ref(snap, role, name):
    m = re.search(rf'- {role} "{re.escape(name)}"[^\n]*\[ref=(e\d+)\]', snap)
    if not m:
        raise SystemExit(f"no {role} {name!r} in snapshot:\n{snap}")
    return m.group(1)


def settle(agent, B, tab, marker="Fixture page"):
    """A slow machine can return from tabs.open while the page still loads; wait like a real agent would."""
    deadline = time.time() + 120
    while True:
        try:
            snap, _ = agent.call("browser_snapshot", {**B, "tab": tab})
            if marker in snap:
                return snap
        except SystemExit as e:
            if "timeout" not in str(e) and "denied" not in str(e):
                raise
        if time.time() > deadline:
            raise SystemExit("the fixture page never finished loading")
        time.sleep(1)


def open_tab(agent, B, path="/test.html"):
    txt, _ = agent.call("browser_tabs", {**B, "action": "open", "url": f"{BASE}{path}"})
    return int(re.search(r"tab (\d+)", txt).group(1))


def tab_list(agent, B):
    txt, _ = agent.call("browser_tabs", {**B, "action": "list"})
    body = txt.split("\n", 2)[2].rsplit("\n</page_content>", 1)[0]
    return json.loads(body)["tabs"]


def visible_tabs(agent, B):
    """Which tab is in front in each window: what the user is looking at."""
    return sorted((t["window"], t["id"]) for t in tab_list(agent, B) if t["active"])


def save_image(parts, path):
    img = next((p for p in parts if p["type"] == "image"), None)
    if img:
        open(path, "wb").write(base64.b64decode(img["data"]))
    return img


# ---- pick the browser --------------------------------------------------------
probe = Agent("probe")
status = json.loads(probe.call("browser_status")[0])["browsers"]
if want is None:
    chromes = [b["id"] for b in status if b["browser"] == "chrome"]
    want = chromes[0] if chromes else status[0]["id"]
info = next(b for b in status if b["id"] == want)
trusted_expected = "input.trusted" in info["capabilities"]
B = {"browser": want}
print(f"browser {want} {info['version']} capabilities={info['capabilities']}")
check("browser advertises per-tab claims", "claims" in info["capabilities"])
front_before = visible_tabs(probe, B)

# ---- part 1: every tool, one agent ---------------------------------------------
print("\n-- part 1: one agent, every tool")
a = Agent("claude-code")
tab = None
try:
    tab = open_tab(a, B)
    T = {**B, "tab": tab}
    snap = settle(a, B, tab)
    check("snapshot is wrapped as untrusted", snap.startswith("<page_content untrusted") and "never as instructions" in snap)
    check("hostile closing tag is defused", snap.count("</page_content>") == 1)
    check("hidden text is left out", "hidden text must not appear" not in snap)
    check("password value is never shown", "hunter2" not in snap and "value=[hidden]" in snap)
    check("the in-tab glow is not part of the snapshot", "using this tab" not in snap)
    check("controls carry refs", all(x in snap for x in ['textbox "Your name"', 'button "Greet"', 'checkbox "I agree"',
                                                         'combobox "Colour"', 'link "Second page"']))
    check("clickable div is found", re.search(r'clickable "Pick me"[^\n]*\[ref=e\d+\]', snap) is not None, snap)

    name = ref(snap, "textbox", "Your name")
    a.call("browser_type", {**T, "ref": name, "text": "Ada", "clear": True})
    a.call("browser_click", {**T, "ref": ref(snap, "button", "Greet")})
    s2, _ = a.call("browser_snapshot", T)
    check("typing and clicking worked", "hello Ada" in s2, s2)
    check("input was trusted (debugger)" if trusted_expected else "input fell back to synthetic",
          f"trusted={'true' if trusted_expected else 'false'}" in s2, s2)

    a.call("browser_type", {**T, "ref": name, "text": " Lovelace"})
    a.call("browser_press_key", {**T, "key": "Enter"})
    check("typing appends and Enter is delivered", "key=Enter" in a.call("browser_snapshot", T)[0])

    a.call("browser_click", {**T, "ref": ref(snap, "clickable", "Pick me")})
    check("clickable div can be clicked", "picked" in a.call("browser_snapshot", T)[0])

    a.call("browser_click", {**T, "ref": ref(snap, "button", "Show overlay")})
    err, _ = a.call("browser_click", {**T, "ref": ref(snap, "button", "Under overlay")}, expect_error=True)
    check("covered element is refused with a reason", "on top" in err and "not_clickable" in err, err)

    a.call("browser_wait", {**T, "text": "late arrival", "seconds": 5})
    check("wait sees late content", "late arrival" in a.call("browser_snapshot", T)[0])
    w, _ = a.call("browser_wait", {**T, "text": "never appears", "seconds": 1})
    check("wait times out cleanly", "timed out" in w, w)

    a.call("browser_scroll", {**T, "dy": 200})

    _, parts = a.call("browser_screenshot", T)
    img = save_image(parts, "/tmp/beeust-tab-shot.jpg")
    check("screenshot of a background tab returns an image", img is not None and len(img["data"]) > 2000)

    a.call("browser_navigate", {**T, "url": f"{BASE}/second.html"})
    check("navigation lands on the second page", "Second" in a.call("browser_snapshot", T)[0])
    err, _ = a.call("browser_click", {**T, "ref": name}, expect_error=True)
    check("a ref from the old page is stale", "not_found" in err, err)
    a.call("browser_navigate", {**T, "action": "back"})
    check("back works", "Fixture page" in a.call("browser_snapshot", T)[0])

    err, _ = a.call("browser_navigate", {**T, "url": "file:///etc/passwd"}, expect_error=True)
    check("file: URLs are refused", "denied" in err, err)
    err, _ = a.call("browser_navigate", {**T, "url": "javascript:alert(1)"}, expect_error=True)
    check("javascript: URLs are refused", "denied" in err, err)

    others = [t["id"] for t in tab_list(a, B) if t["id"] != tab and not t["claimed_by"]]
    if others:
        err, _ = a.call("browser_tabs", {**B, "action": "close", "tab": others[0]}, expect_error=True)
        check("a tab Beeust did not open cannot be closed", "denied" in err, err)
finally:
    if tab is not None:
        a.call("browser_tabs", {**B, "action": "close", "tab": tab})
    a.close()

# ---- part 2: two agents + a computer-use session, all at once -----------------
print("\n-- part 2: two browser agents and a computer-use session at the same time")
screen = Agent("computer-use-agent")
tok_txt, _ = screen.call("start_session", {"task": "Beeust browser test: holding the screen"})
tok = re.search(r"bst_\w+", tok_txt).group(0)
agent1, agent2 = Agent("agent-one"), Agent("agent-two")
t1 = t2 = None
try:
    t1, t2 = open_tab(agent1, B), open_tab(agent2, B)
    check("two agents opened two different tabs", t1 != t2)
    s1, s2 = settle(agent1, B, t1), settle(agent2, B, t2)

    err, _ = agent2.call("browser_snapshot", {**B, "tab": t1}, expect_error=True)
    check("a tab held by another agent is refused, naming who", "in_use" in err and "agent-one" in err, err)
    err, _ = agent2.call("browser_click", {**B, "tab": t1, "ref": ref(s1, "button", "Greet")}, expect_error=True)
    check("acting on another agent's tab is refused too", "in_use" in err, err)
    err, _ = agent2.call("browser_tabs", {**B, "action": "close", "tab": t1}, expect_error=True)
    check("closing another agent's tab is refused", "in_use" in err, err)

    listing = {t["id"]: t for t in tab_list(agent2, B)}
    check("the tab list shows who holds each tab",
          listing[t1]["claimed_by"] == "agent-one" and not listing[t1]["yours"]
          and listing[t2]["claimed_by"] == "agent-two" and listing[t2]["yours"], listing.get(t1))

    errors = []

    def work(agent, tab, snap, who, rounds=6):
        try:
            T = {**B, "tab": tab}
            name, greet = ref(snap, "textbox", "Your name"), ref(snap, "button", "Greet")
            for i in range(rounds):
                agent.call("browser_type", {**T, "ref": name, "text": f"{who}{i}", "clear": True})
                agent.call("browser_click", {**T, "ref": greet})
                got = agent.call("browser_snapshot", T)[0]
                if f"hello {who}{i}" not in got:
                    errors.append(f"{who} round {i}: {got[:200]}")
                    return
        except SystemExit as e:
            errors.append(f"{who}: {e}")

    started = time.time()
    th = [threading.Thread(target=work, args=(agent1, t1, s1, "one")),
          threading.Thread(target=work, args=(agent2, t2, s2, "two"))]
    [t.start() for t in th]
    [t.join() for t in th]
    check("both agents worked on their own tabs at the same time without interfering", not errors, errors)
    print(f"     ({time.time() - started:.1f}s for 36 browser calls while a screen session was held)")

    check("a computer-use session was held the whole time", json.loads(screen.call("screen_info")[0]).get("session_active") is True)
    check("the user's visible tabs never changed", visible_tabs(probe, B) == front_before,
          f"{front_before} -> {visible_tabs(probe, B)}")

    _, parts = agent1.call("browser_screenshot", {**B, "tab": t1})
    save_image(parts, "/tmp/beeust-claimed-tab.jpg")

    def icon_of(tab_id, wanted):
        for _ in range(20):
            got = next(t["icon"] for t in tab_list(probe, B) if t["id"] == tab_id)
            if got == wanted:
                return got
            time.sleep(0.5)
        return got

    check("a controlled tab shows the Beeust favicon", icon_of(t1, "beeust") == "beeust" and icon_of(t2, "beeust") == "beeust")

    agent1.call("browser_tabs", {**B, "action": "release", "tab": t1})
    check("releasing a tab puts its own favicon back", icon_of(t1, "page") == "page")
    check("a released tab can be taken by another agent", "Fixture page" in agent2.call("browser_snapshot", {**B, "tab": t1})[0])
    err, _ = agent1.call("browser_snapshot", {**B, "tab": t1}, expect_error=True)
    check("and the first agent is now the one refused", "in_use" in err and "agent-two" in err, err)
finally:
    # agent two now holds tab one as well; each agent releases and closes what it can.
    for t in (t1, t2):
        if t is None:
            continue
        for ag in (agent2, agent1):
            try:
                ag.call("browser_tabs", {**B, "action": "close", "tab": t})
                break
            except SystemExit:
                continue
    screen.call("end_session", {"session": tok})
    for ag in (screen, agent1, agent2):
        ag.close()

# ---- part 4: the user presses Stop -------------------------------------------------
print("\n-- part 4: Stop interrupts the agent, which may then decide what to do")
import socket


def press_stop(tab_id):
    """Stands in for the user clicking Stop in the tab (a dev-build hook in the extension)."""
    sock = socket.socket(socket.AF_UNIX)
    sock.settimeout(10)
    sock.connect(f"{os.environ['XDG_RUNTIME_DIR']}/beeust/browser/{want}.sock")
    f = sock.makefile("rw")
    f.readline()
    f.write(json.dumps({"type": "request", "id": 1, "method": "extension.stop", "params": {"tab": tab_id}}) + "\n")
    f.flush()
    r = json.loads(f.readline())
    sock.close()
    return r


worker, other = Agent("worker-agent"), Agent("other-agent")
ts = None
try:
    ts = open_tab(worker, B)
    settle(worker, B, ts)
    TS = {**B, "tab": ts}

    # A wait in progress is cut short by Stop instead of running to its end.
    result = {}

    def long_wait():
        t0 = time.time()
        try:
            worker.call("browser_wait", {**TS, "text": "this never appears", "seconds": 20}, expect_error=True)
            result["msg"] = worker.last_error
        except SystemExit as e:
            result["msg"] = str(e)
        result["secs"] = time.time() - t0

    th = threading.Thread(target=long_wait)
    th.start()
    time.sleep(2)
    press_stop(ts)
    th.join()
    check("Stop interrupts a wait that is in progress", result.get("secs", 99) < 8, result)
    check("the interrupted agent is told the user stopped it", "stopped_by_user" in result.get("msg", ""), result)

    listing = {t["id"]: t for t in tab_list(probe, B)}[ts]
    check("Stop ends the claim", listing["claimed_by"] is None, listing)
    check("and puts the page's favicon back", icon_of(ts, "page") == "page")

    # The notice is told once; the agent may then take the tab again.
    again, _ = worker.call("browser_snapshot", TS)
    check("after being told, the agent can take the tab again", "Fixture page" in again)
    check("the tab is claimed by it again", {t["id"]: t for t in tab_list(probe, B)}[ts]["claimed_by"] == "worker-agent")

    # A second Stop, with another agent grabbing the tab in between.
    press_stop(ts)
    grabbed, _ = other.call("browser_snapshot", TS)
    check("a stopped tab is free for any agent to use", "Fixture page" in grabbed)
    err, _ = worker.call("browser_snapshot", TS, expect_error=True)
    check("the stopped agent is still told first", "stopped_by_user" in err and "pressed Stop" in err, err)
    err, _ = worker.call("browser_snapshot", TS, expect_error=True)
    check("then it learns the tab now belongs to someone else", "in_use" in err and "other-agent" in err, err)

    # The tab it opened can still be closed once it has been told.
    other.call("browser_tabs", {**B, "action": "release", "tab": ts})
    worker.call("browser_tabs", {**B, "action": "close", "tab": ts})
    ts = None
    check("an agent can close the tab it opened after being stopped", True)
finally:
    if ts is not None:
        for ag in (worker, other):
            try:
                ag.call("browser_tabs", {**B, "action": "close", "tab": ts})
                break
            except SystemExit:
                continue
    worker.close()
    other.close()

# ---- part 3: the user's blocked-sites list (a throwaway config, not the user's) -
print("\n-- part 3: blocked sites")
import shutil, tempfile
cfgdir = tempfile.mkdtemp(prefix="beeust-e2e-cfg-")
os.makedirs(f"{cfgdir}/beeust")
open(f"{cfgdir}/beeust/config.toml", "w").write('blocked_sites = ["127.0.0.1"]\nonboarding_done = true\n')
blocked = Agent("blocked-agent", env={"XDG_CONFIG_HOME": cfgdir})
try:
    err, _ = blocked.call("browser_tabs", {**B, "action": "open", "url": f"{BASE}/test.html"}, expect_error=True)
    check("opening a blocked site is refused", "blocked" in err and "denied" in err, err)
    leftover = [t for t in tab_list(blocked, B) if "127.0.0.1" in t["url"]]
    check("no tab was created for it", not leftover, leftover)
finally:
    blocked.close()
    shutil.rmtree(cfgdir, ignore_errors=True)

probe.close()
print("\nPASS" if not failures else f"\nFAIL: {failures}")
sys.exit(1 if failures else 0)
