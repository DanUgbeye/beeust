// Injected into a page on demand (see page.ts). A classic script with no
// imports, so it can be loaded with scripting.executeScript({ files }).
//
// Exposes globalThis.__beeust with operations that all return an envelope:
//   { ok: true, value } | { ok: false, code, message }
// Everything here reads or acts on the page as a user could; nothing is sent
// anywhere. The text it returns comes from the website and is untrusted.

(() => {
  const VERSION = 1;
  const g = globalThis as unknown as { __beeust?: { version: number } };
  if (g.__beeust?.version === VERSION) return;

  type Fail = { ok: false; code: string; message: string };
  type Ok<T = unknown> = { ok: true; value: T };
  const fail = (code: string, message: string): Fail => ({ ok: false, code, message });
  const done = <T>(value: T): Ok<T> => ({ ok: true, value });

  const q = (s: string) => JSON.stringify(s);
  const clean = (s: string) => s.replace(/\s+/g, " ").trim();
  const clip = (s: string, n: number) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);

  // ---- element references -------------------------------------------------
  // A ref names the same element for as long as it lives in the page.
  const refOf = new WeakMap<Element, string>();
  const elOf = new Map<string, WeakRef<Element>>();
  let nextRef = 1;

  function refFor(el: Element): string {
    let r = refOf.get(el);
    if (!r) {
      r = `e${nextRef++}`;
      refOf.set(el, r);
      elOf.set(r, new WeakRef(el));
    }
    return r;
  }

  function resolve(ref: unknown): Element | Fail {
    const el = typeof ref === "string" ? elOf.get(ref)?.deref() : undefined;
    if (!el || !el.isConnected) {
      return fail("not_found", `ref ${String(ref)} no longer exists on the page; take a new snapshot`);
    }
    return el;
  }

  // ---- roles and names ----------------------------------------------------
  const SKIP = new Set(["script", "style", "noscript", "template", "head", "meta", "link", "title", "svg"]);
  const TAG_ROLE: Record<string, string> = {
    button: "button", select: "combobox", textarea: "textbox", summary: "button", img: "img",
    h1: "heading", h2: "heading", h3: "heading", h4: "heading", h5: "heading", h6: "heading",
    nav: "navigation", main: "main", header: "banner", footer: "contentinfo", aside: "complementary",
    form: "form", ul: "list", ol: "list", table: "table", dialog: "dialog",
  };
  const INPUT_ROLE: Record<string, string> = {
    checkbox: "checkbox", radio: "radio", button: "button", submit: "button", reset: "button",
    image: "button", range: "slider", search: "searchbox", number: "spinbutton", file: "button",
  };
  const INTERACTIVE = new Set([
    "link", "button", "textbox", "searchbox", "combobox", "checkbox", "radio", "switch", "slider",
    "spinbutton", "menuitem", "menuitemcheckbox", "menuitemradio", "tab", "option", "treeitem", "clickable",
  ]);
  const CONTAINERS = new Set([
    "main", "navigation", "banner", "contentinfo", "complementary", "form", "list", "table", "dialog",
    "alertdialog", "menu", "menubar", "tablist", "toolbar", "listbox", "tree", "region",
  ]);
  const CLICKABLE_TAGS = new Set(["div", "span", "li", "td", "img", "label", "p"]);
  const INTERACTIVE_SELECTOR =
    "a[href],button,input:not([type=hidden]),select,textarea,[role=button],[role=link],[role=checkbox],[role=tab]";

  function roleOf(el: Element, style: CSSStyleDeclaration): string | null {
    const explicit = el.getAttribute("role")?.trim().split(/\s+/)[0];
    if (explicit && explicit !== "presentation" && explicit !== "none") return explicit;
    const tag = el.tagName.toLowerCase();
    if (tag === "a") return el.hasAttribute("href") ? "link" : null;
    if (tag === "input") {
      const t = (el as HTMLInputElement).type;
      return t === "hidden" ? null : (INPUT_ROLE[t] ?? "textbox");
    }
    const ce = el.getAttribute("contenteditable");
    if (ce !== null && ce !== "false") return "textbox";
    const byTag = TAG_ROLE[tag];
    if (byTag) return byTag;
    if (CLICKABLE_TAGS.has(tag)) {
      const parentPointer = el.parentElement ? getComputedStyle(el.parentElement).cursor === "pointer" : false;
      if (el.hasAttribute("onclick") || (style.cursor === "pointer" && !parentPointer)) return "clickable";
    }
    return null;
  }

  function nameOf(el: Element): string {
    const aria = el.getAttribute("aria-label");
    if (aria?.trim()) return clip(clean(aria), 80);
    const by = el.getAttribute("aria-labelledby");
    if (by) {
      const t = by
        .split(/\s+/)
        .map((id) => document.getElementById(id)?.textContent ?? "")
        .join(" ");
      if (clean(t)) return clip(clean(t), 80);
    }
    if (el instanceof HTMLInputElement || el instanceof HTMLSelectElement || el instanceof HTMLTextAreaElement) {
      const labels = Array.from(el.labels ?? [])
        .map((l) => l.textContent ?? "")
        .join(" ");
      if (clean(labels)) return clip(clean(labels), 80);
      if (el instanceof HTMLInputElement && ["button", "submit", "reset"].includes(el.type) && el.value) {
        return clip(clean(el.value), 80);
      }
      const ph = el.getAttribute("placeholder");
      if (ph?.trim()) return clip(clean(ph), 80);
    }
    if (el instanceof HTMLImageElement && el.alt.trim()) return clip(clean(el.alt), 80);
    const text = clean((el as HTMLElement).innerText ?? el.textContent ?? "");
    if (text) return clip(text, 80);
    const alt = el.querySelector("img[alt]")?.getAttribute("alt");
    if (alt?.trim()) return clip(clean(alt), 80);
    const title = el.getAttribute("title");
    return title?.trim() ? clip(clean(title), 80) : "";
  }

  function sensitive(el: Element): boolean {
    if (!(el instanceof HTMLInputElement)) return false;
    return el.type === "password" || (el.autocomplete ?? "").startsWith("cc-");
  }

  function describe(el: Element, role: string): string {
    let s = `${role} ${q(nameOf(el))} [ref=${refFor(el)}]`;
    if ((el as HTMLButtonElement).disabled || el.getAttribute("aria-disabled") === "true") s += " [disabled]";
    if (el instanceof HTMLInputElement && (el.type === "checkbox" || el.type === "radio")) {
      s += el.checked ? " [checked]" : " [unchecked]";
    } else if (el.getAttribute("aria-checked")) {
      s += ` [checked=${el.getAttribute("aria-checked")}]`;
    }
    if (el.getAttribute("aria-expanded")) s += ` [expanded=${el.getAttribute("aria-expanded")}]`;
    if (el.getAttribute("aria-selected") === "true") s += " [selected]";
    if (["textbox", "searchbox", "combobox", "slider", "spinbutton"].includes(role)) {
      let value = "";
      if (el instanceof HTMLSelectElement) value = el.selectedOptions[0]?.textContent ?? "";
      else if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) value = el.value;
      else value = (el as HTMLElement).innerText ?? "";
      if (value) s += sensitive(el) ? " value=[hidden]" : ` value=${q(clip(clean(value), 100))}`;
    }
    if (role === "link") {
      const href = el.getAttribute("href");
      if (href) s += ` href=${q(clip(href, 120))}`;
    }
    return s;
  }

  // ---- snapshot -----------------------------------------------------------
  const MAX_NODES = 2000;
  const MAX_CHARS = 100_000;

  function snapshot() {
    const lines: string[] = [];
    let nodes = 0;
    let chars = 0;
    let truncated = false;
    const emit = (depth: number, line: string) => {
      if (truncated) return;
      if (nodes >= MAX_NODES || chars + line.length > MAX_CHARS) {
        truncated = true;
        return;
      }
      nodes++;
      chars += line.length + 1;
      lines.push(`${"  ".repeat(depth)}- ${line}`);
    };

    const walk = (el: Element, depth: number): void => {
      if (truncated) return;
      const tag = el.tagName.toLowerCase();
      if (SKIP.has(tag)) return;
      const style = getComputedStyle(el);
      if (style.display === "none" || el.getAttribute("aria-hidden") === "true") return;
      const shown = style.visibility !== "hidden" && (style.display === "contents" || el.getClientRects().length > 0);
      const role = roleOf(el, style);
      let childDepth = depth;

      if (role && shown) {
        if (INTERACTIVE.has(role)) {
          emit(depth, describe(el, role));
          return;
        }
        if (role === "img") {
          const alt = nameOf(el);
          if (alt) emit(depth, `img ${q(alt)}`);
          return;
        }
        if (role === "heading") {
          const level = tag.length === 2 && tag[0] === "h" ? tag[1] : (el.getAttribute("aria-level") ?? "2");
          if (el.querySelector(INTERACTIVE_SELECTOR)) {
            emit(depth, `heading [level=${level}]`);
            childDepth = depth + 1;
          } else {
            emit(depth, `heading ${q(nameOf(el))} [level=${level}]`);
            return;
          }
        } else if (CONTAINERS.has(role)) {
          const name = el.getAttribute("aria-label");
          emit(depth, name ? `${role} ${q(clip(clean(name), 80))}` : role);
          childDepth = depth + 1;
        }
      }

      const kids: Node[] = [...(el.shadowRoot?.childNodes ?? []), ...el.childNodes];
      for (const child of kids) {
        if (child.nodeType === Node.TEXT_NODE) {
          if (!shown) continue;
          const t = clean(child.textContent ?? "");
          if (t) emit(childDepth, `text ${q(clip(t, 200))}`);
        } else if (child instanceof Element) {
          walk(child, childDepth);
        }
      }
    };

    walk(document.body ?? document.documentElement, 0);
    return done({ url: location.href, title: document.title, text: lines.join("\n"), truncated });
  }

  // ---- locating and acting ------------------------------------------------
  function topElementAt(x: number, y: number): Element | null {
    let el = document.elementFromPoint(x, y);
    while (el?.shadowRoot) {
      const inner = el.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === el) break;
      el = inner;
    }
    return el;
  }

  /** Scroll an element into view and report where to click it. */
  function locate(a: { ref: string }) {
    const el = resolve(a.ref);
    if ("ok" in el) return el;
    (el as HTMLElement).scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
    const r = el.getBoundingClientRect();
    const left = Math.max(r.left, 0);
    const top = Math.max(r.top, 0);
    const right = Math.min(r.right, window.innerWidth);
    const bottom = Math.min(r.bottom, window.innerHeight);
    if (right - left < 1 || bottom - top < 1) return fail("not_clickable", "the element is not visible on screen");
    const x = Math.round((left + right) / 2);
    const y = Math.round((top + bottom) / 2);
    const hit = topElementAt(x, y);
    let covered: string | undefined;
    if (hit && hit !== el && !el.contains(hit) && !hit.contains(el)) {
      const role = roleOf(hit, getComputedStyle(hit)) ?? hit.tagName.toLowerCase();
      covered = `${role} ${q(nameOf(hit))}`;
    }
    return done({
      x, y, covered, dpr: window.devicePixelRatio,
      rect: { x: left, y: top, w: right - left, h: bottom - top },
    });
  }

  function focus(a: { ref: string }) {
    const el = resolve(a.ref);
    if ("ok" in el) return el;
    (el as HTMLElement).focus();
    if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
      try {
        el.setSelectionRange(el.value.length, el.value.length);
      } catch {
        // input types such as email do not support selection
      }
    }
    return done(null);
  }

  const mouse = (el: Element, type: string, detail = 1) => {
    const r = el.getBoundingClientRect();
    el.dispatchEvent(
      new MouseEvent(type, {
        bubbles: true, cancelable: true, composed: true, view: window, detail,
        clientX: r.left + r.width / 2, clientY: r.top + r.height / 2, button: 0,
      }),
    );
  };

  /** Fallback when trusted input is unavailable: synthetic events. */
  function synthClick(a: { ref: string; double?: boolean }) {
    const el = resolve(a.ref);
    if ("ok" in el) return el;
    for (const type of ["pointerdown", "mousedown", "pointerup", "mouseup"]) mouse(el, type);
    (el as HTMLElement).click();
    if (a.double) {
      (el as HTMLElement).click();
      mouse(el, "dblclick", 2);
    }
    return done(null);
  }

  function setValue(el: HTMLInputElement | HTMLTextAreaElement, value: string) {
    const proto = el instanceof HTMLInputElement ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
    // The native setter bypasses frameworks that wrap `value`, so React-style inputs notice the change.
    Object.getOwnPropertyDescriptor(proto, "value")?.set?.call(el, value);
    el.dispatchEvent(new InputEvent("input", { bubbles: true, composed: true, data: value, inputType: "insertText" }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
  }

  function synthType(a: { ref: string; text: string; clear?: boolean; submit?: boolean }) {
    const el = resolve(a.ref);
    if ("ok" in el) return el;
    (el as HTMLElement).focus();
    if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) {
      setValue(el, (a.clear ? "" : el.value) + a.text);
    } else if ((el as HTMLElement).isContentEditable) {
      if (a.clear) document.execCommand("selectAll");
      document.execCommand("insertText", false, a.text);
    } else {
      return fail("not_editable", "that element does not accept text");
    }
    if (a.submit) synthKey({ key: "Enter" });
    return done(null);
  }

  const KEY_ALIAS: Record<string, string> = {
    return: "Enter", esc: "Escape", del: "Delete", up: "ArrowUp", down: "ArrowDown", left: "ArrowLeft",
    right: "ArrowRight", space: " ", pageup: "PageUp", pagedown: "PageDown",
  };

  function synthKey(a: { key: string }) {
    const parts = a.key.split("+");
    const raw = parts.pop() ?? "";
    const key = KEY_ALIAS[raw.toLowerCase()] ?? raw;
    const mods = parts.map((m) => m.toLowerCase());
    const init: KeyboardEventInit = {
      key, bubbles: true, cancelable: true, composed: true,
      ctrlKey: mods.includes("ctrl") || mods.includes("control"),
      altKey: mods.includes("alt"), shiftKey: mods.includes("shift"),
      metaKey: mods.includes("meta") || mods.includes("cmd"),
    };
    const target = document.activeElement ?? document.body;
    target.dispatchEvent(new KeyboardEvent("keydown", init));
    if (key === "Enter") {
      target.dispatchEvent(new KeyboardEvent("keypress", init));
      const form = (target as HTMLInputElement).form;
      if (form && target instanceof HTMLInputElement) form.requestSubmit();
    }
    target.dispatchEvent(new KeyboardEvent("keyup", init));
    return done(null);
  }

  function scroll(a: { ref?: string; dy: number }) {
    if (a.ref) {
      const el = resolve(a.ref);
      if ("ok" in el) return el;
      el.scrollBy({ top: a.dy, behavior: "instant" });
    } else {
      window.scrollBy({ top: a.dy, behavior: "instant" });
    }
    return done(null);
  }

  function hasText(a: { text: string }) {
    return done((document.body?.innerText ?? "").includes(a.text));
  }

  g.__beeust = { version: VERSION, snapshot, locate, focus, synthClick, synthType, synthKey, scroll, hasText } as never;
})();
