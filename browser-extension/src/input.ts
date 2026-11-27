// Trusted input (isTrusted: true) through the Chromium debugger API. Firefox
// has no equivalent, so every function here reports `false` when it cannot
// help and the caller falls back to synthetic events in the content script.
//
// Attaching the debugger makes the browser show a "debugging this browser"
// bar, so a tab is detached again a few seconds after its last use.

import { ext, ProtoError } from "./ext.js";

const IDLE_DETACH_MS = 10_000;

/**
 * Whether trusted input is available right now. In release builds the debugger
 * permission is optional and only exists after the user grants it, so this is
 * checked at the moment of use rather than once at load.
 */
export function trustedSupported(): boolean {
  return typeof ext.debugger?.attach === "function";
}

const attached = new Map<number, ReturnType<typeof setTimeout>>();

async function detach(tabId: number): Promise<void> {
  const t = attached.get(tabId);
  if (t !== undefined) clearTimeout(t);
  attached.delete(tabId);
  try {
    await ext.debugger.detach({ tabId });
  } catch {
    // already detached
  }
}

let watching = false;

/** Forget a tab when its debugger session ends for any reason (registered once the API exists). */
function watchDetach(): void {
  if (watching || !trustedSupported()) return;
  watching = true;
  ext.debugger.onDetach.addListener((source) => {
    if (source.tabId !== undefined) attached.delete(source.tabId);
  });
}

async function ensureAttached(tabId: number): Promise<boolean> {
  if (!trustedSupported()) return false;
  watchDetach();
  const existing = attached.get(tabId);
  if (existing !== undefined) clearTimeout(existing);
  else {
    try {
      await ext.debugger.attach({ tabId }, "1.3");
      // Make a background tab behave as if it had focus, so input and
      // rendering work without ever bringing it to the front.
      await ext.debugger.sendCommand({ tabId }, "Emulation.setFocusEmulationEnabled", { enabled: true });
    } catch (e) {
      // After a background restart we may still hold our own attachment.
      if (!String(e instanceof Error ? e.message : e).includes("already attached")) return false;
    }
  }
  attached.set(tabId, setTimeout(() => void detach(tabId), IDLE_DETACH_MS));
  return true;
}

async function send(tabId: number, method: string, params: Record<string, unknown>): Promise<unknown> {
  return ext.debugger.sendCommand({ tabId }, method, params);
}

/** Capture a tab's page without showing it. `null` when the debugger is unavailable. */
export async function trustedScreenshot(tabId: number, format: "png" | "jpeg"): Promise<string | null> {
  if (!(await ensureAttached(tabId))) return null;
  try {
    const r = (await send(tabId, "Page.captureScreenshot", { format, quality: 80, fromSurface: true })) as {
      data?: string;
    };
    return r.data ?? null;
  } catch {
    await detach(tabId);
    return null;
  }
}

/** Run trusted input, returning whether it was sent. */
async function trusted(tabId: number, run: () => Promise<unknown>): Promise<boolean> {
  if (!(await ensureAttached(tabId))) return false;
  try {
    await run();
    return true;
  } catch {
    await detach(tabId);
    return false;
  }
}

export function trustedClick(tabId: number, x: number, y: number, count: 1 | 2): Promise<boolean> {
  return trusted(tabId, async () => {
    const base = { x, y, button: "left", modifiers: 0 };
    await send(tabId, "Input.dispatchMouseEvent", { ...base, type: "mouseMoved" });
    for (let i = 1; i <= count; i++) {
      await send(tabId, "Input.dispatchMouseEvent", { ...base, type: "mousePressed", clickCount: i });
      await send(tabId, "Input.dispatchMouseEvent", { ...base, type: "mouseReleased", clickCount: i });
    }
  });
}

export function trustedInsertText(tabId: number, text: string): Promise<boolean> {
  return trusted(tabId, () => send(tabId, "Input.insertText", { text }));
}

// ---- keys -------------------------------------------------------------------

interface KeyDef {
  key: string;
  code: string;
  vk: number;
  text?: string;
}

