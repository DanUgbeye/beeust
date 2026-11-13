//! First-run setup: enable the GNOME Shell extension and connect your AI
//! tools. Shown once; after "Done" (or "Skip for now") `onboarding_done` is
//! set and the everyday Settings window never shows this again — see
//! status.rs for the one thing it still watches afterwards (the extension).

use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::sections::extension_running;
use crate::ui::{Ctx, label};

/// A plain, always-open card (no collapse chevron) for the two onboarding
/// steps that aren't the agent-apps list — same look as the real section
/// cards, minus the click-to-toggle behaviour.
fn step_card(icon: &str, tone: &str, title: &str) -> (gtk::Box, gtk::Box) {
    let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["bs-card"]).build();
    let header = gtk::Box::builder().spacing(14).css_classes(["bs-header"]).build();
    let tile = gtk::Box::builder().css_classes(["bs-tile", tone]).valign(gtk::Align::Center).hexpand(false).homogeneous(true).build();
    tile.append(&gtk::Image::builder().icon_name(icon).pixel_size(18).halign(gtk::Align::Center).valign(gtk::Align::Center).build());
    header.append(&tile);
    let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).hexpand(true).valign(gtk::Align::Center).build();
    words.append(&label(title, &["bs-title"]));
    header.append(&words);
    card.append(&header);
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_start(16).margin_end(16).margin_bottom(16).build();
    card.append(&body);
    (card, body)
}

fn extension_step(ctx: &Ctx) -> gtk::Box {
    let (card, body) = step_card("puzzle-piece-symbolic", "tone-violet", "GNOME Shell extension");
    let row = gtk::Box::builder().spacing(12).build();
    let status = label("", &["bs-summary"]);
    status.set_hexpand(true);
    let button = gtk::Button::builder().label("Turn on").css_classes(["suggested-action"]).valign(gtk::Align::Center).build();
    row.append(&status);
    row.append(&button);
    body.append(&row);

    let refresh = Rc::new(glib::clone!(
        #[weak] status, #[weak] button,
        move || {
            if extension_running() {
                status.set_label("Running — draws the screen glow and the top-bar icon.");
                button.set_visible(false);
            } else {
                status.set_label("Not running yet.");
                button.set_visible(true);
                button.set_sensitive(true);
                button.set_label("Turn on");
            }
        }
    ));
    refresh();

    button.connect_clicked(glib::clone!(
        #[strong] ctx, #[strong] refresh, #[weak] button, #[weak] status,
        move |_| {
            button.set_sensitive(false);
            button.set_label("Turning on…");
            status.set_label("Asking GNOME to enable it…");
            glib::spawn_future_local(glib::clone!(
                #[strong] ctx, #[strong] refresh,
                async move {
                    let result = gio::spawn_blocking(|| {
                        std::process::Command::new("gnome-extensions")
                            .args(["enable", "beeust@beeust.dev"])
                            .output()
                    })
                    .await;
                    match result {
                        Ok(Ok(o)) if !o.status.success() => {
                            ctx.toast(&format!("Couldn't enable it: {}", String::from_utf8_lossy(&o.stderr).trim()));
                        }
                        Ok(Err(e)) => ctx.toast(&format!("Couldn't run gnome-extensions: {e}")),
                        Err(_) => ctx.toast("Couldn't run gnome-extensions: worker thread panicked"),
                        Ok(Ok(_)) => {}
                    }
                    // Give GNOME Shell a moment to actually load it.
                    glib::timeout_future(Duration::from_millis(500)).await;
                    refresh();
                    if !extension_running() {
                        ctx.toast(
                            "Enabled, but it hasn't loaded yet — this can happen the very first \
                             time. Log out and back in to finish.",
                        );
                    }
                }
            ));
        }
    ));

    // Pick up a `gnome-extensions enable` the user runs themselves elsewhere.
    // Anchored to `status` so the timer stops once this page is torn down.
    glib::timeout_add_seconds_local(1, glib::clone!(
        #[weak] status, #[upgrade_or] glib::ControlFlow::Break,
        move || {
            let _ = &status; // keeps the timer alive only as long as this page is
            refresh();
            glib::ControlFlow::Continue
        }
    ));
    card
}

fn access_step() -> gtk::Box {
    let (card, body) = step_card("security-high-symbolic", "tone-green", "Screen and input access");
    body.append(&label(
        "Granted automatically the first time an agent connects — GNOME will ask then. \
         Nothing to do here now.",
        &["bs-summary"],
    ));
    card
}

/// The onboarding screen. `on_done` is called once, after "Done" or "Skip
/// for now", so main.rs can swap in the normal Settings content.
pub fn page(ctx: &Ctx, toasts: &adw::ToastOverlay, on_done: impl Fn() + 'static) -> gtk::Widget {
    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).margin_top(28).margin_bottom(28).build();

    let head = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).halign(gtk::Align::Center).margin_bottom(6).build();
    head.append(&gtk::Image::builder().icon_name("dev.beeust.Settings-symbolic").pixel_size(40).build());
    head.append(&label("Set up Beeust", &["bs-onboarding-title"]));
    let sub = label(
        "A quick one-time check. After this, Beeust stays out of your way — \
         it'll only speak up here again if something stops working.",
        &["bs-onboarding-sub"],
    );
    sub.set_justify(gtk::Justification::Center);
    sub.set_halign(gtk::Align::Center);
    sub.set_max_width_chars(44);
    head.append(&sub);
    column.append(&head);

    column.append(&extension_step(ctx));
    column.append(&access_step());

    let apps_card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["bs-card"]).build();
    let apps_header = gtk::Box::builder().spacing(14).css_classes(["bs-header"]).build();
    let apps_tile = gtk::Box::builder().css_classes(["bs-tile", "tone-amber"]).valign(gtk::Align::Center).hexpand(false).homogeneous(true).build();
    apps_tile.append(&gtk::Image::builder().icon_name("network-wired-symbolic").pixel_size(18).halign(gtk::Align::Center).valign(gtk::Align::Center).build());
    apps_header.append(&apps_tile);
    let apps_words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).hexpand(true).valign(gtk::Align::Center).build();
    apps_words.append(&label("Connect your AI tools", &["bs-title"]));
    apps_words.append(&label("Give agents the Beeust MCP tools and the skill that teaches them to use it safely.", &["bs-summary"]));
    apps_header.append(&apps_words);
    let report: Rc<dyn Fn(usize, usize)> = Rc::new(|_, _| {});
    let (agents_body, connect_all) = crate::agents::body(toasts, report);
    connect_all.set_valign(gtk::Align::Center);
    apps_header.append(&connect_all);
    apps_card.append(&apps_header);
    apps_card.append(&agents_body);
    column.append(&apps_card);

    let footer = gtk::Box::builder().spacing(10).halign(gtk::Align::End).margin_top(4).build();
    let skip = gtk::Button::builder().label("Skip for now").css_classes(["flat"]).build();
    let done = gtk::Button::builder().label("Done").css_classes(["suggested-action"]).build();
    footer.append(&skip);
    footer.append(&done);
    column.append(&footer);

    let finish = Rc::new(glib::clone!(
        #[strong] ctx,
        move || {
            ctx.update(|c| c.onboarding_done = true);
            on_done();
        }
    ));
    skip.connect_clicked(glib::clone!(#[strong] finish, move |_| finish()));
    done.connect_clicked(move |_| finish());

    let clamp = adw::Clamp::builder().maximum_size(520).tightening_threshold(520).margin_start(16).margin_end(16).child(&column).build();
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&clamp).build().upcast()
}
