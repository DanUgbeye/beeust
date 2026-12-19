//! gtk4-layer-shell, loaded at run time instead of linked.
//!
//! Linking it would make the package uninstallable where it isn't packaged
//! (Ubuntu 24.04 and so Linux Mint 22, openSUSE Leap 16, RHEL 10), though only
//! the Wayland (KDE) side needs it; X11 desktops don't. It can't simply be
//! dlopen()ed either: it hooks libwayland-client, so it has to be loaded
//! before it. So on Wayland [`preload`] re-runs this program once with
//! `LD_PRELOAD=libgtk4-layer-shell.so.0` (the method gtk4-layer-shell
//! documents for programs that can't control link order), and the functions
//! are then looked up by name.
//!
//! The API mirrors the parts of the `gtk4-layer-shell` crate overlay.rs uses.

use std::ffi::{CStr, c_int, c_void};
use std::sync::OnceLock;

use gtk::glib::translate::{IntoGlib as _, ToGlibPtr as _};
use gtk::{gdk, glib};

const LIB: &str = "libgtk4-layer-shell.so.0";
const MARK: &str = "BEEUST_OVERLAY_PRELOADED";

#[derive(Clone, Copy)]
#[repr(i32)]
pub enum Layer {
    Overlay = 3,
}

#[derive(Clone, Copy)]
#[repr(i32)]
pub enum Edge {
    Left = 0,
    Right = 1,
    Top = 2,
    Bottom = 3,
}

#[derive(Clone, Copy)]
#[repr(i32)]
pub enum KeyboardMode {
    None = 0,
}

type Win = *mut gtk::ffi::GtkWindow;

struct Api {
    is_supported: unsafe extern "C" fn() -> glib::ffi::gboolean,
    init_for_window: unsafe extern "C" fn(Win),
    set_namespace: unsafe extern "C" fn(Win, *const std::ffi::c_char),
    set_layer: unsafe extern "C" fn(Win, c_int),
    set_keyboard_mode: unsafe extern "C" fn(Win, c_int),
    set_exclusive_zone: unsafe extern "C" fn(Win, c_int),
    set_anchor: unsafe extern "C" fn(Win, c_int, glib::ffi::gboolean),
    set_margin: unsafe extern "C" fn(Win, c_int, c_int),
    set_monitor: unsafe extern "C" fn(Win, *mut gdk::ffi::GdkMonitor),
}

fn sym(name: &CStr) -> Option<*mut c_void> {
    // SAFETY: dlsym with RTLD_DEFAULT and a NUL-terminated name.
    let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!p.is_null()).then_some(p)
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        macro_rules! f {
            ($name:literal) => {
                // SAFETY: the symbol has this C signature in gtk4-layer-shell 1.x.
                unsafe { std::mem::transmute::<*mut c_void, _>(sym($name)?) }
            };
        }
        Some(Api {
            is_supported: f!(c"gtk_layer_is_supported"),
            init_for_window: f!(c"gtk_layer_init_for_window"),
            set_namespace: f!(c"gtk_layer_set_namespace"),
            set_layer: f!(c"gtk_layer_set_layer"),
            set_keyboard_mode: f!(c"gtk_layer_set_keyboard_mode"),
            set_exclusive_zone: f!(c"gtk_layer_set_exclusive_zone"),
            set_anchor: f!(c"gtk_layer_set_anchor"),
            set_margin: f!(c"gtk_layer_set_margin"),
            set_monitor: f!(c"gtk_layer_set_monitor"),
        })
    })
    .as_ref()
}

/// Make sure the library is loaded ahead of libwayland, re-running this
/// program once with it preloaded if not. Call first thing in main, before
/// any threads exist. Returns normally either way; [`is_supported`] says
/// whether it worked.
pub fn preload() {
    if sym(c"gtk_layer_is_supported").is_some() || std::env::var_os(MARK).is_some() {
        return;
    }
    // Not installed: don't restart (ld.so would only print a confusing
    // error); is_supported() will be false and main says what to install.
    // Loading it here is harmless: exec below replaces this process.
    let lib = std::ffi::CString::new(LIB).expect("no NUL");
    // SAFETY: dlopen with a NUL-terminated name.
    if unsafe { libc::dlopen(lib.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) }.is_null() {
        return;
    }
    let preload = match std::env::var("LD_PRELOAD") {
        Ok(p) if !p.is_empty() => format!("{LIB}:{p}"),
        _ => LIB.to_string(),
    };
    let Ok(exe) = std::env::current_exe() else { return };
    use std::os::unix::process::CommandExt as _;
    let err = std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .env("LD_PRELOAD", preload)
        .env(MARK, "1")
        .exec();
    eprintln!("beeust-overlay: couldn't restart with {LIB} preloaded: {err}");
}

/// The library is loaded and the compositor supports the protocol.
pub fn is_supported() -> bool {
    // SAFETY: plain query, valid once GTK is initialised.
    api().is_some_and(|a| unsafe { (a.is_supported)() } != 0)
}

pub trait LayerShell {
    fn init_layer_shell(&self);
    fn set_namespace(&self, ns: Option<&str>);
    fn set_layer(&self, layer: Layer);
    fn set_keyboard_mode(&self, mode: KeyboardMode);
    fn set_exclusive_zone(&self, zone: i32);
    fn set_anchor(&self, edge: Edge, on: bool);
    fn set_margin(&self, edge: Edge, px: i32);
    fn set_monitor(&self, monitor: Option<&gdk::Monitor>);
}

// Only called after is_supported() returned true, so api() is Some.
// SAFETY (all): `self` is a live GtkWindow; arguments are plain values.
impl LayerShell for gtk::Window {
    fn init_layer_shell(&self) {
        unsafe { (api().unwrap().init_for_window)(self.to_glib_none().0) }
    }
    fn set_namespace(&self, ns: Option<&str>) {
        let c = ns.map(|s| std::ffi::CString::new(s).unwrap_or_default());
        unsafe { (api().unwrap().set_namespace)(self.to_glib_none().0, c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())) }
    }
    fn set_layer(&self, layer: Layer) {
        unsafe { (api().unwrap().set_layer)(self.to_glib_none().0, layer as c_int) }
    }
    fn set_keyboard_mode(&self, mode: KeyboardMode) {
        unsafe { (api().unwrap().set_keyboard_mode)(self.to_glib_none().0, mode as c_int) }
    }
    fn set_exclusive_zone(&self, zone: i32) {
        unsafe { (api().unwrap().set_exclusive_zone)(self.to_glib_none().0, zone) }
    }
    fn set_anchor(&self, edge: Edge, on: bool) {
        unsafe { (api().unwrap().set_anchor)(self.to_glib_none().0, edge as c_int, on.into_glib()) }
    }
    fn set_margin(&self, edge: Edge, px: i32) {
        unsafe { (api().unwrap().set_margin)(self.to_glib_none().0, edge as c_int, px) }
    }
    fn set_monitor(&self, monitor: Option<&gdk::Monitor>) {
        unsafe { (api().unwrap().set_monitor)(self.to_glib_none().0, monitor.to_glib_none().0) }
    }
}
