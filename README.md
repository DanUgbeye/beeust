# Beeust: computer use for Linux (GNOME, KDE Plasma, and X11 desktops) over MCP

Beeust lets AI agents see and control your Linux desktop through MCP tools. Agents work in explicit **sessions**, and only one agent can hold the screen at a time. While a session is active the screen edges glow, and a pill shows the agent's task: a slow pulse between steps ("Agent session · task"), steadier and brighter while the agent acts ("Agent in control · task"). You decide which apps are off-limits.

| Part | Language | What it does |
|---|---|---|
| `crates/beeust` | Rust | MCP server (stdio): screenshots, mouse, keyboard |
| `crates/beeust-settings` | Rust (GTK4 + libadwaita) | Settings app: pause switch, blocked apps, border style, revoke access |
| `crates/beeust-config` | Rust | Settings file shared by the server and the app (`~/.config/beeust/config.toml`) |
| `gnome-extension` | TypeScript → GJS | Draws the screen glow and reports windows over D-Bus (`org.beeust.Shell`) |
| `crates/beeust-overlay` | Rust (GTK4, X11) | The same `org.beeust.Shell` job elsewhere: on KDE Plasma 6, glow on layer-shell surfaces and windows from KWin; on X11 desktops, glow as always-on-top X windows and windows from EWMH |
| `crates/beeust-browser` | Rust | Native-messaging host and client for the browser extension (browser control) |
| `browser-extension` | TypeScript | Chrome and Firefox extension: tabs, page snapshot, input, in-tab glow |

## Why there's a GNOME Shell extension
On Wayland, a normal app can't draw over other windows or see which app is focused. Only GNOME Shell can. The extension is the trusted piece that:
- shows the click-through glow on every monitor during an agent session. It goes dark by itself if the Beeust process exits or stops sending heartbeats for 30 s
- tells Beeust which window is under the pointer or has keyboard focus, so blocked apps can be enforced

By default (`require_extension = true`), Beeust refuses to act when the extension isn't running, so control never happens without the glow.

