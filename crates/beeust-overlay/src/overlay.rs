//! What the user sees on Wayland (KDE Plasma): a glowing border on each lit
//! monitor with a pill naming the agent's task, and a short caption where the
//! agent acts. All of it is drawn on layer-shell surfaces above every window,
//! including fullscreen ones, and none of it takes input. (X11: x11draw.rs.)

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, glib};
use crate::layer::{Edge, KeyboardMode, Layer, LayerShell};

use crate::Draw;
use crate::bus::Cmd;

pub const DEFAULT_COLOR: &str = "#8b5cf6";
pub const MAX_LABEL: usize = 80;
pub const HINT_MS: u64 = 1400;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Glow {
    Off,
    Session,
    Acting,
}

struct Screen {
    monitor: gdk::Monitor,
    window: gtk::Window,
    frame: gtk::Box,
    pill: gtk::Label,
}

struct State {
    glow: Glow,
    color: String,
    size: u32,
    label: String,
    /// Logical rectangle of the monitor to light; None = every monitor.
    area: Option<gdk::Rectangle>,
    screens: Vec<Screen>,
    css: gtk::CssProvider,
    hint: Option<(gtk::Window, glib::SourceId)>,
}

pub struct Overlay {
    state: Rc<RefCell<State>>,
}

impl Overlay {
    pub fn new() -> Self {
        let display = gdk::Display::default().expect("no display");
        let css = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 10);
        let state = Rc::new(RefCell::new(State {
            glow: Glow::Off,
            color: DEFAULT_COLOR.into(),
            size: 4,
            label: String::new(),
            area: None,
            screens: Vec::new(),
            css,
            hint: None,
        }));
        let me = Self { state };
        me.restyle();
        me.rebuild_screens();
        me
    }
}

impl Draw for Overlay {
    fn rebuild(&self) {
        self.rebuild_screens();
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
                let restyle = {
                    let mut s = self.state.borrow_mut();
                    let unchanged = s.glow == glow && s.color == color && s.size == size && s.label == label;
                    if unchanged {
                        return; // heartbeat: nothing to redraw
                    }
                    let restyle = s.color != color || s.size != size;
                    (s.glow, s.color, s.size, s.label) = (glow, color, size, label);
                    restyle
                };
                if restyle {
                    self.restyle();
                }
                if glow == Glow::Off {
                    self.state.borrow_mut().area = None;
                }
                self.refresh();
            }
            Cmd::Area { x, y, w, h } => {
                self.state.borrow_mut().area = (w > 0 && h > 0).then(|| gdk::Rectangle::new(x, y, w, h));
                self.refresh();
            }
            Cmd::Hint { x, y, text } => self.hint(x, y, &text),
        }
    }
}

impl Overlay {
    fn restyle(&self) {
        let s = self.state.borrow();
        let (c, n) = (&s.color, s.size);
        let ink = ink_on(c);
        s.css.load_from_string(&format!(
            "window.beeust-overlay {{ background: none; }}
             .beeust-frame {{ border: {n}px solid {c}; box-shadow: inset 0 0 {blur}px {c}; }}
             .beeust-frame.session {{ animation: beeust-pulse 1.6s ease-in-out infinite alternate; }}
             .beeust-frame.acting {{ opacity: 1; }}
             @keyframes beeust-pulse {{ from {{ opacity: 0.35; }} to {{ opacity: 0.8; }} }}
             .beeust-pill, .beeust-hint {{ background-color: alpha({c}, 0.92); color: {ink}; font-weight: bold;
                 border-radius: 999px; padding: 4px 12px; font-size: 12px; }}
             .beeust-hint {{ border-radius: 8px; padding: 5px 11px; }}",
            blur = n * 4,
        ));
    }

