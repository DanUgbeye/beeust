// Page methods. Reading and acting on page content happens in content.ts;
// this file injects it, decides between trusted input and synthetic events,
// and handles what only the extension can do (navigation, screenshots).

import { ext, ProtoError, type Params, sleep, strParam, tabParam } from "./ext.js";
import { trustedClick, trustedInsertText, trustedKey, trustedSupported } from "./input.js";
import { checkUrl, waitForLoad } from "./tabs.js";

type Envelope<T> = { ok: true; value: T } | { ok: false; code: string; message: string };

/** Run one content-script operation in the tab's top frame. */
async function content<T = unknown>(tabId: number, op: string, args: object = {}): Promise<T> {
  try {
    await ext.scripting.executeScript({ target: { tabId }, files: ["content.js"] });
    const [res] = await ext.scripting.executeScript({
      target: { tabId },
      func: (name: string, a: object) =>
        (globalThis as unknown as { __beeust: Record<string, (x: object) => unknown> }).__beeust[name](a),
      args: [op, args],
    });
    const env = res?.result as Envelope<T> | undefined;
    if (!env) throw new ProtoError("internal", "the page returned nothing");
    if (!env.ok) throw new ProtoError(env.code, env.message);
    return env.value;
  } catch (e) {
    if (e instanceof ProtoError) throw e;
    const msg = e instanceof Error ? e.message : String(e);
    if (/No tab with id|Invalid tab/i.test(msg)) throw new ProtoError("not_found", `no tab ${tabId}`);
    if (/Missing host permission/i.test(msg)) {
      throw new ProtoError(
        "denied",
        "the browser extension has no access to websites yet; ask the user to click the Beeust toolbar button and allow access",
      );
    }
    // Browser pages, the web store and similar places never allow scripts.
    throw new ProtoError("denied", `cannot use this page: ${msg}`);
  }
}

/** Interactions need the tab in front; background tabs do not render or receive input reliably. */
async function bringToFront(tabId: number): Promise<void> {
  try {
    await ext.tabs.update(tabId, { active: true });
  } catch {
    throw new ProtoError("not_found", `no tab ${tabId}`);
  }
}

async function pressKey(tabId: number, key: string): Promise<boolean> {
  if (await trustedKey(tabId, key)) return true;
  await content(tabId, "synthKey", { key });
  return false;
}

export const pageMethods = {
  "page.navigate": async (p: Params) => {
    const tab = tabParam(p);
    try {
      if (p.action === "back") await ext.tabs.goBack(tab);
      else if (p.action === "forward") await ext.tabs.goForward(tab);
      else if (p.action === "reload") await ext.tabs.reload(tab);
      else await ext.tabs.update(tab, { url: checkUrl(strParam(p, "url")) });
    } catch (e) {
      if (e instanceof ProtoError) throw e;
      throw new ProtoError("not_found", e instanceof Error ? e.message : String(e));
    }
    const { tab: t, loading } = await waitForLoad(tab);
    return { tab, url: t.url ?? "", title: t.title ?? "", loading };
  },

  "page.snapshot": async (p: Params) => {
    const tab = tabParam(p);
    return { tab, ...(await content<object>(tab, "snapshot")) };
  },

  "page.click": async (p: Params) => {
    const tab = tabParam(p);
    const ref = strParam(p, "ref");
    const double = p.double === true;
    await bringToFront(tab);
    const at = await content<{ x: number; y: number; covered?: string }>(tab, "locate", { ref });
    if (at.covered) {
      throw new ProtoError("not_clickable", `${at.covered} is on top of that element; close or dismiss it first`);
    }
    const trusted = await trustedClick(tab, at.x, at.y, double ? 2 : 1);
    if (!trusted) await content(tab, "synthClick", { ref, double });
    return { tab, trusted };
  },

  "page.type": async (p: Params) => {
    const tab = tabParam(p);
    const ref = strParam(p, "ref");
    if (typeof p.text !== "string") throw new ProtoError("invalid_params", "`text` (a string) is required");
    const clear = p.clear === true;
    await bringToFront(tab);
    await content(tab, "focus", { ref });
    let trusted = false;
    if (trustedSupported) {
      if (clear) await trustedKey(tab, "ctrl+a");
      trusted = await trustedInsertText(tab, p.text);
    }
    if (!trusted) await content(tab, "synthType", { ref, text: p.text, clear });
    if (p.submit === true) await pressKey(tab, "Enter");
    return { tab, trusted };
  },

  "page.press_key": async (p: Params) => {
    const tab = tabParam(p);
    await bringToFront(tab);
    return { tab, trusted: await pressKey(tab, strParam(p, "key")) };
  },

  "page.scroll": async (p: Params) => {
    const tab = tabParam(p);
    if (typeof p.dy !== "number") throw new ProtoError("invalid_params", "`dy` (pixels, positive is down) is required");
    await content(tab, "scroll", { ref: p.ref, dy: p.dy });
    return { tab };
  },

  "page.wait": async (p: Params) => {
    const tab = tabParam(p);
    const limit = (v: unknown, dflt: number) => Math.min(Math.max(typeof v === "number" ? v : dflt, 0), 30_000);
    if (typeof p.ms === "number") {
      await sleep(limit(p.ms, 0));
      return { tab, matched: true };
    }
    const text = typeof p.text === "string" ? p.text : undefined;
    const gone = typeof p.text_gone === "string" ? p.text_gone : undefined;
    if (!text && !gone) throw new ProtoError("invalid_params", "give `text`, `text_gone` or `ms`");
    const deadline = Date.now() + limit(p.timeout_ms, 10_000);
    do {
      const present = text ? await content<boolean>(tab, "hasText", { text }) : true;
      const absent = gone ? !(await content<boolean>(tab, "hasText", { text: gone })) : true;
      if (present && absent) return { tab, matched: true };
      await sleep(250);
    } while (Date.now() < deadline);
    return { tab, matched: false };
  },

  "page.screenshot": async (p: Params) => {
    const tab = tabParam(p);
    await bringToFront(tab);
    await sleep(150); // let the tab paint after being activated
    const info = await ext.tabs.get(tab);
    const format = p.format === "png" ? "png" : "jpeg";
    let url: string;
    try {
      url = await ext.tabs.captureVisibleTab(info.windowId, { format, quality: 80 });
    } catch (e) {
      throw new ProtoError("denied", `cannot capture this page: ${e instanceof Error ? e.message : String(e)}`);
    }
    return { tab, mime: `image/${format}`, data: url.slice(url.indexOf(",") + 1) };
  },
};
