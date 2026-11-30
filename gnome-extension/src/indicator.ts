// Top-bar icon for Beeust: dim outline when idle, filled and tinted with the
// glow colour while an agent holds the screen. Its menu shows the status,
// an "Allow agents" switch and a shortcut to Beeust Settings.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Clutter from 'gi://Clutter';
import St from 'gi://St';
import Shell from 'gi://Shell';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';

const SETTINGS_APP = 'dev.beeust.Settings.desktop';

const CHIP_STYLE = 'border-radius: 999px; padding: 4px; transition-duration: 300ms;';

// Colours from design/beeust-settings.pen.
const ACCENT = '#8B5CF6';
const ACCENT_SOFT = '#3A2F55';
const ACCENT_INK = '#C4B5FD';
const SWITCH_OFF = '#545459';
const BUTTON = 'rgba(255,255,255,0.13)';
const BUTTON_HOVER = 'rgba(255,255,255,0.2)';
const DANGER = '#FF7B63';
const DANGER_SOFT = '#432B27';
const DANGER_SOFT_HOVER = '#54342F';
const INK_DIM = '#B4B4BA';

/** A full-width button for the menu: icon + bold label on a rounded fill. */
function menuButton(icon: string, text: string, bg: string, bgHover: string, fg: string, iconFg: string): St.Button {
    const box = new St.BoxLayout({style: 'spacing: 8px;', x_align: Clutter.ActorAlign.CENTER});
    box.add_child(new St.Icon({icon_name: icon, icon_size: 14, style: `color: ${iconFg};`, y_align: Clutter.ActorAlign.CENTER}));
    box.add_child(new St.Label({text, style: `font-size: 13px; font-weight: bold; color: ${fg};`, y_align: Clutter.ActorAlign.CENTER}));
    const style = (c: string) => `background-color: ${c}; border-radius: 8px; padding: 8px 12px;`;
    const button = new St.Button({child: box, x_expand: true, can_focus: true, track_hover: true, style: style(bg)});
    button.connect('notify::hover', () => { button.style = style(button.hover ? bgHover : bg); });
    return button;
}

/** A row of the menu that holds our own widgets (no highlight of its own). */
function plainItem(child: Clutter.Actor): PopupMenu.PopupBaseMenuItem {
    const item = new PopupMenu.PopupBaseMenuItem({reactive: false, can_focus: false});
    item.add_child(child);
    return item;
}

export interface IndicatorState {
    /** An agent session is active (pulsing or acting). */
    active: boolean;
    acting: boolean;
    color: string;
    task: string;
}

/** Text/icon colour that reads on top of `hex` (#RRGGBB): dark on light colours, white otherwise. */
export function inkOn(hex: string): string {
    const n = parseInt(hex.slice(1), 16);
    const lum = (0.2126 * ((n >> 16) & 255) + 0.7152 * ((n >> 8) & 255) + 0.0722 * (n & 255)) / 255;
    return lum > 0.6 ? '#222226' : 'white';
}

export const CONFIG_PATH = GLib.build_filenamev([GLib.get_user_config_dir(), 'beeust', 'config.toml']);

/** Read one boolean from Beeust's config.toml (top-level key); `fallback` if absent. */
export function configFlag(key: string, fallback: boolean): boolean {
    try {
        const [ok, bytes] = GLib.file_get_contents(CONFIG_PATH);
        if (!ok)
            return fallback;
        const m = new RegExp(`^\\s*${key}\\s*=\\s*(true|false)\\b`, 'm').exec(new TextDecoder().decode(bytes));
        return m ? m[1] === 'true' : fallback;
    } catch {
        return fallback; // no config yet: defaults
    }
}

function configPaused(): boolean {
    return configFlag('paused', false);
}

/** Ask the running session to end, through the Settings app's headless flag
 * (the same path as "End session now" in the top-bar menu). */
export function requestEndSession(): void {
    const exe = Shell.AppSystem.get_default().lookup_app(SETTINGS_APP)?.get_app_info()?.get_executable();
    if (!exe) {
        Main.notify('Beeust', 'Beeust Settings isn\'t installed (dev.beeust.Settings.desktop).');
        return;
    }
    try {
        Gio.Subprocess.new([exe, '--end-session'], Gio.SubprocessFlags.NONE);
    } catch (e) {
        Main.notify('Beeust', `Couldn't end the session: ${e}`);
    }
}

