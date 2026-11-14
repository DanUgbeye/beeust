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
    private _allow: PopupMenu.PopupSwitchMenuItem;
    private _end: PopupMenu.PopupImageMenuItem;
    private _syncing = false;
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

        // Status header: icon tile, title and subtitle (as designed).
        const status = new PopupMenu.PopupBaseMenuItem({reactive: false, can_focus: false});
        const row = new St.BoxLayout({style: 'spacing: 12px; padding: 4px 0;', x_expand: true});
        this._statusIcon = new St.Icon({gicon: this._idleIcon, icon_size: 16});
        this._statusTile = new St.Bin({child: this._statusIcon, width: 32, height: 32, y_align: Clutter.ActorAlign.CENTER});
        const words = new St.BoxLayout({vertical: true, style: 'spacing: 2px;', y_align: Clutter.ActorAlign.CENTER});
        this._statusTitle = new St.Label({style: 'font-weight: bold; font-size: 14px;'});
        this._statusSub = new St.Label({style: 'font-size: 12px;'});
        words.add_child(this._statusTitle);
        words.add_child(this._statusSub);
        row.add_child(this._statusTile);
        row.add_child(words);
        status.add_child(row);
        menu.addMenuItem(status);

        this._end = new PopupMenu.PopupImageMenuItem('End session now', 'media-playback-stop-symbolic');
        this._end.style = 'color: #FF7B63;';
        this._end.connect('activate', () => this._runSettings('--end-session'));
        menu.addMenuItem(this._end);
        menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());

        this._allow = new PopupMenu.PopupSwitchMenuItem('Allow agents to use this computer', !configPaused());
        this._allow.connect('toggled', (_item, on: boolean) => {
            if (!this._syncing)
                this._runSettings(on ? '--resume' : '--pause');
        });
        menu.addMenuItem(this._allow);

        const open = new PopupMenu.PopupImageMenuItem('Beeust Settings…', 'emblem-system-symbolic');
        open.connect('activate', () => this._settingsApp()?.activate());
        menu.addMenuItem(open);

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
        this._icon.style = 'transition-duration: 300ms;' + (s.active ? `color: ${s.acting ? inkOn(s.color) : s.color};` : '');
        this._icon.opacity = s.active ? 255 : 170;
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
            : 'background-color: rgba(255,255,255,0.08);');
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
        this._statusSub.style = 'font-size: 12px;' + (s.active ? 'color: #C4B5FD;' : 'opacity: 0.7;');
    }

    /** Re-read settings changed elsewhere (Beeust Settings, the CLI). */
    syncFromConfig(): void {
        this._syncAllow();
    }

    destroy(): void {
        this._button.destroy();
    }

    private _syncAllow(): void {
        this._syncing = true;
        this._allow.setToggleState(!configPaused());
        this._syncing = false;
        this._renderStatus();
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
