pub mod help;
pub mod parameter_grid;
pub mod status_bar;

use crate::commands;
use crate::helpers;
use crate::i18n::Translator;
use crate::presets;
use crate::state::AppState;
use crate::tray::{spawn_tray, TrayEvent};

use gtk::gdk::SELECTION_CLIPBOARD;
use gtk::gdk_pixbuf::Pixbuf;
use gtk::glib::{self, Propagation};
use gtk::prelude::*;
use gtk::{
    Application, ApplicationWindow, Box as GtkBox, Button, ComboBoxText, Dialog, DialogFlags,
    Entry, Image, Label, MessageDialog, MessageType, Orientation, ResponseType,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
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

pub fn build_ui(app: &Application, state: AppState) {
    let window = ApplicationWindow::new(app);
    window.set_title(&state.t("app.title"));
    window.set_default_size(660, 480);
    window.set_resizable(true);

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

    // ---- header: help + lang ----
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

    // ---- controls: interface + preset + icons ----
    let controls = GtkBox::new(Orientation::Horizontal, 6);

    let iface_label = Label::new(Some(&state.t("interface.label")));
    reg_label(&reg, &iface_label, "interface.label");
    let iface_combo = ComboBoxText::new();
    for iface in helpers::get_network_interfaces() {
        iface_combo.append_text(&iface);
    }
    iface_combo.set_active(Some(0));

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

    controls.pack_start(&iface_label, false, false, 0);
    controls.pack_start(&iface_combo, false, false, 0);
    controls.pack_start(&preset_label, false, false, 0);
    controls.pack_start(&preset_combo, true, true, 0);
    controls.pack_start(&save_button, false, false, 0);
    controls.pack_start(&delete_button, false, false, 0);
    controls.pack_start(&reset_button, false, false, 0);
    vbox.pack_start(&controls, false, false, 0);

    // ---- parameter grid ----
    let parameters = Rc::new(
        state.with_translator(|tr| parameter_grid::build_parameter_grid(&vbox, &reg, tr)),
    );

    // ---- status bar ----
    let (indicator, status_text, config_label, copy_button) =
        status_bar::build_status_bar(&state, &reg);
    let status_row =
        status_bar::retained_container(&indicator, &status_text, &config_label, &copy_button);

    let spacer = GtkBox::new(Orientation::Vertical, 0);
    vbox.pack_start(&spacer, true, true, 0);

    vbox.pack_start(&status_row, false, false, 0);

    // ---- toggle ----
    let toggle_button = Button::with_label(&state.t("button.start"));
    toggle_button.set_hexpand(false);
    {
        let state = state.clone();
        let tb = toggle_button.clone();
        reg.borrow_mut()
            .push(std::boxed::Box::new(move |tr: &Translator| {
                let active = state.is_active();
                tb.set_label(&tr.t(if active { "button.stop" } else { "button.start" }));
            }));
    }
    vbox.pack_start(&toggle_button, false, false, 4);

    // ---- numeric input filter ----
    let numeric_entries = [
        &parameters.delay,
        &parameters.jitter,
        &parameters.loss,
        &parameters.loss_corr,
        &parameters.reorder,
        &parameters.reorder_corr,
        &parameters.corrupt,
        &parameters.corrupt_corr,
        &parameters.duplicate,
        &parameters.duplicate_corr,
        &parameters.limit,
    ];
    for entry in &numeric_entries {
        entry.connect_changed(move |entry| {
            let text = entry.text().to_string();
            let filtered = helpers::filter_numeric(&text);
            if filtered != text {
                entry.set_text(&filtered);
            }
        });
    }

    // ---- preset select -> fill ----
    {
        let entries = parameters.clone();
        let state = state.clone();
        preset_combo.connect_changed(move |combo| {
            if let Some(text) = combo.active_text() {
                if let Some(p) = state.find_preset(&text) {
                    helpers::fill_fields_from_preset(&entries, &p);
                }
            }
        });
    }

    // ---- update_combo closure ----
    let update_combo = {
        let preset_combo = preset_combo.clone();
        let state = state.clone();
        move || {
            let ps = state.get_presets();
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

    // ---- language switch ----
    {
        let reg = reg.clone();
        let state = state.clone();
        let window = window.clone();
        let copy_button = copy_button.clone();
        let toggle_button = toggle_button.clone();
        let status_text = status_text.clone();
        lang_combo.connect_changed(move |combo| {
            let Some(lang) = combo.active_id() else {
                return;
            };
            if state.set_language(&lang) {
                window.set_title(&state.t("app.title"));
                for f in reg.borrow().iter() {
                    state.with_translator(|tr| f(tr));
                }
                copy_button.set_tooltip_text(Some(&state.t("button.copy")));
                toggle_button.set_label(&state.t(if state.is_active() {
                    "button.stop"
                } else {
                    "button.start"
                }));
                status_text.set_text(&state.t(if state.is_active() {
                    "status.on"
                } else {
                    "status.off"
                }));
            }
        });
    }

    // ---- help ----
    {
        let state = state.clone();
        let window = window.clone();
        help_button.connect_clicked(move |_| {
            state.with_translator(|tr| {
                help::show_help_dialog(&window, tr);
            });
        });
    }

    // ---- copy ----
    copy_button.set_tooltip_text(Some(&state.t("button.copy")));
    {
        let config_label = config_label.clone();
        let state = state.clone();
        copy_button.connect_clicked(move |btn| {
            let text = config_label.text().to_string();
            let cb = gtk::Clipboard::get(&SELECTION_CLIPBOARD);
            cb.set_text(&text);
            let done = state.t("button.copy.done");
            btn.set_tooltip_text(Some(&done));
            let btn = btn.clone();
            let state2 = state.clone();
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
        let state = state.clone();
        let update_combo = update_combo.clone();
        let entries = parameters.clone();
        save_button.connect_clicked(move |_| {
            let (dialog, name_entry) = save_dialog(&window, &state);
            if dialog.run() == ResponseType::Accept {
                let name = name_entry.text().to_string().trim().to_string();
                if let Err(e) = presets::validate_preset_name(&name) {
                    config_label.set_text(&state.error_message(&e));
                    dialog.close();
                    return;
                }
                if state.get_presets().iter().any(|p| p.name == name) {
                    let msg = state.t_with("dialog.overwrite.message", &[("name", &name)]);
                    if !confirm_dialog(&window, &state.t("dialog.overwrite.title"), &msg) {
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
                    user_defined: true,
                };
                match state.upsert_preset(new_preset) {
                    Ok(()) => {
                        let m = state.t_with("msg.preset_saved", &[("name", &name)]);
                        config_label.set_text(&m);
                        update_combo();
                    }
                    Err(e) => config_label.set_text(&state.error_message(&e)),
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
        let state = state.clone();
        let update_combo = update_combo.clone();
        delete_button.connect_clicked(move |_| {
            let Some(name) = preset_combo.active_text().map(|s| s.to_string()) else {
                config_label.set_text(&state.t("msg.no_preset"));
                return;
            };
            let msg = state.t_with("dialog.delete.message", &[("name", &name)]);
            if confirm_dialog(&window, &state.t("dialog.delete.title"), &msg) {
                match state.delete_preset(&name) {
                    Ok(()) => {
                        let m = state.t_with("msg.preset_deleted", &[("name", &name)]);
                        config_label.set_text(&m);
                        update_combo();
                    }
                    Err(e) => config_label.set_text(&state.error_message(&e)),
                }
            }
        });
    }

    // ---- reset presets ----
    {
        let reset_button = reset_button.clone();
        let window = window.clone();
        let config_label = config_label.clone();
        let state = state.clone();
        let update_combo = update_combo.clone();
        let entries = parameters.clone();
        reset_button.connect_clicked(move |_| {
            if confirm_dialog(
                &window,
                &state.t("dialog.reset.title"),
                &state.t("dialog.reset.message"),
            ) {
                match state.reset_to_defaults() {
                    Ok(()) => {
                        config_label.set_text(&state.t("msg.preset_reset"));
                        update_combo();
                        if let Some(p) = state.get_presets().first() {
                            helpers::fill_fields_from_preset(&entries, p);
                        }
                    }
                    Err(e) => config_label.set_text(&state.error_message(&e)),
                }
            }
        });
    }

    // ---- start / stop ----
    {
        let state = state.clone();
        let iface_combo = iface_combo.clone();
        let entries = parameters.clone();
        let status_text = status_text.clone();
        let config_label = config_label.clone();
        let indicator = indicator.clone();
        let tb = toggle_button.clone();
        toggle_button.connect_clicked(move |_| {
            let iface = iface_combo
                .active_text()
                .map(|s| s.to_string())
                .unwrap_or_else(|| "lo".into());
            if state.is_active() {
                match commands::stop_netem(&state, &iface) {
                    Ok(()) => {
                        status_text.set_text(&state.t("status.off"));
                        config_label.set_text(&state.t("status.no_config"));
                        tb.set_label(&state.t("button.start"));
                        indicator.queue_draw();
                    }
                    Err(e) => {
                        let m =
                            state.t_with("msg.error_stop", &[("error", &state.error_message(&e))]);
                        config_label.set_text(&m);
                    }
                }
            } else {
                let params = entries.get_params();
                match commands::start_netem(&state, &iface, &params) {
                    Ok(()) => {
                        status_text.set_text(&state.t("status.on"));
                        config_label.set_text(&state.current_config());
                        tb.set_label(&state.t("button.stop"));
                        indicator.queue_draw();
                    }
                    Err(e) => {
                        let m =
                            state.t_with("msg.error_start", &[("error", &state.error_message(&e))]);
                        config_label.set_text(&m);
                    }
                }
            }
        });
    }

    // ---- tray ----
    let active_flag = Arc::new(AtomicBool::new(false));
    if let Some((handle, rx)) = spawn_tray(active_flag.clone()) {
        state.attach_tray(handle, active_flag.clone());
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
        let state = state.clone();
        let iface_combo = iface_combo.clone();
        window.connect_delete_event(move |window, _| {
            if state.is_active() {
                let iface = iface_combo
                    .active_text()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "lo".into());
                if let Err(e) = commands::stop_netem(&state, &iface) {
                    let msg = state.t_with(
                        "dialog.shutdown_error.message",
                        &[("error", &state.error_message(&e)), ("iface", &iface)],
                    );
                    show_warning_dialog(window, &state.t("dialog.shutdown_error.title"), &msg);
                }
            }
            state.shutdown_tray();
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