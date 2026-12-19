# `org.beeust.Shell`: the overlay contract

Beeust controls input and capture through the XDG RemoteDesktop and ScreenCast portals (on X11, directly through XTest and the X server). Everything a portal can't do is the job of an **overlay provider**: drawing the screen glow and action hints, and reporting windows, the pointer and monitor changes. On GNOME the provider is the Beeust GNOME Shell extension (`gnome-extension/`); on KDE Plasma 6 it's `beeust-overlay` (`crates/beeust-overlay/`), which draws on layer-shell surfaces and asks KWin for windows; on X11 desktops it's also `beeust-overlay`, drawing with override-redirect windows and reading windows from EWMH properties. Each other desktop gets its own provider that serves this same interface, so the Rust server doesn't change per desktop (see `docs/linux-support.md`, part B).

This document is the contract. The reference implementation is `gnome-extension/src/extension.ts`, the second one is `crates/beeust-overlay/`, and the client is `crates/beeust/src/shell.rs`.

## Bus
- Session bus, well-known name `org.beeust.Shell`, object `/org/beeust/Shell`, interface `org.beeust.Shell`.
- A provider should own the name with replacement allowed, so an updated provider can take over from an old one.
- Property `Version` (`u`, currently `4`). Older providers may lack `SetArea`, `GetPointer` and `GetLayoutGeneration`; Beeust copes (it lights every monitor, uses its own last pointer position and skips stale-stream detection).

## Coordinates
All positions are **logical, desktop-global** coordinates: the same space the RemoteDesktop portal's `NotifyPointerMotionAbsolute` positions map to, before any per-monitor stream offset. Beeust converts between this space and screenshot pixels itself.

## Methods

| Method | Signature | Meaning |
|---|---|---|
| `SetState` | `(u state, s color, u size, s label) → ()` | Glow state: `0` off, `1` session (slow, dim pulse between actions), `2` acting (steady, bright). `color` is `#rrggbb` (anything else falls back to the default); `size` is the border width in logical px, clamped to 1–32; `label` is the agent's task for the pill, at most 80 characters. Beeust repeats the current state every few seconds as a heartbeat; an unchanged repeat must not redraw. |
| `SetArea` | `(i x, i y, i w, i h) → ()` | Light only the monitor at this rectangle (the one the agent was given). A zero-size area means every monitor. |
| `ShowHint` | `(d x, d y, s text) → ()` | A short ripple at `(x, y)` and, if `text` isn't empty, a caption near the pointer for about 1.4 s, following the real pointer. Best-effort: Beeust ignores errors. |
| `GetWindows` | `() → s json` | JSON array of windows, **topmost first**. Schema below. |
| `GetPointer` | `() → (d x, d y)` | Where the pointer really is. |
| `GetLayoutGeneration` | `() → u` | A counter that changes whenever monitors are added, removed or moved. Beeust uses it to notice a stale portal stream. |

### Window JSON
```json
{
  "app_id": "org.gnome.Nautilus.desktop",
  "app_name": "Files",
  "wm_class": "org.gnome.Nautilus",
  "title": "Downloads",
  "x": 120, "y": 80, "w": 1100, "h": 760,
  "focused": true,
  "minimized": false,
  "visible": true
}
```
- `app_id` is what the user's block list matches against (`blocked_apps` in `~/.config/beeust/config.toml`). Use the desktop-file id where the desktop knows it (GNOME: `Shell.App.get_id()`; KDE: the window's `desktopFileName` plus `.desktop`; X11: `_GTK_APPLICATION_ID`, then `WM_CLASS`, matched to an installed desktop file, else the class itself), so a block made on one desktop means the same app on another.
- `x, y, w, h` is the frame rectangle in desktop-global logical coordinates.
- `visible` is true only for windows the user could see now: not minimised, and on the current workspace.
- Only `focused` and the rectangles are used for enforcement, so they must be accurate. Beeust refuses clicks that land on a blocked window and keys while one has focus.

## Safety rules every provider must keep
1. **Fail dark.** If no `SetState` arrives for **30 seconds**, turn the glow off. If the bus client that last lit the glow leaves the bus, turn it off at once (watch its unique name).
2. **Click-through.** The glow, pill and hints never take input. Use an empty input region or shape.
3. **On top.** The glow is drawn above normal windows and fullscreen apps, on every monitor in the area.
4. **Truthful windows.** `GetWindows` must not leave windows out. A provider that can't see some windows (for example, other workspaces on a compositor that hides them) reports them with `visible: false`, never not at all.
5. **Name the trust level.** If the provider is an ordinary client rather than part of the compositor (KDE layer-shell, X11), other apps could draw over it or fake one. The provider documents that, and Beeust reports it in `screen_info`.

## Testing a provider
`crates/beeust-overlay/tests/kwin-headless.sh` is a full example: it runs a headless KWin, checks every method, both fail-dark rules and that forged KWin reports are refused, and saves screenshots. `tests/x11-headless.sh` does the same on Xvfb with Openbox, and also drives a full MCP session.

`beeust --border-test` prints the detected desktop and the window list, then shows the session glow for 4 s and the acting glow for 3 s. It sends no input. Run it in a nested or virtual session (`gnome-shell --devkit`, `kwin_wayland --virtual`, `Xvfb` plus a window manager), never on a desktop with real work open.
