// Beeust GNOME Shell extension.
// - Lights the screen edges with a soft glow while an agent session is active:
//   a slow pulse while the agent is between steps, steady and brighter while it acts.
// - Exposes window info (app id, geometry, focus, stacking) so Beeust can
//   enforce the block list. Wayland apps can't see this; only the Shell can.
//
// D-Bus: name org.beeust.Shell, path /org/beeust/Shell, interface org.beeust.Shell

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';
import Shell from 'gi://Shell';
import Clutter from 'gi://Clutter';
import Graphene from 'gi://Graphene';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import {BeeustIndicator, CONFIG_PATH, configFlag, IndicatorState, inkOn, requestEndSession} from './indicator.js';

const IFACE = `
<node>
  <interface name="org.beeust.Shell">
    <method name="SetState">
      <arg type="u" direction="in" name="state"/>
      <arg type="s" direction="in" name="color"/>
      <arg type="u" direction="in" name="size"/>
      <arg type="s" direction="in" name="label"/>
    </method>
    <method name="GetWindows">
      <arg type="s" direction="out" name="json"/>
    </method>
    <method name="GetPointer">
      <arg type="d" direction="out" name="x"/>
      <arg type="d" direction="out" name="y"/>
    </method>
    <method name="ShowHint">
      <arg type="d" direction="in" name="x"/>
      <arg type="d" direction="in" name="y"/>
      <arg type="s" direction="in" name="text"/>
    </method>
    <method name="GetLayoutGeneration">
      <arg type="u" direction="out" name="generation"/>
    </method>
    <method name="SetArea">
      <arg type="i" direction="in" name="x"/>
      <arg type="i" direction="in" name="y"/>
      <arg type="i" direction="in" name="w"/>
      <arg type="i" direction="in" name="h"/>
    </method>
    <property name="Version" type="u" access="read"/>
  </interface>
</node>`;

/** How long the action tooltip near the cursor stays up, like Claude Desktop's
 * own computer-use caption. */
const HINT_MS = 1400;
/** Glow brightness (0–255) at the two ends of the between-actions pulse. */
const PULSE_HIGH = 150;
const PULSE_LOW = 70;
/** Brightening for an action, and easing back down after one. */
const GLOW_SHIFT_MS = 450;
const GLOW_SETTLE_MS = 1200;

/** Mirrors `GlowState` in the Rust server. */
enum GlowState {
    Off = 0,
    /** An agent session is running but between actions. */
    Session = 1,
    /** The agent is acting right now. */
    Acting = 2,
}

const DEFAULT_COLOR = '#8B5CF6';
const COLOR_RE = /^#[0-9a-fA-F]{6}$/;
/** Fail-safe: go dark if Beeust stops sending state/heartbeats for this long. */
const WATCHDOG_SECS = 30;
const PREFIX: Record<GlowState, string> = {
    [GlowState.Off]: '',
    [GlowState.Session]: 'Agent session',
    [GlowState.Acting]: 'Agent in control',
};
const MAX_LABEL = 80;

/** Shape returned by GetWindows; mirrored by `ShellWindow` in the Rust server. */
interface WindowInfo {
    app_id: string;
    app_name: string;
    wm_class: string;
    title: string;
    x: number;
    y: number;
    w: number;
    h: number;
    focused: boolean;
    minimized: boolean;
    visible: boolean;
}

function rgba(hex: string, alpha: number): string {
    const n = parseInt(hex.slice(1), 16);
    return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${alpha})`;
}

/** `hex` darkened toward black by `k` (1 = unchanged), as #RRGGBB. */
function shade(hex: string, k: number): string {
    const n = parseInt(hex.slice(1), 16);
    const ch = (v: number) => Math.round(v * k).toString(16).padStart(2, '0');
    return `#${ch((n >> 16) & 255)}${ch((n >> 8) & 255)}${ch(n & 255)}`;
}

interface MonitorOverlay {
    monitor: {x: number; y: number; width: number; height: number};
    glow: St.Widget;
    pill: St.BoxLayout;
    text: St.Label;
}

