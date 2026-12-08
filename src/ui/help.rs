use crate::i18n::Translator;
use gtk::prelude::*;
use gtk::{Dialog, DialogFlags, ScrolledWindow, TextView, WrapMode};

pub fn show_help_dialog(parent: &gtk::ApplicationWindow, tr: &Translator) {
    let dialog = Dialog::with_buttons(
        Some(&tr.t("help.title")),
        Some(parent),
        DialogFlags::MODAL,
        &[(tr.t("dialog.ok").as_str(), gtk::ResponseType::Ok)],
    );
    dialog.set_default_size(600, 520);

    let text_view = TextView::new();
    text_view.set_editable(false);
    text_view.set_cursor_visible(false);
    text_view.set_wrap_mode(WrapMode::Word);
    text_view.set_margin(10);
    if let Some(buffer) = text_view.buffer() {
        buffer.set_text(&tr.t("help.content"));
    }

    let scroll = ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.add(&text_view);
    dialog.content_area().pack_start(&scroll, true, true, 0);

    dialog.show_all();
    dialog.run();
    dialog.close();
}
