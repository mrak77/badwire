use crate::helpers;
use crate::i18n::Translator;
use crate::parameter_entries::{Dir, ParsedParams};
use crate::ui::{reg_fn, reg_label, reg_placeholder, RetranslateRegistry};
use gtk::prelude::*;
use gtk::{Align, CheckButton, ComboBoxText, Entry, Grid, Label};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone)]
pub struct DirChips {
    pub in_: CheckButton,
    pub out: CheckButton,
    pub widget: gtk::Box,
}

impl DirChips {
    pub fn set(&self, dir: Dir) {
        self.in_.set_active(dir.allows_in());
        self.out.set_active(dir.allows_out());
    }

    pub fn dir(&self) -> Dir {
        Dir::from_flags(self.in_.is_active(), self.out.is_active())
    }
}

#[derive(Clone)]
pub struct ParameterEntries {
    pub delay: Entry,
    pub jitter: Entry,
    pub loss: Entry,
    pub loss_corr: Entry,
    pub loss_label: Label,
    pub loss_corr_label: Label,
    /// Entry + unit-suffix boxes; moved together between the basic and the
    /// advanced grid when the loss model changes.
    pub loss_unit: gtk::Box,
    pub loss_corr_unit: gtk::Box,
    pub loss_model: ComboBoxText,
    pub gemodel_p13: Entry,
    pub gemodel_p31: Entry,
    pub gemodel_p32: Entry,
    pub gemodel_p23: Entry,
    /// Unit-suffix boxes for the gemodel parameter entries. Their visibility
    /// must follow the entries, otherwise the "%" hints outlive the fields
    /// when the loss model switches to random.
    pub p13_unit: gtk::Box,
    pub p31_unit: gtk::Box,
    pub p32_unit: gtk::Box,
    pub p23_unit: gtk::Box,
    pub p13_label: Label,
    pub p31_label: Label,
    pub p32_label: Label,
    pub p23_label: Label,
    pub reorder: Entry,
    pub reorder_corr: Entry,
    pub corrupt: Entry,
    pub corrupt_corr: Entry,
    pub duplicate: Entry,
    pub duplicate_corr: Entry,
    pub limit: Entry,
    pub distribution: ComboBoxText,
    pub rate_value: Entry,
    pub rate_unit: ComboBoxText,
    pub dir_delay: DirChips,
    pub dir_loss: DirChips,
    pub dir_reorder: DirChips,
    pub dir_corrupt: DirChips,
    pub dir_duplicate: DirChips,
    pub dir_limit: DirChips,
    pub dir_rate: DirChips,
    basic_grid: Grid,
    advanced_grid: Grid,
    loss_row_in_basic: Rc<Cell<bool>>,
}

impl ParameterEntries {
    pub fn get_params(&self) -> ParsedParams {
        let val_or_empty = |e: &Entry| -> String { helpers::strip_units(&e.text()) };
        let to_optional = |s: String| -> Option<String> {
            if s.is_empty() || s.parse::<f64>().is_ok_and(|v| v == 0.0) {
                None
            } else {
                Some(s)
            }
        };
        let to_optional_keep_zero = |s: String| -> Option<String> {
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        };
        let loss_model = self
            .loss_model
            .active_id()
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty());

