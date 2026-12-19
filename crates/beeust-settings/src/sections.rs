//! Bodies and summary lines for the Blocked apps, Screen glow, Sessions &
//! privacy and Access & extension cards.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use beeust_config::{Config, token_path};
use gtk::{gdk, gio, glib};

use crate::ui::{Ctx, rows};

const SHELL_NAME: &str = "org.beeust.Shell";
/// Preset glow colours (match the .sw-N classes in ui::CSS).
const SWATCHES: [(&str, &str); 6] = [
    ("#8B5CF6", "Violet"),
    ("#3584E4", "Blue"),
    ("#2EC27E", "Green"),
    ("#F6D32D", "Yellow"),
    ("#FF7800", "Orange"),
    ("#E01B24", "Red"),
];

// ---------------------------------------------------------------- extension

fn shell_proxy() -> Result<gio::DBusProxy, glib::Error> {
    gio::DBusProxy::for_bus_sync(
        gio::BusType::Session,
        gio::DBusProxyFlags::DO_NOT_LOAD_PROPERTIES | gio::DBusProxyFlags::DO_NOT_AUTO_START,
        None,
        SHELL_NAME,
        "/org/beeust/Shell",
        "org.beeust.Shell",
        gio::Cancellable::NONE,
    )
}

pub fn extension_running() -> bool {
    shell_proxy().ok().and_then(|p| p.name_owner()).is_some()
}

/// 0 = off, 1 = session (dim pulse), 2 = acting (bright). See GlowState.
fn set_glow(state: u32, cfg: &Config) -> Result<(), glib::Error> {
    shell_proxy()?.call_sync(
        "SetState",
        Some(&(state, cfg.border_color.as_str(), cfg.border_width, "Preview").to_variant()),
        gio::DBusCallFlags::NONE,
        2000,
        gio::Cancellable::NONE,
    )?;
    Ok(())
}

/// Show the session pulse, then the brighter "acting" glow, then turn it off.
fn preview_glow(ctx: &Ctx) {
    let cfg = ctx.cfg();
    if let Err(e) = set_glow(1, &cfg) {
        ctx.toast(&format!("Beeust's glow isn't reachable: {}", e.message()));
        return;
    }
    let c2 = cfg.clone();
    glib::timeout_add_local_once(Duration::from_secs(3), move || {
        let _ = set_glow(2, &c2);
    });
    glib::timeout_add_local_once(Duration::from_secs(6), move || {
        let _ = set_glow(0, &cfg);
    });
}

// ---------------------------------------------------------------- blocked apps

thread_local! {
    /// Installed apps, loaded once (gio::AppInfo::all() takes ~150 ms).
    static ALL_APPS: RefCell<Option<Rc<Vec<gio::AppInfo>>>> = const { RefCell::new(None) };
}

fn all_apps() -> Rc<Vec<gio::AppInfo>> {
    ALL_APPS.with(|c| c.borrow_mut().get_or_insert_with(|| Rc::new(gio::AppInfo::all())).clone())
}

/// Reload the cache (e.g. when the picker opens, to see newly installed apps).
fn refresh_apps() -> Rc<Vec<gio::AppInfo>> {
    ALL_APPS.with(|c| c.borrow_mut().insert(Rc::new(gio::AppInfo::all())).clone())
}

fn installed_apps() -> Vec<gio::AppInfo> {
    let mut apps: Vec<_> = refresh_apps().iter().filter(|a| a.should_show()).cloned().collect();
    apps.sort_by_key(|a| a.display_name().to_lowercase());
    apps
}

fn app_info(id: &str) -> Option<gio::AppInfo> {
    all_apps().iter().find(|a| a.id().as_deref() == Some(id)).cloned()
}

fn app_name(id: &str) -> String {
    app_info(id).map(|i| i.display_name().to_string()).unwrap_or_else(|| id.trim_end_matches(".desktop").to_owned())
}

fn app_row(id: &str) -> adw::ActionRow {
    app_row_for(id, app_info(id).as_ref())
}