export default class BeeustExtension extends Extension {
    private _overlays: MonitorOverlay[] = [];
    private _state = GlowState.Off;
    private _color = DEFAULT_COLOR;
    private _size = 6;
    private _label = '';
    /** The screen the agent was given (logical); null lights every screen. */
    private _area: {x: number; y: number; w: number; h: number} | null = null;
    private _dbus: Gio.DBusExportedObject | null = null;
    private _nameId = 0;
    private _monitorsId = 0;
    /** Bumped whenever monitors are added, removed or rearranged, so Beeust
     * can tell its screen-share stream and offsets have gone stale. */
    private _layoutGeneration = 0;
    private _watchId = 0;
    private _watchedOwner = '';
    private _watchdogId = 0;
    private _indicator: BeeustIndicator | null = null;
    private _lastIndicatorState: IndicatorState = {active: false, acting: false, color: DEFAULT_COLOR, task: ''};
    private _configMonitor: Gio.FileMonitor | null = null;
    /** The cursor-following action caption (e.g. "Left click") and its ripple. */
    private _hintLabel: St.Label | null = null;
    private _hintTimeoutId = 0;
    /** Timer that keeps the caption next to the pointer while it shows. */
    private _hintFollowId = 0;
    /** Where the user dragged the pill to, per monitor; kept until the session ends. */
    private _pillPos = new Map<string, {x: number; y: number}>();

    enable(): void {
        this._overlays = [];
        this._state = GlowState.Off;
        this._dbus = Gio.DBusExportedObject.wrapJSObject(IFACE, this);
        this._dbus.export(Gio.DBus.session, '/org/beeust/Shell');
        this._nameId = Gio.bus_own_name_on_connection(
            Gio.DBus.session, 'org.beeust.Shell', Gio.BusNameOwnerFlags.REPLACE, null, null);
        this._monitorsId = Main.layoutManager.connect('monitors-changed', () => {
            this._layoutGeneration++;
            this._build();
        });
        this._syncIndicator();
        this._configMonitor = Gio.File.new_for_path(CONFIG_PATH).monitor_file(Gio.FileMonitorFlags.NONE, null);
        this._configMonitor.connect('changed', () => this._syncIndicator());
    }

    /** Show or hide the top-bar icon per `show_topbar_icon` (and "Quit"), and refresh its menu. */
    private _syncIndicator(): void {
        const want = configFlag('show_topbar_icon', true) && !configFlag('quit', false);
        if (want && !this._indicator) {
            this._indicator = new BeeustIndicator(this.dir);
            this._indicator.update(this._lastIndicatorState);
        } else if (!want && this._indicator) {
            this._indicator.destroy();
            this._indicator = null;
        }
        this._indicator?.syncFromConfig();
    }

    disable(): void {
        Main.layoutManager.disconnect(this._monitorsId);
        this._stopWatching();
        Gio.bus_unown_name(this._nameId);
        this._dbus?.unexport();
        this._dbus = null;
        this._clear();
        this._configMonitor?.cancel();
        this._configMonitor = null;
        this._indicator?.destroy();
        this._indicator = null;
        if (this._hintTimeoutId)
            GLib.source_remove(this._hintTimeoutId);
        this._hintTimeoutId = 0;
        this._stopHintFollow();
        this._hintLabel?.destroy();
        this._hintLabel = null;
    }

    // ---- D-Bus interface (invoked by wrapJSObject) ----

    get Version(): number {
        return 4;
    }

    GetLayoutGeneration(): number {
        return this._layoutGeneration;
    }

    // Async form so we learn which bus client lit the screen.
    SetStateAsync(params: [number, string, number, string], invocation: Gio.DBusMethodInvocation): void {
        const [state, color, size, label] = params;
        const next = state in GlowState ? state as GlowState : GlowState.Off;
        if (next === GlowState.Off) {
            this._stopWatching();
        } else {
            this._watchOwner(invocation.get_sender() ?? '');
            this._armWatchdog();
        }
        this._apply(next, COLOR_RE.test(color) ? color : DEFAULT_COLOR, Math.max(1, Math.min(size, 32)),
            label.slice(0, MAX_LABEL));
        invocation.return_value(null);
    }