        ParsedParams {
            delay: val_or_empty(&self.delay),
            jitter: to_optional(val_or_empty(&self.jitter)),
            loss: to_optional(val_or_empty(&self.loss)),
            loss_corr: to_optional(val_or_empty(&self.loss_corr)),
            loss_model,
            gemodel_p13: to_optional_keep_zero(val_or_empty(&self.gemodel_p13)),
            gemodel_p31: to_optional_keep_zero(val_or_empty(&self.gemodel_p31)),
            gemodel_p32: to_optional_keep_zero(val_or_empty(&self.gemodel_p32)),
            gemodel_p23: to_optional_keep_zero(val_or_empty(&self.gemodel_p23)),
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
            rate_value: to_optional(val_or_empty(&self.rate_value)),
            rate_unit: self
                .rate_unit
                .active_id()
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty() && s != "none"),
            dir_delay: self.dir_delay.dir(),
            dir_loss: self.dir_loss.dir(),
            dir_reorder: self.dir_reorder.dir(),
            dir_corrupt: self.dir_corrupt.dir(),
            dir_duplicate: self.dir_duplicate.dir(),
            dir_limit: self.dir_limit.dir(),
            dir_rate: self.dir_rate.dir(),
        }
    }

    pub fn all_dir_chips(&self) -> Vec<DirChips> {
        vec![
            self.dir_delay.clone(),
            self.dir_loss.clone(),
            self.dir_reorder.clone(),
            self.dir_corrupt.clone(),
            self.dir_duplicate.clone(),
            self.dir_limit.clone(),
            self.dir_rate.clone(),
        ]
    }

    pub fn update_loss_visibility(&self) {
        let mode = self
            .loss_model
            .active_id()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let random_active = mode == "random" || mode.is_empty();

        self.loss.set_visible(random_active);
        self.loss_label.set_visible(random_active);
        self.loss_corr.set_visible(random_active);
        self.loss_corr_label.set_visible(random_active);

        // Keep one DirChips instance so its state and signal handlers survive
        // moving between the basic loss row and the advanced loss-model row.
        // Remove the whole basic row for other models to avoid an empty row.
        let loss_row_in_basic = random_active;
        if self.loss_row_in_basic.get() != loss_row_in_basic {
            if loss_row_in_basic {
                self.advanced_grid.remove(&self.dir_loss.widget);
                self.basic_grid.attach(&self.loss_label, 0, 1, 1, 1);
                self.basic_grid.attach(&self.loss_unit, 1, 1, 1, 1);
                self.basic_grid.attach(&self.loss_corr_label, 2, 1, 1, 1);
                self.basic_grid.attach(&self.loss_corr_unit, 3, 1, 1, 1);
                self.basic_grid.attach(&self.dir_loss.widget, 4, 1, 1, 1);
                // The unit boxes can be detached before the window's first
                // show_all (a gemodel preset is applied during startup), so
                // they never received a show(). Show the boxes together with
                // their unit labels when the row comes back, otherwise the
                // entries stay invisible after the move.
                self.loss_unit.show_all();
                self.loss_corr_unit.show_all();
            } else {
                self.basic_grid.remove(&self.loss_label);
                self.basic_grid.remove(&self.loss_unit);
                self.basic_grid.remove(&self.loss_corr_label);
                self.basic_grid.remove(&self.loss_corr_unit);
                self.basic_grid.remove(&self.dir_loss.widget);
                self.advanced_grid.attach(&self.dir_loss.widget, 2, 0, 1, 1);
            }
            self.loss_row_in_basic.set(loss_row_in_basic);
        }
        self.dir_loss.widget.set_visible(true);

        self.gemodel_p13.set_visible(!random_active);
        self.p13_unit.set_visible(!random_active);
        self.p13_label.set_visible(!random_active);
        self.gemodel_p31.set_visible(!random_active);
        self.p31_unit.set_visible(!random_active);
        self.p31_label.set_visible(!random_active);
        self.gemodel_p32.set_visible(!random_active);
        self.p32_unit.set_visible(!random_active);
        self.p32_label.set_visible(!random_active);
        self.gemodel_p23.set_visible(!random_active);
        self.p23_unit.set_visible(!random_active);
        self.p23_label.set_visible(!random_active);

        let (s13, s31, s32, s23) = if mode == "gemodel" {
            ("p", "r", "1-h", "1-k")
        } else {
            ("P13", "P31", "P32", "P23")
        };
        self.p13_label.set_text(s13);
        self.p31_label.set_text(s31);
        self.p32_label.set_text(s32);
        self.p23_label.set_text(s23);
    }
}

