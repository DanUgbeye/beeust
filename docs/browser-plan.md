# Browser control: phased plan (Ubuntu, Chrome + Firefox)

Goal: any MCP agent can control the user's real, logged-in browser through beeust. One MV3 WebExtension codebase, native messaging to the beeust binary, a `BrowserBackend` trait, no vendor lock-in. Safari is out of scope until a macOS port.

## Ubuntu caveat
Ubuntu ships Firefox and Chromium as snaps. Snap confinement can block native messaging. Chrome/Brave `.deb` and non-snap Firefox are the safe baseline. Phase 0 decides the supported install matrix.

## Phase 0: Spike
- Test native messaging end to end: Chrome `.deb`, snap Firefox, non-snap Firefox.
- Hello-world extension plus stub host (a throwaway; removed after Phase 1, kept in git history at `97a10e8`).
- Exit: a table of what works per install type.

### Phase 0 results (2026-11-25, Ubuntu 26.04, Wayland)

| Browser / install | Native messaging | Notes |
|---|---|---|
| Chrome 158 `.deb` | Works | Host launched per `sendNativeMessage`, no sandbox. Manifest in `~/.config/google-chrome/NativeMessagingHosts/`, `allowed_origins` needs the extension ID. |
| Firefox 158 snap | Works | Reads `~/.mozilla/native-messaging-hosts/`, host ran with no snap sandbox. Firefox shows a one-time "Allow Firefox to start WebExtension backend?" prompt for the host. Temporary add-on only so far. |
| Non-snap Firefox | Not tested | |
| Chromium snap, Brave, Edge | Not tested | |

Findings:
- Loaded Chrome extensions need no sudo and no root-owned paths.
- The Firefox consent prompt must be handled in the install flow (Phase 6).
- Each `sendNativeMessage` spawns a new host process. Phase 1 should use `connectNative` for a long-lived port.
- Chrome's profile picker lists many profiles; install must target an explicit profile.

## Phase 1: Protocol and skeleton
- `beeust-browser` crate, versioned JSON protocol spec in `docs/`.
- Native-messaging host mode in the binary, bridging to the MCP server over a Unix socket.
- `browser-extension/` TypeScript project, one source for Chrome and Firefox MV3.
- Exit: the MCP server reports connected browsers and capabilities.

### Phase 1 status (2026-11-25): done and verified on Chrome 158 and Firefox 158 (snap)
- Protocol v1 is specified in `docs/browser-protocol.md`; `crates/beeust-browser` implements it (host, client, 8 unit tests); `browser-extension/` builds Chrome and Firefox from one source.
- **Design change:** the native host owns the Unix socket and MCP servers connect to it (not the other way round). Several agents each run their own MCP process, and the browser spawns exactly one host per extension connection, so this gives many-clients-to-one-browser with no broker. The socket lives in `$XDG_RUNTIME_DIR/beeust/browser/` (dir 0700, socket 0600).
- The `beeust` binary doubles as the host: it detects the browser's launch arguments (`chrome-extension://…` or a `native-messaging-hosts/*.json` path) and switches mode.
- `browser_status` MCP tool lists connected browsers, capabilities and ping latency.
- Verified: a browserless end-to-end test (`browser-extension/scripts/e2e-fake-extension.py`) and real Chrome 158 (ping 3 ms). Firefox 158 (snap) also verified (ping 4 ms) with both browsers connected at once; Firefox shows its one-time host consent prompt on first load.
- Dev setup: `cd browser-extension && npm install && npm run build`, `cargo build && target/debug/beeust install --only chrome,firefox`, then load `dist/chrome` unpacked (pinned dev ID `opkofllfnbfhjfjmgojogmenedhphgch`) or `dist/firefox` as a temporary add-on.
- Known gaps for later phases: events are relayed by the host but the client drops them; the dev key in `scripts/build.mjs` is used only for the GitHub Chrome zip (see Phase 6).

## Phase 2: Core tools on Chrome
- `browser_tabs`, `browser_navigate`, `browser_snapshot` (DOM/ARIA with stable refs), `browser_click`, `browser_type`, `browser_press_key`, `browser_screenshot`, `browser_wait`.
- `chrome.debugger` for trusted input, behind a capability flag.
- Exit: an agent completes a multi-step task on a real site.

