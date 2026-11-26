// Tab management. Agents never switch the user's tabs or windows: new tabs
// open in the background, and nothing here raises a tab. The extension only
// closes tabs it opened itself, because closing a tab the user opened can lose
// their unsaved work.

import { BLOCKED_MESSAGE, claimTab, currentClaims, dropTab, releaseTab, siteBlocked } from "./claims.js";
import { ext, type Handler, ProtoError, sleep, strParam, tabParam } from "./ext.js";

const OWNED = "ownedTabs";

// Kept in storage because the background context can be unloaded or the
// extension reloaded while a tab it opened is still there. Tab ids are not
// reused within a browser run, and ids of tabs that have gone are pruned.
async function owned(): Promise<number[]> {
  const r = await ext.storage.local.get(OWNED);
  const ids = (r[OWNED] as number[] | undefined) ?? [];
  const open = new Set((await ext.tabs.query({})).map((t) => t.id));
  return ids.filter((id) => open.has(id));
}

async function setOwned(ids: number[]): Promise<void> {
  await ext.storage.local.set({ [OWNED]: ids });
}

/** Only web pages can be opened: no javascript:, data:, file: or browser-internal URLs. */
export function checkUrl(url: string): string {
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    throw new ProtoError("invalid_params", `not a valid URL: ${url}`);
  }
  if (u.protocol !== "http:" && u.protocol !== "https:" && url !== "about:blank") {
    throw new ProtoError("denied", `only http(s) pages can be opened, not ${u.protocol}`);
  }
  return u.href === url || url === "about:blank" ? url : u.href;
}

/**
 * Wait until a navigation that has started finishes loading. A slow page is
 * not an error: the tab exists and may well be usable, so the caller gets the
 * tab back with `loading: true`.
 */
export async function waitForLoad(
  tabId: number,
  timeoutMs = 20_000,
): Promise<{ tab: chrome.tabs.Tab; loading: boolean }> {
  const started = Date.now();
  let sawLoading = false;
  for (;;) {
    const tab = await ext.tabs.get(tabId);
    if (tab.status === "loading") sawLoading = true;
    // A navigation can finish before the first poll, so stop expecting a
    // "loading" state after a moment.
    if (tab.status === "complete" && (sawLoading || Date.now() - started > 1_500)) return { tab, loading: false };
    if (Date.now() - started > timeoutMs) return { tab, loading: true };
    await sleep(150);
  }
}

/** Whether the extension may touch websites (Firefox leaves this to the user). */
export async function hasSiteAccess(): Promise<boolean> {
  return ext.permissions.contains({ origins: ["<all_urls>"] });
}

/** Put back the tab that was in front in each window if the new tab took its place. */
async function restoreFront(before: chrome.tabs.Tab[], newTab: number): Promise<void> {
  for (let i = 0; i < 6; i++) {
    const now = await ext.tabs.get(newTab);
    if (!now.active) {
      if (i > 0) return;
    } else {
      const prev = before.find((t) => t.windowId === now.windowId);
      if (prev?.id !== undefined) await ext.tabs.update(prev.id, { active: true }).catch(() => undefined);
    }
    await sleep(80);
  }
}

export const tabsMethods: Record<string, Handler> = {
  "tabs.list": async (_p, c) => {
    const claims = await currentClaims();
    const tabs = await ext.tabs.query({});
    return {
      tabs: tabs.map((t) => {
        const claim = claims[String(t.id)];
        const blocked = siteBlocked(t.url ?? "", c.policy);
        return {
          id: t.id,
          window: t.windowId,
          active: t.active,
          status: t.status ?? "",
          title: blocked ? "[blocked]" : (t.title ?? ""),
          url: blocked ? "[blocked site]" : (t.url ?? ""),
          // Only a fixed word, never the page-controlled URL.
          icon: (t.favIconUrl ?? "").startsWith("data:image/svg+xml") ? "beeust" : "page",
          claimed_by: claim?.name ?? null,
          yours: claim !== undefined && claim.agent === c.agent?.id,
        };
      }),
    };
  },

  "tabs.open": async (p, c) => {
    const url = checkUrl(strParam(p, "url"));
    if (siteBlocked(url, c.policy)) throw new ProtoError("denied", BLOCKED_MESSAGE);
    if (!c.agent) throw new ProtoError("invalid_params", "this request must say which agent is making it");
    // Remember what the user is looking at: some browsers ignore active:false
    // (an extension or setting can switch to new tabs), and an agent must
    // never change the user's view.
    const frontBefore = await ext.tabs.query({ active: true });
    const tab = await ext.tabs.create({ url, active: false });
    const id = tab.id as number;
    await restoreFront(frontBefore, id);
    await setOwned([...(await owned()), id]);
    await claimTab(id, c);
    const { loading } = await waitForLoad(id);
    return { tab: id, loading };
  },

  "tabs.close": async (p, c) => {
    const id = tabParam(p);
    if (!(await owned()).includes(id)) {
      throw new ProtoError("denied", "that tab was not opened by Beeust; ask the user to close it");
    }
    await claimTab(id, c);
    await ext.tabs.remove(id);
    await dropTab(id);
    await setOwned((await owned()).filter((t) => t !== id));
    return {};
  },

  "tabs.release": async (p, c) => {
    await releaseTab(tabParam(p), c);
    return {};
  },
};
