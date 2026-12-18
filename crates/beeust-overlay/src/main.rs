//! beeust-overlay: Beeust's overlay provider for desktops other than GNOME:
//! KDE Plasma 6 on Wayland, and X11 desktops (Cinnamon, MATE, Xfce…). It
//! serves `org.beeust.Shell` (docs/shell-protocol.md) like the GNOME Shell
//! extension does: the screen glow and action hints (layer-shell surfaces on
//! Wayland, override-redirect windows on X11), and windows and the pointer
//! (from KWin on Plasma, from EWMH properties on X11).
//!
//! Trust note: on GNOME the glow is drawn by the compositor itself. Here it is
//! an ordinary (if always-on-top) client, so another app could in principle
//! draw over it or imitate it. Beeust reports this in `screen_info`.

mod apps;
mod bus;
mod ewmh;
mod kwin;
mod layer;
mod overlay;
mod x11draw;

use std::sync::Arc;

use std::sync::atomic::Ordering;

use beeust_config::platform::{Platform, Provider, SessionType};
use gtk::prelude::*;
use gtk::{gdk, glib};

/// Something that draws the glow and hints.
pub trait Draw {
    fn apply(&self, cmd: bus::Cmd);
    /// The monitors changed.
    fn rebuild(&self);
}

fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!(
            "beeust-overlay: draws Beeust's screen glow and reports windows on KDE Plasma (Wayland)\n\
             and X11 desktops. Started automatically with the desktop session; run it by hand to test. It exits if another\n\
             provider (such as the GNOME Shell extension) already serves org.beeust.Shell."
        );
        return;
    }
    let platform = Platform::detect();
    if platform.provider() != Provider::Overlay {
        // Started on a desktop it isn't for (GNOME has its extension; others
        // aren't supported yet): nothing to do.
        eprintln!("beeust-overlay: not needed on {platform}; exiting");
        return;
    }
    let x11 = platform.session == SessionType::X11;
    if !x11 {
        layer::preload();
    }
    if x11 {
        // SAFETY: no other threads exist yet.
        unsafe { std::env::set_var("GDK_BACKEND", "x11") };
    }
    if let Err(e) = gtk::init() {
        eprintln!("beeust-overlay: can't open the display: {e}");
        std::process::exit(1);
    }
    if !x11 && !layer::is_supported() {
        eprintln!(
            "beeust-overlay: can't draw the glow: gtk4-layer-shell isn't installed, or this desktop \
             doesn't support the layer-shell protocol (install libgtk4-layer-shell0 on Debian/Ubuntu, \
             gtk4-layer-shell on Fedora, openSUSE and Arch)"
        );
        std::process::exit(1);
    }

    let shared = Arc::new(bus::Shared::default());
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let bus_shared = shared.clone();
    std::thread::Builder::new()
        .name("dbus".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("tokio runtime");
            if let Err(e) = rt.block_on(bus::run(tx, bus_shared, x11)) {
                eprintln!("beeust-overlay: {e:#}");
                std::process::exit(1);
            }
        })
        .expect("spawn D-Bus thread");

    let drawer: std::rc::Rc<dyn Draw> = if x11 {
        match x11draw::X11Overlay::new() {
            Ok(d) => std::rc::Rc::new(d),
            Err(e) => {
                eprintln!("beeust-overlay: {e:#}");
                std::process::exit(1);
            }
        }
    } else {
        std::rc::Rc::new(overlay::Overlay::new())
    };
    // Monitors added, removed or rearranged: redraw, and tell Beeust its
    // coordinates may be stale.
    let monitors = gdk::Display::default().expect("no display").monitors();
    let weak = std::rc::Rc::downgrade(&drawer);
    monitors.connect_items_changed(move |_, _, _, _| {
        shared.layout_generation.fetch_add(1, Ordering::Relaxed);
        if let Some(d) = weak.upgrade() {
            d.rebuild();
        }
    });
    glib::spawn_future_local(async move {
        while let Some(cmd) = rx.recv().await {
            drawer.apply(cmd);
        }
    });
    glib::MainLoop::new(None, false).run();
}
