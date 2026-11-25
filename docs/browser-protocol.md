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

### `request` (client -> host -> extension)

```json
{ "type": "request", "id": 7, "method": "ping", "params": {} }
```

`id` is a client-chosen unsigned integer, unique per connection. `params` is optional.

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

`unsupported` (method or capability missing in this browser), `invalid_params`, `not_found` (tab or element), `denied` (blocked by user policy), `timeout`, `internal`. Hosts and clients also synthesise `disconnected` and `timeout` locally.

## Methods

Version 1 defines only the transport and `ping` (capability `ping`, result `{ "pong": true, "time": <ms since epoch> }`). Tab, snapshot and input methods are added in later phases under capability names such as `tabs`, `snapshot`, `input.trusted` and `screenshot`, and are documented here as they land.

## Compatibility rules

- Unknown fields must be ignored.
- New methods and capabilities do not bump `protocol`; changes to existing message shapes do.
