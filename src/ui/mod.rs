pub mod help;
pub mod parameter_grid;
pub mod status_bar;

use crate::commands::{self, Command, Outcome};
use crate::helpers;
use crate::i18n::Translator;
use crate::parameter_entries::{side_has_groups, Side};
use crate::presets;
use crate::state::{AppState, ImportSummary};
use crate::tc;
use crate::tray::{spawn_tray, TrayEvent};

use gtk::gdk;
use gtk::gdk::SELECTION_CLIPBOARD;
use gtk::gdk_pixbuf::Pixbuf;
use gtk::gio;
use gtk::glib::{self, Propagation};
use gtk::prelude::*;
use gtk::{
    Application, ApplicationWindow, Box as GtkBox, Button, CheckButton, ComboBoxText, Dialog,
    DialogFlags, Entry, Expander, FileChooserAction, FileChooserDialog, FileFilter, Image, Label,
    Menu, MenuButton, MenuItem, MessageDialog, MessageType, Orientation, ResponseType, Separator,
    SeparatorMenuItem, SpinButton,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub type RetranslateFn = std::boxed::Box<dyn Fn(&Translator)>;
pub type RetranslateRegistry = Rc<RefCell<Vec<RetranslateFn>>>;

pub fn reg_fn(reg: &RetranslateRegistry, f: impl Fn(&Translator) + 'static) {
    reg.borrow_mut().push(std::boxed::Box::new(f));
}

pub fn reg_label(reg: &RetranslateRegistry, label: &Label, key: &'static str) {
    let lbl = label.clone();
    reg_fn(reg, move |tr| lbl.set_text(&tr.t(key)));
}

pub fn reg_button(reg: &RetranslateRegistry, btn: &Button, key: &'static str) {
    let b = btn.clone();
    reg_fn(reg, move |tr| b.set_tooltip_text(Some(&tr.t(key))));
}

pub fn reg_placeholder(reg: &RetranslateRegistry, entry: &Entry, key: &'static str) {
    let e = entry.clone();
    reg_fn(reg, move |tr| e.set_placeholder_text(Some(&tr.t(key))));
}

fn reg_menu_item(reg: &RetranslateRegistry, item: &MenuItem, key: &'static str) {
    let it = item.clone();
    reg_fn(reg, move |tr| it.set_label(&tr.t(key)));
}

fn icon_button(icon: &str, tooltip: &str) -> Button {
    let b = Button::new();
    b.set_image(Some(&Image::from_icon_name(
        Some(icon),
        gtk::IconSize::Button,
    )));
    b.set_relief(gtk::ReliefStyle::Normal);
    b.set_tooltip_text(Some(tooltip));
    b
}

fn is_dark_theme() -> bool {
    gtk::Settings::default()
        .and_then(|s| {
            s.gtk_theme_name()
                .map(|n| n.to_lowercase().contains("dark"))
        })
        .unwrap_or(false)
}

/// Combo row label: the startup-default preset is marked with a star. The
/// preset id stays the bare name; only the display text carries the marker.
fn preset_display_name(name: &str, startup: Option<&str>) -> String {
    if Some(name) == startup {
        format!("{name} ★")
    } else {
        name.to_string()
    }
}

fn refresh_status(
    label: &Label,
    state: &AppState,
    iface_combo: &ComboBoxText,
    entries: &parameter_grid::ParameterEntries,
) {
    if state.is_active() {
        let config = state.current_config();
        if config.is_empty() {
            label.set_text("");
        } else {
            let mut markup = glib::markup_escape_text(&config).to_string();
            if state.active_egress() && state.active_ingress() {
                let note = format!(
                    "\n<span foreground=\"gray\"><small>{}</small></span>",
                    glib::markup_escape_text(&state.t("preview.ingress_note"))
                );
                markup.push_str(&note);
            }
            label.set_markup(&markup);
        }
        return;
    }
    let iface = iface_combo
        .active_text()
        .map(|s| s.to_string())
        .unwrap_or_else(|| "lo".into());
    let params = entries.get_params();
    match commands::build_preview_sequence(&iface, &params) {
        Ok(steps) => {
            let mut lines = vec![state.t("preview.main_note")];
            for args in &steps {
                // qdisc/filter steps belong to tc; ip and modprobe steps
                // already start with their own binary name.
                let prefix = match args.first().map(String::as_str) {
                    Some("qdisc") | Some("filter") => "tc ",
                    _ => "",
                };
                lines.push(format!("{prefix}{}", args.join(" ")));
            }
            let preview = lines.join("\n");
            let markup = format!(
                "<span foreground=\"gray\"><small>{}</small></span>",
                glib::markup_escape_text(&preview)
            );
            label.set_markup(&markup);
        }
        Err(e) => {
            let msg = state.t_with("preview.invalid", &[("error", &state.error_message(&e))]);
            label.set_markup(&format!(
                "<span foreground=\"#a00\"><small>{}</small></span>",
                glib::markup_escape_text(&msg)
            ));
        }
    }
}

fn fit_window_to_content(window: &gtk::ApplicationWindow, vbox: &gtk::Box) {
    let window = window.clone();
    let vbox = vbox.clone();
    glib::timeout_add_local_once(Duration::ZERO, move || {
        let (_, natural) = vbox.preferred_height();
        let (width, _) = window.size();
        window.resize(width, natural);
    });
}

fn set_window_icon(window: &ApplicationWindow) {
    if let Some(theme) = gtk::IconTheme::default() {
        if let Ok(Some(pixbuf)) = theme.load_icon("badwire", 48, gtk::IconLookupFlags::empty()) {
            window.set_icon(Some(&pixbuf));
            return;
        }
    }
    for size in &[48, 64, 256] {
        let icon_path = format!("assets/icons/{}x{}/badwire.png", size, size);
        if let Ok(pixbuf) = Pixbuf::from_file(&icon_path) {
            window.set_icon(Some(&pixbuf));
            break;
        }
    }
}

pub fn build_ui(app: &Application, state: AppState) {
    let window = ApplicationWindow::new(app);
    window.set_title(&state.t("app.title"));
    window.set_default_size(-1, -1);
    window.set_resizable(true);
    window.add_events(gdk::EventMask::KEY_PRESS_MASK);
    set_window_icon(&window);

    let reg: RetranslateRegistry = Rc::new(RefCell::new(Vec::new()));

    let dirty = Rc::new(RefCell::new(false));
    let set_dirty = {
        let window = window.clone();
        let state = state.clone();
        let dirty = dirty.clone();
        move |d: bool| {
            if *dirty.borrow() == d {
                return;
            }
            *dirty.borrow_mut() = d;
            let title = state.t("app.title");
            let new_title = if d { format!("{title} *") } else { title };
            window.set_title(&new_title);
        }
    };

    let vbox = GtkBox::new(Orientation::Vertical, 8);
    vbox.set_margin(12);

    let help_button = icon_button("help-about-symbolic", &state.t("help.tooltip"));
    reg_button(&reg, &help_button, "help.tooltip");

    let update_button = Button::new();
    update_button.set_image(Some(&Image::from_icon_name(
        Some("software-update-available-symbolic"),
        gtk::IconSize::Button,
    )));
    update_button.set_relief(gtk::ReliefStyle::Normal);
    update_button.set_no_show_all(true);
    let update_found: Arc<std::sync::Mutex<Option<(String, String)>>> =
        Arc::new(std::sync::Mutex::new(None));
    {
        let update_found = update_found.clone();
        let window = window.clone();
        update_button.connect_clicked(move |_| {
            let url = update_found
                .lock()
                .ok()
                .and_then(|guard| guard.as_ref().map(|(url, _)| url.clone()));
            if let Some(url) = url {
                if let Err(e) = gtk::show_uri_on_window(Some(&window), &url, 0) {
                    tracing::warn!(error = %e, "failed to open release page");
                }
            }
        });
    }

    let lang_label = Label::new(Some(&state.t("lang.label")));
    reg_label(&reg, &lang_label, "lang.label");
    let lang_combo = ComboBoxText::new();
    for lang in state.available_languages() {
        lang_combo.append(Some(lang.as_str()), &lang);
    }
    let cur_lang = state.current_language();
    lang_combo.set_active_id(Some(cur_lang.as_str()));

    let dep_label = Label::new(None);
    dep_label.set_halign(gtk::Align::Start);
    dep_label.set_xalign(0.0);
    dep_label.set_line_wrap(true);
    let missing = helpers::check_dependencies();
    if missing.is_empty() {
        dep_label.set_text("");
    } else {
        let text = state.t_with("error.dep_missing", &[("names", &missing.join(", "))]);
        dep_label.set_markup(&format!(
            "<span foreground=\"#a00\">{}</span>",
            glib::markup_escape_text(&text)
        ));
    }
    if !missing.is_empty() {
        vbox.pack_start(&dep_label, false, false, 0);
    }

    let iface_label = Label::new(Some(&state.t("interface.label")));
    reg_label(&reg, &iface_label, "interface.label");
    let iface_combo = ComboBoxText::new();
    for iface in helpers::get_network_interfaces() {
        iface_combo.append(Some(iface.as_str()), &iface);
    }
    iface_combo.set_active(Some(0));
    let iface_refresh = icon_button("view-refresh-symbolic", &state.t("iface.refresh"));

    let preset_label = Label::new(Some(&state.t("preset.label")));
    reg_label(&reg, &preset_label, "preset.label");

    let preset_combo = ComboBoxText::new();
    {
        let ps = state.get_presets();
        let startup =
            presets::load_startup_preset().filter(|name| ps.iter().any(|p| &p.name == name));
        for p in &ps {
            let display = preset_display_name(&p.name, startup.as_deref());
            preset_combo.append(Some(&p.name), &display);
        }
        if !ps.is_empty() {
            // The preset marked as the startup default wins, when it exists.
            let idx = startup
                .as_deref()
                .and_then(|name| ps.iter().position(|p| p.name == name))
                .unwrap_or(0);
            preset_combo.set_active(Some(idx as u32));
        }
    }

    let save_button = icon_button("document-save-symbolic", &state.t("button.save"));
    reg_button(&reg, &save_button, "button.save");

    let reset_form_button = icon_button("edit-clear-all-symbolic", &state.t("button.reset_form"));
    reg_button(&reg, &reset_form_button, "button.reset_form");

    let presets_menu = Menu::new();
    let menu_set_default = MenuItem::with_label(&state.t("presets.menu.set_default"));
    let menu_delete = MenuItem::with_label(&state.t("button.delete"));
    let menu_reset = MenuItem::with_label(&state.t("button.reset"));
    let menu_import = MenuItem::with_label(&state.t("button.import"));
    let menu_export = MenuItem::with_label(&state.t("button.export"));
    menu_delete.style_context().add_class("destructive-action");
    menu_reset.style_context().add_class("destructive-action");
    for (item, key) in [
        (&menu_set_default, "presets.menu.set_default"),
        (&menu_delete, "button.delete"),
        (&menu_reset, "button.reset"),
        (&menu_import, "button.import"),
        (&menu_export, "button.export"),
    ] {
        reg_menu_item(&reg, item, key);
    }
    presets_menu.append(&menu_set_default);
    presets_menu.append(&menu_delete);
    presets_menu.append(&menu_reset);
    presets_menu.append(&SeparatorMenuItem::new());
    presets_menu.append(&menu_import);
    presets_menu.append(&menu_export);
    presets_menu.show_all();

    let presets_menu_button = MenuButton::new();
    presets_menu_button.set_image(Some(&Image::from_icon_name(
        Some("open-menu-symbolic"),
        gtk::IconSize::Button,
    )));
    presets_menu_button.set_relief(gtk::ReliefStyle::Normal);
    presets_menu_button.set_tooltip_text(Some(&state.t("presets.menu.tooltip")));
    presets_menu_button.set_popup(Some(&presets_menu));
    {
        let b = presets_menu_button.clone();
        reg_fn(&reg, move |tr| {
            b.set_tooltip_text(Some(&tr.t("presets.menu.tooltip")))
        });
    }

    let controls_iface = GtkBox::new(Orientation::Horizontal, 6);
    controls_iface.pack_start(&iface_label, false, false, 0);
    controls_iface.pack_start(&iface_combo, false, false, 0);
    controls_iface.pack_start(&iface_refresh, false, false, 0);
    controls_iface.pack_start(&GtkBox::new(Orientation::Horizontal, 0), true, true, 0);
    controls_iface.pack_start(&update_button, false, false, 0);
    controls_iface.pack_start(&lang_label, false, false, 0);
    controls_iface.pack_start(&lang_combo, false, false, 0);
    controls_iface.pack_start(&help_button, false, false, 0);
    vbox.pack_start(&controls_iface, false, false, 0);

    let controls_preset = GtkBox::new(Orientation::Horizontal, 6);
    controls_preset.pack_start(&preset_label, false, false, 0);
    controls_preset.pack_start(&preset_combo, true, true, 0);
    controls_preset.pack_start(&Separator::new(Orientation::Vertical), false, false, 6);
    controls_preset.pack_start(&reset_form_button, false, false, 0);
    controls_preset.pack_start(&save_button, false, false, 0);
    controls_preset.pack_start(&presets_menu_button, false, false, 0);
    vbox.pack_start(&controls_preset, false, false, 0);

    let (parameters, advanced_container) =
        state.with_translator(|tr| parameter_grid::build_parameter_grid(&vbox, &reg, tr));
    let parameters = Rc::new(parameters);

    let (indicator, status_label, countdown_label, copy_button) =
        status_bar::build_status_bar(&state);
    let status_row =
        status_bar::retained_container(&indicator, &status_label, &countdown_label, &copy_button);
    let countdown = Rc::new(RefCell::new(status_bar::AutoStopCountdown::new(
        countdown_label,
    )));

    let options_row = GtkBox::new(Orientation::Horizontal, 6);
    let autostop_check = CheckButton::with_label(&state.t("option.autostop"));
    {
        let cb = autostop_check.clone();
        reg_fn(&reg, move |tr| cb.set_label(&tr.t("option.autostop")));
    }
    let autostop_spin = SpinButton::with_range(1.0, 3600.0, 1.0);
    autostop_spin.set_value(60.0);
    autostop_spin.set_width_chars(5);
    autostop_spin.set_sensitive(false);
    {
        let spin = autostop_spin.clone();
        autostop_check.connect_toggled(move |cb| {
            spin.set_sensitive(cb.is_active());
        });
    }
    let autostop_suffix = Label::new(Some(&state.t("option.autostop.suffix")));
    reg_label(&reg, &autostop_suffix, "option.autostop.suffix");
    options_row.pack_start(&autostop_check, false, false, 0);
    options_row.pack_start(&autostop_spin, false, false, 0);
    options_row.pack_start(&autostop_suffix, false, false, 0);
    options_row.pack_start(&GtkBox::new(Orientation::Horizontal, 0), true, true, 0);

    advanced_container.pack_start(&options_row, false, false, 4);

    let expander = Expander::new(Some(&state.t("expander.advanced")));
    {
        let exp = expander.clone();
        reg_fn(&reg, move |tr| {
            exp.set_label(Some(&tr.t("expander.advanced")))
        });
    }
    expander.add(&advanced_container);
    vbox.pack_start(&expander, false, false, 0);

    {
        let window = window.clone();
        let vbox = vbox.clone();
        expander.connect_notify_local(Some("expanded"), move |_, _| {
            fit_window_to_content(&window, &vbox);
        });
    }
    {
        let window = window.clone();
        let vbox = vbox.clone();
        parameters.loss_model.connect_changed(move |_| {
            fit_window_to_content(&window, &vbox);
        });
    }

    let spacer = GtkBox::new(Orientation::Vertical, 0);
    vbox.pack_start(&spacer, true, true, 0);

    let actions_row = GtkBox::new(Orientation::Horizontal, 6);
    let toggle_button = Button::with_label(&state.t("button.start"));
    toggle_button.set_hexpand(true);
    toggle_button.set_property("name", "badwire-toggle");
    {
        let provider = gtk::CssProvider::new();
        let _ = provider.load_from_data(
            b"#badwire-toggle { min-height: 22px; padding-top: 2px; padding-bottom: 2px; }",
        );
        if let Some(screen) = gdk::Screen::default() {
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    }
    {
        let state = state.clone();
        let tb = toggle_button.clone();
        reg_fn(&reg, move |tr| {
            let active = state.is_active();
            tb.set_label(&tr.t(if active {
                "button.stop"
            } else {
                "button.start"
            }));
        });
    }

    actions_row.pack_start(&toggle_button, true, true, 0);
    vbox.pack_start(&actions_row, false, false, 4);
    vbox.pack_start(&status_row, false, false, 0);

    let numeric_entries = [
        &parameters.delay,
        &parameters.jitter,
        &parameters.loss,
        &parameters.loss_corr,
        &parameters.gemodel_p13,
        &parameters.gemodel_p31,
        &parameters.gemodel_p32,
        &parameters.gemodel_p23,
        &parameters.reorder,
        &parameters.reorder_corr,
        &parameters.corrupt,
        &parameters.corrupt_corr,
        &parameters.duplicate,
        &parameters.duplicate_corr,
        &parameters.limit,
        &parameters.rate_value,
    ];
    for entry in &numeric_entries {
        let status_clone = status_label.clone();
        let state_clone = state.clone();
        let iface_clone = iface_combo.clone();
        let entries_clone = parameters.clone();
        let dirty_clone = set_dirty.clone();
        entry.connect_changed(move |entry| {
            let text = entry.text().to_string();
            let filtered = helpers::filter_numeric(&text);
            if filtered != text {
                entry.set_text(&filtered);
            }
            dirty_clone(true);
            refresh_status(&status_clone, &state_clone, &iface_clone, &entries_clone);
        });
    }

    for chips in parameters.all_dir_chips() {
        for btn in [chips.in_.clone(), chips.out.clone()] {
            let status_clone = status_label.clone();
            let state_clone = state.clone();
            let iface_clone = iface_combo.clone();
            let entries_clone = parameters.clone();
            let dirty_clone = set_dirty.clone();
            btn.connect_toggled(move |_| {
                dirty_clone(true);
                refresh_status(&status_clone, &state_clone, &iface_clone, &entries_clone);
            });
        }
    }
    {
        let entries_s = parameters.clone();
        let iface_s = iface_combo.clone();
        let sync_in = Rc::new(move || {
            let enabled = iface_s.active_text().as_deref() != Some("lo");
            for chips in entries_s.all_dir_chips() {
                chips.in_.set_sensitive(enabled);
            }
        });
        let sync_a = Rc::clone(&sync_in);
        iface_combo.connect_changed(move |_| sync_a());
        sync_in();
    }

    {
        let e = parameters.clone();
        let p = status_label.clone();
        let s = state.clone();
        let i = iface_combo.clone();
        let d = set_dirty.clone();
        parameters.distribution.connect_changed(move |_| {
            d(true);
            refresh_status(&p, &s, &i, &e);
        });
    }
    {
        let e = parameters.clone();
        let p = status_label.clone();
        let s = state.clone();
        let i = iface_combo.clone();
        let d = set_dirty.clone();
        parameters.loss_model.connect_changed(move |_| {
            d(true);
            refresh_status(&p, &s, &i, &e);
        });
    }
    {
        let e = parameters.clone();
        let p = status_label.clone();
        let s = state.clone();
        let i = iface_combo.clone();
        let d = set_dirty.clone();
        parameters.rate_unit.connect_changed(move |_| {
            d(true);
            refresh_status(&p, &s, &i, &e);
        });
    }

    {
        let state_c = state.clone();
        let p = status_label.clone();
        let e = parameters.clone();
        let i = iface_combo.clone();
        iface_combo.connect_changed(move |_| {
            refresh_status(&p, &state_c, &i, &e);
        });
    }

    {
        reg_button(&reg, &iface_refresh, "iface.refresh");
        let state_c = state.clone();
        let p = status_label.clone();
        let e = parameters.clone();
        let i = iface_combo.clone();
        let btn = iface_refresh.clone();
        btn.connect_clicked(move |_| {
            let cur = i.active_text().map(|s| s.to_string());
            i.remove_all();
            for iface in helpers::get_network_interfaces() {
                i.append(Some(iface.as_str()), &iface);
            }
            if let Some(c) = &cur {
                if !i.set_active_id(Some(c)) {
                    i.set_active(Some(0));
                }
            } else {
                i.set_active(Some(0));
            }
            refresh_status(&p, &state_c, &i, &e);
        });
    }

    {
        let entries = parameters.clone();
        let state_c = state.clone();
        let p = status_label.clone();
        let i = iface_combo.clone();
        let d = set_dirty.clone();
        preset_combo.connect_changed(move |combo| {
            if let Some(id) = combo.active_id() {
                if let Some(pr) = state_c.find_preset(&id) {
                    helpers::fill_fields_from_preset(&entries, &pr);
                }
            }
            d(false);
            refresh_status(&p, &state_c, &i, &entries);
        });
    }

    if let Some(id) = preset_combo.active_id() {
        if let Some(pr) = state.find_preset(&id) {
            helpers::fill_fields_from_preset(&parameters, &pr);
        }
    }
    set_dirty(false);
    refresh_status(&status_label, &state, &iface_combo, &parameters);

    {
        let entries = parameters.clone();
        let status_label = status_label.clone();
        let state_c = state.clone();
        let p = status_label.clone();
        let i = iface_combo.clone();
        let combo = preset_combo.clone();
        let d = set_dirty.clone();
        reset_form_button.connect_clicked(move |_| {
            let presets = state_c.get_presets();
            // Reset to the preset marked as the startup default; without one,
            // fall back to the built-in default preset.
            let startup = presets::load_startup_preset()
                .filter(|name| presets.iter().any(|pr| &pr.name == name));
            let target: &str = startup
                .as_deref()
                .unwrap_or(crate::presets::DEFAULT_PRESET_NAME);
            if let Some(idx) = presets.iter().position(|pr| pr.name == target) {
                combo.set_active(Some(idx as u32));
            }
            if let Some(pr) = presets.iter().find(|pr| pr.name == target) {
                helpers::fill_fields_from_preset(&entries, pr);
            }
            d(false);
            refresh_status(&p, &state_c, &i, &entries);
            status_label.set_text(&state_c.t("msg.form_reset"));
        });
    }

    let update_combo = {
        let preset_combo = preset_combo.clone();
        let state_c = state.clone();
        move |select: Option<&str>| {
            let ps = state_c.get_presets();
            let name = select
                .map(String::from)
                .or_else(|| preset_combo.active_id().map(|s| s.to_string()));
            let startup =
                presets::load_startup_preset().filter(|name| ps.iter().any(|p| &p.name == name));
            preset_combo.remove_all();
            for p in &ps {
                let display = preset_display_name(&p.name, startup.as_deref());
                preset_combo.append(Some(&p.name), &display);
            }
            let idx = name
                .as_deref()
                .and_then(|n| ps.iter().position(|p| p.name == n))
                .or_else(|| (!ps.is_empty()).then_some(0));
            if let Some(idx) = idx {
                preset_combo.set_active(Some(idx as u32));
            }
        }
    };

    {
        let reg = reg.clone();
        let state_c = state.clone();
        let window = window.clone();
        let copy_button = copy_button.clone();
        let toggle_button = toggle_button.clone();
        let status_label = status_label.clone();
        let update_button_l = update_button.clone();
        let update_found_l = update_found.clone();
        let iface_combo_l = iface_combo.clone();
        let entries_l = parameters.clone();
        let dirty_l = dirty.clone();
        let dep_label_l = dep_label.clone();
        let dep_missing = missing.clone();
        lang_combo.connect_changed(move |combo| {
            let Some(lang) = combo.active_id() else {
                return;
            };
            if state_c.set_language(&lang) {
                let title = state_c.t("app.title");
                let title = if *dirty_l.borrow() {
                    format!("{title} *")
                } else {
                    title
                };
                window.set_title(&title);
                for f in reg.borrow().iter() {
                    state_c.with_translator(|tr| f(tr));
                }
                if !dep_missing.is_empty() {
                    let text =
                        state_c.t_with("error.dep_missing", &[("names", &dep_missing.join(", "))]);
                    dep_label_l.set_markup(&format!(
                        "<span foreground=\"#a00\">{}</span>",
                        glib::markup_escape_text(&text)
                    ));
                }
                copy_button.set_tooltip_text(Some(&state_c.t("button.copy")));
                toggle_button.set_label(&state_c.t(if state_c.is_active() {
                    "button.stop"
                } else {
                    "button.start"
                }));
                refresh_status(&status_label, &state_c, &iface_combo_l, &entries_l);
                if let Ok(guard) = update_found_l.lock() {
                    if let Some((_, version)) = guard.as_ref() {
                        update_button_l.set_tooltip_text(Some(
                            &state_c.t_with("update.tooltip", &[("version", version)]),
                        ));
                    }
                }
                state_c.set_tray_labels(
                    &state_c.t("tray.show"),
                    &state_c.t("tray.start"),
                    &state_c.t("tray.stop"),
                    &state_c.t("tray.quit"),
                );
                // Refresh the tooltip so its localized text matches the new language.
                state_c.refresh_tray();
            }
        });
    }

    {
        let state_c = state.clone();
        let window = window.clone();
        help_button.connect_clicked(move |_| {
            state_c.with_translator(|tr| {
                help::show_help_dialog(&window, tr);
            });
        });
    }

    copy_button.set_tooltip_text(Some(&state.t("button.copy")));
    {
        let status_label = status_label.clone();
        let state_c = state.clone();
        copy_button.connect_clicked(move |btn| {
            let text = status_label.text().to_string();
            let cb = gtk::Clipboard::get(&SELECTION_CLIPBOARD);
            cb.set_text(&text);
            let done = state_c.t("button.copy.done");
            btn.set_tooltip_text(Some(&done));
            let btn = btn.clone();
            let state2 = state_c.clone();
            glib::timeout_add_local_once(Duration::from_secs(2), move || {
                btn.set_tooltip_text(Some(&state2.t("button.copy")));
            });
        });
    }

    {
        let save_button = save_button.clone();
        let window = window.clone();
        let status_label = status_label.clone();
        let state_c = state.clone();
        let update_combo = update_combo.clone();
        let entries = parameters.clone();
        save_button.connect_clicked(move |_| {
            let (dialog, name_entry) = save_dialog(&window, &state_c);
            if dialog.run() == ResponseType::Accept {
                let name = name_entry.text().to_string().trim().to_string();
                if let Err(e) = presets::validate_preset_name(&name) {
                    status_label.set_text(&state_c.error_message(&e));
                    dialog.close();
                    return;
                }
                if state_c.get_presets().iter().any(|p| p.name == name) {
                    let msg = state_c.t_with("dialog.overwrite.message", &[("name", &name)]);
                    if !confirm_dialog(&window, &state_c.t("dialog.overwrite.title"), &msg) {
                        dialog.close();
                        return;
                    }
                }
                let params = entries.get_params();
                let new_preset = presets::Preset::from_params(&name, &params);
                match state_c.upsert_preset(new_preset) {
                    Ok(()) => {
                        update_combo(Some(&name));
                        let m = state_c.t_with("msg.preset_saved", &[("name", &name)]);
                        status_label.set_text(&m);
                    }
                    Err(e) => status_label.set_text(&state_c.error_message(&e)),
                }
            }
            dialog.close();
        });
    }

    {
        let status_label = status_label.clone();
        let state_c = state.clone();
        let combo = preset_combo.clone();
        let update_combo = update_combo.clone();
        menu_set_default.connect_activate(move |_| {
            let Some(name) = combo.active_id().map(|s| s.to_string()) else {
                status_label.set_text(&state_c.t("msg.no_preset"));
                return;
            };
            let result = if presets::load_startup_preset().as_deref() == Some(name.as_str()) {
                presets::clear_startup_preset();
                Ok(state_c.t("msg.startup_default_cleared"))
            } else {
                presets::save_startup_preset(&name)
                    .map(|()| state_c.t_with("msg.startup_default_set", &[("name", &name)]))
            };
            match result {
                Ok(message) => {
                    status_label.set_text(&message);
                    // Rebuild the list so the ★ marker moves with the default.
                    update_combo(None);
                }
                Err(e) => {
                    let app_e: crate::error::AppError = e.into();
                    status_label.set_text(&state_c.error_message(&app_e));
                }
            }
        });
    }

    {
        let window = window.clone();
        let preset_combo = preset_combo.clone();
        let status_label = status_label.clone();
        let state_c = state.clone();
        let update_combo = update_combo.clone();
        menu_delete.connect_activate(move |_| {
            let Some(name) = preset_combo.active_id().map(|s| s.to_string()) else {
                status_label.set_text(&state_c.t("msg.no_preset"));
                return;
            };
            let msg = state_c.t_with("dialog.delete.message", &[("name", &name)]);
            if confirm_dialog(&window, &state_c.t("dialog.delete.title"), &msg) {
                match state_c.delete_preset(&name) {
                    Ok(()) => {
                        if presets::load_startup_preset().as_deref() == Some(name.as_str()) {
                            presets::clear_startup_preset();
                        }
                        update_combo(None);
                        let m = state_c.t_with("msg.preset_deleted", &[("name", &name)]);
                        status_label.set_text(&m);
                    }
                    Err(e) => status_label.set_text(&state_c.error_message(&e)),
                }
            }
        });
    }

    {
        let window = window.clone();
        let status_label = status_label.clone();
        let state_c = state.clone();
        let update_combo = update_combo.clone();
        let entries = parameters.clone();
        let p = status_label.clone();
        let i = iface_combo.clone();
        let d = set_dirty.clone();
        menu_reset.connect_activate(move |_| {
            if confirm_dialog(
                &window,
                &state_c.t("dialog.reset.title"),
                &state_c.t("dialog.reset.message"),
            ) {
                match state_c.reset_to_defaults() {
                    Ok(()) => {
                        update_combo(None);
                        if let Some(pr) = state_c.get_presets().first() {
                            helpers::fill_fields_from_preset(&entries, pr);
                        }
                        d(false);
                        refresh_status(&p, &state_c, &i, &entries);
                        status_label.set_text(&state_c.t("msg.preset_reset"));
                    }
                    Err(e) => status_label.set_text(&state_c.error_message(&e)),
                }
            }
        });
    }

    {
        let window = window.clone();
        let status_label = status_label.clone();
        let state_c = state.clone();
        let update_combo = update_combo.clone();
        menu_import.connect_activate(move |_| {
            let Some(path) = pick_file(
                &window,
                &state_c,
                FileChooserAction::Open,
                "dialog.import.title",
                None,
            ) else {
                return;
            };
            match presets::import_presets_from_file(&path) {
                Ok(imported) => match state_c.import_presets(imported) {
                    Ok(summary) => {
                        update_combo(None);
                        status_label.set_text(&format_import_summary(&state_c, &summary));
                    }
                    Err(e) => {
                        let msg = state_c
                            .t_with("msg.import_error", &[("error", &state_c.error_message(&e))]);
                        status_label.set_text(&msg);
                    }
                },
                Err(e) => {
                    let app_e: crate::error::AppError = e.into();
                    let msg = state_c.t_with(
                        "msg.import_error",
                        &[("error", &state_c.error_message(&app_e))],
                    );
                    status_label.set_text(&msg);
                }
            }
        });
    }

    {
        let window = window.clone();
        let status_label = status_label.clone();
        let state_c = state.clone();
        menu_export.connect_activate(move |_| {
            let Some(path) = pick_file(
                &window,
                &state_c,
                FileChooserAction::Save,
                "dialog.export.title",
                Some("presets.json"),
            ) else {
                return;
            };
            match presets::export_presets_to_file(&state_c.get_presets(), &path) {
                Ok(()) => {
                    let msg =
                        state_c.t_with("msg.export_ok", &[("path", &path.display().to_string())]);
                    status_label.set_text(&msg);
                }
                Err(e) => {
                    let app_e: crate::error::AppError = e.into();
                    let msg = state_c.t_with(
                        "msg.export_error",
                        &[("error", &state_c.error_message(&app_e))],
                    );
                    status_label.set_text(&msg);
                }
            }
        });
    }

    {
        let state_c = state.clone();
        let iface_combo = iface_combo.clone();
        let entries = parameters.clone();
        let status_label = status_label.clone();
        let indicator = indicator.clone();
        let tb = toggle_button.clone();
        let autostop_check = autostop_check.clone();
        let autostop_spin = autostop_spin.clone();
        let app_notify = app.clone();
        let window_notify = window.clone();
        let countdown = countdown.clone();
        toggle_button.connect_clicked(move |_| {
            let iface = iface_combo
                .active_text()
                .map(|s| s.to_string())
                .unwrap_or_else(|| "lo".into());
            let mut confirmed_root = None;
            let cmd = if state_c.is_active() {
                let stop_iface = state_c.selected_iface().unwrap_or_else(|| iface.clone());
                Command::Stop { iface: stop_iface }
            } else {
                let params = entries.get_params();
                let use_out = side_has_groups(&params, Side::Out);
                let use_in = iface != "lo" && side_has_groups(&params, Side::In);
                let safety = match tc::check_start(&iface, use_out, use_in) {
                    Ok(safety) => safety,
                    Err(e) => {
                        let app_e = crate::error::AppError::Tc(e);
                        let msg = state_c.t_with(
                            "msg.error_start",
                            &[("error", &state_c.error_message(&app_e))],
                        );
                        status_label.set_text(&msg);
                        return;
                    }
                };
                if let Some(foreign) = safety.root_qdisc.confirmation() {
                    let msg = state_c.t_with(
                        "dialog.takeover.message",
                        &[("qdisc", &foreign.description)],
                    );
                    if !confirm_dialog(&window_notify, &state_c.t("dialog.takeover.title"), &msg) {
                        return;
                    }
                    confirmed_root = Some(foreign.fingerprint.clone());
                }
                Command::Start {
                    iface: iface.clone(),
                    params: Box::new(params),
                }
            };
            match cmd.execute_with_root_replace(&state_c, confirmed_root) {
                Ok(Outcome::Started) => {
                    tb.set_label(&state_c.t("button.stop"));
                    indicator.queue_draw();

                    if autostop_check.is_active() {
                        let seconds = autostop_spin.value() as u32;
                        let state_clone = state_c.clone();
                        let iface_clone = iface.clone();
                        let tb_clone = tb.clone();
                        let status_label_clone = status_label.clone();
                        let indicator_clone = indicator.clone();
                        let status_clone = status_label.clone();
                        let iface_combo_clone = iface_combo.clone();
                        let entries_clone = entries.clone();
                        let countdown_clone = countdown.clone();
                        let source = glib::timeout_add_seconds_local_once(seconds, move || {
                            // GLib destroys the one-shot source as it fires;
                            // forget the stored id so a later cancel cannot
                            // try to remove it and panic.
                            state_clone.forget_fired_autostop_timer();
                            if !state_clone.is_active() {
                                countdown_clone.borrow_mut().disarm();
                                return;
                            }
                            match commands::stop_netem(&state_clone, &iface_clone) {
                                Ok(()) => {
                                    countdown_clone.borrow_mut().disarm();
                                    tb_clone.set_label(&state_clone.t("button.start"));
                                    indicator_clone.queue_draw();
                                    refresh_status(
                                        &status_clone,
                                        &state_clone,
                                        &iface_combo_clone,
                                        &entries_clone,
                                    );
                                }
                                Err(e) => {
                                    // The one-shot timer is consumed even on
                                    // failure, so no further auto-stop happens.
                                    countdown_clone.borrow_mut().disarm();
                                    let m = state_clone.t_with(
                                        "msg.error_stop",
                                        &[("error", &state_clone.error_message(&e))],
                                    );
                                    status_label_clone.set_text(&m);
                                }
                            }
                        });
                        state_c.set_autostop_timer(source, seconds);
                        countdown.borrow_mut().arm(&state_c, seconds);
                    }

                    if !window_notify.is_active() {
                        let notif = gio::Notification::new(&state_c.t("notify.netem_active"));
                        app_notify.send_notification(Some("badwire-active"), &notif);
                    }
                    refresh_status(&status_label, &state_c, &iface_combo, &entries);
                }
                Ok(Outcome::Stopped) => {
                    state_c.cancel_autostop_timer();
                    countdown.borrow_mut().disarm();
                    tb.set_label(&state_c.t("button.start"));
                    indicator.queue_draw();
                    refresh_status(&status_label, &state_c, &iface_combo, &entries);
                }
                Err(e) => {
                    let key = if state_c.is_active() {
                        "msg.error_stop"
                    } else {
                        "msg.error_start"
                    };
                    let m = state_c.t_with(key, &[("error", &state_c.error_message(&e))]);
                    status_label.set_text(&m);
                }
            }
            indicator.queue_draw();
        });
    }

    {
        let save_button = save_button.clone();
        let toggle_button = toggle_button.clone();
        let help_button = help_button.clone();
        window.connect_key_press_event(move |_, key| {
            let ctrl = key.state().contains(gdk::ModifierType::CONTROL_MASK);
            let kv = key.keyval();
            if ctrl && kv == gdk::keys::constants::s {
                save_button.emit_clicked();
                return Propagation::Stop;
            }
            if ctrl && (kv == gdk::keys::constants::Return || kv == gdk::keys::constants::KP_Enter)
            {
                toggle_button.emit_clicked();
                return Propagation::Stop;
            }
            if !ctrl && kv == gdk::keys::constants::F1 {
                help_button.emit_clicked();
                return Propagation::Stop;
            }
            Propagation::Proceed
        });
    }

    let active_flag = Arc::new(AtomicBool::new(false));
    let dark_theme_flag = Arc::new(AtomicBool::new(is_dark_theme()));
    if let Some((handle, rx)) = spawn_tray(
        active_flag.clone(),
        dark_theme_flag.clone(),
        state.t("tray.show"),
        state.t("tray.start"),
        state.t("tray.stop"),
        state.t("tray.quit"),
    ) {
        state.attach_tray(handle, active_flag.clone());
        // Push the initial tooltip text (icon labels arrive with spawn).
        state.refresh_tray();

        if let Some(settings) = gtk::Settings::default() {
            let dt = dark_theme_flag.clone();
            let state_theme = state.clone();
            settings.connect_notify_local(Some("gtk-theme-name"), move |_, _| {
                let new_val = is_dark_theme();
                if dt.swap(new_val, Ordering::Relaxed) != new_val {
                    state_theme.refresh_tray();
                }
            });
        }

        let window_ev = window.clone();
        let toggle_ev = toggle_button.clone();
        glib::timeout_add_local(Duration::from_millis(200), move || {
            while let Ok(event) = rx.try_recv() {
                match event {
                    TrayEvent::ShowWindow => window_ev.present(),
                    TrayEvent::ToggleActive => toggle_ev.emit_clicked(),
                    // Закрытие окна проходит через штатный delete-event:
                    // остановка netem, отмена авто-стопа, выключение трея
                    // и завершение приложения после закрытия последнего окна.
                    TrayEvent::Quit => window_ev.close(),
                }
            }
            glib::ControlFlow::Continue
        });
    }

    {
        let state_c = state.clone();
        let iface_combo = iface_combo.clone();
        let countdown_del = countdown.clone();
        window.connect_delete_event(move |window, _| {
            if state_c.is_active() {
                let iface = state_c.selected_iface().unwrap_or_else(|| {
                    iface_combo
                        .active_text()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| "lo".into())
                });
                if let Err(e) = commands::stop_netem(&state_c, &iface) {
                    let msg = state_c.t_with(
                        "dialog.shutdown_error.message",
                        &[("error", &state_c.error_message(&e)), ("iface", &iface)],
                    );
                    show_warning_dialog(window, &state_c.t("dialog.shutdown_error.title"), &msg);
                }
            }
            state_c.cancel_autostop_timer();
            countdown_del.borrow_mut().disarm();
            state_c.shutdown_tray();
            Propagation::Proceed
        });
    }

    state.with_translator(|tr| {
        for f in reg.borrow().iter() {
            f(tr);
        }
    });

    {
        let found_bg = update_found.clone();
        std::thread::spawn(move || {
            if let Some(release) = crate::updates::fetch_latest_release() {
                if crate::updates::is_newer(&release.version, crate::updates::current_version()) {
                    if let Ok(mut guard) = found_bg.lock() {
                        *guard = Some((release.url, release.version));
                    }
                }
            }
        });

        let state_u = state.clone();
        let button_u = update_button.clone();
        let found_u = update_found.clone();
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        glib::timeout_add_local(Duration::from_millis(500), move || {
            let found = found_u.lock().ok().and_then(|guard| guard.clone());
            if let Some((_, version)) = found {
                button_u.set_tooltip_text(Some(
                    &state_u.t_with("update.tooltip", &[("version", &version)]),
                ));
                button_u.show();
                return glib::ControlFlow::Break;
            }
            if std::time::Instant::now() >= deadline {
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    window.add(&vbox);
    window.show_all();
    parameters.update_loss_visibility();
}

fn pick_file(
    parent: &ApplicationWindow,
    state: &AppState,
    action: FileChooserAction,
    title_key: &'static str,
    suggested_name: Option<&str>,
) -> Option<PathBuf> {
    let title = state.t(title_key);
    let dialog = FileChooserDialog::new(Some(&title), Some(parent), action);

    let cancel_label = state.t("dialog.cancel");
    let accept_label = state.t(if action == FileChooserAction::Save {
        "dialog.save.action"
    } else {
        "dialog.ok"
    });
    dialog.add_button(&cancel_label, ResponseType::Cancel);
    dialog.add_button(&accept_label, ResponseType::Accept);
    dialog.set_default_response(ResponseType::Accept);

    if let Some(name) = suggested_name {
        dialog.set_current_name(name);
    }

    let filter = FileFilter::new();
    filter.set_name(Some(&state.t("dialog.json_filter")));
    filter.add_pattern("*.json");
    dialog.add_filter(filter);

    let result = if dialog.run() == ResponseType::Accept {
        dialog.filename()
    } else {
        None
    };
    dialog.close();
    result
}

fn format_import_summary(state: &AppState, summary: &ImportSummary) -> String {
    let mut extras: Vec<String> = Vec::new();
    if !summary.skipped_builtin.is_empty() {
        extras.push(state.t_with(
            "msg.import_skipped",
            &[("names", &summary.skipped_builtin.join(", "))],
        ));
    }
    if !summary.overwritten.is_empty() {
        extras.push(state.t_with(
            "msg.import_overwritten",
            &[("names", &summary.overwritten.join(", "))],
        ));
    }
    let extra = extras.join(" ");
    state.t_with(
        "msg.import_ok",
        &[("count", &summary.imported.to_string()), ("extra", &extra)],
    )
}

fn confirm_dialog(parent: &ApplicationWindow, title: &str, message: &str) -> bool {
    let dialog = MessageDialog::new(
        Some(parent),
        DialogFlags::MODAL,
        MessageType::Question,
        gtk::ButtonsType::OkCancel,
        message,
    );
    dialog.set_title(title);
    let resp = dialog.run();
    dialog.close();
    resp == ResponseType::Ok
}

fn save_dialog(parent: &ApplicationWindow, state: &AppState) -> (Dialog, Entry) {
    let cancel = state.t("dialog.cancel");
    let accept = state.t("dialog.save.action");
    let dialog = Dialog::with_buttons(
        Some(&state.t("dialog.save.title")),
        Some(parent),
        DialogFlags::MODAL,
        &[
            (cancel.as_str(), ResponseType::Cancel),
            (accept.as_str(), ResponseType::Accept),
        ],
    );
    dialog.set_default_size(320, 100);
    let content = dialog.content_area();
    let hbox = GtkBox::new(Orientation::Horizontal, 8);
    hbox.set_margin(10);
    let name_label = Label::new(Some(&state.t("dialog.save.label")));
    let name_entry = Entry::new();
    name_entry.set_hexpand(true);
    name_entry.set_placeholder_text(Some(&state.t("dialog.save.placeholder")));
    name_entry.set_max_length(presets::MAX_PRESET_NAME_LEN as i32);
    hbox.pack_start(&name_label, false, false, 0);
    hbox.pack_start(&name_entry, true, true, 0);
    content.pack_start(&hbox, false, false, 0);
    content.show_all();
    (dialog, name_entry)
}

fn show_warning_dialog(parent: &ApplicationWindow, title: &str, message: &str) {
    let dialog = MessageDialog::new(
        Some(parent),
        DialogFlags::MODAL,
        MessageType::Warning,
        gtk::ButtonsType::Ok,
        message,
    );
    dialog.set_title(title);
    dialog.run();
    dialog.close();
}