export class BeeustIndicator {
    private _button: PanelMenu.Button;
    private _icon: St.Icon;
    private _iconChip: St.Bin;
    private _idleIcon: Gio.Icon;
    private _activeIcon: Gio.Icon;
    private _statusTile: St.Bin;
    private _statusIcon: St.Icon;
    private _statusTitle: St.Label;
    private _statusSub: St.Label;
    private _allowTrack!: St.Widget;
    private _allowKnob!: St.Widget;
    private _allowOn = true;
    private _end!: PopupMenu.PopupBaseMenuItem;
    private _state: IndicatorState = {active: false, acting: false, color: '#8B5CF6', task: ''};
    private _activeSince = 0;

    constructor(dir: Gio.File) {
        this._idleIcon = new Gio.FileIcon({file: dir.get_child('icons').get_child('beeust-idle-symbolic.svg')});
        this._activeIcon = new Gio.FileIcon({file: dir.get_child('icons').get_child('beeust-active-symbolic.svg')});

        this._button = new PanelMenu.Button(0.0, 'Beeust', false);
        // Keep the button tight around the icon: 4 px of button padding plus
        // the chip's 4 px a side. The stock 'system-status-icon' class is
        // left off because it adds 6 px a side of its own.
        this._button.style = '-natural-hpadding: 4px; -minimum-hpadding: 4px;';
        this._icon = new St.Icon({gicon: this._idleIcon, icon_size: 16});
        // A small solid "pill" behind the icon while actually acting — the
        // same highlighted-toolbar-icon look Chrome gives an active extension —
        // kept separate from the dimmer, merely-pulsing "session, idle" look.
        this._iconChip = new St.Bin({child: this._icon, y_align: Clutter.ActorAlign.CENTER, style: CHIP_STYLE});
        this._button.add_child(this._iconChip);

        const menu = this._button.menu as PopupMenu.PopupMenu;
        // One width for every state: the status text changes length (idle,
        // paused, agent in control) and would otherwise resize the menu.
        menu.box.style = 'width: 320px;';

        // Status header: icon tile, title and subtitle (as designed).
        const status = new PopupMenu.PopupBaseMenuItem({reactive: false, can_focus: false});
        const row = new St.BoxLayout({style: 'spacing: 12px; padding: 4px 0;', x_expand: true});
        this._statusIcon = new St.Icon({gicon: this._idleIcon, icon_size: 16});
        this._statusTile = new St.Bin({child: this._statusIcon, width: 32, height: 32, y_align: Clutter.ActorAlign.CENTER});
        const words = new St.BoxLayout({vertical: true, style: 'spacing: 2px;', y_align: Clutter.ActorAlign.CENTER});
        this._statusTitle = new St.Label({style: 'font-weight: bold; font-size: 14px; color: white;'});
        this._statusSub = new St.Label({style: 'font-size: 12px;'});
        words.add_child(this._statusTitle);
        words.add_child(this._statusSub);
        row.add_child(this._statusTile);
        row.add_child(words);
        status.add_child(row);
        menu.addMenuItem(status);

        const end = menuButton('media-playback-stop-symbolic', 'End session now', DANGER_SOFT, DANGER_SOFT_HOVER, DANGER, DANGER);
        end.connect('clicked', () => {
            menu.close();
            this._runSettings('--end-session');
        });
        this._end = plainItem(end);
        menu.addMenuItem(this._end);
        menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());

