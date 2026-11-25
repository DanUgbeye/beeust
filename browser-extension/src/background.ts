// Beeust browser extension, background script.
//
// Holds one long-lived native-messaging port to the Beeust host, announces
// itself with a `hello`, then answers `request` messages. The wire format is
// documented in docs/browser-protocol.md; nothing here is specific to one
// agent or vendor.

// Firefox exposes `browser`, Chromium browsers expose `chrome`; both give the
// same promise-based API in Manifest V3.
declare const browser: typeof chrome | undefined;
const ext: typeof chrome = typeof browser !== "undefined" ? browser : chrome;

const HOST = "dev.beeust.browser";
const PROTOCOL = 1;
/** Method groups this build implements. Grows as phases land. */
const CAPABILITIES = ["ping"];

class ProtoError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
  }
}

type Handler = (params: Record<string, unknown>) => unknown | Promise<unknown>;

const handlers: Record<string, Handler> = {
  ping: () => ({ pong: true, time: Date.now() }),
};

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
    capabilities: CAPABILITIES,
  };
}

let port: chrome.runtime.Port | undefined;
let retryMs = 1_000;
let retryTimer: ReturnType<typeof setTimeout> | undefined;

function send(message: unknown): void {
  port?.postMessage(message);
}

async function onMessage(msg: { type?: string; id?: unknown; method?: unknown; params?: unknown }): Promise<void> {
  if (msg?.type !== "request" || typeof msg.id !== "number") return; // unknown types are ignored
  const id = msg.id;
  try {
    const handler = typeof msg.method === "string" ? handlers[msg.method] : undefined;
    if (!handler) throw new ProtoError("unsupported", `unknown method '${String(msg.method)}'`);
    const params = (msg.params && typeof msg.params === "object" ? msg.params : {}) as Record<string, unknown>;
    send({ type: "response", id, result: (await handler(params)) ?? null });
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

// A service worker can be stopped and restarted; every wake-up path reconnects.
ext.runtime.onStartup.addListener(connect);
ext.runtime.onInstalled.addListener(connect);
ext.action.onClicked.addListener(connect);
ext.alarms.create("beeust-reconnect", { periodInMinutes: 1 });
ext.alarms.onAlarm.addListener((a) => {
  if (a.name === "beeust-reconnect") connect();
});
connect();
