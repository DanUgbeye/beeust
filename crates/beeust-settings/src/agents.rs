//! "Agent apps": connect Beeust to AI tools (MCP server + usage skill).
//! Drives the `beeust` binary next to this app (`beeust status --json`,
//! `beeust install|uninstall --only <id>`) on a worker thread.

use std::path::PathBuf;
use std::rc::Rc;
use std::process::Command;

use adw::prelude::*;
use gtk::{gio, glib};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
struct Harness {
    id: String,
    name: String,
    installed: bool,
    /// "registered" | "other-path" | "missing" | "error"
    mcp: String,
    mcp_detail: String,
    skill: bool,
    config: String,
    skill_path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Report {
    server: String,
    harnesses: Vec<Harness>,
}

/// The MCP server binary installed alongside this app.
fn beeust_bin() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("beeust")))
        .unwrap_or_else(|| PathBuf::from("beeust"))
}

/// Run `beeust <args>` off the main thread; Ok(stdout) or Err(message).
async fn beeust(args: Vec<&'static str>, only: Option<String>) -> Result<String, String> {
    let bin = beeust_bin();
    gio::spawn_blocking(move || {
        let mut cmd = Command::new(&bin);
        cmd.args(&args);
        if let Some(id) = only {
            cmd.args(["--only", &id]);
        }
        match cmd.output() {
            Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).into_owned()),
            Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_owned()),
            Err(e) => Err(format!("couldn't run {}: {e}", bin.display())),
        }
    })
    .await
    .unwrap_or_else(|_| Err("worker thread panicked".into()))
}

fn connected(h: &Harness) -> bool {
    h.mcp == "registered" && (h.skill || h.skill_path.is_none())
}


/// Desktop entries whose icon represents each harness (first installed wins).
fn desktop_ids(id: &str) -> &'static [&'static str] {
    match id {
        "claude-code" => &["com.anthropic.Claude.desktop", "claude-desktop.desktop"],
        "codex" => &["chatgpt.desktop", "codex.desktop"],
        "cursor" => &["cursor.desktop", "co.anysphere.cursor.desktop"],
        "gemini" => &["gemini.desktop", "com.google.gemini.desktop"],
        "opencode" => &["ai.opencode.desktop.desktop", "opencode-desktop.desktop"],
        "vscode" => &["code_code.desktop", "code.desktop", "com.visualstudio.code.desktop"],
        _ => &[],
    }
}

/// Fallback when the tool has no installed app (e.g. a CLI-only install).
fn fallback_icon(id: &str) -> &'static str {
    match id {
        "gemini" | "codex" | "opencode" | "claude-code" => "utilities-terminal-symbolic",
        _ => "application-x-executable-symbolic",
    }
}

/// The tool's real app icon from its installed desktop entry, if any.
fn app_icon(id: &str) -> Option<gio::Icon> {
    let apps = gio::AppInfo::all();
    desktop_ids(id)
        .iter()
        .find_map(|want| apps.iter().find(|a| a.id().as_deref() == Some(*want)).and_then(|a| a.icon()))
}

fn status_markup(h: &Harness) -> String {
    let (colour, text) = if !h.installed {
        ("#8A8A92", "Not installed")
    } else {
        match (h.mcp.as_str(), h.skill || h.skill_path.is_none()) {
            ("registered", true) => ("#57E389", "Connected"),
            ("registered", false) => ("#F8E45C", "Skill missing"),
            ("other-path", _) => ("#F8E45C", "Uses another Beeust"),
            ("error", _) => ("#FF7B63", "Couldn't check"),
            _ => ("#B4B4BA", "Not connected"),
        }
    };
    let detail = match h.mcp.as_str() {
        "other-path" | "error" => h.mcp_detail.clone(),
        _ => h.config.replace(&std::env::var("HOME").unwrap_or_default(), "~"),
    };
    format!(
        "<span foreground=\"{colour}\" weight=\"bold\">● {text}</span>  {}",
        glib::markup_escape_text(&detail)
    )
}

