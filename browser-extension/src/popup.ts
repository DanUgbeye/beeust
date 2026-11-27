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
  trustedInput: boolean;
  canOfferTrustedInput: boolean;
  agents: { tab: number; agent: string; title: string; url: string }[];
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const send = <T>(msg: object) => ext.runtime.sendMessage(msg) as Promise<T>;

if (new URLSearchParams(location.search).has("welcome")) document.body.classList.add("welcome");

function dot(id: string, ok: boolean) {
  $(id).className = `dot ${ok ? "ok" : "bad"}`;
}

function render(s: Status) {
  $("version").textContent = `Extension ${s.version}`;

  dot("link-dot", s.connected && !s.protocolMismatch);
  $("link-text").textContent = s.connected ? `Connected to Beeust ${s.hostVersion ?? ""}`.trim() : "Not connected to the Beeust app";
  $("link-help").hidden = s.connected;
  $("link-error").textContent = s.lastError ? `Browser says: ${s.lastError}` : "";
  $("mismatch").hidden = !s.protocolMismatch;

  dot("site-dot", s.siteAccess);
  $("site-text").textContent = s.siteAccess ? "Can use the sites you open for agents" : "No access to websites yet";
  $("trusted-row").hidden = !s.canOfferTrustedInput;
  dot("trusted-dot", s.trustedInput);
  $("trusted-text").textContent = s.trustedInput ? "Real clicks and typing (debugger) allowed" : "Real clicks and typing not allowed yet";
  const missing = !s.siteAccess || (s.canOfferTrustedInput && !s.trustedInput);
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
  const s = await send<Status>({ beeustStatus: true });
  const request: { origins: string[]; permissions?: string[] } = { origins: ["<all_urls>"] };
  if (s.canOfferTrustedInput) request.permissions = ["debugger"];
  try {
    await ext.permissions.request(request as chrome.permissions.Permissions);
  } catch {
    // declined, or the browser refused: the status below shows what is still missing
  }
  void refresh();
});

$("stop-all").addEventListener("click", async () => {
  await send({ beeustStopAll: true });
  void refresh();
});

void refresh();
setInterval(() => void refresh(), 2_000);
