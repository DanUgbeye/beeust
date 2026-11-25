// Tab management. The extension only closes tabs it opened itself: closing a
// tab the user opened can lose their unsaved work.

import { ext, ProtoError, type Params, sleep, strParam, tabParam } from "./ext.js";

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
 * tab back with `loading: true` (and, for tabs.open, still learns its id).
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

export const tabsMethods = {
  "tabs.list": async () => {
    const tabs = await ext.tabs.query({});
    return {
      tabs: tabs.map((t) => ({
        id: t.id, window: t.windowId, active: t.active, status: t.status ?? "", title: t.title ?? "", url: t.url ?? "",
      })),
    };
  },

  "tabs.open": async (p: Params) => {
    const url = checkUrl(strParam(p, "url"));
    const tab = await ext.tabs.create({ url, active: p.active !== false });
    const id = tab.id as number;
    await setOwned([...(await owned()), id]);
    const { loading } = await waitForLoad(id);
    return { tab: id, loading };
  },

  "tabs.close": async (p: Params) => {
    const id = tabParam(p);
    const mine = await owned();
    if (!mine.includes(id)) {
      throw new ProtoError("denied", "that tab was not opened by Beeust; ask the user to close it");
    }
    await ext.tabs.remove(id);
    await setOwned(mine.filter((t) => t !== id));
    return {};
  },

  "tabs.activate": async (p: Params) => {
    const id = tabParam(p);
    const tab = await ext.tabs.update(id, { active: true });
    if (tab?.windowId !== undefined) await ext.windows.update(tab.windowId, { focused: true });
    return {};
  },
};
