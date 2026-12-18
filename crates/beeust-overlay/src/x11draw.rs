//! What the user sees on X11: the same glow, pill and hints as on Wayland,
//! drawn with plain X11 windows. They're override-redirect (no window manager
//! frames or focus), take no input (an empty Shape input region), and are
//! raised above everything every second while lit. Without a compositor
//! there's no transparency, so the border is four solid strips and the pulse
//! is a change of shade rather than of opacity.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use gtk::{cairo, glib, pango};
use x11rb::connection::Connection as _;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    ChangeWindowAttributesAux, ClipOrdering, ConfigureWindowAux, ConnectionExt as _, CreateGCAux,
    CreateWindowAux, ImageFormat, ImageOrder, Pixmap, StackMode, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;

use crate::Draw;
use crate::bus::Cmd;
use crate::overlay::{DEFAULT_COLOR, HINT_MS, MAX_LABEL, ink_on, valid_color};

const TICK: Duration = Duration::from_millis(100);
/// Ticks per half pulse (1.6 s, as on Wayland).
const HALF_PULSE: u32 = 16;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Rect {
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Glow {
    Off,
    Session,
    Acting,
}

struct Screen {
    rect: Rect,
    strips: [Window; 4],
    pill: Window,
    pill_pix: Option<Pixmap>,
}

struct St {
    conn: RustConnection,
    root: Window,
    depth: u8,
    glow: Glow,
    color: String,
    size: u32,
    label: String,
    area: Option<Rect>,
    screens: Vec<Screen>,
    hint: Option<(Window, Pixmap, glib::SourceId)>,
    timer: Option<glib::SourceId>,
    phase: u32,
}

pub struct X11Overlay {
    st: Rc<RefCell<St>>,
}

impl X11Overlay {
    pub fn new() -> Result<Self> {
        let (conn, n) = x11rb::connect(None).context("can't connect to the X server")?;
        let screen = &conn.setup().roots[n];
        let (root, depth) = (screen.root, screen.root_depth);
        // Pixels are drawn as 32-bit 0x00RRGGBB words, as cairo lays them out.
        if depth != 24 || conn.setup().image_byte_order != ImageOrder::LSB_FIRST {
            bail!("unsupported X display (depth {depth}); the glow needs a 24-bit little-endian TrueColor screen");
        }
        conn.shape_query_version()?.reply().context("the X server lacks the SHAPE extension")?;
        let st = St {
            conn,
            root,
            depth,
            glow: Glow::Off,
            color: DEFAULT_COLOR.into(),
            size: 4,
            label: String::new(),
            area: None,
            screens: Vec::new(),
            hint: None,
            timer: None,
            phase: 0,
        };
        let me = Self { st: Rc::new(RefCell::new(st)) };
        me.rebuild();
        Ok(me)
    }
}

impl Draw for X11Overlay {
    fn rebuild(&self) {
        if let Err(e) = rebuild(&mut self.st.borrow_mut()) {
            eprintln!("beeust-overlay: can't set up the glow: {e:#}");
        }
        self.refresh();
    }

    fn apply(&self, cmd: Cmd) {
        match cmd {
            Cmd::State { state, color, size, label } => {
                let glow = match state {
                    1 => Glow::Session,
                    2 => Glow::Acting,
                    _ => Glow::Off,
                };
                let color = if valid_color(&color) { color } else { DEFAULT_COLOR.into() };
                let size = size.clamp(1, 32);
                let label: String = label.chars().take(MAX_LABEL).collect();
                {
                    let mut s = self.st.borrow_mut();
                    if s.glow == glow && s.color == color && s.size == size && s.label == label {
                        let _ = raise(&s); // heartbeat
                        return;
                    }
                    (s.glow, s.color, s.size, s.label) = (glow, color, size, label);
                    if glow == Glow::Off {
                        s.area = None;
                    }
                }
                self.refresh();
            }
            Cmd::Area { x, y, w, h } => {
                self.st.borrow_mut().area = (w > 0 && h > 0).then_some(Rect { x, y, w, h });
                self.refresh();
            }
            Cmd::Hint { x, y, text } => {
                if let Err(e) = self.hint(x, y, &text) {
                    eprintln!("beeust-overlay: can't show a hint: {e:#}");
                }
            }
        }
    }
}

impl X11Overlay {
    fn refresh(&self) {
        let lit = {
            let mut s = self.st.borrow_mut();
            if let Err(e) = refresh(&mut s) {
                eprintln!("beeust-overlay: can't draw the glow: {e:#}");
            }
            s.glow != Glow::Off
        };
        // The pulse and the keep-on-top run only while lit.
        let mut s = self.st.borrow_mut();
        if lit && s.timer.is_none() {
            let weak = Rc::downgrade(&self.st);
            s.timer = Some(glib::timeout_add_local(TICK, move || {
                let Some(st) = weak.upgrade() else { return glib::ControlFlow::Break };
                let _ = tick(&mut st.borrow_mut());
                glib::ControlFlow::Continue
            }));
        } else if !lit {
            if let Some(t) = s.timer.take() {
                t.remove();
            }
        }
    }

    /// A caption below-right of (x, y), in root-window pixels, kept on that
    /// point's monitor, gone after HINT_MS.
    fn hint(&self, x: f64, y: f64, text: &str) -> Result<()> {
        let mut s = self.st.borrow_mut();
        if let Some((w, pix, timer)) = s.hint.take() {
            timer.remove();
            s.conn.destroy_window(w)?;
            s.conn.free_pixmap(pix)?;
            s.conn.flush()?;
        }
        if text.is_empty() {
            return Ok(());
        }
        let (px, py) = (x.round() as i32, y.round() as i32);
        let Some(mon) = s.screens.iter().find(|sc| sc.rect.contains(px, py)).or(s.screens.first()).map(|sc| sc.rect)
        else {
            return Ok(());
        };
        let (pix, w, h) = render(&s, text, 5.0, 11.0)?;
        let lx = (px + 18).clamp(mon.x + 4, (mon.x + mon.w - w - 4).max(mon.x + 4));
        let ly = (py + 18).clamp(mon.y + 4, (mon.y + mon.h - h - 4).max(mon.y + 4));
        let win = make_window(&s, Rect { x: lx, y: ly, w, h }, 0)?;
        s.conn.change_window_attributes(win, &ChangeWindowAttributesAux::new().background_pixmap(pix))?;
        s.conn.map_window(win)?;
        s.conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        s.conn.flush()?;
        let weak = Rc::downgrade(&self.st);
        let timer = glib::timeout_add_local_once(Duration::from_millis(HINT_MS), move || {
            if let Some(st) = weak.upgrade() {
                let mut s = st.borrow_mut();
                if let Some((w, pix, _)) = s.hint.take() {
                    let _ = s.conn.destroy_window(w);
                    let _ = s.conn.free_pixmap(pix);
                    let _ = s.conn.flush();
                }
            }
        });
        s.hint = Some((win, pix, timer));
        Ok(())
    }
}

/// The monitors, from RandR; the whole root window if that fails.
fn monitors(s: &St) -> Vec<Rect> {
    let list = s
        .conn
        .randr_get_monitors(s.root, true)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| {
            r.monitors
                .iter()
                .map(|m| Rect { x: m.x as i32, y: m.y as i32, w: m.width as i32, h: m.height as i32 })
                .filter(|r| r.w > 0 && r.h > 0)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if !list.is_empty() {
        return list;
    }
    let screen = s.conn.setup().roots.iter().find(|r| r.root == s.root);
    screen
        .map(|r| vec![Rect { x: 0, y: 0, w: r.width_in_pixels as i32, h: r.height_in_pixels as i32 }])
        .unwrap_or_default()
}

/// An unmapped, override-redirect, click-through window.
fn make_window(s: &St, r: Rect, bg: u32) -> Result<Window> {
    let id = s.conn.generate_id()?;
    s.conn.create_window(
        0, // depth: copy from parent
        id,
        s.root,
        r.x as i16,
        r.y as i16,
        r.w.max(1) as u16,
        r.h.max(1) as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        0, // visual: copy from parent
        &CreateWindowAux::new().override_redirect(1).background_pixel(bg),
    )?;
    s.conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, id, 0, 0, &[])?;
    s.conn.change_property8(
        x11rb::protocol::xproto::PropMode::REPLACE,
        id,
        x11rb::protocol::xproto::AtomEnum::WM_NAME,
        x11rb::protocol::xproto::AtomEnum::STRING,
        b"beeust-glow",
    )?;
    Ok(id)
}

fn rebuild(s: &mut St) -> Result<()> {
    for sc in std::mem::take(&mut s.screens) {
        for w in sc.strips.iter().chain([&sc.pill]) {
            s.conn.destroy_window(*w)?;
        }
        if let Some(p) = sc.pill_pix {
            s.conn.free_pixmap(p)?;
        }
    }
    let mut screens = Vec::new();
    for rect in monitors(s) {
        let strips = [
            make_window(s, rect, 0)?,
            make_window(s, rect, 0)?,
            make_window(s, rect, 0)?,
            make_window(s, rect, 0)?,
        ];
        let pill = make_window(s, rect, 0)?;
        screens.push(Screen { rect, strips, pill, pill_pix: None });
    }
    s.screens = screens;
    s.conn.flush()?;
    Ok(())
}

fn refresh(s: &mut St) -> Result<()> {
    let label = {
        let what = if s.glow == Glow::Acting { "Agent in control" } else { "Agent session" };
        if s.label.is_empty() { what.to_string() } else { format!("{what} · {}", s.label) }
    };
    let n = s.size as i32;
    let bg = shade(s);
    for i in 0..s.screens.len() {
        let r = s.screens[i].rect;
        let lit = s.glow != Glow::Off && s.area.is_none_or(|a| r.contains(a.x + a.w / 2, a.y + a.h / 2));
        let (strips, pill, old_pix) = (s.screens[i].strips, s.screens[i].pill, s.screens[i].pill_pix.take());
        if let Some(p) = old_pix {
            s.conn.free_pixmap(p)?;
        }
        if !lit {
            for w in strips.iter().chain([&pill]) {
                s.conn.unmap_window(*w)?;
            }
            continue;
        }
        let rects = [
            Rect { x: r.x, y: r.y, w: r.w, h: n },
            Rect { x: r.x, y: r.y + r.h - n, w: r.w, h: n },
            Rect { x: r.x, y: r.y, w: n, h: r.h },
            Rect { x: r.x + r.w - n, y: r.y, w: n, h: r.h },
        ];
        for (w, g) in strips.iter().zip(rects) {
            place(s, *w, g)?;
            s.conn.change_window_attributes(*w, &ChangeWindowAttributesAux::new().background_pixel(bg))?;
            s.conn.clear_area(false, *w, 0, 0, 0, 0)?;
            s.conn.map_window(*w)?;
        }
        let (pix, pw, ph) = render(s, &label, 4.0, 12.0)?;
        place(s, pill, Rect { x: r.x + (r.w - pw) / 2, y: r.y + 10, w: pw, h: ph })?;
        s.conn.change_window_attributes(pill, &ChangeWindowAttributesAux::new().background_pixmap(pix))?;
        s.conn.clear_area(false, pill, 0, 0, 0, 0)?;
        s.conn.map_window(pill)?;
        s.screens[i].pill_pix = Some(pix);
    }
    raise(s)?;
    Ok(())
}

fn place(s: &St, w: Window, g: Rect) -> Result<()> {
    s.conn.configure_window(
        w,
        &ConfigureWindowAux::new().x(g.x).y(g.y).width(g.w.max(1) as u32).height(g.h.max(1) as u32),
    )?;
    Ok(())
}

/// Put the glow (and any hint) back on top: new windows and menus may have
/// been stacked above it since.
fn raise(s: &St) -> Result<()> {
    if s.glow != Glow::Off {
        for sc in &s.screens {
            for w in sc.strips.iter().chain([&sc.pill]) {
                s.conn.configure_window(*w, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
            }
        }
    }
    if let Some((w, _, _)) = &s.hint {
        s.conn.configure_window(*w, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
    }
    s.conn.flush()?;
    // Errors (a window gone with a monitor, say) arrive as events; drop them.
    while let Ok(Some(_)) = s.conn.poll_for_event() {}
    Ok(())
}

fn tick(s: &mut St) -> Result<()> {
    s.phase = s.phase.wrapping_add(1);
    if s.glow == Glow::Session {
        let bg = shade(s);
        for sc in &s.screens {
            for w in sc.strips {
                s.conn.change_window_attributes(w, &ChangeWindowAttributesAux::new().background_pixel(bg))?;
                s.conn.clear_area(false, w, 0, 0, 0, 0)?;
            }
        }
    }
    if s.phase % 10 == 0 {
        raise(s)?;
    } else {
        s.conn.flush()?;
    }
    Ok(())
}

/// The border colour now: full while acting; while only in session, pulsing
/// between 35% and 80% strength over a dark backdrop, like the Wayland glow.
fn shade(s: &St) -> u32 {
    let c = rgb(&s.color);
    if s.glow != Glow::Session {
        return c;
    }
    let p = s.phase % (2 * HALF_PULSE);
    let t = if p < HALF_PULSE { p } else { 2 * HALF_PULSE - p } as f64 / HALF_PULSE as f64;
    let a = 0.35 + 0.45 * t;
    let mix = |sh: u32| {
        let v = ((c >> sh) & 255) as f64;
        ((v * a + 24.0 * (1.0 - a)).round() as u32) << sh
    };
    mix(16) | mix(8) | mix(0)
}

fn rgb(hex: &str) -> u32 {
    u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x8b5cf6)
}

/// `text` in bold on the glow colour, padded, as a server-side pixmap.
fn render(s: &St, text: &str, pad_y: f64, pad_x: f64) -> Result<(Pixmap, i32, i32)> {
    let mut font = pango::FontDescription::from_string("Sans Bold");
    font.set_absolute_size(12.0 * pango::SCALE as f64);
    let layout_for = |cr: &cairo::Context| {
        let layout = pangocairo::functions::create_layout(cr);
        layout.set_font_description(Some(&font));
        layout.set_text(text);
        layout
    };
    let probe = cairo::ImageSurface::create(cairo::Format::Rgb24, 1, 1)?;
    let (tw, th) = layout_for(&cairo::Context::new(&probe)?).pixel_size();
    let (w, h) = ((tw as f64 + 2.0 * pad_x) as i32, (th as f64 + 2.0 * pad_y) as i32);

    let mut surface = cairo::ImageSurface::create(cairo::Format::Rgb24, w, h)?;
    {
        let cr = cairo::Context::new(&surface)?;
        let c = rgb(&s.color);
        let f = |sh: u32| ((c >> sh) & 255) as f64 / 255.0;
        cr.set_source_rgb(f(16), f(8), f(0));
        cr.paint()?;
        let ink = rgb(ink_on(&s.color));
        let g = |sh: u32| ((ink >> sh) & 255) as f64 / 255.0;
        cr.set_source_rgb(g(16), g(8), g(0));
        cr.move_to(pad_x, pad_y);
        pangocairo::functions::show_layout(&cr, &layout_for(&cr));
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.data()?;
    let mut rows = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h as usize {
        rows.extend_from_slice(&data[y * stride..y * stride + w as usize * 4]);
    }
    drop(data);

    let pix = s.conn.generate_id()?;
    s.conn.create_pixmap(s.depth, pix, s.root, w as u16, h as u16)?;
    let gc = s.conn.generate_id()?;
    s.conn.create_gc(gc, pix, &CreateGCAux::new())?;
    s.conn.put_image(ImageFormat::Z_PIXMAP, pix, gc, w as u16, h as u16, 0, 0, 0, s.depth, &rows)?;
    s.conn.free_gc(gc)?;
    Ok((pix, w, h))
}
