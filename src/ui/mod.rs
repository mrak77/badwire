pub mod help;
pub mod parameter_grid;
pub mod status_bar;

use crate::commands::{self, Command, Outcome};
use crate::helpers;
use crate::i18n::Translator;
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
    MessageDialog, MessageType, Orientation, ResponseType, SpinButton, TextView, WrapMode,
};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub type RetranslateFn = std::boxed::Box<dyn Fn(&Translator)>;
pub type RetranslateRegistry = Rc<RefCell<Vec<RetranslateFn>>>;

pub fn reg_label(reg: &RetranslateRegistry, label: &Label, key: &'static str) {
    let lbl = label.clone();
    reg.borrow_mut()
        .push(std::boxed::Box::new(move |tr: &Translator| {
            lbl.set_text(&tr.t(key));
        }));
}

pub fn reg_button(reg: &RetranslateRegistry, btn: &Button, key: &'static str) {
    let b = btn.clone();
    reg.borrow_mut()
        .push(std::boxed::Box::new(move |tr: &Translator| {
            b.set_tooltip_text(Some(&tr.t(key)));
        }));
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
        .and_then(|s| s.gtk_theme_name().map(|n| n.to_lowercase().contains("dark")))
        .unwrap_or(false)
}

fn update_iface_status(label: &Label, iface: &str, state: &AppState) {
    let key = match helpers::is_iface_up(iface) {
        Some(true) => "iface.up",
        Some(false) => "iface.down",
        None => "iface.missing",
    };
    let text = state.t(key);
    label.set_markup(&format!(
        "<span foreground=\"gray\">● {}</span>",
        glib::markup_escape_text(&text)
    ));
}

fn refresh_preview(
    preview: &Label,
    state: &AppState,
    iface_combo: &ComboBoxText,
    entries: &parameter_grid::ParameterEntries,
) {
    if state.is_active() {
        preview.set_text("");
        return;
    }
    let iface = iface_combo
        .active_text()
        .map(|s| s.to_string())
        .unwrap_or_else(|| "lo".into());
    let cmd = Command::Start {
        iface: iface.clone(),
        params: entries.get_params(),
    };
    match cmd.build_tc_args() {
        Ok(args) => {
            let full = format!("tc {}", args.join(" "));
            let prefix = state.t("preview.prefix");
            preview.set_markup(&format!(
                "<span foreground=\"gray\"><small>{} {}</small></span>",
                glib::markup_escape_text(&prefix),
                glib::markup_escape_text(&full)
            ));
        }
        Err(e) => {
            let msg = state.t_with("preview.invalid", &[("error", &state.error_message(&e))]);
            preview.set_markup(&format!(
                "<span foreground=\"#a00\"><small>{}</small></span>",
                glib::markup_escape_text(&msg)
            ));
        }
    }
}