        // "Allow agents" with the design's small switch: a 36×20 track and
        // a 16 px knob that slides. The whole row toggles it.
        // The track is a plain St.Widget, so its child is placed by x/y
        // inside a fixed 36×20 box: the knob can't push the row around.
        this._allowKnob = new St.Widget({
            x: 2, y: 2, width: 16, height: 16, style: 'background-color: white; border-radius: 8px;',
        });
        this._allowTrack = new St.Widget({
            width: 36, height: 20, x_expand: false, y_expand: false,
            x_align: Clutter.ActorAlign.END, y_align: Clutter.ActorAlign.CENTER,
            clip_to_allocation: true,
        });
        this._allowTrack.add_child(this._allowKnob);
        const allowRow = new St.BoxLayout({style: 'spacing: 10px;', x_expand: true});
        allowRow.add_child(new St.Label({
            text: 'Allow agents to use this computer', style: 'font-size: 14px; color: white;',
            x_expand: true, y_align: Clutter.ActorAlign.CENTER,
        }));
        allowRow.add_child(this._allowTrack);
        const allow = new St.Button({child: allowRow, x_expand: true, can_focus: true, style: 'padding: 4px 0;'});
        allow.connect('clicked', () => {
            this._setAllow(!this._allowOn, true);
            this._runSettings(this._allowOn ? '--resume' : '--pause');
        });
        menu.addMenuItem(plainItem(allow));
        menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());

        const footer = new St.BoxLayout({style: 'spacing: 8px; padding-top: 2px;', x_expand: true});
        const settings = menuButton('emblem-system-symbolic', 'Settings', BUTTON, BUTTON_HOVER, 'white', 'white');
        settings.connect('clicked', () => {
            menu.close();
            this._settingsApp()?.activate();
        });
        const quit = menuButton('system-shutdown-symbolic', 'Quit', BUTTON, BUTTON_HOVER, 'white', 'white');
        quit.connect('clicked', () => {
            menu.close();
            this._runSettings('--quit');
        });
        (footer.layout_manager as Clutter.BoxLayout).homogeneous = true; // equal halves
        footer.add_child(settings);
        footer.add_child(quit);
        menu.addMenuItem(plainItem(footer));
        this._setAllow(!configPaused(), false);

        // Re-read the pause switch each time the menu opens (Settings may have changed it).
        menu.connect('open-state-changed', (_m, isOpen: boolean) => {
            if (isOpen) {
                this._syncAllow();
                this._renderStatus(); // refresh the session timer
            }
            return undefined;
        });

        this.update(this._state);
        Main.panel.addToStatusArea('beeust', this._button);
    }

    update(s: IndicatorState): void {
        if (s.active && !this._state.active)
            this._activeSince = GLib.get_monotonic_time();
        this._state = s;
        this._icon.gicon = s.active ? this._activeIcon : this._idleIcon;
        this._icon.style = 'transition-duration: 300ms;' + `color: ${s.active ? (s.acting ? inkOn(s.color) : s.color) : 'white'};`;
        this._iconChip.style = CHIP_STYLE +
            (s.acting ? `background-color: ${s.color};` : '');
        this._end.visible = s.active;
        this._renderStatus();
    }

    private _renderStatus(): void {
        const s = this._state;
        const paused = configPaused();
        this._statusIcon.gicon = s.active ? this._activeIcon : this._idleIcon;
        this._statusTile.style = 'border-radius: 8px;' + (s.active
            ? `background-color: ${s.color}; color: ${inkOn(s.color)};`
            : `background-color: ${ACCENT_SOFT}; color: ${ACCENT_INK};`);
        this._statusTitle.text = s.active
            ? (s.acting ? 'Agent in control' : 'Agent session')
            : (paused ? 'Agents are paused' : 'No agent is using the screen');
        let sub: string;
        if (s.active) {
            const secs = Math.floor((GLib.get_monotonic_time() - this._activeSince) / 1e6);
            const time = `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, '0')}`;
            sub = s.task ? `${s.task} · ${time}` : time;
        } else {
            sub = paused ? 'Turn on the switch below to allow them again' : 'Agents can start a session when needed';
        }
        this._statusSub.text = sub;
        this._statusSub.style = 'font-size: 12px;' + (s.active ? 'color: #C4B5FD;' : `color: ${INK_DIM};`);
    }

    /** Re-read settings changed elsewhere (Beeust Settings, the CLI). */
    syncFromConfig(): void {
        this._syncAllow();
    }

    destroy(): void {
        this._button.destroy();
    }

    private _syncAllow(): void {
        this._setAllow(!configPaused(), (this._button.menu as PopupMenu.PopupMenu).isOpen);
        this._renderStatus();
    }

    private _setAllow(on: boolean, animate: boolean): void {
        this._allowOn = on;
        this._allowTrack.style = `width: 36px; height: 20px; border-radius: 10px; background-color: ${on ? ACCENT : SWITCH_OFF};`;
        const x = on ? 18 : 2;
        this._allowKnob.remove_all_transitions();
        if (animate)
            this._allowKnob.ease({x, duration: 150, mode: Clutter.AnimationMode.EASE_OUT_QUAD});
        else
            this._allowKnob.x = x;
    }

    private _settingsApp(): Shell.App | null {
        const app = Shell.AppSystem.get_default().lookup_app(SETTINGS_APP);
        if (!app)
            Main.notify('Beeust', 'Beeust Settings isn\'t installed (dev.beeust.Settings.desktop).');
        return app;
    }

    /** Flip the pause setting through the Settings app's headless flags. */
    private _runSettings(flag: string): void {
        const exe = this._settingsApp()?.get_app_info()?.get_executable();
        if (!exe) {
            this._syncAllow();
            return;
        }
        try {
            const proc = Gio.Subprocess.new([exe, flag], Gio.SubprocessFlags.NONE);
            proc.wait_check_async(null, () => this._syncAllow());
        } catch (e) {
            Main.notify('Beeust', `Couldn't change the setting: ${e}`);
            this._syncAllow();
        }
    }
}
