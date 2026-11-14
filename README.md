# Beeust: computer use for Ubuntu (Wayland/GNOME) over MCP

Beeust lets AI agents see and control your Ubuntu desktop through MCP tools. Agents work in explicit **sessions**, and only one agent can hold the screen at a time. While a session is active the screen edges glow, and a pill shows the agent's task: a slow pulse between steps ("Agent session · task"), steadier and brighter while the agent acts ("Agent in control · task"). You decide which apps are off-limits.

| Part | Language | What it does |
|---|---|---|
| `crates/beeust` | Rust | MCP server (stdio): screenshots, mouse, keyboard |
| `crates/beeust-settings` | Rust (GTK4 + libadwaita) | Settings app: pause switch, blocked apps, border style, revoke access |
| `crates/beeust-config` | Rust | Settings file shared by the server and the app (`~/.config/beeust/config.toml`) |
| `gnome-extension` | TypeScript → GJS | Draws the screen glow and reports windows over D-Bus (`org.beeust.Shell`) |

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
- **Consent:** the first connection shows GNOME's remote-desktop dialog. The approval is saved as a restore token; the Settings app can revoke it. If the saved approval no longer grants a screen (for example after a monitor change), Beeust asks again.
- **Visible control:** a session isn't granted unless the glow is confirmed on.
- **Pause:** the Settings switch takes effect on the agent's next tool call.
- **Blocked apps:** clicks, drags and scrolls that land on a blocked app's window are refused. Typing and keys are refused while a blocked app has focus. Blocked windows are blacked out in screenshots, and `list_windows` hides their titles.
- Refusals come back to the agent as readable tool errors.

## Build and install
```bash
sudo apt install -y libpipewire-0.3-dev libadwaita-1-dev pkg-config clang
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

## Testing without touching your desktop
```bash
cargo test
dbus-run-session -- bash -c 'gnome-shell --devkit --wayland & sleep 8; ./target/release/beeust --border-test'
```
`--border-test` prints the window list, then shows the session glow (4 s) and the acting glow (3 s). It sends no input.

## Known limitations
- `type_text` drops characters that aren't on the active keyboard layout (é, —, emoji).
- One monitor is captured; window coordinates assume that monitor starts at (0, 0).