### Phase 2 status (2026-11-25): done and verified on Chrome 158 and Firefox 158
- Tools: `browser_tabs`, `browser_navigate`, `browser_snapshot`, `browser_click`, `browser_type`, `browser_press_key`, `browser_scroll`, `browser_wait`, `browser_screenshot` (methods and snapshot format in `docs/browser-protocol.md`).
- Same session token, pause switch and blocked-app list as the screen tools. Page text is wrapped as untrusted and cannot close its own wrapper. `tab` is always explicit; only tabs Beeust opened can be closed; only http(s) URLs load; password values are never shown.
- Verified on real Chrome 158 with `browser-extension/scripts/e2e-browser.py` (20 checks incl. trusted input, covered-element refusal, stale refs). Run it against a fixture server: see the script header.
- Firefox: the extension now asks for site access when the toolbar button is clicked (Firefox grants none at install). Until clicked, tools return a clear `denied` message. Firefox 158 also passes all 20 checks once site access is granted; input there is synthetic (`trusted: false`), so the OS-level fallback in Phase 3 still matters.
- Findings: a heavily loaded machine made page loads exceed 30 s, so `tabs.open`/`page.navigate` now return `loading: true` after 20 s instead of failing.

## Phase 3: Independent browser use (replaces "Firefox parity via OS input")
- Decided 2026-11-25: browser use is its own thing, not computer use. Many agents drive many tabs at once, alongside a computer-use session; browser tools take no screen session and show no screen glow.
- Per-agent identity, per-tab claims with a 2-minute idle lease, `in_use` errors, `tabs.release`, an in-tab glow, pill and favicon with a Stop button that interrupts the agent and tells it (`stopped_by_user`) so it can decide what to do (see `docs/browser-protocol.md`).
- All input, scroll and screenshots are browser-native and work on background tabs; nothing raises a tab or touches the user's pointer. An OS-level input mode was built, tested and removed because it needed the browser visible and in front.
- Firefox keeps synthetic DOM input (no debugger API), so sites that ignore untrusted events need computer use.
- `blocked_sites` in `config.toml` is enforced by the extension. There is no Settings UI for it yet.
- Verified on Chrome 158 and Firefox 158 by `browser-extension/scripts/e2e-browser.py`: every tool; two agents on two tabs at once while a third process holds a computer-use session; the user's front tabs unchanged; blocked sites refused.

## Phase 4: Safety and sessions
- Browser tools take the existing `session` token; glow and top label show browser control.
- Per-origin allow/block lists in `beeust-settings`; default blocklist for banking and password managers.
- Page text wrapped as untrusted; skill tells agents to treat it as data.
- Confirmation for downloads, uploads and `browser_eval`; `browser_eval` off by default.
- Panic button/hotkey that revokes browser access.
- Exit: a prompt-injection test page cannot push the agent off its allowed origins.

## Phase 5: Remaining tools and polish
- `browser_select`, `browser_scroll`, `browser_eval`, iframes, shadow DOM, file chooser, multi-window.
- Survive MV3 service-worker restarts and reconnects.
- Extend the `beeust-computer-use` skill.

## Phase 6: Packaging and distribution
Status (2026-11-26): built; waiting on accounts only you have.
- Done: licence (MIT OR Apache-2.0), one version from `Cargo.toml`, release manifests that ask for no website access at install (all-sites access is optional, requested from the popup's **Allow** button; Chrome's `debugger` cannot be optional, so Chrome builds declare it up front, and the install warning says so), icons, a toolbar popup and first-run welcome page (app connection, permissions, agents using tabs with Stop and Stop all), `npm run package` with checks that refuse a build containing dev hooks, and `beeust install` / `uninstall` / `status` registering the native host for Chrome, Chromium, Edge, Brave and Firefox (never touching a file that is not Beeust's).
- Release channels chosen: Firefox listed on addons.mozilla.org, Firefox signed self-hosted `.xpi`, GitHub zips for Chrome-family browsers. Chrome Web Store later.
- Needs you: AMO submission and API keys, signing, the GitHub release, the first run of a clean release install on a fresh browser profile. Steps in `docs/releasing.md`; listing text in `docs/store-listing.md`; privacy in `PRIVACY.md`.
- Not done: CI release workflow, a packaged binary (.deb), Chrome Web Store ID, publishing the GNOME extension.

## Risks
- Snap confinement (Phase 0).
- Wayland coordinate mapping with fractional scaling.
- Chrome Web Store review of `debugger` and host permissions; host access is requested optionally at runtime; `debugger` cannot be (Chrome refuses an optional request for it, verified on Chrome 158).
