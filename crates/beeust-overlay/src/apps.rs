//! Installed apps, for turning window classes into desktop-file ids (the form
//! GNOME reports, `org.gnome.TextEditor.desktop`), so a block list made on one
//! desktop means the same apps on another.

use gtk::gio;
use gtk::gio::prelude::AppInfoExt as _;

/// The desktop-file id for the first candidate (GTK app id, WM class, WM
/// instance…) that matches an installed app, or `fallback` if none does.
pub fn resolve(candidates: &[&str], fallback: &str) -> String {
    let apps = gio::AppInfo::all();
    let ids: Vec<String> = apps.iter().filter_map(|a| a.id().map(|s| s.to_string())).collect();
    for c in candidates.iter().map(|c| c.trim()).filter(|c| !c.is_empty()) {
        let want = if c.ends_with(".desktop") { c.to_string() } else { format!("{c}.desktop") };
        if let Some(id) = ids.iter().find(|id| id.eq_ignore_ascii_case(&want)) {
            return id.clone();
        }
    }
    // Otherwise the app whose command is the window's instance name
    // (`xterm` → `xterm` → `debian-xterm.desktop`).
    for c in candidates.iter().map(|c| c.trim()).filter(|c| !c.is_empty()) {
        let found = apps.iter().find(|a| {
            a.executable().file_name().is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(c))
        });
        if let Some(id) = found.and_then(|a| a.id()) {
            return id.to_string();
        }
    }
    fallback.trim().to_string()
}

/// The app's name from its desktop file ("Text Editor"), if it has one.
pub fn name(app_id: &str) -> Option<String> {
    if !app_id.ends_with(".desktop") {
        return None;
    }
    gio::AppInfo::all().into_iter().find(|a| a.id().as_deref() == Some(app_id)).map(|a| a.name().to_string())
}
