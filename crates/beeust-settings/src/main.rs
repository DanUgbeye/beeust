//! Beeust Settings: a small GTK4/libadwaita app for the Beeust MCP server.
//! Layout (design/beeust-settings.pen): a pinned status card, then one
//! collapsible card per section. Every change is written to
//! ~/.config/beeust/config.toml immediately; the server re-reads it on each
//! tool call.

mod agents;
mod onboarding;
mod sections;
mod status;
mod ui;

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use beeust_config::{Config, config_path};
use gtk::glib;

use ui::{Ctx, Section, section_card};

const APP_ID: &str = "dev.beeust.Settings";
/// Extra space between the floating status card and the first section (on
/// top of the column spacing), so its shadow doesn't sit on the section.
const CARD_GAP: i32 = 12;
/// The window's width; the height is fitted to the content when it opens.
const WIDTH: i32 = 620;

fn main() -> glib::ExitCode {
    // Headless switches used by the top-bar menu.
    match std::env::args().nth(1).as_deref() {
        Some(flag @ ("--pause" | "--resume")) => {
            let mut cfg = Config::load().unwrap_or_default();
            cfg.paused = flag == "--pause";
            return exit(cfg.save());
        }
        // "Quit" in the top-bar menu: stop everything and hide the icon.
        // Agents stay paused until the user allows them again.
        Some("--quit") => {
            let mut cfg = Config::load().unwrap_or_default();
            cfg.paused = true;
            cfg.quit = true;
            let saved = cfg.save();
            let _ = beeust_config::request_end_session();
            return exit(saved);
        }
        Some("--end-session") => return exit(beeust_config::request_end_session().map(|_| ())),
        _ => {}
    }
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| {
        // Use the icons in the repo when running from a build tree.
        if let (Some(display), Ok(exe)) = (gtk::gdk::Display::default(), std::env::current_exe()) {
            if let Some(root) = exe.ancestors().nth(3) {
                gtk::IconTheme::for_display(&display).add_search_path(root.join("data/icons"));
            }
        }
        gtk::Window::set_default_icon_name(APP_ID);
        // The design is dark-only (design/beeust-settings.pen).
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        ui::install_css();
    });
    app.connect_activate(build_ui);
    app.run()
}

fn exit(r: anyhow::Result<()>) -> glib::ExitCode {
    match r {
        Ok(()) => glib::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("beeust-settings: {e:#}");
            glib::ExitCode::FAILURE
        }
    }
}

fn build_ui(app: &adw::Application) {
    if let Some(w) = app.active_window() {
        w.present();
        return;
    }
    // Opening Settings brings Beeust back after "Quit" (the icon returns;
    // the allow switch is still off until the user turns it on).
    if let Ok(mut cfg) = Config::load() {
        if cfg.quit {
            cfg.quit = false;
            let _ = cfg.save();
        }
    }
    if Config::load().map(|c| c.onboarding_done).unwrap_or(false) {
        build_main(app);
    } else {
        build_onboarding(app);
    }
}

/// First run only: enable the extension and connect AI tools, once. On
/// "Done"/"Skip for now" this window closes and the normal one opens.
fn build_onboarding(app: &adw::Application) {
    let toasts = adw::ToastOverlay::new();
    let ctx = Ctx::new(Config::load().unwrap_or_default(), toasts.clone());
    let page = onboarding::page(&ctx, &toasts, glib::clone!(
        #[strong] app,
        move || {
            if let Some(w) = app.active_window() {
                w.close();
            }
            build_ui(&app);
        }
    ));
    toasts.set_child(Some(&page));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&toasts));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Set up Beeust")
        .icon_name(APP_ID)
        .default_width(560)
        .default_height(760)
        .content(&view)
        .build();
    window.add_css_class("bs-root");
    window.present();
}