pub fn build_ui(app: &Application, state: AppState) {
    let window = ApplicationWindow::new(app);
    window.set_title(&state.t("app.title"));
    window.set_default_size(760, 620);
    window.set_resizable(true);
    window.add_events(gdk::EventMask::KEY_PRESS_MASK);

    for size in &[48, 64, 256] {
        let icon_path = format!("assets/icons/{}x{}/badwire.png", size, size);
        if let Ok(pixbuf) = Pixbuf::from_file(&icon_path) {
            window.set_icon(Some(&pixbuf));
            break;
        }
    }

    let reg: RetranslateRegistry = Rc::new(RefCell::new(Vec::new()));

    let vbox = GtkBox::new(Orientation::Vertical, 8);
    vbox.set_margin(12);

    // ---- header ----
    let header = GtkBox::new(Orientation::Horizontal, 6);
    let help_button = icon_button("help-about-symbolic", &state.t("help.tooltip"));
    reg_button(&reg, &help_button, "help.tooltip");
    header.pack_start(&help_button, false, false, 0);
    header.pack_start(&GtkBox::new(Orientation::Horizontal, 0), true, true, 0);

    let lang_label = Label::new(Some(&state.t("lang.label")));
    reg_label(&reg, &lang_label, "lang.label");
    let lang_combo = ComboBoxText::new();
    for lang in state.available_languages() {
        lang_combo.append(Some(lang.as_str()), &lang);
    }
    let cur_lang = state.current_language();
    lang_combo.set_active_id(Some(cur_lang.as_str()));
    header.pack_start(&lang_label, false, false, 0);
    header.pack_start(&lang_combo, false, false, 0);
    vbox.pack_start(&header, false, false, 0);

    // ---- dependency check label ----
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
    vbox.pack_start(&dep_label, false, false, 0);

    // ---- controls ----
    let controls = GtkBox::new(Orientation::Horizontal, 6);

    let iface_label = Label::new(Some(&state.t("interface.label")));
    reg_label(&reg, &iface_label, "interface.label");
    let iface_combo = ComboBoxText::new();
    for iface in helpers::get_network_interfaces() {
        iface_combo.append_text(&iface);
    }
    iface_combo.set_active(Some(0));
    let iface_status = Label::new(None);
    if let Some(iface) = iface_combo.active_text() {
        update_iface_status(&iface_status, &iface, &state);
    }

    let preset_label = Label::new(Some(&state.t("preset.label")));
    reg_label(&reg, &preset_label, "preset.label");

    let preset_combo = ComboBoxText::new();
    {
        let ps = state.get_presets();
        for p in &ps {
            preset_combo.append_text(&p.name);
        }
        if !ps.is_empty() {
            preset_combo.set_active(Some(0));
        }
    }

    let save_button = icon_button("document-save-symbolic", &state.t("button.save"));
    reg_button(&reg, &save_button, "button.save");
    let delete_button = icon_button("edit-delete-symbolic", &state.t("button.delete"));
    reg_button(&reg, &delete_button, "button.delete");
    let reset_button = icon_button("edit-undo-symbolic", &state.t("button.reset"));
    reg_button(&reg, &reset_button, "button.reset");
    let reset_form_button = icon_button("edit-clear-all-symbolic", &state.t("button.reset_form"));
    reg_button(&reg, &reset_form_button, "button.reset_form");
    let import_button = icon_button("document-open-symbolic", &state.t("button.import"));
    reg_button(&reg, &import_button, "button.import");
    let export_button = icon_button("document-save-as-symbolic", &state.t("button.export"));
    reg_button(&reg, &export_button, "button.export");

    controls.pack_start(&iface_label, false, false, 0);
    controls.pack_start(&iface_combo, false, false, 0);
    controls.pack_start(&iface_status, false, false, 0);
    controls.pack_start(&preset_label, false, false, 0);
    controls.pack_start(&preset_combo, true, true, 0);
    controls.pack_start(&save_button, false, false, 0);
    controls.pack_start(&delete_button, false, false, 0);
    controls.pack_start(&reset_button, false, false, 0);
    controls.pack_start(&reset_form_button, false, false, 0);
    controls.pack_start(&import_button, false, false, 0);
    controls.pack_start(&export_button, false, false, 0);
    vbox.pack_start(&controls, false, false, 0);

    // ---- parameter grid (basic visible + advanced in expander) ----
    let (parameters, advanced_container) =
        state.with_translator(|tr| parameter_grid::build_parameter_grid(&vbox, &reg, tr));
    let parameters = Rc::new(parameters);

    // ---- status bar ----
    let (indicator, status_text, config_label, copy_button) =
        status_bar::build_status_bar(&state, &reg);
    let status_row =
        status_bar::retained_container(&indicator, &status_text, &config_label, &copy_button);

    // ---- auto-stop (goes into expander) ----
    let options_row = GtkBox::new(Orientation::Horizontal, 6);
    let autostop_check = CheckButton::with_label(&state.t("option.autostop"));
    {
        let cb = autostop_check.clone();
        reg.borrow_mut().push(std::boxed::Box::new(move |tr: &Translator| {
            cb.set_label(&tr.t("option.autostop"));
        }));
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

    // ---- expander for advanced options ----
    let expander = Expander::new(Some(&state.t("expander.advanced")));
    {
        let exp = expander.clone();
        reg.borrow_mut().push(std::boxed::Box::new(move |tr: &Translator| {
            exp.set_label(Some(&tr.t("expander.advanced")));
        }));
    }
    expander.add(&advanced_container);
    vbox.pack_start(&expander, false, false, 0);

    // ---- status bar (already created) ----
    let spacer = GtkBox::new(Orientation::Vertical, 0);
    vbox.pack_start(&spacer, true, true, 0);
    vbox.pack_start(&status_row, false, false, 0);

    // ---- actions: toggle + stats ----
    let actions_row = GtkBox::new(Orientation::Horizontal, 6);
    let toggle_button = Button::with_label(&state.t("button.start"));
    toggle_button.set_hexpand(true);
    {
        let state = state.clone();
        let tb = toggle_button.clone();
        reg.borrow_mut()
            .push(std::boxed::Box::new(move |tr: &Translator| {
                let active = state.is_active();
                tb.set_label(&tr.t(if active { "button.stop" } else { "button.start" }));
            }));
    }
    let stats_button = icon_button("utilities-system-monitor-symbolic", &state.t("button.stats"));
    reg_button(&reg, &stats_button, "button.stats");

    actions_row.pack_start(&toggle_button, true, true, 0);
    actions_row.pack_start(&stats_button, false, false, 0);
    vbox.pack_start(&actions_row, false, false, 4);

    // ---- preview (gray text below Start/Stop) ----
    let preview_label = Label::new(None);
    preview_label.set_halign(gtk::Align::Start);
    preview_label.set_xalign(0.0);
    preview_label.set_line_wrap(true);
    preview_label.set_margin_start(4);
    vbox.pack_start(&preview_label, false, false, 0);

    // initial preview
    refresh_preview(&preview_label, &state, &iface_combo, &parameters);

    // ---- numeric filter + preview refresh on any change ----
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
        let preview_clone = preview_label.clone();
        let state_clone = state.clone();
        let iface_clone = iface_combo.clone();
        let entries_clone = parameters.clone();
        entry.connect_changed(move |entry| {
            let text = entry.text().to_string();
            let filtered = helpers::filter_numeric(&text);
            if filtered != text {
                entry.set_text(&filtered);
            }
            refresh_preview(&preview_clone, &state_clone, &iface_clone, &entries_clone);
        });
    }

    // distribution change → preview
    {
        let e = parameters.clone();
        let p = preview_label.clone();
        let s = state.clone();
        let i = iface_combo.clone();
        parameters.distribution.connect_changed(move |_| {
            refresh_preview(&p, &s, &i, &e);
        });
    }
    {
        let e = parameters.clone();
        let p = preview_label.clone();
        let s = state.clone();
        let i = iface_combo.clone();
        parameters.loss_model.connect_changed(move |_| {
            refresh_preview(&p, &s, &i, &e);
        });
    }
    {
        let e = parameters.clone();
        let p = preview_label.clone();
        let s = state.clone();
        let i = iface_combo.clone();
        parameters.rate_unit.connect_changed(move |_| {
            refresh_preview(&p, &s, &i, &e);
        });
    }

    // iface change → iface status + preview
    {
        let iface_status = iface_status.clone();
        let state_c = state.clone();
        let p = preview_label.clone();
        let e = parameters.clone();
        let i = iface_combo.clone();
        iface_combo.connect_changed(move |combo| {
            if let Some(iface) = combo.active_text() {
                update_iface_status(&iface_status, &iface, &state_c);
            }
            refresh_preview(&p, &state_c, &i, &e);
        });
    }

    // preset select → fill + preview
    {
        let entries = parameters.clone();
        let state_c = state.clone();
        let p = preview_label.clone();
        let i = iface_combo.clone();
        preset_combo.connect_changed(move |combo| {
            if let Some(text) = combo.active_text() {
                if let Some(pr) = state_c.find_preset(&text) {
                    helpers::fill_fields_from_preset(&entries, &pr);
                }
            }
            refresh_preview(&p, &state_c, &i, &entries);
        });
    }

    // reset form → preview
    {
        let entries = parameters.clone();
        let config_label = config_label.clone();
        let state_c = state.clone();
        let p = preview_label.clone();
        let i = iface_combo.clone();
        reset_form_button.connect_clicked(move |_| {
            entries.reset_to_defaults();
            config_label.set_text(&state_c.t("msg.form_reset"));
            refresh_preview(&p, &state_c, &i, &entries);
        });
    }

    // ---- update_combo ----
    let update_combo = {
        let preset_combo = preset_combo.clone();
        let state_c = state.clone();
        move || {
            let ps = state_c.get_presets();
            let active_text = preset_combo.active_text().map(|s| s.to_string());
            preset_combo.remove_all();
            for p in &ps {
                preset_combo.append_text(&p.name);
            }
            if let Some(name) = active_text {
                if let Some(idx) = ps.iter().position(|p| p.name == name) {
                    preset_combo.set_active(Some(idx as u32));
                } else if !ps.is_empty() {
                    preset_combo.set_active(Some(0));
                }
            } else if !ps.is_empty() {
                preset_combo.set_active(Some(0));
            }
        }
    };

    // ---- language ----
    {
        let reg = reg.clone();
        let state_c = state.clone();
        let window = window.clone();
        let copy_button = copy_button.clone();
        let toggle_button = toggle_button.clone();
        let status_text = status_text.clone();
        let preview_label = preview_label.clone();
        let iface_combo_l = iface_combo.clone();
        let entries_l = parameters.clone();
        lang_combo.connect_changed(move |combo| {
            let Some(lang) = combo.active_id() else {
                return;
            };
            if state_c.set_language(&lang) {
                window.set_title(&state_c.t("app.title"));
                for f in reg.borrow().iter() {
                    state_c.with_translator(|tr| f(tr));
                }
                copy_button.set_tooltip_text(Some(&state_c.t("button.copy")));
                toggle_button.set_label(&state_c.t(if state_c.is_active() {
                    "button.stop"
                } else {
                    "button.start"
                }));
                status_text.set_text(&state_c.t(if state_c.is_active() {
                    "status.on"
                } else {
                    "status.off"
                }));
                refresh_preview(&preview_label, &state_c, &iface_combo_l, &entries_l);
            }
        });
    }

    // ---- help ----
    {
        let state_c = state.clone();
        let window = window.clone();
        help_button.connect_clicked(move |_| {
            state_c.with_translator(|tr| {
                help::show_help_dialog(&window, tr);
            });
        });
    }

    // ---- copy ----
    copy_button.set_tooltip_text(Some(&state.t("button.copy")));
    {
        let config_label = config_label.clone();
        let state_c = state.clone();
        copy_button.connect_clicked(move |btn| {
            let text = config_label.text().to_string();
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

    // ---- save preset ----
    {
        let save_button = save_button.clone();
        let window = window.clone();
        let config_label = config_label.clone();
        let state_c = state.clone();
        let update_combo = update_combo.clone();
        let entries = parameters.clone();
        save_button.connect_clicked(move |_| {
            let (dialog, name_entry) = save_dialog(&window, &state_c);
            if dialog.run() == ResponseType::Accept {
                let name = name_entry.text().to_string().trim().to_string();
                if let Err(e) = presets::validate_preset_name(&name) {
                    config_label.set_text(&state_c.error_message(&e));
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
                let new_preset = presets::Preset {
                    name: name.clone(),
                    delay: format!("{}ms", params.delay),
                    jitter: params.jitter.map_or(String::new(), |v| format!("{}ms", v)),
                    loss: params.loss.map_or(String::new(), |v| format!("{}%", v)),
                    loss_corr: params.loss_corr.map_or(String::new(), |v| format!("{}%", v)),
                    loss_model: params.loss_model.unwrap_or_default(),
                    gemodel_p13: params.gemodel_p13.map_or(String::new(), |v| format!("{}%", v)),
                    gemodel_p31: params.gemodel_p31.map_or(String::new(), |v| format!("{}%", v)),
                    gemodel_p32: params.gemodel_p32.map_or(String::new(), |v| format!("{}%", v)),
                    gemodel_p23: params.gemodel_p23.map_or(String::new(), |v| format!("{}%", v)),
                    reorder: params.reorder.map_or(String::new(), |v| format!("{}%", v)),
                    reorder_corr: params
                        .reorder_corr
                        .map_or(String::new(), |v| format!("{}%", v)),
                    corrupt: params.corrupt.map_or(String::new(), |v| format!("{}%", v)),
                    corrupt_corr: params
                        .corrupt_corr
                        .map_or(String::new(), |v| format!("{}%", v)),
                    duplicate: params.duplicate.map_or(String::new(), |v| format!("{}%", v)),
                    duplicate_corr: params
                        .duplicate_corr
                        .map_or(String::new(), |v| format!("{}%", v)),
                    limit: params.limit.unwrap_or_default(),
                    distribution: params.distribution.unwrap_or_default(),
                    rate_value: params.rate_value.unwrap_or_default(),
                    rate_unit: params.rate_unit.unwrap_or_default(),
                    user_defined: true,
                };
                match state_c.upsert_preset(new_preset) {
                    Ok(()) => {
                        let m = state_c.t_with("msg.preset_saved", &[("name", &name)]);
                        config_label.set_text(&m);
                        update_combo();
                    }
                    Err(e) => config_label.set_text(&state_c.error_message(&e)),
                }
            }
            dialog.close();
        });
    }

    // ---- delete preset ----
    {
        let delete_button = delete_button.clone();
        let window = window.clone();
        let preset_combo = preset_combo.clone();
        let config_label = config_label.clone();
        let state_c = state.clone();
        let update_combo = update_combo.clone();
        delete_button.connect_clicked(move |_| {
            let Some(name) = preset_combo.active_text().map(|s| s.to_string()) else {
                config_label.set_text(&state_c.t("msg.no_preset"));
                return;
            };
            let msg = state_c.t_with("dialog.delete.message", &[("name", &name)]);
            if confirm_dialog(&window, &state_c.t("dialog.delete.title"), &msg) {
                match state_c.delete_preset(&name) {
                    Ok(()) => {
                        let m = state_c.t_with("msg.preset_deleted", &[("name", &name)]);
                        config_label.set_text(&m);
                        update_combo();
                    }
                    Err(e) => config_label.set_text(&state_c.error_message(&e)),
                }
            }
        });
    }

    // ---- reset presets ----
    {
        let reset_button = reset_button.clone();
        let window = window.clone();
        let config_label = config_label.clone();
        let state_c = state.clone();
        let update_combo = update_combo.clone();
        let entries = parameters.clone();
        let p = preview_label.clone();
        let i = iface_combo.clone();
        reset_button.connect_clicked(move |_| {
            if confirm_dialog(
                &window,
                &state_c.t("dialog.reset.title"),
                &state_c.t("dialog.reset.message"),
            ) {
                match state_c.reset_to_defaults() {
                    Ok(()) => {
                        config_label.set_text(&state_c.t("msg.preset_reset"));
                        update_combo();
                        if let Some(pr) = state_c.get_presets().first() {
                            helpers::fill_fields_from_preset(&entries, pr);
                        }
                        refresh_preview(&p, &state_c, &i, &entries);
                    }
                    Err(e) => config_label.set_text(&state_c.error_message(&e)),
                }
            }
        });
    }

    // ---- import ----
    {
        let import_button = import_button.clone();
        let window = window.clone();
        let config_label = config_label.clone();
        let state_c = state.clone();
        let update_combo = update_combo.clone();
        import_button.connect_clicked(move |_| {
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
                        config_label.set_text(&format_import_summary(&state_c, &summary));
                        update_combo();
                    }
                    Err(e) => {
                        let msg = state_c.t_with(
                            "msg.import_error",
                            &[("error", &state_c.error_message(&e))],
                        );
                        config_label.set_text(&msg);
                    }
                },
                Err(e) => {
                    let app_e: crate::error::AppError = e.into();
                    let msg = state_c.t_with(
                        "msg.import_error",
                        &[("error", &state_c.error_message(&app_e))],
                    );
                    config_label.set_text(&msg);
                }
            }
        });
    }

    // ---- export ----
    {
        let export_button = export_button.clone();
        let window = window.clone();
        let config_label = config_label.clone();
        let state_c = state.clone();
        export_button.connect_clicked(move |_| {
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
                    let msg = state_c.t_with(
                        "msg.export_ok",
                        &[("path", &path.display().to_string())],
                    );
                    config_label.set_text(&msg);
                }
                Err(e) => {
                    let app_e: crate::error::AppError = e.into();
                    let msg = state_c.t_with(
                        "msg.export_error",
                        &[("error", &state_c.error_message(&app_e))],
                    );
                    config_label.set_text(&msg);
                }
            }
        });
    }

    // ---- start / stop ----
    {
        let state_c = state.clone();
        let iface_combo = iface_combo.clone();
        let iface_status = iface_status.clone();
        let entries = parameters.clone();
        let status_text = status_text.clone();
        let config_label = config_label.clone();
        let indicator = indicator.clone();
        let tb = toggle_button.clone();
        let autostop_check = autostop_check.clone();
        let autostop_spin = autostop_spin.clone();
        let app_notify = app.clone();
        let window_notify = window.clone();
        let preview_label = preview_label.clone();
        toggle_button.connect_clicked(move |_| {
            let iface = iface_combo
                .active_text()
                .map(|s| s.to_string())
                .unwrap_or_else(|| "lo".into());
            let cmd = if state_c.is_active() {
                Command::Stop {
                    iface: iface.clone(),
                }
            } else {
                Command::Start {
                    iface: iface.clone(),
                    params: entries.get_params(),
                }
            };
            match cmd.execute(&state_c) {
                Ok(Outcome::Started { description }) => {
                    status_text.set_text(&state_c.t("status.on"));
                    config_label.set_text(&description);
                    tb.set_label(&state_c.t("button.stop"));

                    if autostop_check.is_active() {
                        let seconds = autostop_spin.value() as u32;
                        let state_clone = state_c.clone();
                        let iface_clone = iface.clone();
                        let tb_clone = tb.clone();
                        let status_text_clone = status_text.clone();
                        let config_label_clone = config_label.clone();
                        let indicator_clone = indicator.clone();
                        let preview_clone = preview_label.clone();
                        let iface_combo_clone = iface_combo.clone();
                        let entries_clone = entries.clone();
                        let source = glib::timeout_add_seconds_local_once(
                            seconds,
                            move || {
                                if state_clone.is_active() {
                                    let _ = commands::stop_netem(&state_clone, &iface_clone);
                                    status_text_clone.set_text(&state_clone.t("status.off"));
                                    config_label_clone
                                        .set_text(&state_clone.t("status.no_config"));
                                    tb_clone.set_label(&state_clone.t("button.start"));
                                    indicator_clone.queue_draw();
                                    refresh_preview(
                                        &preview_clone,
                                        &state_clone,
                                        &iface_combo_clone,
                                        &entries_clone,
                                    );
                                }
                            },
                        );
                        state_c.set_autostop_timer(source);
                    }

                    if !window_notify.is_active() {
                        let notif = gio::Notification::new(&state_c.t("notify.netem_active"));
                        app_notify.send_notification(Some("badwire-active"), &notif);
                    }
                    refresh_preview(&preview_label, &state_c, &iface_combo, &entries);
                }
                Ok(Outcome::Stopped) => {
                    state_c.cancel_autostop_timer();
                    status_text.set_text(&state_c.t("status.off"));
                    config_label.set_text(&state_c.t("status.no_config"));
                    tb.set_label(&state_c.t("button.start"));
                    refresh_preview(&preview_label, &state_c, &iface_combo, &entries);
                }
                Err(e) => {
                    let key = if state_c.is_active() {
                        "msg.error_stop"
                    } else {
                        "msg.error_start"
                    };
                    let m = state_c.t_with(key, &[("error", &state_c.error_message(&e))]);
                    config_label.set_text(&m);
                }
            }
            update_iface_status(&iface_status, &iface, &state_c);
            indicator.queue_draw();
        });
    }

    // ---- stats ----
    {
        let state_c = state.clone();
        let window = window.clone();
        let iface_combo = iface_combo.clone();
        stats_button.connect_clicked(move |_| {
            let iface = iface_combo
                .active_text()
                .map(|s| s.to_string())
                .unwrap_or_else(|| "lo".into());
            show_stats_dialog(&window, &state_c, &iface);
        });
    }

    // ---- keyboard shortcuts ----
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
            if ctrl
                && (kv == gdk::keys::constants::Return || kv == gdk::keys::constants::KP_Enter)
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

    // ---- tray + theme ----
    let active_flag = Arc::new(AtomicBool::new(false));
    let dark_theme_flag = Arc::new(AtomicBool::new(is_dark_theme()));
    if let Some((handle, rx)) = spawn_tray(active_flag.clone(), dark_theme_flag.clone()) {
        state.attach_tray(handle, active_flag.clone());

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
        glib::timeout_add_local(Duration::from_millis(200), move || {
            while let Ok(TrayEvent::ShowWindow) = rx.try_recv() {
                window_ev.present();
            }
            glib::ControlFlow::Continue
        });
    }

    // ---- close ----
    {
        let state_c = state.clone();
        let iface_combo = iface_combo.clone();
        window.connect_delete_event(move |window, _| {
            if state_c.is_active() {
                let iface = iface_combo
                    .active_text()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "lo".into());
                if let Err(e) = commands::stop_netem(&state_c, &iface) {
                    let msg = state_c.t_with(
                        "dialog.shutdown_error.message",
                        &[("error", &state_c.error_message(&e)), ("iface", &iface)],
                    );
                    show_warning_dialog(window, &state_c.t("dialog.shutdown_error.title"), &msg);
                }
            }
            state_c.cancel_autostop_timer();
            state_c.shutdown_tray();
            Propagation::Proceed
        });
    }

    // ---- initial retranslate ----
    state.with_translator(|tr| {
        for f in reg.borrow().iter() {
            f(tr);
        }
    });

    window.add(&vbox);
    window.show_all();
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

fn show_stats_dialog(parent: &ApplicationWindow, state: &AppState, iface: &str) {
    let text = match tc::show_qdisc_stats(iface) {
        Ok(s) if !s.trim().is_empty() => s,
        Ok(_) => state.t("dialog.stats.empty"),
        Err(e) => state.with_translator(|tr| e.message(tr)),
    };

    let dialog = Dialog::with_buttons(
        Some(&state.t("dialog.stats.title")),
        Some(parent),
        DialogFlags::MODAL,
        &[(&state.t("dialog.ok"), ResponseType::Ok)],
    );
    dialog.set_default_size(560, 320);
    let content = dialog.content_area();
    let text_view = TextView::new();
    text_view.set_editable(false);
    text_view.set_cursor_visible(false);
    text_view.set_monospace(true);
    text_view.set_wrap_mode(WrapMode::WordChar);
    text_view.set_margin(8);
    if let Some(buffer) = text_view.buffer() {
        buffer.set_text(&text);
    }
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.add(&text_view);
    content.pack_start(&scroll, true, true, 0);
    content.show_all();

    dialog.run();
    dialog.close();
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