const NAMED: Record<string, KeyDef> = {
  enter: { key: "Enter", code: "Enter", vk: 13, text: "\r" },
  return: { key: "Enter", code: "Enter", vk: 13, text: "\r" },
  tab: { key: "Tab", code: "Tab", vk: 9 },
  escape: { key: "Escape", code: "Escape", vk: 27 },
  esc: { key: "Escape", code: "Escape", vk: 27 },
  backspace: { key: "Backspace", code: "Backspace", vk: 8 },
  delete: { key: "Delete", code: "Delete", vk: 46 },
  del: { key: "Delete", code: "Delete", vk: 46 },
  space: { key: " ", code: "Space", vk: 32, text: " " },
  arrowup: { key: "ArrowUp", code: "ArrowUp", vk: 38 },
  up: { key: "ArrowUp", code: "ArrowUp", vk: 38 },
  arrowdown: { key: "ArrowDown", code: "ArrowDown", vk: 40 },
  down: { key: "ArrowDown", code: "ArrowDown", vk: 40 },
  arrowleft: { key: "ArrowLeft", code: "ArrowLeft", vk: 37 },
  left: { key: "ArrowLeft", code: "ArrowLeft", vk: 37 },
  arrowright: { key: "ArrowRight", code: "ArrowRight", vk: 39 },
  right: { key: "ArrowRight", code: "ArrowRight", vk: 39 },
  home: { key: "Home", code: "Home", vk: 36 },
  end: { key: "End", code: "End", vk: 35 },
  pageup: { key: "PageUp", code: "PageUp", vk: 33 },
  pagedown: { key: "PageDown", code: "PageDown", vk: 34 },
};

// Editing shortcuts only act through the debugger when named as commands.
const COMMANDS: Record<string, string> = {
  "ctrl+a": "selectAll", "ctrl+c": "copy", "ctrl+x": "cut", "ctrl+v": "paste",
  "ctrl+z": "undo", "ctrl+y": "redo", "ctrl+shift+z": "redo",
};

interface ParsedKey extends KeyDef {
  modifiers: number;
  commands: string[];
}

export function parseKey(spec: string): ParsedKey {
  const parts = spec.split("+");
  const last = parts.pop() ?? "";
  const mods = parts.map((m) => m.toLowerCase());
  let modifiers = 0;
  for (const m of mods) {
    if (m === "alt" || m === "option") modifiers |= 1;
    else if (m === "ctrl" || m === "control") modifiers |= 2;
    else if (m === "meta" || m === "cmd" || m === "super") modifiers |= 4;
    else if (m === "shift") modifiers |= 8;
    else throw new ProtoError("invalid_params", `unknown modifier '${m}' in key '${spec}'`);
  }
  let def = NAMED[last.toLowerCase()];
  if (!def) {
    if (last.length !== 1) throw new ProtoError("invalid_params", `unknown key '${last}'`);
    const shift = (modifiers & 8) !== 0;
    const ch = shift ? last.toUpperCase() : last;
    const upper = last.toUpperCase();
    const code = /[a-z]/i.test(last) ? `Key${upper}` : /[0-9]/.test(last) ? `Digit${last}` : "";
    def = { key: ch, code, vk: upper.charCodeAt(0), text: ch };
  }
  const plainText = (modifiers & (1 | 2 | 4)) === 0;
  const norm = [...mods.map((m) => (m === "control" ? "ctrl" : m)), def.key.toLowerCase()].join("+");
  const cmd = COMMANDS[norm];
  return { ...def, text: plainText ? def.text : undefined, modifiers, commands: cmd ? [cmd] : [] };
}

export function trustedKey(tabId: number, spec: string): Promise<boolean> {
  const k = parseKey(spec); // throws on a bad key even when trusted input is unavailable
  return trusted(tabId, async () => {
    const common = { modifiers: k.modifiers, key: k.key, code: k.code, windowsVirtualKeyCode: k.vk };
    await send(tabId, "Input.dispatchKeyEvent", {
      ...common,
      type: k.text ? "keyDown" : "rawKeyDown",
      text: k.text,
      commands: k.commands,
    });
    await send(tabId, "Input.dispatchKeyEvent", { ...common, type: "keyUp" });
  });
}
