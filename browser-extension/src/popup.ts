// Toolbar popup and first-run welcome page. A plain view: the background
// script gathers the state; this file only draws it and passes on the user's
// clicks. Anything that came from a website (tab titles, URLs) is shown with
// textContent only.

import { ext } from "./ext.js";

interface Status {
  version: string;
  connected: boolean;
  hostVersion?: string;
  protocolMismatch: boolean;
  lastError?: string;
  siteAccess: boolean;
  agents: { tab: number; agent: string; title: string; url: string }[];
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const send = <T>(msg: object) => ext.runtime.sendMessage(msg) as Promise<T>;

const welcome = new URLSearchParams(location.search).has("welcome");
if (welcome) document.body.classList.add("welcome");

// The one-glance state shown beside the title, most urgent first.
function summary(s: Status): { cls: string; text: string } {
  if (!s.connected || s.protocolMismatch) return { cls: "bad", text: "Offline" };
  if (!s.siteAccess) return { cls: "warn", text: "Needs access" };
  if (s.agents.length > 0) return { cls: "live", text: `${s.agents.length} working` };
  return { cls: "ok", text: "Connected" };
}

function pill(cls: string, text: string) {
  const p = document.createElement("span");
  p.className = `pill ${cls}`;
  p.append(document.createElement("i"), text);
  return p;
}

function render(s: Status) {
  $("version").textContent = `Browser Control · v${s.version}`;
  const sum = summary(s);
  $("status").className = `pill ${sum.cls}`;
  $("status-text").textContent = sum.text;

  $("link-text").textContent = s.connected ? `Connected to Beeust ${s.hostVersion ?? ""}`.trim() : "Not connected to the Beeust app";
  $("link-help").hidden = s.connected;
  $("link-error").textContent = s.lastError ? `Browser says: ${s.lastError}` : "";
  $("mismatch").hidden = !s.protocolMismatch;

  $("site-text").textContent = s.siteAccess ? "Can use the sites you open for agents" : "No access to websites yet";
  const missing = !s.siteAccess;
  $("allow").hidden = !missing;
  $("allow-help").hidden = !missing;

  $("none").hidden = s.agents.length > 0;
  $("stop-all").hidden = s.agents.length === 0;
  const list = $("agents");
  list.replaceChildren(
    ...s.agents.map((a) => {
      const li = document.createElement("li");
      const what = document.createElement("div");
      what.className = "what";
      const name = document.createElement("b");
      name.textContent = a.agent;
      const where = document.createElement("span");
      where.textContent = a.title || a.url || `tab ${a.tab}`;
      what.append(name, where);
      const stop = document.createElement("button");
      stop.textContent = "Stop";
      stop.className = "stop";
      stop.addEventListener("click", async () => {
        await send({ beeustStopTab: a.tab });
        void refresh();
      });
      li.append(what, stop);
      return li;
    }),
  );
}

// ---- First-run wizard: one step at a time -------------------------------

const ICONS: Record<string, string> = {
  terminal: '<polyline points="4 17 10 11 4 5"/><line x1="12" y1="19" x2="20" y2="19"/>',
  shield: '<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m9 12 2 2 4-4"/>',
  sparkles: '<path d="M9.94 14.06 8 20l-1.94-5.94L0 12l6.06-2.06L8 4l1.94 5.94L16 12z" transform="translate(4 0)"/>',
};

let step = 0;
let last: Status | undefined;
let note = "";

const STEPS = 3;

function icon(name: string) {
  const el = $("w-icon");
  el.innerHTML = `<svg viewBox="0 0 24 24" aria-hidden="true">${ICONS[name]}</svg>`;
}

function renderWizard() {
  const s = last;
  if (!s) return;
  const bars = $("w-bars");
  bars.replaceChildren(...Array.from({ length: STEPS }, (_, i) => {
    const b = document.createElement("i");
    if (i <= step) b.className = "on";
    return b;
  }));
  $("w-count").textContent = `STEP ${step + 1} OF ${STEPS}`;
  $("w-back").hidden = step === 0;
  const content = $("w-content");
  const next = $<HTMLButtonElement>("w-next");
  const p = (cls: string, text: string) => {
    const el = document.createElement("div");
    el.className = cls;
    el.textContent = text;
    return el;
  };

  if (step === 0) {
    icon("terminal");
    $("w-title").textContent = "Install the Beeust app";
    $("w-desc").textContent = "The extension talks to the Beeust app on your computer. Run this in a terminal, then restart your browser.";
    const code = document.createElement("code");
    code.textContent = "beeust install";
    content.replaceChildren(
      code,
      s.connected ? pill("ok", `Connected to Beeust ${s.hostVersion ?? ""}`.trim()) : pill("warn", "Waiting for the app…"),
      ...(note ? [p("w-note", note)] : []),
    );
    next.textContent = s.connected ? "Continue" : "I've run it";
  } else if (step === 1) {
    icon("shield");
    $("w-title").textContent = "Allow access to your tabs";
    $("w-desc").textContent = "Agents only use tabs no other agent is using. Page contents go to the agent app on your computer and nowhere else.";
    content.replaceChildren(
      s.siteAccess ? pill("ok", "Access allowed") : pill("warn", "Needs access"),
      p("w-note", note || "You can revoke this in your browser at any time."),
    );
    next.textContent = s.siteAccess ? "Continue" : "Allow access";
  } else {
    icon("sparkles");
    $("w-title").textContent = "Ask your agent to open a page";
    $("w-desc").textContent = "Watch the tab glow purple while it works. Press Stop on the tab, or in the toolbar popup, any time.";
    content.replaceChildren(p("w-prompt", "“Open github.com and summarise my open pull requests.”"));
    next.textContent = "Done";
  }
}

$("w-back").addEventListener("click", () => {
  step = Math.max(0, step - 1);
  note = "";
  renderWizard();
});

$("w-next").addEventListener("click", async () => {
  note = "";
  if (step === 0) {
    if (!last?.connected) note = "Not connected yet. Run the command, then restart your browser.";
    else step = 1;
  } else if (step === 1) {
    if (last?.siteAccess) step = 2;
    else {
      try {
        // Called straight from the click, before any await, so the browser sees the user gesture.
        const granted = await ext.permissions.request({ origins: ["<all_urls>"] });
        if (granted) step = 2;
        else note = "The browser did not grant access (it was declined or dismissed).";
      } catch (e) {
        note = `The browser refused the request: ${e instanceof Error ? e.message : String(e)}`;
      }
    }
  } else {
    const tab = await ext.tabs.getCurrent();
    if (tab?.id !== undefined) await ext.tabs.remove(tab.id);
    else window.close();
    return;
  }
  void refresh();
});

// The request must come straight from this click, so it is made here and not in the background.
$("allow").addEventListener("click", async () => {
  const result = $("allow-result");
  result.textContent = "";
  try {
    // Called straight from the click, before any await, so the browser sees the user gesture.
    const granted = await ext.permissions.request({ origins: ["<all_urls>"] });
    if (!granted) result.textContent = "The browser did not grant access (it was declined or dismissed).";
  } catch (e) {
    result.textContent = `The browser refused the request: ${e instanceof Error ? e.message : String(e)}`;
  }
  void refresh();
});

$("stop-all").addEventListener("click", async () => {
  await send({ beeustStopAll: true });
  void refresh();
});

async function refresh() {
  last = await send<Status>({ beeustStatus: true });
  render(last);
  renderWizard();
}

void refresh();
setInterval(() => void refresh(), 2_000);
