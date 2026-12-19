//! Windows and the pointer on X11, from the standard EWMH properties every
//! X11 window manager (Muffin, Xfwm, Marco, KWin/X11, Openbox…) maintains.

use std::collections::HashMap;

use anyhow::{Context, Result};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, Window};
use x11rb::rust_connection::RustConnection;

use crate::apps;
use crate::kwin::WindowInfo;

const ATOMS: &[&str] = &[
    "_NET_CLIENT_LIST_STACKING",
    "_NET_CLIENT_LIST",
    "_NET_ACTIVE_WINDOW",
    "_NET_CURRENT_DESKTOP",
    "_NET_WM_DESKTOP",
    "_NET_WM_STATE",
    "_NET_WM_STATE_HIDDEN",
    "_NET_WM_WINDOW_TYPE",
    "_NET_WM_WINDOW_TYPE_DOCK",
    "_NET_WM_WINDOW_TYPE_DESKTOP",
    "_NET_WM_NAME",
    "UTF8_STRING",
    "_NET_FRAME_EXTENTS",
    "_GTK_APPLICATION_ID",
];

pub struct Ewmh {
    conn: RustConnection,
    root: Window,
    atoms: HashMap<&'static str, u32>,
}

impl Ewmh {
    pub fn connect() -> Result<Self> {
        let (conn, screen) = x11rb::connect(None).context("can't connect to the X server")?;
        let root = conn.setup().roots[screen].root;
        let cookies: Vec<_> = ATOMS.iter().map(|a| conn.intern_atom(false, a.as_bytes())).collect::<Result<_, _>>()?;
        let mut atoms = HashMap::new();
        for (name, c) in ATOMS.iter().zip(cookies) {
            atoms.insert(*name, c.reply()?.atom);
        }
        Ok(Self { conn, root, atoms })
    }

    fn atom(&self, name: &str) -> u32 {
        self.atoms[name]
    }

    fn cardinals(&self, win: Window, prop: u32) -> Vec<u32> {
        self.conn
            .get_property(false, win, prop, AtomEnum::ANY, 0, 1024)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }

    fn text(&self, win: Window, prop: u32) -> String {
        self.conn
            .get_property(false, win, prop, AtomEnum::ANY, 0, 4096)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.value).into_owned())
            .unwrap_or_default()
    }

    pub fn pointer(&self) -> Result<(f64, f64)> {
        let p = self.conn.query_pointer(self.root)?.reply()?;
        Ok((p.root_x as f64, p.root_y as f64))
    }

    /// Windows, topmost first. Docks and the desktop are left out; windows on
    /// other workspaces and minimised ones are listed with `visible: false`.
    pub fn windows(&self) -> Result<Vec<WindowInfo>> {
        let mut list = self.cardinals(self.root, self.atom("_NET_CLIENT_LIST_STACKING"));
        if list.is_empty() {
            list = self.cardinals(self.root, self.atom("_NET_CLIENT_LIST"));
        }
        let active = self.cardinals(self.root, self.atom("_NET_ACTIVE_WINDOW")).first().copied().unwrap_or(0);
        let desk = self.cardinals(self.root, self.atom("_NET_CURRENT_DESKTOP")).first().copied();
        let skip = [self.atom("_NET_WM_WINDOW_TYPE_DOCK"), self.atom("_NET_WM_WINDOW_TYPE_DESKTOP")];
        let hidden = self.atom("_NET_WM_STATE_HIDDEN");

        let mut out = Vec::new();
        for &win in list.iter().rev() {
            let types = self.cardinals(win, self.atom("_NET_WM_WINDOW_TYPE"));
            if types.iter().any(|t| skip.contains(t)) {
                continue;
            }
            let Ok(geo) = self.conn.get_geometry(win).map_err(anyhow::Error::from).and_then(|c| Ok(c.reply()?)) else {
                continue; // closed while we looked
            };
            let Ok(pos) = self.conn.translate_coordinates(win, self.root, 0, 0).map_err(anyhow::Error::from).and_then(|c| Ok(c.reply()?)) else {
                continue;
            };
            let ext = self.cardinals(win, self.atom("_NET_FRAME_EXTENTS"));
            let (l, r, t, b) = match ext.as_slice() {
                [l, r, t, b, ..] => (*l as i32, *r as i32, *t as i32, *b as i32),
                _ => (0, 0, 0, 0),
            };
            let wm_desk = self.cardinals(win, self.atom("_NET_WM_DESKTOP")).first().copied();
            let on_desktop = match (wm_desk, desk) {
                (Some(0xFFFF_FFFF), _) | (None, _) | (_, None) => true,
                (Some(w), Some(d)) => w == d,
            };
            let minimized = self.cardinals(win, self.atom("_NET_WM_STATE")).contains(&hidden);
            let class = self.text(win, AtomEnum::WM_CLASS.into());
            let mut parts = class.split('\0');
            let (instance, class) = (parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
            let mut title = self.text(win, self.atom("_NET_WM_NAME"));
            if title.is_empty() {
                title = self.text(win, AtomEnum::WM_NAME.into());
            }
            let gtk_id = self.text(win, self.atom("_GTK_APPLICATION_ID"));
            let app_id = apps::resolve(&[&gtk_id, &class, &instance], &class);
            out.push(WindowInfo {
                app_name: apps::name(&app_id).unwrap_or_else(|| class.clone()),
                app_id,
                wm_class: class,
                title,
                x: pos.dst_x as i32 - l,
                y: pos.dst_y as i32 - t,
                w: geo.width as i32 + l + r,
                h: geo.height as i32 + t + b,
                focused: win == active,
                minimized,
                visible: !minimized && on_desktop,
            });
        }
        Ok(out)
    }
}
