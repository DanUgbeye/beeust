// Run operations of the content script (content.ts) in a tab's top frame.

import { ext, ProtoError } from "./ext.js";

async function hasSiteAccess(): Promise<boolean> {
  return ext.permissions.contains({ origins: ["<all_urls>"] });
}

type Envelope<T> = { ok: true; value: T } | { ok: false; code: string; message: string };

export async function content<T = unknown>(tabId: number, op: string, args: object = {}): Promise<T> {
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
    // Browsers word this differently (Firefox: "Missing host permission", Chromium:
    // "Cannot access contents of url … must request permission"), so ask the
    // browser whether site access is missing rather than matching its text.
    if (/Missing host permission|must request permission/i.test(msg) || !(await hasSiteAccess())) {
      throw new ProtoError(
        "denied",
        "the browser extension has no access to websites yet; ask the user to open the Beeust toolbar popup and press Allow access",
      );
    }
    // Browser pages, the web store and similar places never allow scripts.
    throw new ProtoError("denied", `cannot use this page: ${msg}`);
  }
}
