# Store listing text

Copy for addons.mozilla.org (and for a Chrome Web Store listing later). Keep it in step with `PRIVACY.md` and the manifest in `browser-extension/scripts/build.mjs`.

## Name
Beeust Browser Control

## Summary (max 132 characters)
Lets the AI agents you run work in your browser tabs in the background, with a glow and a Stop button on every tab they use.

## Description
Beeust Browser Control connects your browser to the Beeust app on your computer so AI agents you run (coding assistants and other MCP clients) can read and operate web pages for you.

- **Many agents, many tabs, at the same time.** Each agent works in a tab in the background, and a tab is used by one agent at a time. Your screen, mouse and keyboard are not touched.
- **You always see it.** A tab an agent is using glows, shows the agent's name in a pill, and gets Beeust's icon in place of the site's.
- **You are in charge.** Press **Stop** on a tab and the agent is interrupted and told. Block sites an agent may never use, and pause all agents from Beeust Settings.
- **Private by design.** The extension has no server and collects nothing. Page content goes only to the Beeust app on your own computer and the agent app you run. Password and card fields are left out of the page text agents read.

This extension needs the free Beeust app (Linux, GNOME). After installing the app, run `beeust install`, then restart your browser. Source and instructions: https://github.com/DanUgbeye/beeust

## Single purpose
Let AI agents that the user runs on their own computer operate browser tabs, with a visible indicator and user control on every tab they use.

## Permission justifications

| Permission | Why it is needed |
|---|---|
| `nativeMessaging` | The only way the extension talks to the Beeust app on the user's computer. |
| `tabs` | Lists tabs so agents can choose a free tab, shows which tab an agent uses in the popup, and reads each tab's address to enforce the user's blocked-sites list. |
| `scripting` | Runs the extension's own content script in tabs an agent is using, to read the page's structure and to click, type and scroll. |
| `storage` | Remembers across background-script restarts which tabs an agent holds and which tabs Beeust opened (so it only closes those). |
| `alarms` | Reconnects to the Beeust app after it restarts, and ends claims on tabs an agent has stopped using. |
| Access to all websites (optional, asked on first use) | Agents may be asked to work on any site, so the user grants access once for all sites; the user's blocked-sites list and per-tab Stop narrow it. |
| `debugger` (Chrome and Chromium only; Chrome does not allow it to be optional, so it is declared at install) | Sends real clicks and typing and takes screenshots in background tabs, which sites require and which no other extension API provides. The browser shows its own "debugging this browser" notice while it is used. |

## Data use disclosure
Collects no data. No data is sold or transferred to third parties by the extension. Page content is passed to the Beeust app on the user's own computer when the user directs an agent to use a tab.

## Notes for reviewers
- The extension does nothing until the user installs the Beeust app and starts an agent.
- Source is bundled by `esbuild` without minification; `browser-extension/BUILD.md` rebuilds it exactly.
- The development-only test hooks are compiled out of release builds (checked by `npm run package`).
