// Beeust browser extension, background script.
//
// Holds one long-lived native-messaging port to the Beeust host, announces
// itself with a `hello`, then answers `request` messages. The wire format is
// documented in docs/browser-protocol.md; nothing here is specific to one
// agent or vendor.

import { dropTab, refreshGlow, stopByUser, sweep } from "./claims.js";
import { type Agent, type Caller, ext, type Handler, type Policy, ProtoError } from "./ext.js";
import { trustedSupported } from "./input.js";
import { pageMethods } from "./page.js";
import { hasSiteAccess, tabsMethods } from "./tabs.js";

declare const __DEV__: boolean;

const HOST = "dev.beeust.browser";
const PROTOCOL = 1;

const handlers: Record<string, Handler> = {
  ping: async () => ({ pong: true, time: Date.now(), site_access: await hasSiteAccess() }),
  ...tabsMethods,
  ...pageMethods,
  // Development builds can be reloaded over the protocol after a rebuild.
  ...(__DEV__
    ? {
        "extension.reload": () => (setTimeout(() => ext.runtime.reload(), 50), {}),
        // Stands in for the user pressing Stop in the tab, for tests.
        "extension.stop": async (p: Record<string, unknown>) => (await stopByUser(Number(p.tab)), {}),
      }
    : {}),
};

/** Method groups this build implements, named as in docs/browser-protocol.md. */
function capabilities(): string[] {
  const caps = ["ping", "tabs", "page", "snapshot", "screenshot", "claims"];
  if (trustedSupported) caps.push("input.trusted");
  return caps;
}

function browserInfo(): { name: string; version: string } {
  const ua = navigator.userAgent;
  const version = (re: RegExp) => re.exec(ua)?.[1] ?? "0";
  if (/Edg\//.test(ua)) return { name: "edge", version: version(/Edg\/([\d.]+)/) };
  if (/Firefox\//.test(ua)) return { name: "firefox", version: version(/Firefox\/([\d.]+)/) };
  if (/Chrome\//.test(ua)) return { name: "chrome", version: version(/Chrome\/([\d.]+)/) };
  return { name: "unknown", version: "0" };
}

function hello() {
  return {
    type: "hello",
    protocol: PROTOCOL,
    browser: browserInfo(),
    extension: { id: ext.runtime.id, version: ext.runtime.getManifest().version },
    capabilities: capabilities(),
  };
}

let port: chrome.runtime.Port | undefined;
let retryMs = 1_000;
let retryTimer: ReturnType<typeof setTimeout> | undefined;

function send(message: unknown): void {
  port?.postMessage(message);
}

interface Request {
  type?: string;
  id?: unknown;
  method?: unknown;
  params?: unknown;
  agent?: Partial<Agent>;
  policy?: Policy;
}

async function onMessage(msg: Request): Promise<void> {
  if (msg?.type !== "request" || typeof msg.id !== "number") return; // unknown types are ignored
  const id = msg.id;
  try {
    const handler = typeof msg.method === "string" ? handlers[msg.method] : undefined;
    if (!handler) throw new ProtoError("unsupported", `unknown method '${String(msg.method)}'`);
    const params = (msg.params && typeof msg.params === "object" ? msg.params : {}) as Record<string, unknown>;
    const a = msg.agent;
    const caller: Caller = {
      agent:
        typeof a?.id === "string" && a.id
          ? { id: a.id.slice(0, 64), name: String(a.name ?? "an agent").slice(0, 40) }
          : undefined,
      policy: msg.policy && typeof msg.policy === "object" ? msg.policy : {},
    };
    send({ type: "response", id, result: (await handler(params, caller)) ?? null });
  } catch (e) {
    const err = e instanceof ProtoError ? e : new ProtoError("internal", e instanceof Error ? e.message : String(e));
    send({ type: "response", id, error: { code: err.code, message: err.message } });
  }
}

function scheduleRetry(): void {
  clearTimeout(retryTimer);
  retryTimer = setTimeout(connect, retryMs);
  retryMs = Math.min(retryMs * 2, 30_000);
}

function connect(): void {
  if (port) return;
  let p: chrome.runtime.Port;
  try {
    p = ext.runtime.connectNative(HOST);
  } catch (e) {
    console.warn("[beeust] cannot start the native host:", e);
    scheduleRetry();
    return;
  }
  port = p;
  p.onMessage.addListener(onMessage);
  p.onDisconnect.addListener(() => {
    // Chromium reports the reason in runtime.lastError, Firefox on the port.
    const reason = ext.runtime.lastError?.message ?? (p as { error?: { message?: string } }).error?.message;
    console.info("[beeust] native host disconnected:", reason ?? "closed");
    port = undefined;
    scheduleRetry();
  });
  p.postMessage(hello());
  // Only forget the backoff once the connection has proven stable.
  setTimeout(() => {
    if (port === p) retryMs = 1_000;
  }, 5_000);
}

// The user pressed Stop on a tab's indicator.
ext.runtime.onMessage.addListener((msg: { beeustStop?: boolean }, sender) => {
  if (msg?.beeustStop && sender.tab?.id !== undefined) void stopByUser(sender.tab.id);
});

ext.tabs.onRemoved.addListener((id) => void dropTab(id));
// A navigation replaces the page, and the indicator with it.
ext.tabs.onUpdated.addListener((id, info) => {
  if (info.status === "complete") void refreshGlow(id);
});

// A service worker can be stopped and restarted; every wake-up path reconnects.
ext.runtime.onStartup.addListener(connect);
ext.runtime.onInstalled.addListener(connect);
ext.action.onClicked.addListener(() => {
  connect();
  // Firefox does not grant site access at install: the user grants it by
  // clicking the toolbar button, which is the gesture this request needs.
  // Chromium already has it, so this resolves at once there.
  void ext.permissions.request({ origins: ["<all_urls>"] }).catch(() => undefined);
});
ext.alarms.create("beeust-reconnect", { periodInMinutes: 1 });
ext.alarms.onAlarm.addListener((a) => {
  if (a.name === "beeust-reconnect") {
    connect();
    void sweep();
  }
});
connect();