/// The Agent apps section body, plus its "Connect all" header button.
/// `report(connected, installed)` is called after every check.
pub fn body(toasts: &adw::ToastOverlay, report: Rc<dyn Fn(usize, usize)>) -> (gtk::Box, gtk::Button) {
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    let list = crate::ui::rows();
    body.append(&list);
    let foot = gtk::Box::builder().spacing(8).margin_start(16).margin_end(10).margin_top(6).margin_bottom(6).build();
    let server = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::Middle).selectable(true).css_classes(["bs-mono"]).build();
    let refresh = gtk::Button::builder().icon_name("view-refresh-symbolic").tooltip_text("Check again").css_classes(["flat", "circular", "bs-refresh"]).valign(gtk::Align::Center).build();
    foot.append(&server);
    foot.append(&refresh);
    body.append(&foot);
    let all = gtk::Button::builder().label("Connect all").build();

    let ui = Ui { list, server, all: all.clone(), refresh: refresh.clone(), toasts: toasts.clone(), report };
    ui.reload();
    refresh.connect_clicked(glib::clone!(#[strong] ui, move |_| ui.reload()));
    all.connect_clicked(glib::clone!(#[strong] ui, move |_| ui.run(true, None)));
    (body, all)
}

#[derive(Clone)]
struct Ui {
    list: gtk::ListBox,
    server: gtk::Label,
    all: gtk::Button,
    refresh: gtk::Button,
    toasts: adw::ToastOverlay,
    report: Rc<dyn Fn(usize, usize)>,
}

impl Ui {
    fn busy(&self, busy: bool) {
        // Spin the refresh icon while a check or change is running.
        if busy { self.refresh.add_css_class("spinning") } else { self.refresh.remove_css_class("spinning") }
        self.all.set_sensitive(!busy);
        self.list.set_sensitive(!busy);
    }

    fn reload(&self) {
        self.busy(true);
        let ui = self.clone();
        let started = std::time::Instant::now();
        glib::spawn_future_local(async move {
            match beeust(vec!["status", "--json"], None).await.and_then(|out| {
                serde_json::from_str::<Report>(&out).map_err(|e| format!("unexpected status output: {e}"))
            }) {
                Ok(r) => ui.render(r),
                Err(e) => {
                    ui.list.remove_all();
                    ui.list.append(&adw::ActionRow::builder().title("Couldn't check agent apps").subtitle(&e).build());
                }
            }
            // Keep the spinner visible long enough to read as "working".
            let min = std::time::Duration::from_millis(700);
            if let Some(rest) = min.checked_sub(started.elapsed()) {
                glib::timeout_future(rest).await;
            }
            ui.busy(false);
        });
    }

    fn render(&self, r: Report) {
        self.list.remove_all();
        self.server.set_label(&r.server.replace(&std::env::var("HOME").unwrap_or_default(), "~"));
        let installed = r.harnesses.iter().filter(|h| h.installed).count();
        let ok = r.harnesses.iter().filter(|h| h.installed && connected(h)).count();
        (self.report)(ok, installed);
        self.all.set_sensitive(ok < installed);
        for h in r.harnesses {
            let row = adw::ActionRow::builder().title(&h.name).subtitle(status_markup(&h)).use_markup(true).build();
            row.set_sensitive(h.installed);
            let image = match app_icon(&h.id) {
                Some(icon) => gtk::Image::builder().gicon(&icon).pixel_size(32).build(),
                None => {
                    let i = gtk::Image::builder().icon_name(fallback_icon(&h.id)).build();
                    i.add_css_class("bs-app-fallback");
                    i
                }
            };
            image.set_valign(gtk::Align::Center);
            image.set_halign(gtk::Align::Center);
            let tile = gtk::Box::builder().css_classes(["bs-app-tile"]).valign(gtk::Align::Center).hexpand(false).homogeneous(true).build();
            tile.append(&image);
            row.add_prefix(&tile);
            if let Some(p) = &h.skill_path {
                row.set_tooltip_text(Some(&format!("Config: {}\nSkill: {p}", h.config)));
            }
            let switch = gtk::Switch::builder().valign(gtk::Align::Center).active(connected(&h)).sensitive(h.installed).build();
            let ui = self.clone();
            let id = h.id.clone();
            switch.connect_state_set(move |_, on| {
                ui.run(on, Some(id.clone()));
                glib::Propagation::Stop // redrawn from the real state afterwards
            });
            row.add_suffix(&switch);
            row.set_activatable_widget(Some(&switch));
            self.list.append(&row);
        }
    }
    /// Install (connect) or uninstall (disconnect) for one harness or all.
    fn run(&self, connect: bool, only: Option<String>) {
        self.busy(true);
        let ui = self.clone();
        glib::spawn_future_local(async move {
            let verb = if connect { "install" } else { "uninstall" };
            let msg = match beeust(vec![verb], only.clone()).await {
                Ok(out) => {
                    let problems: Vec<_> = out.lines().filter(|l| l.contains('✗')).map(str::trim).collect();
                    if problems.is_empty() {
                        match (connect, only.is_some()) {
                            (true, true) => "Connected. Restart that app to pick up Beeust.".to_owned(),
                            (true, false) => "Connected all. Restart your agent apps to pick up Beeust.".to_owned(),
                            (false, _) => "Disconnected.".to_owned(),
                        }
                    } else {
                        problems.join("\n")
                    }
                }
                Err(e) => e,
            };
            ui.toasts.add_toast(adw::Toast::builder().title(msg).timeout(6).build());
            ui.reload();
        });
    }
}