fn app_row_for(id: &str, info: Option<&gio::AppInfo>) -> adw::ActionRow {
    let info = info.cloned();
    let row = adw::ActionRow::builder()
        .title(info.as_ref().map(|i| i.display_name().to_string()).unwrap_or_else(|| id.to_owned()))
        .subtitle(id)
        .subtitle_lines(1)
        .build();
    let icon = gtk::Image::builder().pixel_size(32).build();
    match info.and_then(|i| i.icon()) {
        Some(g) => icon.set_from_gicon(&g),
        None => icon.set_icon_name(Some("application-x-executable")),
    }
    row.add_prefix(&icon);
    row
}

pub fn blocked_summary(cfg: &Config) -> String {
    match cfg.blocked_apps.len() {
        0 => "No apps blocked · agents can use every app".into(),
        n => {
            let names: Vec<_> = cfg.blocked_apps.iter().take(3).map(|id| app_name(id)).collect();
            let more = if n > 3 { format!(" +{}", n - 3) } else { String::new() };
            format!("{n} blocked · {}{more}", names.join(", "))
        }
    }
}

pub fn blocked(ctx: &Ctx) -> (gtk::ListBox, gtk::Button) {
    let list = rows();
    let add = gtk::Button::builder().label("Block apps").build();
    let rebuild: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    let f: Rc<dyn Fn()> = Rc::new(glib::clone!(
        #[strong] ctx, #[weak] list, #[strong] rebuild,
        move || {
            list.remove_all();
            let ids = ctx.cfg().blocked_apps;
            if ids.is_empty() {
                list.append(&adw::ActionRow::builder().title("No apps blocked").subtitle("Agents can use every app").build());
            }
            for id in ids {
                let row = app_row(&id);
                let remove = gtk::Button::builder()
                    .icon_name("user-trash-symbolic")
                    .tooltip_text("Unblock")
                    .valign(gtk::Align::Center)
                    .css_classes(["flat"])
                    .build();
                remove.connect_clicked(glib::clone!(
                    #[strong] ctx, #[strong] rebuild,
                    move |_| {
                        ctx.update(|c| c.blocked_apps.retain(|b| b != &id));
                        if let Some(f) = rebuild.borrow().as_ref() { f() }
                    }
                ));
                row.add_suffix(&remove);
                list.append(&row);
            }
        }
    ));
    *rebuild.borrow_mut() = Some(f.clone());
    f();
    add.connect_clicked(glib::clone!(
        #[strong] ctx,
        move |btn| show_app_picker(btn, &ctx, f.clone())
    ));
    (list, add)
}

