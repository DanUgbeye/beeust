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

if (new URLSearchParams(location.search).has("welcome")) document.body.classList.add("welcome");

function dot(id: string, ok: boolean) {
  $(id).className = `dot ${ok ? "ok" : "bad"}`;
}

// The one-glance state shown beside the title, most urgent first.
function summary(s: Status): { cls: string; text: string } {
  if (!s.connected || s.protocolMismatch) return { cls: "bad", text: "Offline" };
  if (!s.siteAccess) return { cls: "warn", text: "Needs access" };
  if (s.agents.length > 0) return { cls: "live", text: `${s.agents.length} working` };
  return { cls: "ok", text: "Connected" };
}

function render(s: Status) {
  $("version").textContent = `Browser Control · v${s.version}`;
  const sum = summary(s);
  $("status").className = `pill ${sum.cls}`;
  $("status-text").textContent = sum.text;

  dot("link-dot", s.connected && !s.protocolMismatch);
  $("link-text").textContent = s.connected ? `Connected to Beeust ${s.hostVersion ?? ""}`.trim() : "Not connected to the Beeust app";
  $("link-help").hidden = s.connected;
  $("link-error").textContent = s.lastError ? `Browser says: ${s.lastError}` : "";
  $("mismatch").hidden = !s.protocolMismatch;

  dot("site-dot", s.siteAccess);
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

async function refresh() {
  render(await send<Status>({ beeustStatus: true }));
}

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

void refresh();
setInterval(() => void refresh(), 2_000);
