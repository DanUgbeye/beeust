# Privacy: Beeust browser extension

The Beeust browser extension lets AI agents that **you** run on your own computer work in your browser tabs. This page says what it can see, where that goes, and what it never does.

## What it collects

Nothing. The extension has no accounts, no analytics, no tracking and no server of its own. It never contacts the internet on its own behalf.

## What an agent can see, and where it goes

When an agent uses a tab, the extension can read that tab's title, address and visible page structure (headings, text, buttons and fields), take screenshots of it, and click, type and scroll in it. That information is passed over a local connection to the Beeust app on your computer, and from there to the agent app you chose to run (for example a coding assistant). It does not go anywhere else from the extension.

What the agent app does next is up to that app: most send what they read to their AI provider. Only let agents you trust work in your browser, and use the blocked-sites list (`blocked_sites` in `~/.config/beeust/config.toml`) for sites an agent must never touch (banking, email, password managers).

## What agents can reach, and what is held back

- **Your open tabs.** An agent can list your open tabs (titles and addresses, except sites on your blocked list) and can use any tab that no other agent is using. That is why every controlled tab is marked so clearly, and why Stop and the blocked-sites list exist.
- **Password and card fields.** Their values are left out of the page text agents read. A screenshot, however, shows whatever is on screen, so keep sensitive pages on the blocked-sites list.
- **Browser-internal pages** (settings, the extension store) cannot be used at all.
- **Visible control.** A tab an agent is using shows a glow, a pill with the agent's name and a **Stop** button, and Beeust's icon in place of the site's.

## Your controls

- **Stop** on any controlled tab ends the agent's work there; it is told it was stopped and decides what to do next.
- **Blocked sites** (`blocked_sites` in `~/.config/beeust/config.toml`; a screen for it in Beeust Settings is planned) stop agents from opening or acting on those sites, including after redirects.
- **Pause** in Beeust Settings makes every agent's next request be refused.
- Permissions are asked for on first use and can be taken back in the browser's extension settings at any time. Removing the extension removes everything it stored.

## What it stores

Only small working data in the browser's own extension storage: which tabs an agent currently holds, and which tabs Beeust opened, so it can close only those. Nothing is written outside the browser.

Questions or problems: https://github.com/DanUgbeye/beeust/issues
