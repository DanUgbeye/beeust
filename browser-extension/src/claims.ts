// Who is using which tab.
//
// Many agents share one browser, so a tab is claimed by the first agent that
// acts on it and stays that agent's until it has been idle for TTL_MS, the
// agent releases it, the tab closes, or the user presses Stop in the tab.
// Another agent asking for a claimed tab gets `in_use`; nothing ever blocks
// on anything else, so agents working on different tabs never wait for each
// other. The table lives in session storage so it survives the background
// context being stopped and restarted.
//
// A claimed tab shows a glow and a label in the page itself (content.ts).

import { ext, ProtoError, type Caller, type Params, type Policy, tabParam } from "./ext.js";
import { content } from "./inject.js";

interface Claim {
  agent: string;
  name: string;
  expires: number;
}

interface Table {
  claims: Record<string, Claim>;
  /**
   * Tabs where the user pressed Stop. The agent that was using the tab is told
   * once, on its next call there; after that it may take the tab again.
   */
  stopped: Record<string, { agent: string; until: number }>;
}

/** How long an idle claim lasts. */
export const TTL_MS = 120_000;
/** How long a Stop notice waits for its agent to come back. */
const NOTICE_MS = 3_600_000;
const KEY = "beeustClaims";
/** Do not redraw a tab's glow more often than this unless the page changed. */
const GLOW_REFRESH_MS = 10_000;

let table: Table | undefined;
let chain: Promise<unknown> = Promise.resolve();
const glowAt = new Map<number, number>();

/** Run `fn` after every earlier call: the table is read and written without interleaving. */
function locked<T>(fn: () => Promise<T>): Promise<T> {
  const run = chain.then(fn, fn);
  chain = run.catch(() => undefined);
  return run;
}

async function load(): Promise<Table> {
  if (!table) {
    const r = await ext.storage.session.get(KEY);
    table = (r[KEY] as Table | undefined) ?? { claims: {}, stopped: {} };
  }
  return table;
}

async function save(): Promise<void> {
  await ext.storage.session.set({ [KEY]: table });
}

/** Drop what has expired; returns the tabs whose claim ended. */
function prune(t: Table, now: number): number[] {
  const ended: number[] = [];
  for (const [id, c] of Object.entries(t.claims)) {
    if (c.expires <= now) {
      delete t.claims[id];
      ended.push(Number(id));
    }
  }
  for (const [id, r] of Object.entries(t.stopped)) if (r.until <= now) delete t.stopped[id];
  return ended;
}

/** Whether a user-blocked site matches this URL (a host and everything under it). */
export function siteBlocked(url: string, policy: Policy): boolean {
  let host: string;
  try {
    const u = new URL(url);
    if (u.protocol !== "http:" && u.protocol !== "https:") return false;
    host = u.hostname.toLowerCase();
  } catch {
    return false;
  }
  return (policy.blocked_sites ?? []).some((raw) => {
    const p = raw.trim().toLowerCase().replace(/^\*?\./, "");
    return p !== "" && (host === p || host.endsWith(`.${p}`));
  });
}

export const BLOCKED_MESSAGE = "the user has blocked agents from this site in Beeust Settings";

async function showGlow(tabId: number, label: string, force = false): Promise<void> {
  const now = Date.now();
  if (!force && now - (glowAt.get(tabId) ?? 0) < GLOW_REFRESH_MS) return;
  glowAt.set(tabId, now);
  try {
    await content(tabId, "glow", { label });
  } catch {
    // a page that cannot be scripted has nothing to light
  }
}

async function hideGlow(tabId: number): Promise<void> {
  glowAt.delete(tabId);
  try {
    await content(tabId, "unglow");
  } catch {
    // the tab may be gone
  }
}

/**
 * If the user pressed Stop on this tab while this agent was using it, tell the
 * agent now, once. It then decides: tell the user it was stopped, or take the
 * tab again by calling a browser tool on it.
 */
function notifyIfStopped(t: Table, tabId: number, agentId: string): void {
  const s = t.stopped[tabId];
  if (s && s.agent === agentId) {
    delete t.stopped[tabId];
    void save();
    throw new ProtoError(
      "stopped_by_user",
      `the user pressed Stop on tab ${tabId}, interrupting what you were doing. Do not carry on as if nothing ` +
        "happened: either tell the user you were stopped, or, if continuing still makes sense, call a browser " +
        "tool on the tab again to take it back (it will work this time).",
    );
  }
}