fn show_app_picker(parent: &gtk::Button, ctx: &Ctx, rebuild: Rc<dyn Fn()>) {
    let dialog = adw::Dialog::builder().title("Block apps").content_width(440).content_height(580).build();
    let search = gtk::SearchEntry::builder().placeholder_text("Search apps").hexpand(true).build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_start(12)
        .margin_end(12)
        .margin_top(12)
        .margin_bottom(12)
        .valign(gtk::Align::Start)
        .build();
    list.set_filter_func(glib::clone!(
        #[weak] search, #[upgrade_or] true,
        move |row| {
            let q = search.text().to_lowercase();
            q.is_empty() || row.widget_name().contains(q.as_str())
        }
    ));
    search.connect_search_changed(glib::clone!(#[weak] list, move |_| list.invalidate_filter()));

    // Selected app ids, and the header button that blocks them all at once.
    let selected: Rc<RefCell<Vec<String>>> = Rc::default();
    let block = gtk::Button::builder().label("Block").css_classes(["destructive-action"]).sensitive(false).build();
    let cancel = gtk::Button::builder().label("Cancel").build();
    cancel.connect_clicked(glib::clone!(#[weak] dialog, move |_| { dialog.close(); }));
    block.connect_clicked(glib::clone!(
        #[strong] ctx, #[strong] rebuild, #[strong] selected, #[weak] dialog,
        move |_| {
            let ids = selected.borrow().clone();
            let n = ids.len();
            ctx.update(|c| {
                for id in ids {
                    if !c.blocked_apps.contains(&id) {
                        c.blocked_apps.push(id);
                    }
                }
            });
            rebuild();
            ctx.toast(&if n == 1 { "Blocked 1 app".to_owned() } else { format!("Blocked {n} apps") });
            dialog.close();
        }
    ));
    let update_button = glib::clone!(
        #[weak] block, #[strong] selected,
        move || {
            let n = selected.borrow().len();
            block.set_sensitive(n > 0);
            block.set_label(&if n == 0 { "Block".to_owned() } else { format!("Block ({n})") });
        }
    );

    let header = adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
    header.pack_start(&cancel);
    header.pack_end(&block);
    header.set_title_widget(Some(&search));
    let hint = gtk::Label::builder()
        .label("Select every app agents shouldn't touch, then press Block.")
        .css_classes(["dim-label", "caption"])
        .margin_top(10)
        .build();
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    body.append(&hint);
    body.append(&list);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&gtk::ScrolledWindow::builder().child(&body).vexpand(true).build()));
    dialog.set_child(Some(&view));
    // Show the dialog right away, then fill it in small batches so the
    // window never freezes while icons load.
    dialog.present(Some(parent));
    search.grab_focus();

    let blocked = ctx.cfg().blocked_apps;
    // Loaded on the first idle pass, after the dialog has drawn.
    let mut pending: Option<std::collections::VecDeque<gio::AppInfo>> = None;
    glib::idle_add_local(glib::clone!(
        #[weak] list, #[strong] selected,
        #[upgrade_or] glib::ControlFlow::Break,
        move || {
            let pending = pending.get_or_insert_with(|| {
                installed_apps()
                    .into_iter()
                    .filter(|a| a.id().is_some_and(|id| !blocked.iter().any(|b| b == id.as_str())))
                    .collect()
            });
            for _ in 0..12 {
                let Some(app) = pending.pop_front() else { return glib::ControlFlow::Break };
                let id = app.id().map(|s| s.to_string()).unwrap_or_default();
                let row = app_row_for(&id, Some(&app));
                row.set_widget_name(&format!("{} {}", app.display_name().to_lowercase(), id.to_lowercase()));
                let check = gtk::CheckButton::builder().valign(gtk::Align::Center).build();
                check.connect_toggled(glib::clone!(
                    #[strong] selected, #[strong] update_button,
                    move |c| {
                        let mut sel = selected.borrow_mut();
                        sel.retain(|x| x != &id);
                        if c.is_active() {
                            sel.push(id.clone());
                        }
                        drop(sel);
                        update_button();
                    }
                ));
                row.add_suffix(&check);
                row.set_activatable_widget(Some(&check)); // clicking the row toggles it
                list.append(&row);
            }
            glib::ControlFlow::Continue
        }
    ));
}

// ---------------------------------------------------------------- screen glow

fn colour_name(hex: &str) -> String {
    SWATCHES.iter().find(|(h, _)| h.eq_ignore_ascii_case(hex)).map(|(_, n)| n.to_string()).unwrap_or_else(|| hex.to_owned())
}

pub fn glow_summary(cfg: &Config) -> String {
    format!(
        "{} · size {} · bright for {} s after each action",
        colour_name(&cfg.border_color),
        cfg.border_width,
        cfg.border_linger_secs
    )
}

fn is_preset(hex: &str) -> bool {
    SWATCHES.iter().any(|(h, _)| h.eq_ignore_ascii_case(hex))
}

/// The colour the custom swatch shows: the last one picked, or — for configs
/// from before it was remembered — the glow colour itself if it's no preset.
fn custom_colour(cfg: &Config) -> Option<String> {
    cfg.custom_color
        .clone()
        .filter(|c| !is_preset(c))
        .or_else(|| (!is_preset(&cfg.border_color)).then(|| cfg.border_color.clone()))
}

fn to_hex(c: &gdk::RGBA) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}", b(c.red()), b(c.green()), b(c.blue()))
}

/// Every swatch sits in a 30 px slot: a 22 px colour, a 2 px gap, and the
/// 2 px ring that marks the one in use (design/beeust-settings.pen, frame 10).
const SWATCH_SLOT: i32 = 30;

/// Light colours get dark ink on top (the pencil, the label in the glow
/// preview), everything else white. Same rule as `inkOn` in the extension.
fn needs_dark_pencil(r: f64, g: f64, b: f64) -> bool {
    0.2126 * r + 0.7152 * g + 0.0722 * b > 0.6
}

