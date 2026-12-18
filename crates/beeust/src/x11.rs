//! X11 desktop control (Cinnamon, Xfce, MATE, KDE on X11…): XTest for input,
//! GetImage for screenshots, RandR to pick the monitor. There is no system
//! consent dialog on X11, so the user allows it once in Beeust Settings
//! (`allow_x11`). Also note that on X11 any app can read the screen and fake
//! input, so the glow and block list are best-effort here.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use x11rb::connection::Connection as _;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{self, ConnectionExt as _, ImageFormat, ImageOrder};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use crate::desktop::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};

const SHIFT_L: u32 = 0xffe1;
/// After the last input, wait this long before a screenshot so apps repaint.
const SETTLE: Duration = Duration::from_millis(200);

/// How to type one keysym: which keycode, and whether Shift must be held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    code: u8,
    shift: bool,
}

pub struct X11 {
    conn: Arc<RustConnection>,
    root: xproto::Window,
    /// Logical = physical pixels on X11.
    pub size: (u32, u32),
    /// The chosen monitor in root-window coordinates.
    pub area: (i32, i32, i32, i32),
    keys: Mutex<Keymap>,
    last_input: Mutex<Instant>,
}

/// The keyboard map, plus keycodes we borrowed for characters the layout
/// doesn't have (restored on close).
struct Keymap {
    min: u8,
    per: u8,
    syms: Vec<u32>,
    borrowed: HashMap<u32, u8>,
    /// Keys pressed with Shift added by us, to release Shift with them.
    shifted: HashMap<u32, Key>,
}

impl X11 {
    pub async fn connect() -> Result<Self> {
        let cfg = beeust_config::Config::load()?;
        if !cfg.allow_x11 {
            bail!(
                "screen control isn't allowed on this X11 desktop yet. X11 has no system permission \
                 dialog, so Beeust asks in its own Settings app: open Beeust Settings and turn on \
                 \"Allow agents to control this X11 desktop\"."
            );
        }
        tokio::task::spawn_blocking(Self::connect_blocking).await?
    }

    fn connect_blocking() -> Result<Self> {
        let (conn, screen) = x11rb::connect(None).context("can't connect to the X server (is DISPLAY set?)")?;
        let root = conn.setup().roots[screen].root;
        let area = primary_monitor(&conn, root)?;
        let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let map = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
        Ok(Self {
            root,
            size: (area.2 as u32, area.3 as u32),
            area,
            keys: Mutex::new(Keymap {
                min,
                per: map.keysyms_per_keycode,
                syms: map.keysyms,
                borrowed: HashMap::new(),
                shifted: HashMap::new(),
            }),
            last_input: Mutex::new(Instant::now() - SETTLE),
            conn: Arc::new(conn),
        })
    }

    pub fn origin(&self) -> (i32, i32) {
        (self.area.0, self.area.1)
    }

    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<()> {
        self.conn.xtest_fake_input(kind, detail, x11rb::CURRENT_TIME, self.root, x, y, 0)?;
        self.conn.flush()?;
        *self.last_input.lock().unwrap() = Instant::now();
        Ok(())
    }

    pub async fn move_to(&self, x: f64, y: f64) -> Result<()> {
        let x = x.clamp(0.0, self.size.0 as f64 - 1.0).round() as i32 + self.area.0;
        let y = y.clamp(0.0, self.size.1 as f64 - 1.0).round() as i32 + self.area.1;
        self.fake(xproto::MOTION_NOTIFY_EVENT, 0, x as i16, y as i16)
    }

    pub async fn button(&self, button: i32, pressed: bool) -> Result<()> {
        let b = match button {
            BTN_LEFT => 1,
            BTN_MIDDLE => 2,
            BTN_RIGHT => 3,
            other => bail!("unsupported button {other:#x}"),
        };
        let kind = if pressed { xproto::BUTTON_PRESS_EVENT } else { xproto::BUTTON_RELEASE_EVENT };
        self.fake(kind, b, 0, 0)
    }