/**
 * Called between the steps of a long operation: ends it if the user pressed
 * Stop, so Stop interrupts the work and does not just wait for it to finish.
 */
export async function checkpoint(tabId: number, c: Caller): Promise<void> {
  const agent = c.agent;
  if (!agent) return;
  await locked(async () => notifyIfStopped(await load(), tabId, agent.id));
}

/** Claim a tab for the caller (or renew its claim), or explain who has it. */
export async function claimTab(tabId: number, c: Caller): Promise<void> {
  const agent = c.agent;
  if (!agent) throw new ProtoError("invalid_params", "this request must say which agent is making it");
  let url: string | undefined;
  try {
    url = (await ext.tabs.get(tabId)).url;
  } catch {
    throw new ProtoError("not_found", `no tab ${tabId}`);
  }
  if (url && siteBlocked(url, c.policy)) throw new ProtoError("denied", BLOCKED_MESSAGE);

  const ended = await locked(async () => {
    const t = await load();
    const now = Date.now();
    const ended = prune(t, now);
    notifyIfStopped(t, tabId, agent.id);
    const cur = t.claims[tabId];
    if (cur && cur.agent !== agent.id) {
      const idle = Math.round((TTL_MS - (cur.expires - now)) / 1000);
      throw new ProtoError(
        "in_use",
        `tab ${tabId} is being used by ${cur.name} (idle ${idle}s); use another tab or open a new one`,
      );
    }
    t.claims[tabId] = { agent: agent.id, name: agent.name, expires: now + TTL_MS };
    await save();
    return ended;
  });
  for (const id of ended) void hideGlow(id);
  void showGlow(tabId, agent.name);
  setTimeout(() => void sweep(), TTL_MS + 500);
}

/** `tab` from the params, claimed for the caller. */
export async function useTab(p: Params, c: Caller): Promise<number> {
  const tab = tabParam(p);
  await claimTab(tab, c);
  return tab;
}

export async function releaseTab(tabId: number, c: Caller): Promise<void> {
  const agent = c.agent;
  if (!agent) throw new ProtoError("invalid_params", "this request must say which agent is making it");
  await locked(async () => {
    const t = await load();
    const cur = t.claims[tabId];
    if (!cur) return;
    if (cur.agent !== agent.id) throw new ProtoError("in_use", `tab ${tabId} is being used by ${cur.name}, not you`);
    delete t.claims[tabId];
    await save();
  });
  await hideGlow(tabId);
}

/** The tab closed: its claim is moot. */
export async function dropTab(tabId: number): Promise<void> {
  glowAt.delete(tabId);
  await locked(async () => {
    const t = await load();
    if (t.claims[tabId] || t.stopped[tabId]) {
      delete t.claims[tabId];
      delete t.stopped[tabId];
      await save();
    }
  });
}

/** The user pressed Stop in the tab: take it back from whoever has it. */
export async function stopByUser(tabId: number): Promise<void> {
  await locked(async () => {
    const t = await load();
    const cur = t.claims[tabId];
    if (cur) t.stopped[tabId] = { agent: cur.agent, until: Date.now() + NOTICE_MS };
    delete t.claims[tabId];
    await save();
  });
  await hideGlow(tabId);
}

/** Current claims, for listing tabs. */
export async function currentClaims(): Promise<Record<string, Claim>> {
  const ended = await locked(async () => {
    const t = await load();
    const ended = prune(t, Date.now());
    if (ended.length) await save();
    return ended;
  });
  for (const id of ended) void hideGlow(id);
  return { ...(await load()).claims };
}

/** End expired claims and put out their glow. */
export async function sweep(): Promise<void> {
  await currentClaims();
}

/** A page finished loading: put the glow back if the tab is still claimed. */
export async function refreshGlow(tabId: number): Promise<void> {
  const claim = (await currentClaims())[tabId];
  glowAt.delete(tabId);
  if (claim) await showGlow(tabId, claim.name, true);
}