## Sessions
1. `start_session(task)` takes the screen and returns a session token (`bst_…`, 128 random bits). If another agent holds the screen, it fails and says who holds it and for how long.
2. Every other screen tool requires that token as `session`. A missing or wrong token is refused, so another agent, even one sharing the same server, can't act in or end your session.
3. `end_session(session)` releases the screen immediately. The glow switches off, the screen-sharing connection closes (GNOME's orange indicator goes away), and the next agent can start.

A session also ends automatically after `session_idle_secs` without tool calls (2 minutes by default; change it in Settings), when the user pauses agents, or when the agent disconnects. The lock is an OS file lock in `$XDG_RUNTIME_DIR/beeust/`, so a crashed agent can't keep the screen locked.

## Safety model
- **Consent:** the first connection shows the desktop's remote-desktop dialog (on X11, which has none, you turn on **Allow agents to control this X11 desktop** in Settings instead). The approval is saved as a restore token; the Settings app can revoke it. If the saved approval no longer grants a screen (for example after a monitor change), Beeust asks again.
- **Visible control:** a session isn't granted unless the glow is confirmed on.
- **Pause:** the Settings switch takes effect on the agent's next tool call.
- **Blocked apps:** clicks, drags and scrolls that land on a blocked app's window are refused. Typing and keys are refused while a blocked app has focus. Blocked windows are blacked out in screenshots, and `list_windows` hides their titles.
- Refusals come back to the agent as readable tool errors.

## Supported systems
GNOME or KDE Plasma 6 on Wayland, or an X11 desktop (Linux Mint Cinnamon, MATE, Xfce…), 64-bit Intel/AMD. Packages on the [releases page](https://github.com/DanUgbeye/beeust/releases):

| Distro | Install |
|---|---|
| Ubuntu 24.04 or newer, Linux Mint 22, Debian 13 | `sudo apt install ./beeust_amd64.deb` |
| Fedora 43 or newer, RHEL / AlmaLinux / Rocky 10 | `sudo dnf install ./beeust.x86_64.rpm` |
| openSUSE Tumbleweed, Leap 16 | `sudo zypper install --allow-unsigned-rpm ./beeust.x86_64.rpm` |
| Arch and derivatives | `beeust` on the AUR, e.g. `yay -S beeust` (recipe in `packaging/arch/PKGBUILD`) |

Then log out and back in, open **Beeust Settings** and follow its first steps (on GNOME, turning on the extension), and run `beeust install`.

**KDE Plasma 6 and X11 desktops:** the same package includes `beeust-overlay`, which starts with the desktop and does what the GNOME extension does: the glow, the window list for blocked apps, and the pointer. On KDE it needs `gtk4-layer-shell`: install `libgtk4-layer-shell0` (Ubuntu 26.04, Debian 13) or `gtk4-layer-shell` (Fedora, openSUSE Tumbleweed, Arch). Ubuntu 24.04, Leap 16 and RHEL 10 don't package it, so KDE on Wayland isn't supported there. One difference to know: on GNOME the glow is drawn by GNOME Shell itself, but here it's drawn by `beeust-overlay`, an ordinary always-on-top app, so another app could draw over it or imitate it. `screen_info` reports which one you have.

**X11 (Linux Mint Cinnamon, MATE, Xfce, KDE on X11):** there's no permission dialog, so open Beeust Settings and turn on **Allow agents to control this X11 desktop**. Input goes through XTest and screenshots read the screen directly. X11 lets any app read the screen and fake input, so on X11 the glow and the block list are best-effort, and `screen_info` says so. The glow has no transparency without a compositor and shows up in the agent's own screenshots. GNOME on X11 isn't supported (log in to GNOME on Wayland).

Other desktops (wlroots compositors such as Sway and Hyprland, COSMIC) aren't supported for screen control yet. Beeust detects them, says so in `screen_info` and Settings, and browser control still works. The roadmap is in [`docs/linux-support.md`](docs/linux-support.md), and the interface a new desktop has to provide is [`docs/shell-protocol.md`](docs/shell-protocol.md).

## Build from source
Build dependencies, by distro:
```bash
sudo apt install -y libpipewire-0.3-dev libadwaita-1-dev pkg-config clang  # Ubuntu, Debian
sudo dnf install -y pipewire-devel libadwaita-devel gtk4-devel pkgconf-pkg-config clang  # Fedora
sudo zypper install -y pipewire-devel libadwaita-devel gtk4-devel pkg-config clang  # openSUSE
sudo pacman -S --needed libpipewire libadwaita gtk4 pkgconf clang                  # Arch
```
You also need Rust (stable) and Node.js with npm. `beeust-overlay` loads `gtk4-layer-shell` at run time, so it isn't needed to build. Then:
```bash
cargo build --release
(cd gnome-extension && npm install && npm run install-ext)
gnome-extensions enable beeust@beeust.dev     # after logging out and back in (Wayland)
cp data/dev.beeust.Settings.desktop ~/.local/share/applications/
```

## Set up your agents
```bash
./target/release/beeust install --dry-run   # show what would change
./target/release/beeust install             # register the MCP server + install the skill
```
For every agent tool it finds, this registers the MCP server and installs the `beeust-computer-use` skill (`skills/beeust-computer-use/SKILL.md`), which teaches agents the session rules and the look, act, verify loop:

| Harness | MCP config | Skill folder |
|---|---|---|
| Claude Code | `claude mcp add --scope user` | `~/.claude/skills/` |
| Codex | `~/.codex/config.toml` (section appended) | `~/.codex/skills/` |
| Cursor | `~/.cursor/mcp.json` | `~/.cursor/skills/` |
| Gemini CLI | `~/.gemini/settings.json` | `~/.gemini/skills/` |
| opencode | `~/.config/opencode/opencode.json` | `~/.config/opencode/skills/` |
| VS Code (Copilot) | `~/.config/Code/User/mcp.json` | `~/.claude/skills/` (shared) |

Only harnesses that are already installed are touched. Each config file is backed up once as `<file>.beeust-backup` before it's first changed, and JSON files with comments are skipped with manual instructions. `--only codex,cursor` limits it to some harnesses, and `beeust uninstall` reverses everything. For any other agent app, `beeust config` prints a ready-to-paste MCP config (`--format json|vscode|opencode|toml|command`, `--skill` prints the usage guide); Settings → Agent apps → Other app shows the same. Any other MCP client can read the same guide as the MCP prompt `beeust-computer-use`.
Tools: `start_session`, `end_session`, `screenshot`, `list_windows`, `mouse_move`, `click`, `drag`, `scroll`, `type_text`, `key`, `wait` (all except `start_session` take the `session` token), and `screen_info` (status; no token). Coordinates are in the pixel space of the latest screenshot.

## Browser control (separate from computer use)
Agents can also work **inside your web browser** without taking the screen. This is independent of computer-use sessions: no session token, no screen glow, and any number of agents can use different tabs at the same time, even while another agent holds the screen. A Chrome, Edge, Brave or Firefox extension talks to the Beeust app over native messaging.

- **Tools:** `browser_status`, `browser_tabs` (`list`, `open`, `close`, `release`), `browser_navigate`, `browser_snapshot`, `browser_click`, `browser_type`, `browser_press_key`, `browser_scroll`, `browser_wait`, `browser_screenshot`. Agents read pages as a compact outline with element refs, so clicking and typing don't depend on pixels.
- **Always visible:** a tab an agent uses glows, shows a pill with the agent's name and a **Stop** button, and carries Beeust's icon. Stop interrupts the agent and tells it, so it can decide whether to carry on or ask you.
- **Safe by default:** page text is marked as untrusted data for the model, password and card fields are left out of it, only `http(s)` pages open, agents can only close tabs they opened, and sites on your blocked list (`blocked_sites` in `~/.config/beeust/config.toml`) are refused, including after redirects.

Set it up:
```bash
./target/release/beeust install        # also registers the native host with every browser it finds
```
then restart your browser and install the extension: from the [releases page](https://github.com/DanUgbeye/beeust/releases) (Firefox: the signed `.xpi`; Chrome, Edge, Brave: unzip and **Load unpacked**). A welcome page opens; press **Allow access**. `beeust status` shows which browsers are registered. Details: [`docs/browser-protocol.md`](docs/browser-protocol.md) (the open protocol, so other tools can speak it), [`PRIVACY.md`](PRIVACY.md), and [`docs/releasing.md`](docs/releasing.md) for maintainers.

On Linux, Chrome and Firefox are supported, including Firefox as a snap. Chromium installed as a snap is not verified.

## Testing without touching your desktop
```bash
cargo test
dbus-run-session -- bash -c 'gnome-shell --devkit --wayland & sleep 8; ./target/release/beeust --border-test'
```
`--border-test` prints the window list, then shows the session glow (4 s) and the acting glow (3 s). It sends no input.

## Known limitations
- `type_text` drops characters that aren't on the active keyboard layout (é, —, emoji).
- One monitor is captured; window coordinates assume that monitor starts at (0, 0).

## License
MIT OR Apache-2.0, at your option. See [`LICENSE-MIT`](LICENSE-MIT) and [`LICENSE-APACHE`](LICENSE-APACHE).
