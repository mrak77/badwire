use crate::i18n::Translator;
use crate::state::AppState;
use crate::ui::RetranslateRegistry;
use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, Button, DrawingArea, Image, Label, Orientation};

pub fn build_status_bar(
    state: &AppState,
    reg: &RetranslateRegistry,
) -> (DrawingArea, Label, Label, Button) {
    let indicator = DrawingArea::new();
    indicator.set_size_request(18, 18);
    indicator.set_halign(Align::Start);
    indicator.set_valign(Align::Center);

    let status_text = Label::new(Some(&state.t("status.off")));
    status_text.set_halign(Align::Start);
    status_text.set_xalign(0.0);
    status_text.set_valign(Align::Center);

    {
        let state = state.clone();
        let status_text = status_text.clone();
        reg.borrow_mut()
            .push(std::boxed::Box::new(move |tr: &Translator| {
                status_text.set_text(&tr.t(if state.is_active() {
                    "status.on"
                } else {
                    "status.off"
                }));
            }));
    }

    {
        let state = state.clone();
        indicator.connect_draw(move |widget, cr| {
            let w = widget.allocated_width() as f64;
            let h = widget.allocated_height() as f64;
            let cx = w / 2.0;
            let cy = h / 2.0;
            let radius = (cx.min(cy) - 2.0).max(1.0);
            let (r, g, b) = if state.is_active() {
                (0.0, 0.8, 0.0)
            } else {
                (0.8, 0.0, 0.0)
            };
            cr.set_source_rgb(r, g, b);
            cr.arc(cx, cy, radius, 0.0, 2.0 * std::f64::consts::PI);
            let _ = cr.fill();
            false.into()
        });
    }

    let config_label = Label::new(Some(&state.t("status.no_config")));
    config_label.set_halign(Align::Start);
    config_label.set_xalign(0.0);
    config_label.set_line_wrap(true);
    config_label.set_hexpand(true);
    config_label.set_selectable(true);
    config_label.set_valign(Align::Center);

    let copy_button = Button::new();
    copy_button.set_image(Some(&Image::from_icon_name(
        Some("edit-copy-symbolic"),
        gtk::IconSize::Button,
    )));
    copy_button.set_relief(gtk::ReliefStyle::None);
    copy_button.set_valign(Align::Center);
    copy_button.set_halign(Align::Start);

    (indicator, status_text, config_label, copy_button)
}

pub fn retained_container(
    indicator: &DrawingArea,
    status_text: &Label,
    config_label: &Label,
    copy_button: &Button,
) -> GtkBox {
    let outer = GtkBox::new(Orientation::Vertical, 4);

    let status_row = GtkBox::new(Orientation::Horizontal, 6);
    status_row.pack_start(indicator, false, false, 0);
    status_row.pack_start(status_text, false, false, 0);

    let config_row = GtkBox::new(Orientation::Horizontal, 6);
    config_row.pack_start(config_label, true, true, 0);
    config_row.pack_start(copy_button, false, false, 0);

    outer.pack_start(&status_row, false, false, 0);
    outer.pack_start(&config_row, false, false, 0);
    outer
}