fn build_main(app: &adw::Application) {
    let toasts = adw::ToastOverlay::new();
    let ctx = Ctx::new(Config::load().unwrap_or_default(), toasts.clone());
    let apps: status::AppsCount = Rc::new(Cell::new(None));

    // The status card floats above the list (never scrolls away); the
    // section cards scroll behind it. Once scrolling starts, the card itself
    // shrinks to its compact form (design/beeust-settings.pen, frame 09) —
    // icon, title and the allow switch only, no health chips or subtitle —
    // so it stays out of the way of whatever the user scrolled down to see.
    let (status_card, set_compact) = status::card(&ctx, sections::extension_running);
    let floating = adw::Clamp::builder()
        .maximum_size(560)
        .tightening_threshold(560)
        .margin_start(16)
        .margin_end(16)
        .margin_top(12)
        .valign(gtk::Align::Start)
        .child(&status_card)
        .build();

    // Inset 12 px each side so the (wider) floating status card overhangs the
    // section cards and they read as sliding underneath it.
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(14)
        .margin_top(12)
        .margin_bottom(28)
        .margin_start(12)
        .margin_end(12)
        .build();
    // Reserve the card's height at the top of the list so the first section
    // starts below it. A SizeGroup — not a poll loop — keeps the spacer's
    // height equal to the card's on every layout pass, including mid-way
    // through the card's own collapse/expand transition, so the list never
    // jumps out of step with what's visibly floating above it.
    let spacer = gtk::Box::builder().margin_bottom(CARD_GAP).build();
    column.append(&spacer);
    let card_height_group = gtk::SizeGroup::new(gtk::SizeGroupMode::Vertical);
    card_height_group.add_widget(&status_card);
    card_height_group.add_widget(&spacer);

    // Agent apps
    let agent_summary = Rc::new(std::cell::RefCell::new(String::from("Checking…")));
    let agents_label: Rc<std::cell::RefCell<Option<gtk::Label>>> = Rc::default();
    let report: Rc<dyn Fn(usize, usize)> = Rc::new(glib::clone!(
        #[strong] apps, #[strong] agent_summary, #[strong] agents_label, #[strong] ctx,
        move |ok, total| {
            apps.set(Some((ok, total)));
            *agent_summary.borrow_mut() = format!("{ok} of {total} connected");
            if let Some(l) = agents_label.borrow().as_ref() {
                l.set_label(&agent_summary.borrow());
            }
            ctx.refresh();
        }
    ));
    let (agents_body, connect_all) = agents::body(&toasts, report);
    let (card, summary) = section_card(
        &ctx,
        Section { id: "agents", title: "Agent apps", icon: "network-wired-symbolic", tone: "tone-violet" },
        glib::clone!(#[strong] agent_summary, move |_| agent_summary.borrow().clone()),
        &agents_body,
        Some(connect_all),
    );
    *agents_label.borrow_mut() = Some(summary);
    column.append(&card);

    // Blocked apps
    let (blocked_body, block_btn) = sections::blocked(&ctx);
    column.append(&section_card(
        &ctx,
        Section { id: "blocked", title: "Blocked apps", icon: "action-unavailable-symbolic", tone: "tone-red" },
        sections::blocked_summary,
        &blocked_body,
        Some(block_btn),
    ).0);

    // Screen glow
    column.append(&section_card(
        &ctx,
        Section { id: "glow", title: "Screen glow", icon: "weather-clear-symbolic", tone: "tone-amber" },
        sections::glow_summary,
        &sections::glow(&ctx),
        None,
    ).0);

    // Sessions & privacy
    column.append(&section_card(
        &ctx,
        Section { id: "sessions", title: "Sessions & privacy", icon: "alarm-symbolic", tone: "tone-blue" },
        sections::sessions_summary,
        &sections::sessions(&ctx),
        None,
    ).0);

    // Access & extension
    column.append(&section_card(
        &ctx,
        Section { id: "access", title: "Access & extension", icon: "emblem-system-symbolic", tone: "tone-green" },
        sections::access_summary,
        &sections::access(&ctx),
        None,
    ).0);

    let foot = gtk::Label::builder()
        .label(format!("Settings file: {}", config_path().display().to_string().replace(&std::env::var("HOME").unwrap_or_default(), "~")))
        .css_classes(["bs-mono"])
        .margin_top(6)
        .build();
    column.append(&foot);

    let content_clamp = adw::Clamp::builder().maximum_size(560).tightening_threshold(560).margin_start(16).margin_end(16).child(&column).build();
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&content_clamp).build();
    // Collapse the card as soon as content starts sliding behind it, expand
    // it back once scrolled to (near) the top. A little hysteresis keeps
    // scroll momentum right at the top from flickering between the two.
    scroll.vadjustment().connect_value_changed(glib::clone!(
        #[strong] set_compact,
        move |adj| {
            if adj.value() > 10.0 {
                set_compact(true);
            } else if adj.value() <= 2.0 {
                set_compact(false);
            }
        }
    ));
    let overlay = gtk::Overlay::builder().child(&scroll).build();
    // Opaque strip above the card's top edge: content scrolling up shows
    // beside the card but never in the gap above it.
    let top_mask = gtk::Box::builder().css_classes(["bs-topmask"]).valign(gtk::Align::Start).height_request(28).build();
    top_mask.set_can_target(false);
    overlay.add_overlay(&top_mask);
    overlay.add_overlay(&floating);
    toasts.set_child(Some(&overlay));

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&toasts));

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Beeust Settings")
        .icon_name(APP_ID)
        .default_width(WIDTH)
        .content(&view)
        .build();
    // Add (not replace) so GTK's own window classes, like `background`, stay.
    window.add_css_class("bs-root");

    // Open at a height that fits the content (no empty space at the bottom).
    // The open Agent apps list fills in asynchronously, so wait for its first
    // report (at most ~1.5 s) before measuring and showing the window.
    glib::spawn_future_local(glib::clone!(
        #[weak] window, #[weak] view, #[weak] scroll, #[strong] apps,
        async move {
            for _ in 0..30 {
                if apps.get().is_some() {
                    break;
                }
                glib::timeout_future(std::time::Duration::from_millis(50)).await;
            }
            // The spacer is already the right height (kept in sync with the
            // card by the SizeGroup above), so measuring the view now gives
            // the content's real natural size.
            scroll.set_propagate_natural_height(true);
            let natural = view.measure(gtk::Orientation::Vertical, WIDTH).1;
            scroll.set_propagate_natural_height(false);
            let screen = gtk::prelude::WidgetExt::display(&window)
                .monitors()
                .item(0)
                .and_downcast::<gtk::gdk::Monitor>()
                .map(|m| m.geometry().height())
                .unwrap_or(1080);
            window.set_default_size(WIDTH, natural.min(screen * 9 / 10));
            window.present();
        }
    ));
    // GTK focuses the first focusable control (a spin box deep in the list),
    // which scrolls the list down. Open at the top with nothing focused.
    glib::idle_add_local_once(glib::clone!(
        #[weak] window, #[weak] scroll,
        move || {
            gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
            scroll.vadjustment().set_value(0.0);
        }
    ));
}