    /// Wheel clicks as X buttons: 4 up, 5 down, 6 left, 7 right.
    pub async fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        for (n, neg, pos) in [(dy, 4u8, 5u8), (dx, 6, 7)] {
            let b = if n < 0 { neg } else { pos };
            for _ in 0..n.unsigned_abs().min(50) {
                self.fake(xproto::BUTTON_PRESS_EVENT, b, 0, 0)?;
                self.fake(xproto::BUTTON_RELEASE_EVENT, b, 0, 0)?;
            }
        }
        Ok(())
    }

    /// Press or release a keysym, the way the RemoteDesktop portal does: find
    /// its key (adding Shift for the upper level), or borrow a spare keycode
    /// for characters the layout doesn't have (é, —, emoji).
    pub async fn keysym(&self, sym: u32, pressed: bool) -> Result<()> {
        let key = if pressed {
            let key = self.key_for(sym)?;
            if key.shift {
                self.keys.lock().unwrap().shifted.insert(sym, key);
                let shift = self.key_for(SHIFT_L)?;
                self.fake(xproto::KEY_PRESS_EVENT, shift.code, 0, 0)?;
            }
            key
        } else {
            // Bind first: a guard in the match scrutinee would live through
            // the arms, and key_for locks again.
            let shifted = self.keys.lock().unwrap().shifted.get(&sym).copied();
            match shifted {
                Some(k) => k,
                None => self.key_for(sym)?,
            }
        };
        let kind = if pressed { xproto::KEY_PRESS_EVENT } else { xproto::KEY_RELEASE_EVENT };
        self.fake(kind, key.code, 0, 0)?;
        let was_shifted = !pressed && self.keys.lock().unwrap().shifted.remove(&sym).is_some();
        if was_shifted {
            let shift = self.key_for(SHIFT_L)?;
            self.fake(xproto::KEY_RELEASE_EVENT, shift.code, 0, 0)?;
        }
        Ok(())
    }

    fn key_for(&self, sym: u32) -> Result<Key> {
        let mut km = self.keys.lock().unwrap();
        if let Some(k) = find(&km, sym) {
            return Ok(k);
        }
        if let Some(&code) = km.borrowed.get(&sym) {
            return Ok(Key { code, shift: false });
        }
        // Borrow a keycode with nothing on it, put the keysym on both levels.
        let per = km.per as usize;
        let spare = (0..km.syms.len() / per)
            .rev()
            .find(|&i| km.syms[i * per..(i + 1) * per].iter().all(|&s| s == 0))
            .ok_or_else(|| anyhow!("no spare keycode to type this character on this keyboard layout"))?;
        let code = km.min + spare as u8;
        let mut row = vec![0u32; per];
        row[0] = sym;
        if per > 1 {
            row[1] = sym;
        }
        self.conn.change_keyboard_mapping(1, code, km.per, &row)?.check()?;
        km.syms[spare * per..(spare + 1) * per].copy_from_slice(&row);
        km.borrowed.insert(sym, code);
        drop(km);
        // Let clients process MappingNotify before the key arrives.
        std::thread::sleep(Duration::from_millis(30));
        Ok(Key { code, shift: false })
    }

    /// The chosen monitor as RGB, after apps have had a moment to repaint.
    pub async fn frame_rgb(&self) -> Result<image::RgbImage> {
        let since = self.last_input.lock().unwrap().elapsed();
        if since < SETTLE {
            tokio::time::sleep(SETTLE - since).await;
        }
        let (conn, root, area) = (self.conn.clone(), self.root, self.area);
        tokio::task::spawn_blocking(move || grab(&conn, root, area)).await?
    }

    /// Give back the keycodes we borrowed.
    pub async fn close(&self) {
        let km = self.keys.lock().unwrap();
        let row = vec![0u32; km.per as usize];
        for &code in km.borrowed.values() {
            let _ = self.conn.change_keyboard_mapping(1, code, km.per, &row);
        }
        let _ = self.conn.flush();
    }
}

fn find(km: &Keymap, sym: u32) -> Option<Key> {
    let per = km.per as usize;
    let mut shifted = None;
    for (i, row) in km.syms.chunks(per).enumerate() {
        let code = km.min + i as u8;
        if row.first() == Some(&sym) {
            return Some(Key { code, shift: false });
        }
        if shifted.is_none() && row.get(1) == Some(&sym) {
            shifted = Some(Key { code, shift: true });
        }
    }
    shifted
}

/// The primary monitor (or the first one) in root coordinates.
fn primary_monitor(conn: &RustConnection, root: xproto::Window) -> Result<(i32, i32, i32, i32)> {
    let mons = conn.randr_get_monitors(root, true).ok().and_then(|c| c.reply().ok()).map(|r| r.monitors);
    if let Some(m) = mons.as_ref().and_then(|ms| ms.iter().find(|m| m.primary).or(ms.first())) {
        return Ok((m.x as i32, m.y as i32, m.width as i32, m.height as i32));
    }
    let g = conn.get_geometry(root)?.reply()?;
    Ok((0, 0, g.width as i32, g.height as i32))
}

fn grab(conn: &RustConnection, root: xproto::Window, (x, y, w, h): (i32, i32, i32, i32)) -> Result<image::RgbImage> {
    let img = conn.get_image(ImageFormat::Z_PIXMAP, root, x as i16, y as i16, w as u16, h as u16, !0)?.reply()?;
    let bpp = conn
        .setup()
        .pixmap_formats
        .iter()
        .find(|f| f.depth == img.depth)
        .map(|f| f.bits_per_pixel)
        .unwrap_or(0);
    if bpp != 32 || img.depth < 24 {
        bail!("unsupported screen format: depth {} at {bpp} bits per pixel", img.depth);
    }
    let lsb = conn.setup().image_byte_order == ImageOrder::LSB_FIRST;
    let (w, h) = (w as u32, h as u32);
    let mut out = image::RgbImage::new(w, h);
    for (i, px) in img.data.chunks_exact(4).take((w * h) as usize).enumerate() {
        let (r, g, b) = if lsb { (px[2], px[1], px[0]) } else { (px[1], px[2], px[3]) };
        out.put_pixel(i as u32 % w, i as u32 / w, image::Rgb([r, g, b]));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(rows: &[[u32; 2]]) -> Keymap {
        Keymap {
            min: 8,
            per: 2,
            syms: rows.iter().flatten().copied().collect(),
            borrowed: HashMap::new(),
            shifted: HashMap::new(),
        }
    }

    #[test]
    fn finds_plain_and_shifted_keys() {
        let km = map(&[[0, 0], ['a' as u32, 'A' as u32], ['1' as u32, '!' as u32]]);
        assert_eq!(find(&km, 'a' as u32), Some(Key { code: 9, shift: false }));
        assert_eq!(find(&km, 'A' as u32), Some(Key { code: 9, shift: true }));
        assert_eq!(find(&km, '!' as u32), Some(Key { code: 10, shift: true }));
        assert_eq!(find(&km, 0x10000e9), None);
    }
}