    /** A short caption near the cursor saying what the agent is doing right
     * now (the same idea as Claude Desktop's own computer-use overlay), plus
     * a small ripple at the exact point so the cursor's target is unambiguous.
     * `x`/`y` are logical (monitor-space) coordinates, same as pointer motion. */
    GetPointer(): [number, number] {
        const [x, y] = global.get_pointer();
        return [x, y];
    }

    private _stopHintFollow(): void {
        if (this._hintFollowId)
            GLib.source_remove(this._hintFollowId);
        this._hintFollowId = 0;
    }

    /** Where the caption goes for a pointer at (x, y): below-right of the tip,
     * kept inside the shared screen (or the pointer's own monitor if none). */
    private _hintPosition(x: number, y: number, w: number, h: number): [number, number] {
        const shared = this._area ? this._glowMonitors()[0] : undefined;
        const m = shared ?? Main.layoutManager.monitors.find(
            m => x >= m.x && x < m.x + m.width && y >= m.y && y < m.y + m.height) ?? Main.layoutManager.monitors[0];
        let lx = x + 18, ly = y + 18;
        if (m) {
            lx = Math.max(m.x + 4, Math.min(lx, m.x + m.width - w - 4));
            ly = Math.max(m.y + 4, Math.min(ly, m.y + m.height - h - 4));
        }
        return [lx, ly];
    }

