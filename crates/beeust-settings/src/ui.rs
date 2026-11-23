//! Shared building blocks for the Beeust Settings layout: the app state,
//! collapsible section cards, and the stylesheet (see design/beeust-settings.pen).

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use beeust_config::Config;
use gtk::{gdk, glib};

pub const CSS: &str = r#"
.bs-pinned { padding: 16px 0; background-color: @window_bg_color;
             box-shadow: 0 6px 14px rgba(0,0,0,0.35); border-bottom: 1px solid rgba(0,0,0,0.35); }
.bs-status { background-color: #38383F; border: 1.5px solid alpha(white,0.16);
             border-radius: 16px; padding: 20px; box-shadow: 0 6px 16px rgba(0,0,0,0.45), 0 0 22px rgba(139,92,246,0); }
/* Same border width and shadow list in both states, so going active only
   fades the colour and the glow in (see the transition below). */
.bs-status.active { border-color: #8B5CF6; box-shadow: 0 6px 16px rgba(0,0,0,0.45), 0 0 22px rgba(139,92,246,0.45); }
/* Collapsed form once the sections behind it have scrolled: icon, title and
   the allow switch only (design/beeust-settings.pen, frame 09). */
.bs-status.compact { padding: 14px 18px; }
.bs-status.compact .bs-mark { min-width: 40px; min-height: 40px; border-radius: 11px; }
.bs-status.compact .bs-status-title { font-size: 15px; }
.bs-status.compact .bs-status-detail { font-size: 12px; }
.bs-status.compact .bs-allow { padding: 8px 12px; }
.bs-topmask { background-color: @window_bg_color; }
.bs-mark { border-radius: 14px; background-color: #3A2F55; color: #C4B5FD; min-width: 56px; min-height: 56px;
           transition: min-width 150ms ease, min-height 150ms ease, border-radius 150ms ease,
                       background-color 400ms ease, color 400ms ease; }
.bs-status.active .bs-mark { background-color: #7C3AED; color: white; }
.bs-status-title { font-size: 19px; font-weight: bold; transition: font-size 150ms ease; }
.bs-status-detail { opacity: 0.72; transition: font-size 150ms ease; }
.bs-status.active .bs-status-detail { opacity: 1; color: #C4B5FD; }
.bs-status { transition: padding 150ms ease, border-color 400ms ease, box-shadow 400ms ease; }
.bs-allow { transition: padding 150ms ease; }
.bs-live { border-radius: 999px; padding: 3px 9px; background-color: #3A2F55; color: #C4B5FD;
           font-weight: bold; font-size: 12px; }
.bs-allow { background-color: alpha(white,0.07); border-radius: 10px; padding: 14px 16px; }
.bs-allow-title { font-weight: bold; font-size: 15px; }
.bs-end { background-color: #FF7B63; color: #222226; font-weight: bold; border-radius: 10px; padding: 10px; }
.bs-end:hover { background-color: #FF917C; }
/* Shown only when something set up in onboarding has actually broken (right
   now: the extension stopped running) — never as routine status. */
.bs-problem { background-color: #432B27; color: #FF7B63; border-radius: 10px; padding: 10px 14px; }
.bs-problem-text { font-size: 13px; font-weight: bold; }

.bs-card { background-color: @card_bg_color; border: 1px solid alpha(white,0.08); border-radius: 14px; }
.bs-card.open { border-color: #5E5E66; }
.bs-header { padding: 14px 16px; border-radius: 14px; }
.bs-header:hover { background-color: alpha(white,0.03); }
.bs-card.open .bs-header { background-color: alpha(white,0.04); border-bottom: 1px solid #5E5E66;
                           border-radius: 14px 14px 0 0; }
.bs-tile { border-radius: 10px; min-width: 38px; min-height: 38px; }
.tone-violet { background-color: #3A2F55; color: #C4B5FD; }
.tone-red { background-color: #432B27; color: #FF7B63; }
.tone-amber { background-color: #45351F; color: #FFBE6F; }
.tone-blue { background-color: #24324A; color: #78AEED; }
.tone-green { background-color: #26392F; color: #57E389; }
.bs-app-tile { min-width: 36px; min-height: 36px; }
.bs-app-fallback { background-color: alpha(white,0.07); border-radius: 9px; min-width: 36px; min-height: 36px; }
/* The design's switch: a 36×20 track with a 16 px knob (GTK sizes the
   track as two knobs wide plus the padding). */
.bs-root switch { min-width: 0; min-height: 0; padding: 2px; border-radius: 10px; }
.bs-root switch > slider { min-width: 16px; min-height: 16px; margin: 0; }
.bs-root switch:checked { background-color: #8B5CF6; }
.bs-refresh { min-width: 26px; min-height: 26px; padding: 0; }
.bs-refresh image { -gtk-icon-size: 13px; }
@keyframes bs-spin { from { -gtk-icon-transform: rotate(0turn); } to { -gtk-icon-transform: rotate(1turn); } }
.bs-refresh.spinning image { animation: bs-spin 0.8s linear infinite; }
.bs-title { font-weight: bold; font-size: 16px; }
.bs-summary { opacity: 0.7; font-size: 13px; }
.bs-rows, .bs-rows > row { background-color: transparent; }
.bs-rows > row { border-bottom: 1px solid alpha(white,0.07); }
.bs-rows > row:last-child { border-bottom: none; }
.bs-pill { border-radius: 999px; padding: 1px 8px; font-weight: bold; font-size: 12px; }
.bs-config { background-color: alpha(white,0.04); border-radius: 10px; font-size: 12px; }
.bs-mono { font-family: monospace; font-size: 12px; opacity: 0.6; }
/* Server path strip at the bottom of the Agent apps card: window colour,
   faint ink, rounded to sit inside the card's 14 px border. */
.bs-foot { background-color: @window_bg_color; color: #8A8A92; padding: 4px 10px 4px 16px;
           border-top: 1px solid alpha(white,0.07); border-radius: 0 0 13px 13px; }
.bs-foot .bs-mono { opacity: 1; }
.bs-onboarding-title { font-size: 22px; font-weight: bold; }
.bs-onboarding-sub { opacity: 0.75; font-size: 14px; }
/* Swatch: a 30 px slot (set in code) holding a 22 px colour. The 2 px
   border + 2 px padding are always there and the background only paints
   inside them (background-clip), so checking one just turns the border
   white: the colour never changes size, and the gap shows the card itself.
   The theme's own button min-size, border and shadows are zeroed out. */
.bs-swatch, .bs-swatch:hover, .bs-swatch:checked, .bs-swatch:checked:hover {
    min-width: 0; min-height: 0; margin: 0; outline: none; border-radius: 999px;
    border: 2px solid transparent; padding: 2px; background-image: none; background-clip: content-box;
    box-shadow: inset 0 0 0 1px alpha(white,0.08);
}
.bs-swatch:checked, .bs-swatch:checked:hover { border-color: white; box-shadow: none; }
/* "− value +" stepper, replacing AdwSpinRow's native entry+arrows. */
.bs-stepper { background-color: alpha(white,0.07); border-radius: 8px; }
.bs-stepper-btn, .bs-stepper-btn:hover, .bs-stepper-btn:disabled {
    padding: 0; margin: 0; min-width: 32px; min-height: 32px; border-radius: 8px; background: none;
}
.bs-stepper-btn:hover { background-color: alpha(white,0.08); }
.bs-stepper-value { font-size: 14px; font-weight: bold; }
.sw-0 { background-color: #8B5CF6; } .sw-1 { background-color: #3584E4; } .sw-2 { background-color: #2EC27E; }
.sw-3 { background-color: #F6D32D; } .sw-4 { background-color: #FF7800; } .sw-5 { background-color: #E01B24; }
"#;

pub fn install_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
}

/// App-wide state: the config, the toast overlay, and callbacks that refresh
/// summaries and the status card after every change.
#[derive(Clone)]
pub struct Ctx {
    pub state: Rc<RefCell<Config>>,
    pub toasts: adw::ToastOverlay,
    refreshers: Rc<RefCell<Vec<Rc<dyn Fn()>>>>,
}

impl Ctx {
    pub fn new(cfg: Config, toasts: adw::ToastOverlay) -> Self {
        Self { state: Rc::new(RefCell::new(cfg)), toasts, refreshers: Rc::default() }
    }

    pub fn cfg(&self) -> Config {
        self.state.borrow().clone()
    }

    /// Change the config, write it, and refresh everything that shows it.
    pub fn update(&self, f: impl FnOnce(&mut Config)) {
        f(&mut self.state.borrow_mut());
        if let Err(e) = self.state.borrow().save() {
            self.toast(&format!("Couldn't save settings: {e:#}"));
        }
        self.refresh();
    }

    /// Re-read the config from disk (another process may have changed it).
    pub fn reload(&self) {
        if let Ok(cfg) = Config::load() {
            if cfg != *self.state.borrow() {
                *self.state.borrow_mut() = cfg;
                self.refresh();
            }
        }
    }

    pub fn on_refresh(&self, f: impl Fn() + 'static) {
        let f: Rc<dyn Fn()> = Rc::new(f);
        f();
        self.refreshers.borrow_mut().push(f);
    }

    pub fn refresh(&self) {
        let fs = self.refreshers.borrow().clone();
        for f in fs {
            f();
        }
    }

    pub fn toast(&self, msg: &str) {
        self.toasts.add_toast(adw::Toast::builder().title(msg).timeout(5).build());
    }
}

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).wrap(true).css_classes(classes.to_vec()).build()
}

/// A list of rows drawn flush inside a section card.
pub fn rows() -> gtk::ListBox {
    gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["bs-rows"]).build()
}

/// The "− value +" pill (design/beeust-settings.pen) used for every number
/// setting, in place of AdwSpinRow's native entry-and-arrows look.
fn stepper(min: f64, max: f64, step: f64, value: f64, fmt: Rc<dyn Fn(f64) -> String>, on_change: Rc<dyn Fn(f64)>) -> gtk::Box {
    let pill = gtk::Box::builder().css_classes(["bs-stepper"]).valign(gtk::Align::Center).build();
    let current = Rc::new(std::cell::Cell::new(value.clamp(min, max)));
    let number = gtk::Label::builder()
        .label(fmt(current.get()))
        .css_classes(["bs-stepper-value"])
        .width_request(44)
        .justify(gtk::Justification::Center)
        .build();

    let btn = |icon: &str| {
        gtk::Button::builder()
            .icon_name(icon)
            .css_classes(["flat", "bs-stepper-btn"])
            .width_request(32)
            .height_request(32)
            .build()
    };
    let minus = btn("list-remove-symbolic");
    let plus = btn("list-add-symbolic");

    let apply: Rc<dyn Fn(f64)> = Rc::new(glib::clone!(
        #[weak] number, #[weak] minus, #[weak] plus, #[strong] current,
        #[upgrade_or_else] || {},
        move |delta: f64| {
            let new = (current.get() + delta).clamp(min, max);
            minus.set_sensitive(new > min);
            plus.set_sensitive(new < max);
            if new == current.get() {
                return;
            }
            current.set(new);
            number.set_label(&fmt(new));
            on_change(new);
        }
    ));
    apply(0.0); // sets the initial minus/plus sensitivity
    minus.connect_clicked(glib::clone!(#[strong] apply, move |_| apply(-step)));
    plus.connect_clicked(glib::clone!(#[strong] apply, move |_| apply(step)));

    pill.append(&minus);
    pill.append(&number);
    pill.append(&plus);
    pill
}

/// A title (+ optional subtitle) row with a stepper on the right, styled
/// like the other rows in a section (design/beeust-settings.pen).
pub fn stepper_row(
    title: &str,
    subtitle: Option<&str>,
    min: f64,
    max: f64,
    step: f64,
    value: f64,
    fmt: impl Fn(f64) -> String + 'static,
    on_change: impl Fn(f64) + 'static,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder().title(title).build();
    if let Some(s) = subtitle {
        row.set_subtitle(s);
    }
    row.add_suffix(&stepper(min, max, step, value, Rc::new(fmt), Rc::new(on_change)));
    row
}

pub struct Section {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub tone: &'static str,
}

/// A collapsible section card: header (tile, title, summary, optional action,
/// chevron) and a body revealed when open. Open state is saved in the config.
pub fn section_card(
    ctx: &Ctx,
    s: Section,
    summary: impl Fn(&Config) -> String + 'static,
    body: &impl IsA<gtk::Widget>,
    action: Option<gtk::Button>,
) -> (gtk::Box, gtk::Label) {
    let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["bs-card"]).build();
    card.set_overflow(gtk::Overflow::Hidden);

    let header = gtk::Box::builder().spacing(14).css_classes(["bs-header"]).build();
    header.set_cursor_from_name(Some("pointer"));
    let tile = gtk::Box::builder().css_classes(["bs-tile", s.tone]).valign(gtk::Align::Center).halign(gtk::Align::Start).hexpand(false).homogeneous(true).build();
    tile.append(&gtk::Image::builder().icon_name(s.icon).pixel_size(18).halign(gtk::Align::Center).valign(gtk::Align::Center).build());
    header.append(&tile);
    let words = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).hexpand(true).valign(gtk::Align::Center).build();
    words.append(&label(s.title, &["bs-title"]));
    let summary_label = label("", &["bs-summary"]);
    words.append(&summary_label);
    header.append(&words);
    if let Some(a) = &action {
        a.set_valign(gtk::Align::Center);
        header.append(a);
    }
    let chevron = gtk::Image::builder().icon_name("pan-down-symbolic").valign(gtk::Align::Center).build();
    header.append(&chevron);
    card.append(&header);

    let revealer = gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::SlideDown).child(body).build();
    card.append(&revealer);

    let id = s.id;
    let apply = {
        let (card, chevron, revealer, action) = (card.clone(), chevron.clone(), revealer.clone(), action.clone());
        move |open: bool| {
            revealer.set_reveal_child(open);
            chevron.set_icon_name(Some(if open { "pan-up-symbolic" } else { "pan-down-symbolic" }));
            if open { card.add_css_class("open") } else { card.remove_css_class("open") }
            if let Some(a) = &action {
                a.set_visible(open);
            }
        }
    };
    apply(ctx.cfg().open_sections.iter().any(|x| x == id));

    let click = gtk::GestureClick::new();
    click.connect_released(glib::clone!(
        #[strong] ctx, #[strong] revealer,
        // A button inside the header (e.g. "Connect all") claims its own clicks,
        // so this only fires for clicks on the header itself.
        move |_, _, _, _| {
            let open = !revealer.reveals_child();
            apply(open);
            ctx.update(|c| {
                c.open_sections.retain(|x| x != id);
                if open {
                    c.open_sections.push(id.to_owned());
                }
            });
        }
    ));
    header.add_controller(click);

    ctx.on_refresh(glib::clone!(
        #[weak] summary_label,
        #[strong] ctx,
        move || summary_label.set_label(&summary(&ctx.cfg()))
    ));
    (card, summary_label)
}
