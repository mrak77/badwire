use crate::helpers;
use crate::i18n::Translator;
use crate::parameter_entries::ParsedParams;
use crate::ui::RetranslateRegistry;
use gtk::prelude::*;
use gtk::{Align, ComboBoxText, Entry, Grid, Label};

pub struct ParameterEntries {
    pub delay: Entry,
    pub jitter: Entry,
    pub loss: Entry,
    pub loss_corr: Entry,
    pub reorder: Entry,
    pub reorder_corr: Entry,
    pub corrupt: Entry,
    pub corrupt_corr: Entry,
    pub duplicate: Entry,
    pub duplicate_corr: Entry,
    pub limit: Entry,
    pub distribution: ComboBoxText,
}

impl ParameterEntries {
    pub fn get_params(&self) -> ParsedParams {
        let val_or_empty = |e: &Entry| -> String { helpers::strip_units(&e.text()) };
        let to_optional = |s: String| -> Option<String> {
            if s.is_empty() || s.parse::<f64>().map_or(false, |v| v == 0.0) {
                None
            } else {
                Some(s)
            }
        };
        ParsedParams {
            delay: val_or_empty(&self.delay),
            jitter: to_optional(val_or_empty(&self.jitter)),
            loss: to_optional(val_or_empty(&self.loss)),
            loss_corr: to_optional(val_or_empty(&self.loss_corr)),
            reorder: to_optional(val_or_empty(&self.reorder)),
            reorder_corr: to_optional(val_or_empty(&self.reorder_corr)),
            corrupt: to_optional(val_or_empty(&self.corrupt)),
            corrupt_corr: to_optional(val_or_empty(&self.corrupt_corr)),
            duplicate: to_optional(val_or_empty(&self.duplicate)),
            duplicate_corr: to_optional(val_or_empty(&self.duplicate_corr)),
            limit: to_optional(val_or_empty(&self.limit)),
            distribution: self
                .distribution
                .active_id()
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty()),
        }
    }
}

fn reg_label(reg: &RetranslateRegistry, lbl: &Label, key: &'static str) {
    let l = lbl.clone();
    reg.borrow_mut()
        .push(std::boxed::Box::new(move |tr: &Translator| l.set_text(&tr.t(key))));
}

fn reg_placeholder(reg: &RetranslateRegistry, entry: &Entry, key: &'static str) {
    let e = entry.clone();
    reg.borrow_mut().push(std::boxed::Box::new(move |tr: &Translator| {
        e.set_placeholder_text(Some(&tr.t(key)))
    }));
}

pub fn build_parameter_grid(
    parent: &gtk::Box,
    reg: &RetranslateRegistry,
    tr: &Translator,
) -> ParameterEntries {
    let grid = Grid::new();
    grid.set_column_spacing(16);
    grid.set_row_spacing(8);
    grid.set_margin_top(6);
    grid.set_hexpand(true);
    grid.set_vexpand(false);

    let label = |text_key: &'static str| -> Label {
        let l = Label::new(Some(&tr.t(text_key)));
        l.set_halign(Align::Start);
        l.set_xalign(0.0);
        reg_label(reg, &l, text_key);
        l
    };

    let make_entry = |placeholder_key: &'static str, initial: Option<&str>| -> Entry {
        let e = Entry::new();
        e.set_halign(Align::Fill);
        e.set_hexpand(true);
        e.set_placeholder_text(Some(&tr.t(placeholder_key)));
        if let Some(v) = initial {
            e.set_text(v);
        }
        reg_placeholder(reg, &e, placeholder_key);
        e
    };

    let delay = make_entry("placeholder.zero", Some("50"));
    let jitter = make_entry("placeholder.optional", None);
    let loss = make_entry("placeholder.zero", Some("0"));
    let loss_corr = make_entry("placeholder.zero", None);
    let reorder = make_entry("placeholder.zero", None);
    let reorder_corr = make_entry("placeholder.zero", None);
    let corrupt = make_entry("placeholder.zero", None);
    let corrupt_corr = make_entry("placeholder.zero", None);
    let duplicate = make_entry("placeholder.zero", None);
    let duplicate_corr = make_entry("placeholder.zero", None);
    let limit = make_entry("placeholder.limit", None);

    let distribution = ComboBoxText::new();
    distribution.set_halign(Align::Fill);
    distribution.set_hexpand(true);
    distribution.append(Some(""), &tr.t("dist.none"));
    distribution.append(Some("normal"), "normal");
    distribution.append(Some("pareto"), "pareto");
    distribution.append(Some("paretonormal"), "paretonormal");
    distribution.set_active(Some(0));

    let rows: [(&'static str, &Entry, &'static str, &Entry); 5] = [
        ("param.delay", &delay, "param.jitter", &jitter),
        ("param.loss", &loss, "param.loss_corr", &loss_corr),
        ("param.reorder", &reorder, "param.reorder_corr", &reorder_corr),
        ("param.corrupt", &corrupt, "param.corrupt_corr", &corrupt_corr),
        ("param.duplicate", &duplicate, "param.duplicate_corr", &duplicate_corr),
    ];

    for (i, (l1, e1, l2, e2)) in rows.iter().enumerate() {
        let i = i as i32;
        grid.attach(&label(l1), 0, i, 1, 1);
        grid.attach(*e1, 1, i, 1, 1);
        grid.attach(&label(l2), 2, i, 1, 1);
        grid.attach(*e2, 3, i, 1, 1);
    }

    grid.attach(&label("param.limit"), 0, 5, 1, 1);
    grid.attach(&limit, 1, 5, 1, 1);
    grid.attach(&label("param.distribution"), 2, 5, 1, 1);
    grid.attach(&distribution, 3, 5, 1, 1);

    parent.pack_start(&grid, true, true, 0);

    ParameterEntries {
        delay,
        jitter,
        loss,
        loss_corr,
        reorder,
        reorder_corr,
        corrupt,
        corrupt_corr,
        duplicate,
        duplicate_corr,
        limit,
        distribution,
    }
}