    /// One click-through layer surface per monitor, covering it edge to edge.
    fn rebuild_screens(&self) {
        let old = std::mem::take(&mut self.state.borrow_mut().screens);
        for s in old {
            s.window.destroy();
        }
        let display = gdk::Display::default().expect("no display");
        let monitors = display.monitors();
        let mut screens = Vec::new();
        for i in 0..monitors.n_items() {
            let Some(monitor) = monitors.item(i).and_downcast::<gdk::Monitor>() else { continue };
            let window = gtk::Window::builder().decorated(false).css_classes(["beeust-overlay"]).build();
            window.init_layer_shell();
            window.set_namespace(Some("beeust-glow"));
            window.set_layer(Layer::Overlay);
            window.set_keyboard_mode(KeyboardMode::None);
            window.set_exclusive_zone(-1);
            for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
                window.set_anchor(edge, true);
            }
            window.set_monitor(Some(&monitor));
            let overlay = gtk::Overlay::new();
            let frame = gtk::Box::builder().hexpand(true).vexpand(true).css_classes(["beeust-frame"]).build();
            overlay.set_child(Some(&frame));
            let pill = gtk::Label::builder()
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Start)
                .margin_top(10)
                .css_classes(["beeust-pill"])
                .build();
            overlay.add_overlay(&pill);
            window.set_child(Some(&overlay));
            click_through(&window);
            // Monitor moved or resized: Beeust needs to know too.
            let mon_state = Rc::downgrade(&self.state);
            monitor.connect_notify_local(Some("geometry"), move |_, _| {
                if let Some(state) = mon_state.upgrade() {
                    Overlay { state }.refresh();
                }
            });
            screens.push(Screen { monitor, window, frame, pill });
        }
        self.state.borrow_mut().screens = screens;
        self.refresh();
    }

    /// Show, hide and label the glow to match the current state.
    fn refresh(&self) {
        let s = self.state.borrow();
        for sc in &s.screens {
            let lit = s.glow != Glow::Off && s.area.is_none_or(|a| same_monitor(&sc.monitor.geometry(), &a));
            if !lit {
                sc.window.set_visible(false);
                continue;
            }
            sc.frame.set_css_classes(&["beeust-frame", if s.glow == Glow::Acting { "acting" } else { "session" }]);
            let what = if s.glow == Glow::Acting { "Agent in control" } else { "Agent session" };
            sc.pill.set_label(&if s.label.is_empty() { what.to_string() } else { format!("{what} · {}", s.label) });
            sc.window.set_visible(true);
        }
    }

    /// A caption below-right of (x, y), in desktop-global logical
    /// coordinates, kept on that point's monitor, gone after HINT_MS.
    fn hint(&self, x: f64, y: f64, text: &str) {
        if let Some((w, timer)) = self.state.borrow_mut().hint.take() {
            timer.remove();
            w.destroy();
        }
        if text.is_empty() {
            return;
        }
        let s = self.state.borrow();
        let (px, py) = (x.round() as i32, y.round() as i32);
        let Some(sc) = s.screens.iter().find(|sc| contains(&sc.monitor.geometry(), px, py)).or(s.screens.first()) else {
            return;
        };
        let g = sc.monitor.geometry();
        let window = gtk::Window::builder().decorated(false).css_classes(["beeust-overlay"]).build();
        window.init_layer_shell();
        window.set_namespace(Some("beeust-hint"));
        window.set_layer(Layer::Overlay);
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_exclusive_zone(-1);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Left, true);
        window.set_monitor(Some(&sc.monitor));
        let label = gtk::Label::builder().label(text).css_classes(["beeust-hint"]).build();
        window.set_child(Some(&label));
        // Clamp using the label's natural size so it stays on the monitor.
        let (_, nat_w, _, _) = label.measure(gtk::Orientation::Horizontal, -1);
        let (_, nat_h, _, _) = label.measure(gtk::Orientation::Vertical, nat_w);
        let lx = (px - g.x() + 18).clamp(4, (g.width() - nat_w - 4).max(4));
        let ly = (py - g.y() + 18).clamp(4, (g.height() - nat_h - 4).max(4));
        window.set_margin(Edge::Left, lx);
        window.set_margin(Edge::Top, ly);
        click_through(&window);
        window.set_visible(true);
        drop(s);
        let weak = Rc::downgrade(&self.state);
        let timer = glib::timeout_add_local_once(Duration::from_millis(HINT_MS), move || {
            if let Some(state) = weak.upgrade() {
                if let Some((w, _)) = state.borrow_mut().hint.take() {
                    w.destroy();
                }
            }
        });
        self.state.borrow_mut().hint = Some((window, timer));
    }
}

/// Never take a click: an empty input region on the surface, set again
/// whenever the surface is (re)created.
fn click_through(window: &gtk::Window) {
    let apply = |w: &gtk::Window| {
        if let Some(surface) = w.surface() {
            surface.set_input_region(Some(&gtk::cairo::Region::create()));
        }
    };
    window.connect_realize(move |w| apply(w));
    window.connect_map(move |w| apply(w));
}

pub fn valid_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

/// Black or white text, whichever reads better on `hex`.
pub fn ink_on(hex: &str) -> &'static str {
    let n = u32::from_str_radix(&hex[1..], 16).unwrap_or(0x8b5cf6);
    let lin = |v: u32| {
        let c = v as f64 / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let l = 0.2126 * lin((n >> 16) & 255) + 0.7152 * lin((n >> 8) & 255) + 0.0722 * lin(n & 255);
    if l > 0.4 { "#111111" } else { "#ffffff" }
}

fn contains(g: &gdk::Rectangle, x: i32, y: i32) -> bool {
    x >= g.x() && y >= g.y() && x < g.x() + g.width() && y < g.y() + g.height()
}

/// The area Beeust asks for is the monitor the portal shared; match it by
/// its centre so rounding in fractional scales doesn't miss it.
fn same_monitor(g: &gdk::Rectangle, area: &gdk::Rectangle) -> bool {
    contains(g, area.x() + area.width() / 2, area.y() + area.height() / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert!(valid_color("#8b5cf6") && !valid_color("red") && !valid_color("#12345") && !valid_color("#12345g"));
        assert_eq!(ink_on("#ffffff"), "#111111");
        assert_eq!(ink_on("#000000"), "#ffffff");
        assert_eq!(ink_on("#8b5cf6"), "#ffffff");
    }
}