/// The custom-colour swatch. At rest it is the same 22 px circle as the
/// presets: an outlined empty circle until a colour is picked, then that
/// colour. In use it gets the presets' white ring. A pencil sits in the
/// middle throughout, dark on light colours. All vectors, so it stays sharp.
fn draw_custom_swatch(cr: &gtk::cairo::Context, colour: Option<(f64, f64, f64)>, active: bool) {
    let tau = std::f64::consts::TAU;
    let c = SWATCH_SLOT as f64 / 2.0;
    if active {
        cr.arc(c, c, 14.0, 0.0, tau);
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.set_line_width(2.0);
        let _ = cr.stroke();
    } else if colour.is_some() {
        cr.arc(c, c, 14.5, 0.0, tau);
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.08);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    }
    let pencil = match colour {
        Some((r, g, b)) => {
            cr.arc(c, c, 11.0, 0.0, tau);
            cr.set_source_rgb(r, g, b);
            let _ = cr.fill();
            if needs_dark_pencil(r, g, b) { (0.133, 0.133, 0.149) } else { (1.0, 1.0, 1.0) }
        }
        None => {
            cr.arc(c, c, 10.0, 0.0, tau);
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.3);
            cr.set_line_width(2.0);
            let _ = cr.stroke();
            (0.706, 0.706, 0.729)
        }
    };
    // Pencil, on a 24-unit grid scaled to 12 px and centred.
    let _ = cr.save();
    cr.translate(c - 6.0, c - 6.0);
    cr.scale(0.5, 0.5);
    cr.set_source_rgb(pencil.0, pencil.1, pencil.2);
    cr.set_line_width(2.0);
    cr.set_line_join(gtk::cairo::LineJoin::Round);
    cr.set_line_cap(gtk::cairo::LineCap::Round);
    cr.move_to(2.5, 21.5);
    cr.line_to(4.0, 16.0);
    cr.line_to(17.0, 3.0);
    cr.line_to(21.0, 7.0);
    cr.line_to(8.0, 20.0);
    cr.close_path();
    let _ = cr.stroke();
    cr.move_to(14.5, 5.5);
    cr.line_to(18.5, 9.5);
    let _ = cr.stroke();
    let _ = cr.restore();
}

