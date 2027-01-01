use crate::state::AppState;
use gtk::glib;
use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, Button, DrawingArea, Image, Label, Orientation};
use std::time::Duration;

pub fn build_status_bar(state: &AppState) -> (DrawingArea, Label, Label, Button) {
    let indicator = DrawingArea::new();
    indicator.set_size_request(18, 18);
    indicator.set_halign(Align::Start);
    indicator.set_valign(Align::Center);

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

    let status_label = Label::new(Some(&state.t("status.no_config")));
    status_label.set_halign(Align::Start);
    status_label.set_xalign(0.0);
    status_label.set_line_wrap(true);
    status_label.set_max_width_chars(70);
    status_label.set_hexpand(true);
    status_label.set_selectable(true);
    status_label.set_valign(Align::Center);

    // Visible only while an auto-stop countdown is running; the window's
    // show_all must not reveal it before it is armed.
    let countdown_label = Label::new(None);
    countdown_label.set_halign(Align::End);
    countdown_label.set_xalign(1.0);
    countdown_label.set_no_show_all(true);
    countdown_label.set_valign(Align::Center);

    let copy_button = Button::new();
    copy_button.set_image(Some(&Image::from_icon_name(
        Some("edit-copy-symbolic"),
        gtk::IconSize::Button,
    )));
    copy_button.set_relief(gtk::ReliefStyle::None);
    copy_button.set_valign(Align::Center);
    copy_button.set_halign(Align::Start);

    (indicator, status_label, countdown_label, copy_button)
}

pub fn retained_container(
    indicator: &DrawingArea,
    status_label: &Label,
    countdown_label: &Label,
    copy_button: &Button,
) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 6);
    row.pack_start(indicator, false, false, 0);
    row.pack_start(status_label, true, true, 0);
    row.pack_start(countdown_label, false, false, 6);
    row.pack_start(copy_button, false, false, 0);
    row
}

/// Per-second countdown shown while the auto-stop timer is armed. The stop
/// itself is performed by the one-shot timer in the UI; this only mirrors the
/// remaining time and hides itself when the countdown ends.
pub struct AutoStopCountdown {
    label: Label,
    source: Option<glib::SourceId>,
}

impl AutoStopCountdown {
    pub fn new(label: Label) -> Self {
        Self {
            label,
            source: None,
        }
    }

    /// Starts showing the countdown. Calling this while a countdown is
    /// running replaces it.
    pub fn arm(&mut self, state: &AppState, seconds: u32) {
        self.remove_source();
        let mut remaining = seconds.max(1);
        render_countdown(&self.label, state, remaining);
        self.label.show();
        let state_c = state.clone();
        let label = self.label.clone();
        // The tick never returns Break: GLib would destroy the source on its
        // own and leave a dead SourceId behind, and removing a dead source
        // panics. After the countdown ends, the tick idles until disarm().
        self.source = Some(glib::timeout_add_local(Duration::from_secs(1), move || {
            if remaining == 0 {
                return glib::ControlFlow::Continue;
            }
            remaining -= 1;
            if remaining == 0 {
                label.hide();
            } else {
                render_countdown(&label, &state_c, remaining);
            }
            state_c.refresh_tray();
            glib::ControlFlow::Continue
        }));
    }

    /// Hides the countdown and stops its timer; safe to call repeatedly.
    pub fn disarm(&mut self) {
        self.remove_source();
        self.label.hide();
    }

    fn remove_source(&mut self) {
        if let Some(source) = self.source.take() {
            source.remove();
        }
    }
}

fn render_countdown(label: &Label, state: &AppState, seconds: u32) {
    let text = state.t_with(
        "status.autostop_countdown",
        &[("seconds", &seconds.to_string())],
    );
    label.set_markup(&format!(
        "<span foreground=\"gray\"><small>{}</small></span>",
        glib::markup_escape_text(&text)
    ));
}
