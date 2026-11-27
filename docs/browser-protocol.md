# Beeust browser protocol, version 1

How an agent-facing tool server talks to a browser extension. The protocol is browser-neutral JSON; any extension or bridge that speaks it works with Beeust, and any client that speaks it can drive the extension.

```
agent --MCP--> beeust (client) --Unix socket--> beeust host --native messaging--> extension --> page
```

## Layers

1. **Native messaging** (browser <-> host). The browser spawns the host (`beeust` binary, detected by its launch arguments) and exchanges length-prefixed JSON on stdio: a 4-byte unsigned length in **native byte order**, then UTF-8 JSON. Size limits: host -> browser 1 MiB, browser -> host up to 4 GiB (we cap at 256 MiB). Requests are small and responses (screenshots) are large, which fits the asymmetry.
2. **Host socket** (host <-> clients). Once the extension says hello, the host listens on `$XDG_RUNTIME_DIR/beeust/browser/<browser>-<hostpid>.sock` (directory mode 0700, socket 0600). Newline-delimited JSON, one message per line. Several clients may connect at once; the host rewrites request ids so responses return to the right client.
3. **Discovery.** A client lists the socket directory, connects to each socket and reads the first line, which is always a `hello`. Sockets that refuse connections are stale and may be deleted.

One socket exists per live extension connection. When the extension disconnects (service worker restart, browser exit) the browser closes stdin, the host removes its socket and exits; the extension reconnects and a new host appears.

## Messages

Every message is a JSON object with a `type` field.

### `hello` (extension -> host -> each client, first line on a socket)

```json
{
  "type": "hello",
  "protocol": 1,
  "browser": { "name": "chrome", "version": "158.0.8127.36" },
  "extension": { "id": "…", "version": "0.1.0" },
  "capabilities": ["ping"],
  "host_pid": 4242
}
```

- `protocol`: integer. Clients refuse a `protocol` they do not implement.
- `browser.name`: lower-case: `chrome`, `edge`, `firefox`, `safari`, … (Brave and Chromium report `chrome`).
- `capabilities`: names of supported method groups. A method whose group is absent returns `unsupported`.
- `host_pid` is added by the host.

### `welcome` (host -> extension, once, right after the extension's hello)

```json
{ "type": "welcome", "host_version": "0.3.0", "protocol": 1 }
```

Tells the extension which Beeust app it is connected to, so it can show the version and warn when the app and extension speak different protocols. Extensions that do not know this type must ignore it.

### `request` (client -> host -> extension)

```json
{ "type": "request", "id": 7, "method": "page.click", "params": { "tab": 12, "ref": "e5" },
  "agent": { "id": "9f2c41aa7b10", "name": "claude-code" },
  "policy": { "blocked_sites": ["mybank.com"] } }
```