fn reg_tip(reg: &RetranslateRegistry, cb: &CheckButton, key: &'static str) {
    let c = cb.clone();
    reg_fn(reg, move |tr| c.set_tooltip_text(Some(&tr.t(key))));
}

fn set_unit_markup(label: &Label, text: &str) {
    label.set_markup(&format!(
        "<span foreground=\"gray\"><small>{}</small></span>",
        gtk::glib::markup_escape_text(text)
    ));
    label.set_valign(Align::Center);
}

pub fn build_parameter_grid(
    parent: &gtk::Box,
    reg: &RetranslateRegistry,
    tr: &Translator,
) -> (ParameterEntries, gtk::Box) {
    let basic_grid = Grid::new();
    basic_grid.set_column_spacing(16);
    basic_grid.set_row_spacing(8);
    basic_grid.set_margin_top(6);
    basic_grid.set_hexpand(true);
    basic_grid.set_vexpand(false);

    let advanced_grid = Grid::new();
    advanced_grid.set_column_spacing(16);
    advanced_grid.set_row_spacing(8);
    advanced_grid.set_margin_top(6);
    advanced_grid.set_hexpand(true);
    advanced_grid.set_vexpand(false);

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

    let make_chips = || -> DirChips {
        let i = CheckButton::with_label("in");
        let o = CheckButton::with_label("out");
        i.set_active(true);
        o.set_active(true);
        i.set_focus_on_click(false);
        o.set_focus_on_click(false);
        i.set_tooltip_text(Some(&tr.t("chip.in.tip")));
        o.set_tooltip_text(Some(&tr.t("chip.out.tip")));
        reg_tip(reg, &i, "chip.in.tip");
        reg_tip(reg, &o, "chip.out.tip");
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        widget.pack_start(&i, false, false, 0);
        widget.pack_start(&o, false, false, 0);
        DirChips {
            in_: i,
            out: o,
            widget,
        }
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
    let rate_value = make_entry("placeholder.rate_value", None);
    let gemodel_p13 = make_entry("placeholder.zero", None);
    let gemodel_p31 = make_entry("placeholder.zero", None);
    let gemodel_p32 = make_entry("placeholder.zero", None);
    let gemodel_p23 = make_entry("placeholder.zero", None);

    for e in [
        &delay,
        &jitter,
        &loss,
        &loss_corr,
        &reorder,
        &reorder_corr,
        &corrupt,
        &corrupt_corr,
        &duplicate,
        &duplicate_corr,
        &limit,
        &gemodel_p13,
        &gemodel_p31,
        &gemodel_p32,
        &gemodel_p23,
        &rate_value,
    ] {
        e.set_hexpand(false);
        e.set_width_chars(10);
        e.set_halign(Align::Start);
    }

    let distribution = ComboBoxText::new();
    distribution.set_halign(Align::Start);
    distribution.set_hexpand(false);
    distribution.append(Some(""), &tr.t("dist.none"));
    distribution.append(Some("normal"), "normal");
    distribution.append(Some("pareto"), "pareto");
    distribution.append(Some("paretonormal"), "paretonormal");
    distribution.set_active(Some(0));

    let loss_model = ComboBoxText::new();
    loss_model.set_halign(Align::Start);
    loss_model.set_hexpand(false);
    loss_model.append(Some("random"), &tr.t("param.loss_model.random"));
    loss_model.append(Some("gemodel"), &tr.t("param.loss_model.gemodel"));
    loss_model.append(Some("state"), &tr.t("param.loss_model.state"));
    loss_model.set_active(Some(0));

    let rate_unit = ComboBoxText::new();
    rate_unit.set_halign(Align::Fill);
    rate_unit.set_hexpand(true);
    rate_unit.append(Some("none"), &tr.t("rate.none"));
    rate_unit.append(Some("kbit"), "kbit");
    rate_unit.append(Some("mbit"), "mbit");
    rate_unit.append(Some("gbit"), "gbit");
    rate_unit.set_active(Some(0));

    let dir_delay = make_chips();
    let dir_loss = make_chips();
    let dir_reorder = make_chips();
    let dir_corrupt = make_chips();
    let dir_duplicate = make_chips();
    let dir_limit = make_chips();
    let dir_rate = make_chips();

    let delay_label = label("param.delay");
    let jitter_label = label("param.jitter");
    let loss_label = label("param.loss");
    let loss_corr_label = label("param.loss_corr");
    let reorder_label = label("param.reorder");
    let reorder_corr_label = label("param.reorder_corr");
    let corrupt_label = label("param.corrupt");
    let corrupt_corr_label = label("param.corrupt_corr");
    let duplicate_label = label("param.duplicate");
    let duplicate_corr_label = label("param.duplicate_corr");

    // Compact unit suffix next to each numeric entry so the measurement unit
    // is visible at the input itself, not only in the row label. The entry
    // must not expand, otherwise the suffix drifts to the right edge of a
    // wide grid column.
    let with_unit = |e: &Entry, unit: &str| -> gtk::Box {
        let b = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        b.pack_start(e, false, false, 0);
        let u = Label::new(None);
        set_unit_markup(&u, unit);
        b.pack_start(&u, false, false, 0);
        b
    };

    let delay_unit = with_unit(&delay, "ms");
    let jitter_unit = with_unit(&jitter, "ms");
    let loss_unit = with_unit(&loss, "%");
    let loss_corr_unit = with_unit(&loss_corr, "%");
    let reorder_unit = with_unit(&reorder, "%");
    let reorder_corr_unit = with_unit(&reorder_corr, "%");
    let corrupt_unit = with_unit(&corrupt, "%");
    let corrupt_corr_unit = with_unit(&corrupt_corr, "%");
    let duplicate_unit = with_unit(&duplicate, "%");
    let duplicate_corr_unit = with_unit(&duplicate_corr, "%");
    let p13_unit = with_unit(&gemodel_p13, "%");
    let p31_unit = with_unit(&gemodel_p31, "%");
    let p32_unit = with_unit(&gemodel_p32, "%");
    let p23_unit = with_unit(&gemodel_p23, "%");

    // The limit unit is a word, so it follows the interface language.
    let limit_unit_label = Label::new(None);
    set_unit_markup(&limit_unit_label, &tr.t("unit.packets"));
    {
        let lu = limit_unit_label.clone();
        reg_fn(reg, move |tr2| set_unit_markup(&lu, &tr2.t("unit.packets")));
    }
    let limit_unit = gtk::Box::new(gtk::Orientation::Horizontal, 3);
    limit_unit.pack_start(&limit, false, false, 0);
    limit_unit.pack_start(&limit_unit_label, false, false, 0);

    let rows: [(&Label, &gtk::Box, &Label, &gtk::Box); 5] = [
        (&delay_label, &delay_unit, &jitter_label, &jitter_unit),
        (&loss_label, &loss_unit, &loss_corr_label, &loss_corr_unit),
        (
            &reorder_label,
            &reorder_unit,
            &reorder_corr_label,
            &reorder_corr_unit,
        ),
        (
            &corrupt_label,
            &corrupt_unit,
            &corrupt_corr_label,
            &corrupt_corr_unit,
        ),
        (
            &duplicate_label,
            &duplicate_unit,
            &duplicate_corr_label,
            &duplicate_corr_unit,
        ),
    ];

    let row_chips = [
        &dir_delay,
        &dir_loss,
        &dir_reorder,
        &dir_corrupt,
        &dir_duplicate,
    ];
    for (i, (l1, e1, l2, e2)) in rows.iter().enumerate() {
        let i = i as i32;
        basic_grid.attach(*l1, 0, i, 1, 1);
        basic_grid.attach(*e1, 1, i, 1, 1);
        basic_grid.attach(*l2, 2, i, 1, 1);
        basic_grid.attach(*e2, 3, i, 1, 1);
        basic_grid.attach(&row_chips[i as usize].widget, 4, i, 1, 1);
    }
    parent.pack_start(&basic_grid, false, false, 0);

    let sym_label = |text: &str| -> Label {
        let l = Label::new(Some(text));
        l.set_halign(Align::Start);
        l.set_xalign(0.0);
        l
    };
    let p13_label = sym_label("P13");
    let p31_label = sym_label("P31");
    let p32_label = sym_label("P32");
    let p23_label = sym_label("P23");

    // One input per row: the advanced parameters are unrelated, and a single
    // input column makes it easy to hide whole rows (e.g. the gemodel
    // probabilities in random mode) without leaving half-empty ones.
    advanced_grid.attach(&label("param.loss_model"), 0, 0, 1, 1);
    advanced_grid.attach(&loss_model, 1, 0, 1, 1);

    advanced_grid.attach(&p13_label, 0, 1, 1, 1);
    advanced_grid.attach(&p13_unit, 1, 1, 1, 1);

    advanced_grid.attach(&p31_label, 0, 2, 1, 1);
    advanced_grid.attach(&p31_unit, 1, 2, 1, 1);

    advanced_grid.attach(&p32_label, 0, 3, 1, 1);
    advanced_grid.attach(&p32_unit, 1, 3, 1, 1);

    advanced_grid.attach(&p23_label, 0, 4, 1, 1);
    advanced_grid.attach(&p23_unit, 1, 4, 1, 1);

    advanced_grid.attach(&label("param.limit"), 0, 5, 1, 1);
    advanced_grid.attach(&limit_unit, 1, 5, 1, 1);
    advanced_grid.attach(&dir_limit.widget, 2, 5, 1, 1);

    advanced_grid.attach(&label("param.distribution"), 0, 6, 1, 1);
    advanced_grid.attach(&distribution, 1, 6, 1, 1);

    advanced_grid.attach(&label("param.rate"), 0, 7, 1, 1);
    let rate_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    rate_unit.set_hexpand(false);
    rate_box.pack_start(&rate_value, false, false, 0);
    rate_box.pack_start(&rate_unit, false, false, 0);
    advanced_grid.attach(&rate_box, 1, 7, 1, 1);
    advanced_grid.attach(&dir_rate.widget, 2, 7, 1, 1);

    let advanced_container = gtk::Box::new(gtk::Orientation::Vertical, 8);
    advanced_container.pack_start(&advanced_grid, false, false, 0);

    let entries = ParameterEntries {
        delay,
        jitter,
        loss,
        loss_corr,
        loss_label,
        loss_corr_label,
        loss_unit,
        loss_corr_unit,
        loss_model,
        gemodel_p13,
        gemodel_p31,
        gemodel_p32,
        gemodel_p23,
        p13_unit,
        p31_unit,
        p32_unit,
        p23_unit,
        p13_label,
        p31_label,
        p32_label,
        p23_label,
        reorder,
        reorder_corr,
        corrupt,
        corrupt_corr,
        duplicate,
        duplicate_corr,
        limit,
        distribution,
        rate_value,
        rate_unit,
        dir_delay,
        dir_loss,
        dir_reorder,
        dir_corrupt,
        dir_duplicate,
        dir_limit,
        dir_rate,
        basic_grid: basic_grid.clone(),
        advanced_grid: advanced_grid.clone(),
        loss_row_in_basic: Rc::new(Cell::new(true)),
    };

    entries.update_loss_visibility();

    {
        let lm = entries.loss_model.clone();
        let handler_entries = entries.clone();
        lm.connect_changed(move |_| {
            handler_entries.update_loss_visibility();
        });
    }

    (entries, advanced_container)
}
