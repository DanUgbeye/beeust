// Page methods. Reading and acting on page content happens in content.ts;
// this file decides between trusted input and synthetic events and handles
// what only the extension can do (navigation, screenshots). Nothing here
// raises a tab or touches the user's mouse or keyboard: everything works on
// background tabs, so agents can drive different tabs at the same time.

import { BLOCKED_MESSAGE, checkpoint, siteBlocked, useTab } from "./claims.js";
import { ext, type Handler, type Params, ProtoError, sleep, strParam } from "./ext.js";
import { content } from "./inject.js";
import { trustedClick, trustedInsertText, trustedKey, trustedScreenshot, trustedSupported } from "./input.js";
import { checkUrl, waitForLoad } from "./tabs.js";

type Point = { x: number; y: number };

/** Where each tab's agent cursor last was, so it carries on from there after a navigation. */
const pointerAt = new Map<number, Point>();

/**
 * Move the on-page agent cursor (content.ts) and show the action it stands for.
 * Waits until the pointer arrives so the real input lands under it. A failure
 * here never stops the action itself.
 */
async function showCursor(tabId: number, args: Record<string, unknown>): Promise<void> {
  try {
    const at = await content<Point | null>(tabId, "cursor", { ...args, from: pointerAt.get(tabId) });
    if (at) pointerAt.set(tabId, at);
  } catch {
    // only a picture
  }
}

export function forgetCursor(tabId: number): void {
  pointerAt.delete(tabId);
}

async function pressKey(tabId: number, key: string): Promise<boolean> {
  await showCursor(tabId, { action: "key", text: key });
  if (await trustedKey(tabId, key)) return true;
  await content(tabId, "synthKey", { key });
  return false;
}

type CaptureTab = (tabId: number, options: { format: string }) => Promise<string>;

export const pageMethods: Record<string, Handler> = {
  "page.navigate": async (p, c) => {
    const tab = await useTab(p, c);
    try {
      if (p.action === "back") await ext.tabs.goBack(tab);
      else if (p.action === "forward") await ext.tabs.goForward(tab);
      else if (p.action === "reload") await ext.tabs.reload(tab);
      else {
        const url = checkUrl(strParam(p, "url"));
        if (siteBlocked(url, c.policy)) throw new ProtoError("denied", BLOCKED_MESSAGE);
        await ext.tabs.update(tab, { url });
      }
    } catch (e) {
      if (e instanceof ProtoError) throw e;
      throw new ProtoError("not_found", e instanceof Error ? e.message : String(e));
    }
    const { tab: t, loading } = await waitForLoad(tab);
    if (t.url && siteBlocked(t.url, c.policy)) {
      throw new ProtoError("denied", `that page redirected to a blocked site: ${BLOCKED_MESSAGE}`);
    }
    return { tab, url: t.url ?? "", title: t.title ?? "", loading };
  },

  "page.snapshot": async (p, c) => {
    const tab = await useTab(p, c);
    return { tab, ...(await content<object>(tab, "snapshot")) };
  },

  "page.click": async (p, c) => {
    const tab = await useTab(p, c);
    const ref = strParam(p, "ref");
    const double = p.double === true;
    const at = await content<{ x: number; y: number; covered?: string }>(tab, "locate", { ref });
    if (at.covered) {
      throw new ProtoError("not_clickable", `${at.covered} is on top of that element; close or dismiss it first`);
    }
    await showCursor(tab, { action: double ? "double" : "click", x: at.x, y: at.y });
    const trusted = await trustedClick(tab, at.x, at.y, double ? 2 : 1);
    if (!trusted) await content(tab, "synthClick", { ref, double });
    return { tab, trusted };
  },

  "page.type": async (p, c) => {
    const tab = await useTab(p, c);
    const ref = strParam(p, "ref");
    if (typeof p.text !== "string") throw new ProtoError("invalid_params", "`text` (a string) is required");
    const clear = p.clear === true;
    await content(tab, "focus", { ref });
    await showCursor(tab, { action: "type", ref, text: p.text });
    let trusted = false;
    if (trustedSupported()) {
      if (clear) await trustedKey(tab, "ctrl+a");
      trusted = await trustedInsertText(tab, p.text);
    }
    if (!trusted) await content(tab, "synthType", { ref, text: p.text, clear });
    if (p.submit === true) await pressKey(tab, "Enter");
    return { tab, trusted };
  },

  "page.press_key": async (p, c) => {
    const tab = await useTab(p, c);
    return { tab, trusted: await pressKey(tab, strParam(p, "key")) };
  },

  "page.scroll": async (p, c) => {
    const tab = await useTab(p, c);
    if (typeof p.dy !== "number") throw new ProtoError("invalid_params", "`dy` (pixels, positive is down) is required");
    await showCursor(tab, { action: "scroll", ref: p.ref, dy: p.dy });
    await content(tab, "scroll", { ref: p.ref, dy: p.dy });
    return { tab };
  },

  "page.wait": async (p: Params, c) => {
    const tab = await useTab(p, c);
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
      await checkpoint(tab, c); // the user may have pressed Stop while we waited
      const present = text ? await content<boolean>(tab, "hasText", { text }) : true;
      const absent = gone ? !(await content<boolean>(tab, "hasText", { text: gone })) : true;
      if (present && absent) return { tab, matched: true };
      await sleep(250);
    } while (Date.now() < deadline);
    return { tab, matched: false };
  },

  // Captures the tab's own page, so it works on a background tab and never
  // shows the user a different tab.
  "page.screenshot": async (p, c) => {
    const tab = await useTab(p, c);
    const format = p.format === "png" ? "png" : "jpeg";
    let data = await trustedScreenshot(tab, format);
    if (data === null) {
      const capture = (ext.tabs as unknown as { captureTab?: CaptureTab }).captureTab;
      if (!capture) throw new ProtoError("unsupported", "this browser cannot screenshot a tab that is not in front");
      try {
        const url = await capture.call(ext.tabs, tab, { format });
        data = url.slice(url.indexOf(",") + 1);
      } catch (e) {
        throw new ProtoError("denied", `cannot capture this page: ${e instanceof Error ? e.message : String(e)}`);
      }
    }
    return { tab, mime: `image/${format}`, data };
  },
};
