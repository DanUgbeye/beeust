// Injected into a page on demand (see page.ts). A classic script with no
// imports, so it can be loaded with scripting.executeScript({ files }).
//
// Exposes globalThis.__beeust with operations that all return an envelope:
//   { ok: true, value } | { ok: false, code, message }
// Everything here reads or acts on the page as a user could; nothing is sent
// anywhere. The text it returns comes from the website and is untrusted.

(() => {
  const VERSION = 2;
  const g = globalThis as unknown as { __beeust?: { version: number } };
  if (g.__beeust?.version === VERSION) return;

  type Fail = { ok: false; code: string; message: string };
  type Ok<T = unknown> = { ok: true; value: T };
  const fail = (code: string, message: string): Fail => ({ ok: false, code, message });
  const done = <T>(value: T): Ok<T> => ({ ok: true, value });

  const q = (s: string) => JSON.stringify(s);
  const clean = (s: string) => s.replace(/\s+/g, " ").trim();
  const clip = (s: string, n: number) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);

  let glowHost: HTMLElement | undefined;
  let glowTimer: ReturnType<typeof setTimeout> | undefined;
  // The tab's own favicon links, set aside while Beeust's icon is shown.
  let savedIcons: Element[] | undefined;
  let ourIcon: HTMLLinkElement | undefined;
  let iconWatch: MutationObserver | undefined;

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
    if (hit && hit === glowHost) {
      covered = "the Beeust agent label";
    } else if (hit && hit !== el && !el.contains(hit) && !hit.contains(el)) {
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

  // ---- in-tab indicator -----------------------------------------------------
  // A glow around the page and a label while an agent holds this tab. It
  // lives in a shadow root so the page cannot style it, ignores the mouse
  // except for its Stop button, and is left out of snapshots (it is not in
  // <body>). It removes itself if the agent goes quiet.
  const GLOW_MS = 125_000;

  // Beeust's hexagon-and-pointer mark, so a controlled tab is easy to spot in the tab strip.
  const ICON_SVG =
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" ' +
    'x1="10.74" y1="15.52" x2="5.26" y2="0.48"><stop offset="0" stop-color="#a78bfa"/><stop offset="1" stop-color="#7c3aed"/></linearGradient></defs>' +
    '<path fill="url(#g)" d="M6.59 1.41Q8 0.6 9.41 1.41L12.99 3.49Q14.4 4.3 14.4 5.93L14.4 10.07Q14.4 11.7 12.99 12.51L9.41 14.59Q8 15.4 6.59 14.59L3.01 12.51Q1.6 11.7 1.6 10.07L1.6 5.93Q1.6 4.3 3.01 3.49Z"/>' +
    '<path fill="#fff" d="M6.96 5.38Q6.4 4.85 6.4 5.61L6.4 10.39Q6.4 11.15 6.59 10.98L7.76 9.87Q7.95 9.7 8.03 9.87L8.52 10.93Q8.6 11.1 8.73 11.05L9.52 10.7Q9.65 10.65 9.57 10.48L9.08 9.42Q9 9.25 9.25 9.25L10.85 9.25Q11.1 9.25 10.54 8.72Z"/></svg>';
  const isIcon = (n: Node): n is HTMLLinkElement =>
    n instanceof HTMLLinkElement && /(^|\s)(shortcut\s+)?icon(\s|$)/i.test(n.rel) && n !== ourIcon;

  function setIcon() {
    const head = document.head ?? document.documentElement;
    if (!savedIcons) {
      savedIcons = Array.from(document.querySelectorAll("link[rel~='icon'],link[rel='shortcut icon']"));
      savedIcons.forEach((l) => l.remove());
    }
    if (!ourIcon) {
      ourIcon = document.createElement("link");
      ourIcon.rel = "icon";
      ourIcon.type = "image/svg+xml";
      ourIcon.href = `data:image/svg+xml,${encodeURIComponent(ICON_SVG)}`;
    }
    if (!ourIcon.isConnected) head.append(ourIcon);
    // Single-page apps swap their icon at will: set aside whatever they add.
    iconWatch ??= new MutationObserver((muts) => {
      for (const m of muts) {
        for (const n of m.addedNodes) {
          if (isIcon(n)) {
            (savedIcons ??= []).push(n);
            n.remove();
          }
        }
      }
    });
    iconWatch.disconnect();
    iconWatch.observe(head, { childList: true });
  }

  function restoreIcon() {
    iconWatch?.disconnect();
    iconWatch = undefined;
    ourIcon?.remove();
    ourIcon = undefined;
    const head = document.head ?? document.documentElement;
    if (savedIcons?.length) {
      // Fresh copies: a browser may ignore a node it has already seen removed.
      savedIcons.forEach((l) => head.append(l.cloneNode(true)));
    } else {
      // The page declared no icon, so the browser used /favicon.ico. Removing
      // ours alone leaves ours showing, so ask for the default again.
      const dflt = document.createElement("link");
      dflt.rel = "icon";
      dflt.href = new URL("/favicon.ico", location.href).href;
      head.append(dflt);
      setTimeout(() => dflt.remove(), 3_000);
    }
    savedIcons = undefined;
  }

  function glow(a: { label: string }) {
    clearTimeout(glowTimer);
    setIcon();
    if (!glowHost || !glowHost.isConnected) {
      const host = document.createElement("div");
      host.setAttribute("style", "all:initial;position:fixed;inset:0;z-index:2147483647;pointer-events:none");
      const root = host.attachShadow({ mode: "closed" });
      // One inset shadow: brightest at the screen edge, fading evenly inward
      // all the way round (corners included), with no solid line.
      root.innerHTML = `<style>
        .glow{position:fixed;inset:0;pointer-events:none;animation:p 2.6s ease-in-out infinite;
          box-shadow:inset 0 0 70px 6px rgba(139,92,246,.62),inset 0 0 160px 0 rgba(139,92,246,.22)}
        @keyframes p{50%{opacity:.7}}
        .pill{position:fixed;top:12px;left:50%;transform:translateX(-50%);display:flex;gap:10px;align-items:center;
          padding:6px 8px 6px 14px;border-radius:999px;background:#8b5cf6;color:#fff;font:600 13px/1 system-ui,sans-serif;
          box-shadow:0 4px 18px rgba(0,0,0,.35);pointer-events:auto}
        button{all:unset;cursor:pointer;padding:5px 10px;border-radius:999px;background:rgba(0,0,0,.28);font:600 12px/1 system-ui,sans-serif}
        button:hover{background:rgba(0,0,0,.5)}
      </style>
      <div class="glow"></div>
      <div class="pill"><span id="t"></span><button id="stop" type="button">Stop</button></div>`;
      root.getElementById("stop")?.addEventListener("click", (e) => {
        e.stopPropagation();
        const api = (globalThis as unknown as { browser?: typeof chrome; chrome?: typeof chrome });
        void (api.browser ?? api.chrome)?.runtime.sendMessage({ beeustStop: true });
      });
      document.documentElement.append(host);
      glowHost = host;
      (host as unknown as { __t: Element | null }).__t = root.getElementById("t");
    }
    const t = (glowHost as unknown as { __t: Element | null }).__t;
    if (t) t.textContent = `${a.label} is using this tab`;
    glowTimer = setTimeout(unglow, GLOW_MS);
    return done(null);
  }

  function unglow() {
    clearTimeout(glowTimer);
    restoreIcon();
    glowHost?.remove();
    glowHost = undefined;
    hideCursor();
    return done(null);
  }

  // ---- agent cursor ---------------------------------------------------------
  // A pointer drawn on the page so the user can follow what the agent does:
  // it glides to each element before acting, ripples on a click and shows a
  // short caption ("Click", "Type …", "Press Enter"). It is only a picture:
  // pointer-events are off, so it never takes a click or changes what
  // elementFromPoint finds, and like the glow it lives outside <body> in a
  // closed shadow root, so snapshots and page styles never see it.
  let cursorHost: HTMLElement | undefined;
  let cursorParts: { ptr: HTMLElement; cap: HTMLElement; fx: HTMLElement } | undefined;
  let cursorAt: { x: number; y: number } | undefined;
  let capTimer: ReturnType<typeof setTimeout> | undefined;
  let moving: Animation | undefined;

  // Arrow with its tip at (2,2) in a 24px box, in Beeust's violet.
  const POINTER_SVG =
    '<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">' +
    '<path d="M3 2.2v17.4c0 .7.8 1 1.3.5l4.3-4.4 2.9 6.6c.2.4.6.6 1 .4l2.3-1c.4-.2.6-.6.4-1l-2.9-6.5h6.1c.7 0 1-.8.5-1.3L4.3 1.7C3.8 1.2 3 1.5 3 2.2z" ' +
    'fill="#8b5cf6" stroke="#fff" stroke-width="1.6" stroke-linejoin="round"/></svg>';

  function cursorRoot() {
    if (cursorHost?.isConnected && cursorParts) return cursorParts;
    const host = document.createElement("div");
    host.setAttribute("style", "all:initial;position:fixed;inset:0;z-index:2147483647;pointer-events:none;overflow:hidden");
    const root = host.attachShadow({ mode: "closed" });
    root.innerHTML = `<style>
      :host,*{pointer-events:none}
      .ptr{position:fixed;left:0;top:0;width:24px;height:24px;margin:-2px 0 0 -3px;will-change:transform;
        filter:drop-shadow(0 2px 3px rgba(0,0,0,.35));transition:opacity .2s}
      .ptr svg{display:block;transform-origin:3px 2px;transition:transform .09s ease-out}
      .ptr.down svg{transform:scale(.82)}
      .cap{position:absolute;left:22px;top:22px;max-width:260px;padding:4px 9px;border-radius:999px;white-space:nowrap;
        overflow:hidden;text-overflow:ellipsis;background:#8b5cf6;color:#fff;font:600 12px/1.3 system-ui,sans-serif;
        box-shadow:0 3px 12px rgba(0,0,0,.3);opacity:0;transform:translateY(-3px);transition:opacity .15s,transform .15s}
      .cap.on{opacity:1;transform:none}
      .fx{position:fixed;left:0;top:0}
      .ring{position:fixed;width:34px;height:34px;margin:-17px 0 0 -17px;border-radius:50%;
        border:2.5px solid #8b5cf6;background:rgba(139,92,246,.18);animation:r .5s ease-out forwards}
      @keyframes r{from{transform:scale(.25);opacity:1}to{transform:scale(1.5);opacity:0}}
    </style>
    <div class="fx"></div>
    <div class="ptr">${POINTER_SVG}<div class="cap"></div></div>`;
    document.documentElement.append(host);
    cursorHost = host;
    cursorParts = {
      ptr: root.querySelector(".ptr") as HTMLElement,
      cap: root.querySelector(".cap") as HTMLElement,
      fx: root.querySelector(".fx") as HTMLElement,
    };
    return cursorParts;
  }

  function hideCursor() {
    clearTimeout(capTimer);
    moving?.cancel();
    cursorHost?.remove();
    cursorHost = undefined;
    cursorParts = undefined;
  }

  const sleepMs = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
  const place = (ptr: HTMLElement, p: { x: number; y: number }) => {
    ptr.style.transform = `translate(${p.x}px,${p.y}px)`;
  };

  /** Glide from the last position to `to`, resolving when the pointer arrives. */
  async function glide(ptr: HTMLElement, to: { x: number; y: number }) {
    const from = cursorAt ?? { x: window.innerWidth / 2, y: window.innerHeight / 2 };
    cursorAt = to;
    moving?.cancel();
    const dist = Math.hypot(to.x - from.x, to.y - from.y);
    // Nobody can see a background tab, and some people ask for less motion: jump.
    const still = document.visibilityState === "hidden" || matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (still || dist < 2) {
      place(ptr, to);
      return;
    }
    const ms = Math.round(Math.min(Math.max(dist * 0.9, 220), 700));
    // A slight arc reads as a hand moving rather than a teleporting box.
    const bend = Math.min(dist * 0.12, 60);
    const mid = {
      x: (from.x + to.x) / 2 + ((to.y - from.y) / dist) * bend,
      y: (from.y + to.y) / 2 - ((to.x - from.x) / dist) * bend,
    };
    const t = (p: { x: number; y: number }) => ({ transform: `translate(${p.x}px,${p.y}px)` });
    moving = ptr.animate([t(from), { ...t(mid), offset: 0.5 }, t(to)], {
      duration: ms,
      easing: "cubic-bezier(.45,.05,.25,1)",
    });
    place(ptr, to);
    // `finished` never settles in a throttled tab, so do not wait on it alone.
    await Promise.race([moving.finished.catch(() => undefined), sleepMs(ms + 80)]);
  }

  function caption(cap: HTMLElement, text: string) {
    clearTimeout(capTimer);
    cap.textContent = text;
    cap.classList.add("on");
    capTimer = setTimeout(() => cap.classList.remove("on"), 1_800);
  }

  function ripple(parts: { ptr: HTMLElement; fx: HTMLElement }, at: { x: number; y: number }, times: number) {
    parts.ptr.classList.add("down");
    setTimeout(() => parts.ptr.classList.remove("down"), 140 * times);
    for (let i = 0; i < times; i++) {
      setTimeout(() => {
        const ring = document.createElement("div");
        ring.className = "ring";
        ring.style.left = `${at.x}px`;
        ring.style.top = `${at.y}px`;
        parts.fx.append(ring);
        setTimeout(() => ring.remove(), 600);
      }, i * 140);
    }
  }

  /** The middle of an element's visible part, or undefined when none of it is on screen. */
  function centerOf(el: Element) {
    const r = el.getBoundingClientRect();
    const left = Math.max(r.left, 0);
    const top = Math.max(r.top, 0);
    const right = Math.min(r.right, window.innerWidth);
    const bottom = Math.min(r.bottom, window.innerHeight);
    if (right - left < 1 || bottom - top < 1) return undefined;
    return { x: Math.round((left + right) / 2), y: Math.round((top + bottom) / 2) };
  }

  type CursorArgs = {
    action: "click" | "double" | "type" | "key" | "scroll";
    x?: number;
    y?: number;
    ref?: string;
    text?: string;
    dy?: number;
    /** Where the pointer was on the previous page, so it carries on across navigations. */
    from?: { x: number; y: number };
  };

  /**
   * Show what the agent is about to do. Resolves once the pointer has reached
   * its target, so the real input lands under it. Never fails: it is only a
   * picture, and an action must not break because of it.
   */
  async function cursor(a: CursorArgs) {
    try {
      if (!cursorAt && a.from) cursorAt = a.from;
      const parts = cursorRoot();
      if (!cursorAt) place(parts.ptr, { x: window.innerWidth / 2, y: window.innerHeight / 2 });
      let el: Element | undefined;
      if (a.ref) {
        const r = resolve(a.ref);
        if (!("ok" in r)) el = r;
      }
      const to =
        typeof a.x === "number" && typeof a.y === "number" ? { x: a.x, y: a.y } : el ? centerOf(el) : undefined;
      if (to) await glide(parts.ptr, to);
      const at = cursorAt ?? { x: window.innerWidth / 2, y: window.innerHeight / 2 };
      switch (a.action) {
        case "click":
        case "double":
          caption(parts.cap, a.action === "double" ? "Double-click" : "Click");
          ripple(parts, at, a.action === "double" ? 2 : 1);
          break;
        case "type": {
          const secret = el ? sensitive(el) : false;
          const shown = secret ? "•".repeat(Math.min(a.text?.length ?? 0, 8)) : clip(clean(a.text ?? ""), 40);
          caption(parts.cap, `Type ${q(shown)}`);
          break;
        }
        case "key":
          caption(parts.cap, `Press ${a.text ?? ""}`);
          break;
        case "scroll":
          caption(parts.cap, (a.dy ?? 0) < 0 ? "Scroll ↑" : "Scroll ↓");
          break;
      }
    } catch {
      // only a picture
    }
    return done(cursorAt ?? null);
  }

  g.__beeust = {
    version: VERSION, snapshot, locate, focus, synthClick, synthType, synthKey, scroll, hasText, glow, unglow, cursor,
  } as never;
})();