`id` is a client-chosen unsigned integer, unique per connection. `params` is optional.
`agent` says who is asking: `id` is random and unique per agent process, `name` is only for people (usually the MCP client's name). Methods that act on a tab require it. `policy` carries the user's current rules and is sent with every request so changes apply at once; the extension enforces `blocked_sites` (a host and its subdomains) against every tab it touches, including after redirects.

### `response` (extension -> host -> client)

Exactly one of `result` or `error`:

```json
{ "type": "response", "id": 7, "result": { "pong": true } }
{ "type": "response", "id": 7, "error": { "code": "unsupported", "message": "…" } }
```

### `event` (extension -> host -> all clients)

```json
{ "type": "event", "name": "tab_closed", "data": { "tab": 12 } }
```

## Error codes

`unsupported` (method or capability missing in this browser), `invalid_params`, `not_found` (tab or element), `in_use` (tab held by another agent), `stopped_by_user` (the user pressed Stop on the tab; sent once, then the tab is free to use again), `not_clickable`, `denied` (blocked by user policy), `timeout`, `internal`. Hosts and clients also synthesise `disconnected` and `timeout` locally.

## Agents, claims and the user's view

Browser work is independent of the computer-use screen: no session, no screen glow, nothing shared with other agents except the tab table below.

- **Claims.** A tab is claimed by the first agent that acts on it (or opens it). It stays that agent's until 2 minutes pass without a request from it, it calls `tabs.release`, the tab closes, or the user presses **Stop** in the tab. A different agent asking for a claimed tab gets `in_use`, naming the holder and how long it has been idle. Agents on different tabs never wait for each other.
- **In-tab indicator.** A claimed tab shows a glow that fades evenly inward from the page edges and a floating pill reading "<agent> is using this tab" with a **Stop** button, drawn by the extension in a closed shadow root. The tab's favicon is replaced by Beeust's while the claim lasts, and the page's own is restored when it ends. None of this is part of snapshots, and it removes itself when the claim lapses.
- **Stop.** Pressing Stop ends the agent's work on the tab: the claim, glow and favicon go away, and anything the agent was waiting on in that tab is cut short. The tab is **not** locked: the agent is told once, on its next call (or immediately, if it was mid-wait), with the error `stopped_by_user`, and then decides for itself whether to tell the user it was stopped or to take the tab again by calling a tool on it. Any other agent may also take the tab at any time.
- **Never the user's view.** No method raises a tab, focuses a window or moves the user's mouse or keyboard. New tabs open in the background (the extension restores the user's front tab if the browser switches to the new one anyway). Input and screenshots work on background tabs: Chromium uses the debugger API (focus emulation on) and Firefox uses DOM events and its per-tab capture. Real OS-level input is computer use, not browser use.

## Methods

All methods below are part of protocol 1. A browser advertises a method group in `hello.capabilities`; calling a method whose group is missing returns `unsupported`. Every `tab` parameter is a browser tab id (integer) and is **required**: there is deliberately no "current tab" default, so an agent never acts on whatever the user happens to be looking at. `tabs.close` only closes tabs the extension itself opened (`denied` otherwise), because closing a user's tab can lose their unsaved work.

| Capability | Method | Params | Result |
|---|---|---|---|
| `ping` | `ping` | none | `{ pong: true, time }` |
| `tabs` | `tabs.list` | none | `{ tabs: [{ id, window, active, status, title, url, claimed_by, yours }] }` |
| `tabs` | `tabs.open` | `url`, `active?` (default true) | `{ tab, loading }`; waits up to 20 s for the page to load, and `loading: true` means it is still going (the tab exists and can be used or closed) |
| `tabs` | `tabs.close` | `tab` (only tabs `tabs.open` created) | `{}` |
| `claims` | `tabs.release` | `tab` | `{}`: give a claimed tab back |
| `page` | `page.navigate` | `tab`, `url` or `action` (`back`/`forward`/`reload`) | `{ tab, url, title, loading }`; same loading rule as `tabs.open` |
| `snapshot` | `page.snapshot` | `tab` | `{ tab, url, title, text, truncated }` |
| `page` | `page.click` | `tab`, `ref`, `double?` | `{ tab, trusted }` |
| `page` | `page.type` | `tab`, `ref`, `text`, `clear?`, `submit?` | `{ tab, trusted }` |
| `page` | `page.press_key` | `tab`, `key` (`Enter`, `ctrl+a`, …) | `{ tab, trusted }` |
| `page` | `page.scroll` | `tab`, `ref?`, `dy` (px, + is down) | `{ tab }` |
| `page` | `page.wait` | `tab`, `text?`, `text_gone?`, `ms?`, `timeout_ms?` (≤ 30000) | `{ tab, matched }` |
| `screenshot` | `page.screenshot` | `tab`, `format?` (`png`/`jpeg`) | `{ tab, mime, data }` (base64) |

Capability `input.trusted` is advertised when the browser can send trusted input events (Chromium, through the debugger API). `trusted` in a result says which path was used; without it the extension falls back to synthetic DOM events, which some sites ignore.

### Snapshot format

`text` is an indented outline of what a user can see and use, one node per line:

```
- heading "Sign in" [level=1]
- textbox "Email" [ref=e4] value="a@b.c"
- button "Continue" [ref=e5]
- link "Forgot password?" [ref=e6] href="/reset"
```

- Roles come from an explicit `role` attribute, else from the element type. Names come from `aria-label`, `aria-labelledby`, an associated `<label>`, `alt`, `title`, `placeholder`, then text content (shortened).
- Only elements an agent can act on carry a `[ref=eN]`. A ref stays the same for the same element while the page lives; a ref whose element was removed returns `not_found` and the caller takes a new snapshot.
- Hidden elements (`display:none`, `visibility:hidden`, `aria-hidden`, zero size) are left out. Open shadow roots are included; frames are not yet.
- Output is capped (2000 nodes, 100 KB); `truncated` says so.
- Everything in `text` comes from the website. Clients must present it to a model as untrusted data.

## Compatibility rules

- Unknown fields must be ignored.
- New methods and capabilities do not bump `protocol`; changes to existing message shapes do.