/// A small screen with the glow drawn around its edges.
fn glow_preview(ctx: &Ctx) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(200).content_height(124).valign(gtk::Align::Center).build();
    area.set_draw_func(glib::clone!(
        #[strong] ctx,
        move |_, cr, w, h| {
            let cfg = ctx.cfg();
            let c = gdk::RGBA::parse(cfg.border_color.as_str()).unwrap_or(gdk::RGBA::new(0.55, 0.36, 0.96, 1.0));
            let (w, h) = (w as f64, h as f64);
            let r = 8.0;
            let rounded = |cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64| {
                cr.new_sub_path();
                cr.arc(x + w - r, y + r, r, -90f64.to_radians(), 0.0);
                cr.arc(x + w - r, y + h - r, r, 0.0, 90f64.to_radians());
                cr.arc(x + r, y + h - r, r, 90f64.to_radians(), 180f64.to_radians());
                cr.arc(x + r, y + r, r, 180f64.to_radians(), 270f64.to_radians());
                cr.close_path();
            };
            rounded(cr, 0.0, 0.0, w, h, r);
            cr.set_source_rgb(0.09, 0.09, 0.1);
            let _ = cr.fill_preserve();
            cr.clip();
            // Glow: gradients fading in from each edge.
            let depth = 10.0 + cfg.border_width as f64 * 2.5;
            let (cr_, cg, cb) = (c.red() as f64, c.green() as f64, c.blue() as f64);
            for (x0, y0, x1, y1, rx, ry, rw, rh) in [
                (0.0, 0.0, 0.0, depth, 0.0, 0.0, w, depth),
                (0.0, h, 0.0, h - depth, 0.0, h - depth, w, depth),
                (0.0, 0.0, depth, 0.0, 0.0, 0.0, depth, h),
                (w, 0.0, w - depth, 0.0, w - depth, 0.0, depth, h),
            ] {
                let g = gtk::cairo::LinearGradient::new(x0, y0, x1, y1);
                g.add_color_stop_rgba(0.0, cr_, cg, cb, 0.6);
                g.add_color_stop_rgba(1.0, cr_, cg, cb, 0.0);
                let _ = cr.set_source(&g);
                cr.rectangle(rx, ry, rw, rh);
                let _ = cr.fill();
            }
            // A window in the middle and the pill on top.
            rounded(cr, w * 0.2, h * 0.3, w * 0.6, h * 0.5, 5.0);
            cr.set_source_rgb(0.18, 0.18, 0.2);
            let _ = cr.fill();
            rounded(cr, w * 0.25, -6.0, w * 0.5, 20.0, 6.0);
            cr.set_source_rgb(cr_ * 0.85, cg * 0.85, cb * 0.85);
            let _ = cr.fill();
            // "● Agent in control": the dot is drawn as a circle, not the
            // "●" glyph — cairo's toy text API can't shape it on every font
            // and falls back to a tofu box (shows as "]"). Dark text on a
            // light glow colour, as on the real label.
            if needs_dark_pencil(cr_, cg, cb) { cr.set_source_rgb(0.133, 0.133, 0.149) } else { cr.set_source_rgb(1.0, 1.0, 1.0) }
            cr.select_font_face("Sans", gtk::cairo::FontSlant::Normal, gtk::cairo::FontWeight::Bold);
            cr.set_font_size(8.5);
            let text = "Agent in control";
            let dot_gap = 6.0;
            if let Ok(ext) = cr.text_extents(text) {
                let total_width = dot_gap + ext.width();
                let start_x = (w - total_width) / 2.0;
                cr.new_sub_path();
                cr.arc(start_x + 1.5, 6.0, 1.5, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
                cr.move_to(start_x + dot_gap, 9.5);
                let _ = cr.show_text(text);
            }
            // Edge line.
            rounded(cr, 0.5, 0.5, w - 1.0, h - 1.0, r);
            cr.set_source_rgba(cr_, cg, cb, 0.75);
            cr.set_line_width(1.0);
            let _ = cr.stroke();
        }
    ));
    ctx.on_refresh(glib::clone!(#[weak] area, move || area.queue_draw()));
    area
}

pub fn glow(ctx: &Ctx) -> gtk::Box {
    let body = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    let top = gtk::Box::builder().spacing(20).margin_start(16).margin_end(16).margin_top(16).margin_bottom(16).build();
    top.append(&glow_preview(ctx));
    let controls = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).valign(gtk::Align::Center).build();
    controls.append(&crate::ui::label("Colour", &["bs-summary"]));
    let swatches = gtk::Box::builder().spacing(4).valign(gtk::Align::Center).build();
    let mut first: Option<gtk::ToggleButton> = None;
    let buttons: Vec<gtk::ToggleButton> = SWATCHES
        .iter()
        .enumerate()
        .map(|(i, (hex, name))| {
            let b = gtk::ToggleButton::builder()
                .css_classes(["bs-swatch", &format!("sw-{i}")])
                .tooltip_text(*name)
                // CSS min-width/min-height is only a floor: without an
                // explicit request *and* valign/halign pinned to Center
                // (instead of the default Fill), the button stretches to
                // the row's full height and comes out an oval, not a circle.
                .width_request(SWATCH_SLOT)
                .height_request(SWATCH_SLOT)
                .valign(gtk::Align::Center)
                .halign(gtk::Align::Center)
                .build();
            if let Some(f) = &first { b.set_group(Some(f)) } else { first = Some(b.clone()) }
            let hex = hex.to_string();
            b.connect_toggled(glib::clone!(
                #[strong] ctx,
                move |b| if b.is_active() && !ctx.cfg().border_color.eq_ignore_ascii_case(&hex) {
                    ctx.update(|c| c.border_color = hex.clone());
                }
            ));
            swatches.append(&b);
            b
        })
        .collect();
    // The custom-colour swatch (design/beeust-settings.pen, "3 · Custom
    // swatch with an edit badge"), drawn by draw_custom_swatch.
    let custom_area = gtk::DrawingArea::builder().content_width(SWATCH_SLOT).content_height(SWATCH_SLOT).build();
    custom_area.set_draw_func(glib::clone!(
        #[strong] ctx,
        move |_, cr, _, _| {
            let cfg = ctx.cfg();
            let custom = custom_colour(&cfg);
            let active = custom.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(&cfg.border_color));
            let rgb = custom
                .as_deref()
                .and_then(|c| gdk::RGBA::parse(c).ok())
                .map(|c| (c.red() as f64, c.green() as f64, c.blue() as f64));
            draw_custom_swatch(cr, rgb, active);
        }
    ));
    let custom_overlay = gtk::Box::builder().valign(gtk::Align::Center).halign(gtk::Align::Center).build();
    custom_overlay.append(&custom_area);
    custom_overlay.set_cursor_from_name(Some("pointer"));
    let pick = glib::clone!(
        #[strong] ctx, #[weak] custom_overlay,
        move || {
            let dialog = gtk::ColorDialog::builder().with_alpha(false).title("Custom colour").build();
            let initial = gdk::RGBA::parse(ctx.cfg().border_color.as_str()).ok();
            let parent = custom_overlay.root().and_downcast::<gtk::Window>();
            dialog.choose_rgba(
                parent.as_ref(),
                initial.as_ref(),
                gio::Cancellable::NONE,
                glib::clone!(
                    #[strong] ctx,
                    move |result| {
                        if let Ok(rgba) = result {
                            let hex = to_hex(&rgba);
                            ctx.update(|c| {
                                c.border_color = hex.clone();
                                c.custom_color = Some(hex);
                            });
                        }
                    }
                ),
            );
        }
    );
    let custom_click = gtk::GestureClick::new();
    custom_click.connect_released(glib::clone!(
        #[strong] ctx,
        move |_, _, _, _| {
            let cfg = ctx.cfg();
            match custom_colour(&cfg) {
                // A saved custom colour that isn't in use: a click selects
                // it; clicking it again, once in use, changes it.
                Some(c) if !c.eq_ignore_ascii_case(&cfg.border_color) => ctx.update(|cfg| cfg.border_color = c),
                _ => pick(),
            }
        }
    ));
    custom_overlay.add_controller(custom_click);
    ctx.on_refresh(glib::clone!(
        #[strong] ctx, #[weak] custom_overlay, #[weak] custom_area,
        move || {
            let cfg = ctx.cfg();
            custom_overlay.set_tooltip_text(Some(match custom_colour(&cfg) {
                Some(c) if c.eq_ignore_ascii_case(&cfg.border_color) => "Custom colour · click to change it",
                Some(_) => "Custom colour",
                None => "Choose a custom colour",
            }));
            custom_area.queue_draw();
        }
    ));
    swatches.append(&custom_overlay);
    controls.append(&swatches);
    let preview = gtk::Button::builder().label("Preview glow").halign(gtk::Align::Start).build();
    preview.connect_clicked(glib::clone!(#[strong] ctx, move |_| preview_glow(&ctx)));
    controls.append(&preview);
    top.append(&controls);
    body.append(&top);
    ctx.on_refresh(glib::clone!(
        #[strong] ctx,
        move || {
            let hex = ctx.cfg().border_color;
            let preset = is_preset(&hex);
            for (b, (h, _)) in buttons.iter().zip(SWATCHES) {
                if h.eq_ignore_ascii_case(&hex) {
                    if !b.is_active() {
                        b.set_active(true);
                    }
                } else if !preset && b.is_active() {
                    // A genuinely custom colour: no preset should show selected.
                    b.set_active(false);
                }
            }
        }
    ));

    let list = rows();
    list.append(&crate::ui::stepper_row(
        "Glow size",
        Some("How far the glow reaches into the screen"),
        1.0, 32.0, 1.0, ctx.cfg().border_width as f64,
        |v| format!("{v:.0}"),
        glib::clone!(#[strong] ctx, move |v| ctx.update(|c| c.border_width = v as u32)),
    ));
    list.append(&crate::ui::stepper_row(
        "Stay bright after each action",
        None,
        1.0, 60.0, 1.0, ctx.cfg().border_linger_secs as f64,
        |v| format!("{v:.0} s"),
        glib::clone!(#[strong] ctx, move |v| ctx.update(|c| c.border_linger_secs = v as u32)),
    ));
    let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
    sep.set_opacity(0.4);
    body.append(&sep);
    body.append(&list);
    body
}

// ---------------------------------------------------------------- sessions

fn minutes(secs: u32) -> String {
    if secs % 60 == 0 { format!("{} min", secs / 60) } else { format!("{secs} s") }
}

pub fn sessions_summary(cfg: &Config) -> String {
    format!(
        "Ends after {} idle · blocked apps {} · {} px",
        minutes(cfg.session_idle_secs.max(10)),
        if cfg.redact_blocked { "hidden" } else { "visible" },
        cfg.max_screenshot_width
    )
}

pub fn sessions(ctx: &Ctx) -> gtk::ListBox {
    let list = rows();
    let cfg = ctx.cfg();
    list.append(&crate::ui::stepper_row(
        "End a session after no activity for",
        Some("Frees the screen if an agent forgets to finish"),
        10.0, 900.0, 10.0, cfg.session_idle_secs as f64,
        |v| format!("{v:.0} s"),
        glib::clone!(#[strong] ctx, move |v| ctx.update(|c| c.session_idle_secs = v as u32)),
    ));
    let redact = adw::SwitchRow::builder().title("Hide blocked apps in screenshots").active(cfg.redact_blocked).build();
    redact.connect_active_notify(glib::clone!(#[strong] ctx, move |r| ctx.update(|c| c.redact_blocked = r.is_active())));
    list.append(&redact);
    let require = adw::SwitchRow::builder()
        .title("Require the screen glow")
        .subtitle("Refuse to act whenever the glow can't be shown")
        .active(cfg.require_extension)
        .build();
    require.connect_active_notify(glib::clone!(#[strong] ctx, move |r| ctx.update(|c| c.require_extension = r.is_active())));
    list.append(&require);
    list.append(&crate::ui::stepper_row(
        "Screenshot width sent to agents",
        Some("Smaller is faster and cheaper; larger shows more detail"),
        640.0, 3840.0, 64.0, cfg.max_screenshot_width as f64,
        |v| format!("{v:.0} px"),
        glib::clone!(#[strong] ctx, move |v| ctx.update(|c| c.max_screenshot_width = v as u32)),
    ));
    list
}

// ---------------------------------------------------------------- access

pub fn access_summary(cfg: &Config) -> String {
    format!(
        "{} · {} · top-bar icon {}",
        if extension_running() { "Extension running" } else { "Extension not running" },
        if token_path().exists() { "access granted" } else { "access not granted" },
        if cfg.show_topbar_icon { "on" } else { "off" }
    )
}

pub fn access(ctx: &Ctx) -> gtk::ListBox {
    let list = rows();
    use beeust_config::platform::{Platform, Provider};
    let provider = Platform::detect().provider();
    let ext = adw::ActionRow::builder()
        .title(if provider == Provider::Overlay { "Beeust overlay" } else { "GNOME Shell extension" })
        .build();
    let show = gtk::Button::builder().label("Show glow").valign(gtk::Align::Center).build();
    show.connect_clicked(glib::clone!(#[strong] ctx, move |_| preview_glow(&ctx)));
    ext.add_suffix(&show);
    list.append(&ext);

    let access = adw::ActionRow::builder().title("Saved screen and input access").build();
    let revoke = gtk::Button::builder().label("Revoke").valign(gtk::Align::Center).css_classes(["destructive-action"]).build();
    revoke.connect_clicked(glib::clone!(
        #[strong] ctx,
        move |_| {
            match std::fs::remove_file(token_path()) {
                Ok(()) => ctx.toast("Access revoked. You'll be asked again the next time an agent connects."),
                Err(e) => ctx.toast(&format!("Couldn't revoke: {e}")),
            }
            ctx.refresh();
        }
    ));
    access.add_suffix(&revoke);
    let on_x11 = Platform::detect().session == beeust_config::platform::SessionType::X11;
    if on_x11 {
        // No portal approval to revoke on X11: Beeust's own switch is the consent.
        let allow = adw::SwitchRow::builder()
            .title("Allow agents to control this X11 desktop")
            .subtitle("X11 has no permission dialog. Any app can read the screen and fake input there, so the glow and blocked apps are best-effort")
            .active(ctx.cfg().allow_x11)
            .build();
        allow.connect_active_notify(glib::clone!(#[strong] ctx, move |r| ctx.update(|c| c.allow_x11 = r.is_active())));
        list.append(&allow);
    } else {
        list.append(&access);
    }

    let topbar = adw::SwitchRow::builder()
        .title("Show Beeust in the top bar")
        .subtitle("Quick status and the allow switch, one click away")
        .active(ctx.cfg().show_topbar_icon)
        .build();
    topbar.connect_active_notify(glib::clone!(#[strong] ctx, move |r| ctx.update(|c| c.show_topbar_icon = r.is_active())));
    list.append(&topbar);

    ctx.on_refresh(glib::clone!(
        #[weak] ext, #[weak] show, #[weak] access, #[weak] revoke,
        move || {
            let running = extension_running();
            let platform = Platform::detect();
            match (running, platform.provider()) {
                (true, Provider::Overlay) => ext.set_subtitle("Running · draws the glow and reports windows"),
                (true, _) => ext.set_subtitle("Running · draws the glow and the top-bar icon"),
                (false, Provider::GnomeExtension) => {
                    ext.set_subtitle("Not running · log out and back in, or run: gnome-extensions enable beeust@beeust.dev")
                }
                (false, Provider::Overlay) => ext.set_subtitle("Not running · log out and back in, or run: beeust-overlay &"),
                (false, Provider::None) => ext.set_subtitle(&format!("Not available on {platform} yet")),
            }
            show.set_sensitive(running);
            let granted = token_path().exists();
            access.set_subtitle(if granted {
                "Granted · agents reconnect without asking"
            } else {
                "Not granted · your desktop asks when an agent first connects"
            });
            revoke.set_sensitive(granted);
        }
    ));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(hex: &str) -> (f64, f64, f64) {
        let c = gdk::RGBA::parse(hex).unwrap();
        (c.red() as f64, c.green() as f64, c.blue() as f64)
    }

    #[test]
    fn pencil_contrasts_with_the_custom_colour() {
        for dark in ["#000000", "#101014", "#1A237E", "#63452C", "#8B5CF6", "#E01B24", "#808080"] {
            let (r, g, b) = rgb(dark);
            assert!(!needs_dark_pencil(r, g, b), "{dark} should get a white pencil");
        }
        for light in ["#FFFFFF", "#F9E2AF", "#F6D32D", "#A8E6CF", "#D0D0D8"] {
            let (r, g, b) = rgb(light);
            assert!(needs_dark_pencil(r, g, b), "{light} should get a dark pencil");
        }
    }

    /// Renders the custom swatch (empty, then a run of colours from dark to
    /// light, in use and not) on the card colour to raw RGB files
    /// (BEEUST_SWATCH_DUMP=dir), at 1× and 12×, for eyeballing.
    #[test]
    fn dump_custom_swatch() {
        let Some(dir) = std::env::var_os("BEEUST_SWATCH_DUMP") else { return };
        let colours = ["#000000", "#1A237E", "#63452C", "#E01B24", "#8B5CF6", "#808080", "#FF7800", "#2EC27E", "#F6D32D", "#F9E2AF", "#FFFFFF"];
        let mut cells: Vec<(Option<(f64, f64, f64)>, bool)> = vec![(None, false)];
        cells.extend(colours.iter().map(|c| (Some(rgb(c)), false)));
        cells.push((None, false));
        cells.extend(colours.iter().map(|c| (Some(rgb(c)), true)));
        for scale in [1, 6] {
            let (w, h) = (12 * 40 * scale, 2 * 40 * scale);
            let mut surface = gtk::cairo::ImageSurface::create(gtk::cairo::Format::Rgb24, w, h).unwrap();
            {
                let cr = gtk::cairo::Context::new(&surface).unwrap();
                cr.set_source_rgb(0.18, 0.18, 0.196);
                let _ = cr.paint();
                cr.scale(scale as f64, scale as f64);
                for (i, (colour, active)) in cells.iter().enumerate() {
                    // Own group per swatch, as GTK gives each widget.
                    cr.push_group();
                    cr.translate((i % 12) as f64 * 40.0 + 5.0, (i / 12) as f64 * 40.0 + 5.0);
                    draw_custom_swatch(&cr, *colour, *active);
                    let _ = cr.pop_group_to_source();
                    let _ = cr.paint();
                }
            }
            let stride = surface.stride() as usize;
            let data = surface.data().unwrap();
            let mut rgb = Vec::with_capacity((w * h * 3) as usize);
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let p = &data[y * stride + x * 4..];
                    rgb.extend_from_slice(&[p[2], p[1], p[0]]);
                }
            }
            std::fs::write(std::path::Path::new(&dir).join(format!("swatch_{w}x{h}.rgb")), rgb).unwrap();
        }
    }
}