    ShowHint(x: number, y: number, text: string): void {
        this._stopHintFollow();
        if (this._hintTimeoutId) {
            GLib.source_remove(this._hintTimeoutId);
            this._hintTimeoutId = 0;
        }
        this._hintLabel?.destroy();
        this._hintLabel = null;

        const color = this._color;
        const ring = new St.Widget({
            reactive: false, width: 16, height: 16,
            style: `border-radius: 999px; border: 2px solid ${rgba(color, 0.9)};`,
            pivot_point: new Graphene.Point({x: 0.5, y: 0.5}),
        });
        ring.set_position(x - 8, y - 8);
        ring.set_scale(0.3, 0.3);
        Main.uiGroup.add_child(ring);
        Main.uiGroup.set_child_above_sibling(ring, null);
        ring.ease({
            scaleX: 1.8, scaleY: 1.8, opacity: 0, duration: 450,
            mode: Clutter.AnimationMode.EASE_OUT_QUAD, onComplete: () => ring.destroy(),
        });

        if (!text)
            return;
        const label = new St.Label({
            reactive: false, text, opacity: 0,
            style: `background-color: ${rgba(color, 0.92)}; color: ${inkOn(color)}; font-size: 12px; font-weight: bold;` +
                   'padding: 5px 11px; border-radius: 8px;',
        });
        Main.uiGroup.add_child(label);
        Main.uiGroup.set_child_above_sibling(label, null);
        // Offset below-right of the cursor tip, nudged back onto the monitor
        // if that would run off its right/bottom edge.
        const [, natWidth] = label.get_preferred_width(-1);
        const [, natHeight] = label.get_preferred_height(-1);
        const [lx, ly] = this._hintPosition(x, y, natWidth, natHeight);
        label.set_position(lx, ly);
        // Follow the real pointer (about one frame behind) until the hint ends.
        this._hintFollowId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 16, () => {
            if (this._hintLabel !== label)
                return GLib.SOURCE_REMOVE;
            const [px, py] = global.get_pointer();
            const [fx, fy] = this._hintPosition(px, py, natWidth, natHeight);
            label.set_position(fx, fy);
            return GLib.SOURCE_CONTINUE;
        });
        label.ease({opacity: 255, duration: 120, mode: Clutter.AnimationMode.EASE_OUT_QUAD});
        this._hintLabel = label;
        this._hintTimeoutId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, HINT_MS, () => {
            this._hintTimeoutId = 0;
            this._stopHintFollow();
            label.ease({
                opacity: 0, duration: 220, mode: Clutter.AnimationMode.EASE_OUT_QUAD,
                onComplete: () => {
                    label.destroy();
                    if (this._hintLabel === label)
                        this._hintLabel = null;
                },
            });
            return GLib.SOURCE_REMOVE;
        });
    }

    GetWindows(): string {
        const tracker = Shell.WindowTracker.get_default();
        const ws = global.workspace_manager.get_active_workspace();
        const wins = global.display
            .sort_windows_by_stacking(global.get_window_actors()
                .map(a => a.meta_window)
                .filter((w): w is NonNullable<typeof w> => w !== null))
            .reverse(); // topmost first
        const info: WindowInfo[] = wins.map(w => {
            const r = w.get_frame_rect();
            const app = tracker.get_window_app(w);
            return {
                app_id: app?.get_id() ?? '',
                app_name: app?.get_name() ?? '',
                wm_class: w.get_wm_class() ?? '',
                title: w.get_title() ?? '',
                x: r.x, y: r.y, w: r.width, h: r.height,
                focused: w.has_focus(),
                minimized: w.minimized,
                visible: !w.minimized && w.located_on_workspace(ws),
            };
        });
        return JSON.stringify(info);
    }

    // ---- fail-safes ----

    private _off(): void {
        this._stopWatching();
        this._apply(GlowState.Off, this._color, this._size, '');
        if (this._hintTimeoutId)
            GLib.source_remove(this._hintTimeoutId);
        this._hintTimeoutId = 0;
        this._stopHintFollow();
        this._hintLabel?.destroy();
        this._hintLabel = null;
    }

    /** Go dark as soon as the Beeust process that lit the screen exits. */
    private _watchOwner(owner: string): void {
        if (!owner || owner === this._watchedOwner)
            return;
        this._unwatchName();
        this._watchedOwner = owner;
        this._watchId = Gio.bus_watch_name_on_connection(
            Gio.DBus.session, owner, Gio.BusNameWatcherFlags.NONE, null, () => this._off());
    }

    private _armWatchdog(): void {
        if (this._watchdogId)
            GLib.source_remove(this._watchdogId);
        this._watchdogId = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, WATCHDOG_SECS, () => {
            this._watchdogId = 0;
            this._off();
            return GLib.SOURCE_REMOVE;
        });
    }

    private _unwatchName(): void {
        if (this._watchId)
            Gio.bus_unwatch_name(this._watchId);
        this._watchId = 0;
        this._watchedOwner = '';
    }

    private _stopWatching(): void {
        this._unwatchName();
        if (this._watchdogId)
            GLib.source_remove(this._watchdogId);
        this._watchdogId = 0;
    }

    // ---- overlay ----

    private _apply(state: GlowState, color: string, size: number, label: string): void {
        const styleChanged = color !== this._color || size !== this._size;
        if (state === this._state && !styleChanged && label === this._label)
            return; // heartbeat: nothing to redraw
        this._label = label;
        this._lastIndicatorState = {
            active: state !== GlowState.Off,
            acting: state === GlowState.Acting,
            color,
            task: label,
        };
        this._indicator?.update(this._lastIndicatorState);
        const wasOff = this._state === GlowState.Off;
        this._state = state;
        this._color = color;
        this._size = size;
        if (state === GlowState.Off) {
            this._area = null;
            this._pillPos.clear();
            this._fadeOut();
            return;
        }
        if (wasOff || styleChanged || this._overlays.length === 0)
            this._build();
        this._animate();
    }

    private _clear(): void {
        for (const o of this._overlays) {
            o.glow.destroy();
            o.pill.destroy();
        }
        this._overlays = [];
    }

    SetArea(x: number, y: number, w: number, h: number): void {
        this._area = w > 0 && h > 0 ? {x, y, w, h} : null;
        if (this._state !== GlowState.Off) {
            this._build();
            this._animate();
        }
    }

    /** Monitors to light: those whose centre lies in the shared area, or all
     * of them if there's no area or it matches none (never go unlit). */
    private _glowMonitors() {
        const all = Main.layoutManager.monitors;
        const a = this._area;
        if (!a)
            return all;
        const hit = all.filter(m => {
            const cx = m.x + m.width / 2, cy = m.y + m.height / 2;
            return cx >= a.x && cx < a.x + a.w && cy >= a.y && cy < a.y + a.h;
        });
        return hit.length > 0 ? hit : all;
    }

    private _build(): void {
        this._clear();
        if (this._state === GlowState.Off)
            return;
        const c = this._color, s = this._size;
        for (const m of this._glowMonitors()) {
            // Edge glow: a hairline plus four gradient strips that fade to
            // transparent toward the centre. Only the edges are tinted (an
            // inset box-shadow spread across the whole monitor). Click-through.
            const glow = new St.Widget({
                reactive: false,
                x: m.x, y: m.y, width: m.width, height: m.height,
                opacity: 0,
                style: `border: 1px solid ${rgba(c, 0.6)};`,
            });
            const depth = Math.max(12, Math.min(s * 8, 160));
            const strip = (x: number, y: number, w: number, h: number, dir: string, inward: boolean) =>
                glow.add_child(new St.Widget({
                    reactive: false, x, y, width: w, height: h,
                    style: `background-gradient-direction: ${dir};` +
                           `background-gradient-start: ${inward ? rgba(c, 0.5) : rgba(c, 0)};` +
                           `background-gradient-end: ${inward ? rgba(c, 0) : rgba(c, 0.5)};`,
                }));
            strip(0, 0, m.width, depth, 'vertical', true); // top
            strip(0, m.height - depth, m.width, depth, 'vertical', false); // bottom
            strip(0, 0, depth, m.height, 'horizontal', true); // left
            strip(m.width - depth, 0, depth, m.height, 'horizontal', false); // right
            const bg = shade(c, 0.8), ink = inkOn(bg);
            // Solid (not see-through) glow colour, deepened a little so the
            // text keeps its contrast over any screen content. Reactive so it
            // can be dragged out of the way; the glow itself stays click-through.
            const pill = new St.BoxLayout({
                reactive: true,
                opacity: 0,
                style: `background-color: ${bg}; color: ${ink};` +
                       'padding: 4px 5px 4px 16px; border-radius: 999px; spacing: 10px;' +
                       `box-shadow: 0 4px 18px rgba(0, 0, 0, 0.35), 0 0 14px ${rgba(c, 0.45)};`,
            });
            const text = new St.Label({
                style: 'font-size: 13px; font-weight: 600; letter-spacing: 0.2px;',
                y_align: Clutter.ActorAlign.CENTER,
            });
            const stopBg = rgba(ink === 'white' ? '#000000' : '#FFFFFF', 0.22);
            const stop = new St.Button({
                label: 'Stop', can_focus: true, reactive: true,
                style: `background-color: ${stopBg}; color: ${ink}; font-size: 12px; font-weight: bold;` +
                       'padding: 4px 12px; border-radius: 999px;',
            });
            stop.connect('clicked', () => requestEndSession());
            pill.add_child(text);
            pill.add_child(stop);
            this._makeDraggable(pill, m);
            Main.uiGroup.add_child(glow);
            Main.uiGroup.add_child(pill);
            Main.uiGroup.set_child_above_sibling(glow, null);
            Main.uiGroup.set_child_above_sibling(pill, null);
            this._overlays.push({monitor: m, glow, pill, text});
        }
    }

    /** Let the user drag the pill anywhere on its monitor (grab it by the
     * text or padding; the Stop button keeps its own clicks). */
    private _makeDraggable(pill: St.BoxLayout, m: MonitorOverlay['monitor']): void {
        const key = `${m.x},${m.y}`;
        let grab: Clutter.Grab | null = null;
        let dx = 0, dy = 0;
        const end = () => {
            grab?.dismiss();
            grab = null;
        };
        pill.connect('button-press-event', (_a, ev: Clutter.Event) => {
            if (ev.get_button() !== 1)
                return Clutter.EVENT_PROPAGATE;
            const [px, py] = ev.get_coords();
            dx = px - pill.x;
            dy = py - pill.y;
            pill.remove_all_transitions(); // stop a slide in progress
            grab = global.stage.grab(pill);
            return Clutter.EVENT_STOP;
        });
        pill.connect('motion-event', (_a, ev: Clutter.Event) => {
            if (!grab)
                return Clutter.EVENT_PROPAGATE;
            const [px, py] = ev.get_coords();
            const x = Math.max(m.x, Math.min(px - dx, m.x + m.width - pill.width));
            const y = Math.max(m.y, Math.min(py - dy, m.y + m.height - pill.height));
            pill.set_position(x, y);
            this._pillPos.set(key, {x, y});
            return Clutter.EVENT_STOP;
        });
        pill.connect('button-release-event', () => {
            if (!grab)
                return Clutter.EVENT_PROPAGATE;
            end();
            return Clutter.EVENT_STOP;
        });
        pill.connect('destroy', end);
    }

    private _animate(): void {
        const acting = this._state === GlowState.Acting;
        for (const {monitor: m, glow, pill, text} of this._overlays) {
            const esc = (t: string) => GLib.markup_escape_text(t, -1);
            const task = this._label
                ? `<span alpha="70%">   ·   </span>${esc(this._label)}`
                : '';
            text.clutter_text.set_markup(`●   <b>${esc(PREFIX[this._state])}</b>${task}`);
            if (m) {
                const [, natWidth] = pill.get_preferred_width(-1);
                const moved = this._pillPos.get(`${m.x},${m.y}`);
                let x = m.x + Math.floor((m.width - natWidth) / 2);
                // A floating pill, clear of the screen edge. On the primary
                // monitor it sits just under the top bar so it never covers
                // the clock.
                let y = m.y + (m === Main.layoutManager.primaryMonitor ? Main.panel.height + 8 : 12);
                if (moved) {
                    // The user put it somewhere: keep it there (the text can
                    // grow, so only pull it back if it would run off-screen).
                    x = Math.max(m.x, Math.min(moved.x, m.x + m.width - natWidth));
                    y = moved.y;
                    pill.remove_all_transitions();
                    pill.set_position(x, y);
                } else if (pill.opacity === 0) {
                    pill.set_position(x, y);
                } else {
                    // The label changes width with the state: slide to the new
                    // centre instead of jumping.
                    pill.ease({x, y, duration: GLOW_SHIFT_MS, mode: Clutter.AnimationMode.EASE_IN_OUT_SINE});
                }
            }
            // Stops the pulse where it is; every change below then eases
            // from that brightness, so nothing snaps.
            glow.remove_all_transitions();
            pill.ease({opacity: 255, duration: 200, mode: Clutter.AnimationMode.EASE_OUT_QUAD});
            if (acting) {
                // Steady while acting, so screenshots aren't waiting on our animation.
                glow.ease({opacity: 255, duration: GLOW_SHIFT_MS, mode: Clutter.AnimationMode.EASE_IN_OUT_SINE});
            } else {
                // Between actions: settle down to the top of a slow breathing
                // pulse, which then carries on from there.
                const fromBright = glow.opacity > PULSE_HIGH;
                glow.ease({
                    opacity: PULSE_HIGH,
                    duration: fromBright ? GLOW_SETTLE_MS : GLOW_SHIFT_MS,
                    mode: Clutter.AnimationMode.EASE_IN_OUT_SINE,
                    onComplete: () => {
                        if (this._state !== GlowState.Session)
                            return;
                        glow.ease({
                            opacity: PULSE_LOW, duration: 1800, mode: Clutter.AnimationMode.EASE_IN_OUT_SINE,
                            repeatCount: -1, autoReverse: true,
                        });
                    },
                });
            }
        }
    }

    private _fadeOut(): void {
        const overlays = this._overlays;
        this._overlays = [];
        for (const {glow, pill} of overlays) {
            glow.remove_all_transitions();
            pill.ease({opacity: 0, duration: 250, mode: Clutter.AnimationMode.EASE_OUT_QUAD,
                onComplete: () => pill.destroy()});
            glow.ease({opacity: 0, duration: 400, mode: Clutter.AnimationMode.EASE_OUT_QUAD,
                onComplete: () => glow.destroy()});
        }
    }
}
