//! The pinned status card: who (if anyone) holds the screen, and the master
//! "Allow agents" switch. Set up once in onboarding (see onboarding.rs), this
//! stays quiet day to day — it only speaks up with a banner if something
//! that was working (the extension) stops. Refreshes every 2 seconds.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use beeust_config::active_session;
use beeust_config::request_end_session;
use gtk::glib;

use crate::ui::{Ctx, label};

/// Connected/total agent apps, filled in by the Agent apps section. Used at
/// startup to know when the first check has finished (see main.rs); no
/// longer shown permanently in the card itself.
pub type AppsCount = Rc<Cell<Option<(usize, usize)>>>;

fn duration(secs: u64) -> String {
    match secs {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{} min {} s", s / 60, s % 60),
        s => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

/// Shrinks the status card to its compact form (icon, title and the allow
/// switch only — no subtitle, no health chips) once the content behind it
/// has scrolled, so what's floating above the list stays unobtrusive. Call
/// with `true` once scrolling starts, `false` back at the top.
pub type SetCompact = Rc<dyn Fn(bool)>;

pub fn card(ctx: &Ctx, extension_running: fn() -> bool) -> (gtk::Box, SetCompact) {
    let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).css_classes(["bs-status"]).build();

    let top = gtk::Box::builder().spacing(16).build();
    let mark = gtk::Box::builder().css_classes(["bs-mark"]).valign(gtk::Align::Center).hexpand(false).homogeneous(true).build();
    let mark_icon = gtk::Image::builder().icon_name("dev.beeust.Settings-symbolic").pixel_size(30).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
    mark.append(&mark_icon);
    top.append(&mark);
    let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).hexpand(true).valign(gtk::Align::Center).build();
    let title = label("", &["bs-status-title"]);
    let detail = label("", &["bs-status-detail"]);
    words.append(&title);
    words.append(&detail);
    let meta = gtk::Box::builder().spacing(10).build();
    let live = gtk::Label::builder().css_classes(["bs-live"]).build();
    let idle = label("", &["bs-summary"]);
    meta.append(&live);
    meta.append(&idle);
    words.append(&meta);
    top.append(&words);
    card.append(&top);

    // Only shown when something that's supposed to just work has stopped
    // working — never as routine status. Stays visible even in compact
    // mode: a real problem shouldn't disappear just because you scrolled.
    let problem = gtk::Box::builder().spacing(10).css_classes(["bs-problem"]).build();
    problem.append(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
    let problem_label = label("", &["bs-problem-text"]);
    problem_label.set_wrap(true);
    problem.append(&problem_label);
    let problem_reveal = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .reveal_child(false)
        .visible(false)
        .child(&problem)
        .build();
    // A Revealer stays a "visible" box-model child even fully collapsed, so
    // it still eats the card's spacing on both sides — hide it outright
    // once it has finished sliding away, and show it before sliding in.
    problem_reveal.connect_child_revealed_notify(|r| {
        if !r.reveals_child() && !r.is_child_revealed() {
            r.set_visible(false);
        }
    });
    card.append(&problem_reveal);

    let end = gtk::Button::builder().css_classes(["bs-end"]).build();
    let end_box = gtk::Box::builder().spacing(8).halign(gtk::Align::Center).build();
    end_box.append(&gtk::Image::from_icon_name("media-playback-stop-symbolic"));
    end_box.append(&gtk::Label::new(Some("End session now")));
    end.set_child(Some(&end_box));
    end.connect_clicked(glib::clone!(
        #[strong] ctx,
        move |b| match request_end_session() {
            Ok(true) => {
                b.set_sensitive(false);
                ctx.toast("Asked the agent to end its session. The screen frees up within a few seconds.");
            }
            Ok(false) => ctx.toast("No agent is using the screen."),
            Err(e) => ctx.toast(&format!("Couldn't end the session: {e:#}")),
        }
    ));
    card.append(&end);

    let allow = gtk::Box::builder().spacing(12).css_classes(["bs-allow"]).build();
    let allow_words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(2).hexpand(true).build();
    allow_words.append(&label("Allow agents to use this computer", &["bs-allow-title"]));
    let allow_sub = label("", &["bs-summary"]);
    let allow_sub_reveal = gtk::Revealer::builder()
        .transition_type(gtk::RevealerTransitionType::SlideDown)
        .reveal_child(true)
        .child(&allow_sub)
        .build();
    allow_words.append(&allow_sub_reveal);
    allow.append(&allow_words);
    let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
    allow.append(&switch);
    card.append(&allow);
    let syncing = Rc::new(Cell::new(false));
    switch.connect_active_notify(glib::clone!(
        #[strong] ctx, #[strong] syncing,
        move |s| {
            if !syncing.get() {
                let on = s.is_active();
                ctx.update(|c| c.paused = !on);
            }
        }
    ));

    // Whether the card is currently shrunk to its compact form (set by the
    // scroll position in main.rs). Read by `update` so the periodic refresh
    // doesn't fight the collapse, and by `set_compact` for the instant parts.
    let compact_state = Rc::new(Cell::new(false));

    let update = glib::clone!(
        #[weak] card, #[weak] title, #[weak] detail, #[weak] meta, #[weak] live, #[weak] idle,
        #[weak] end, #[weak] switch, #[weak] allow_sub, #[weak] mark_icon,
        #[weak] allow_sub_reveal, #[weak] problem_reveal, #[weak] problem_label,
        #[strong] ctx, #[strong] syncing, #[strong] compact_state,
        move || {
            let cfg = ctx.cfg();
            let session = active_session();
            let active = session.is_some();
            let compact = compact_state.get();
            if active { card.add_css_class("active") } else { card.remove_css_class("active") }
            mark_icon.set_icon_name(Some("dev.beeust.Settings-symbolic"));
            meta.set_visible(active && !compact);
            allow_sub_reveal.set_reveal_child(!compact);
            end.set_visible(active);
            match &session {
                Some(h) => {
                    title.set_label("Agent in control");
                    detail.set_label(&format!("“{}”", h.task));
                    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                    live.set_label(&format!("● Session active · {}", duration(now.saturating_sub(h.started))));
                    idle.set_label(&format!("ends after {} idle", duration(cfg.session_idle_secs.max(10) as u64)));
                }
                None => {
                    end.set_sensitive(true);
                    title.set_label(if cfg.paused { "Agents are paused" } else { "No agent is using the screen" });
                    detail.set_label(if cfg.paused {
                        "Turn on “Allow agents” below to let them start sessions again."
                    } else {
                        "Agents can start a session when they need your desktop."
                    });
                }
            }
            syncing.set(true);
            switch.set_active(!cfg.paused);
            syncing.set(false);
            allow_sub.set_label(if active {
                "Turning this off ends the current session too"
            } else {
                "Turn off to stop every agent right away"
            });
            // The only thing that gets a permanent-feeling warning: the
            // extension (set up once in onboarding) has actually stopped
            // working, so agents are silently refused until this is fixed.
            // Independent of `compact` — a real problem stays visible.
            if cfg.require_extension && !extension_running() {
                let platform = beeust_config::platform::Platform::detect();
                if platform.may_be_gnome() {
                    problem_label.set_label(
                        "The Beeust GNOME Shell extension isn't running, so agents can't act. \
                         Run “gnome-extensions enable beeust@beeust.dev”, or log out and back in.",
                    );
                } else {
                    problem_label.set_label(&platform.overlay_hint());
                }
                problem_reveal.set_visible(true);
                problem_reveal.set_reveal_child(true);
            } else {
                problem_reveal.set_reveal_child(false);
            }
        }
    );
    ctx.on_refresh(update.clone());
    glib::timeout_add_seconds_local(2, glib::clone!(
        #[strong] ctx,
        move || {
            ctx.reload();
            update();
            glib::ControlFlow::Continue
        }
    ));

    let set_compact: SetCompact = Rc::new(glib::clone!(
        #[weak] card, #[weak] mark_icon, #[weak] meta, #[weak] allow_sub_reveal,
        #[strong] compact_state,
        #[upgrade_or_else] || {},
        move |compact: bool| {
            if compact_state.replace(compact) == compact {
                return;
            }
            if compact { card.add_css_class("compact") } else { card.remove_css_class("compact") }
            mark_icon.set_pixel_size(if compact { 20 } else { 30 });
            allow_sub_reveal.set_reveal_child(!compact);
            // Only hide the session timer in compact mode while a session is
            // actually active; otherwise leave it as `update` last set it.
            // The problem banner (if shown) is untouched: a real issue
            // doesn't disappear just because you scrolled.
            if !card.has_css_class("active") {
                meta.set_visible(false);
            } else {
                meta.set_visible(!compact);
            }
        }
    ));
    (card, set_compact)
}
