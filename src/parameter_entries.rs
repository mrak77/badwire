#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    #[default]
    Both,
    Out,
    In,
    None,
}

impl Dir {
    pub fn allows_out(self) -> bool {
        matches!(self, Dir::Out | Dir::Both)
    }

    pub fn allows_in(self) -> bool {
        matches!(self, Dir::In | Dir::Both)
    }

    pub fn from_flags(in_: bool, out: bool) -> Dir {
        match (in_, out) {
            (true, true) => Dir::Both,
            (true, false) => Dir::In,
            (false, true) => Dir::Out,
            (false, false) => Dir::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Out,
    In,
}

impl Side {
    pub fn allows(self, d: Dir) -> bool {
        matches!(
            (self, d),
            (Side::Out, Dir::Out)
                | (Side::Out, Dir::Both)
                | (Side::In, Dir::In)
                | (Side::In, Dir::Both)
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct ParsedParams {
    pub delay: String,
    pub jitter: Option<String>,
    pub loss: Option<String>,
    pub loss_corr: Option<String>,
    pub loss_model: Option<String>,
    pub gemodel_p13: Option<String>,
    pub gemodel_p31: Option<String>,
    pub gemodel_p32: Option<String>,
    pub gemodel_p23: Option<String>,
    pub reorder: Option<String>,
    pub reorder_corr: Option<String>,
    pub corrupt: Option<String>,
    pub corrupt_corr: Option<String>,
    pub duplicate: Option<String>,
    pub duplicate_corr: Option<String>,
    pub limit: Option<String>,
    pub distribution: Option<String>,
    pub rate_value: Option<String>,
    pub rate_unit: Option<String>,
    pub dir_delay: Dir,
    pub dir_loss: Dir,
    pub dir_reorder: Dir,
    pub dir_corrupt: Dir,
    pub dir_duplicate: Dir,
    pub dir_limit: Dir,
    pub dir_rate: Dir,
}

impl ParsedParams {
    pub fn describe(&self, t: &dyn Fn(&str) -> String) -> String {
        let mut parts = vec![format!("{}: {}ms", t("param.describe.delay"), self.delay)];
        if let Some(j) = &self.jitter {
            parts.push(format!("{}: {}ms", t("param.describe.jitter"), j));
        }
        if let Some(lm) = &self.loss_model {
            if lm == "gemodel" || lm == "state" {
                parts.push(format!("{}: {}", t("param.describe.loss_model"), lm));
                let (k13, k31, k32, k23) = if lm == "gemodel" {
                    ("p", "r", "1-h", "1-k")
                } else {
                    ("P13", "P31", "P32", "P23")
                };
                let mut pv: Vec<String> = Vec::new();
                if let Some(v) = &self.gemodel_p13 {
                    pv.push(format!("{}={}", k13, v));
                }
                if let Some(v) = &self.gemodel_p31 {
                    pv.push(format!("{}={}", k31, v));
                }
                if let Some(v) = &self.gemodel_p32 {
                    pv.push(format!("{}={}", k32, v));
                }
                if let Some(v) = &self.gemodel_p23 {
                    pv.push(format!("{}={}", k23, v));
                }
                if !pv.is_empty() {
                    parts.push(pv.join(" "));
                }
            }
        }
        let loss_applies = self
            .loss_model
            .as_deref()
            .is_none_or(|m| m.is_empty() || m == "random");
        if loss_applies {
            push_pct(
                &mut parts,
                t,
                "param.describe.loss",
                &self.loss,
                &self.loss_corr,
            );
        }
        push_pct(
            &mut parts,
            t,
            "param.describe.reorder",
            &self.reorder,
            &self.reorder_corr,
        );
        push_pct(
            &mut parts,
            t,
            "param.describe.corrupt",
            &self.corrupt,
            &self.corrupt_corr,
        );
        push_pct(
            &mut parts,
            t,
            "param.describe.duplicate",
            &self.duplicate,
            &self.duplicate_corr,
        );
        if let Some(l) = &self.limit {
            parts.push(format!("{}: {}", t("param.describe.limit"), l));
        }
        if let Some(d) = &self.distribution {
            parts.push(format!("{}: {}", t("param.describe.distribution"), d));
        }
        if let (Some(v), Some(u)) = (&self.rate_value, &self.rate_unit) {
            if !v.is_empty() && u != "none" {
                parts.push(format!("{}: {}{}", t("param.describe.rate"), v, u));
            }
        }
        parts.join(", ")
    }

    pub fn from_preset(preset: &crate::presets::Preset) -> Self {
        use crate::helpers::strip_units;
        ParsedParams {
            delay: strip_units(&preset.delay),
            jitter: maybe_empty(strip_units(&preset.jitter)),
            loss: maybe_empty(strip_units(&preset.loss)),
            loss_corr: maybe_empty(strip_units(&preset.loss_corr)),
            loss_model: if preset.loss_model.trim().is_empty() {
                None
            } else {
                Some(preset.loss_model.trim().to_string())
            },
            gemodel_p13: keep_if_nonempty(strip_units(&preset.gemodel_p13)),
            gemodel_p31: keep_if_nonempty(strip_units(&preset.gemodel_p31)),
            gemodel_p32: keep_if_nonempty(strip_units(&preset.gemodel_p32)),
            gemodel_p23: keep_if_nonempty(strip_units(&preset.gemodel_p23)),
            reorder: maybe_empty(strip_units(&preset.reorder)),
            reorder_corr: maybe_empty(strip_units(&preset.reorder_corr)),
            corrupt: maybe_empty(strip_units(&preset.corrupt)),
            corrupt_corr: maybe_empty(strip_units(&preset.corrupt_corr)),
            duplicate: maybe_empty(strip_units(&preset.duplicate)),
            duplicate_corr: maybe_empty(strip_units(&preset.duplicate_corr)),
            limit: maybe_empty(strip_units(&preset.limit)),
            distribution: if preset.distribution.trim().is_empty() {
                None
            } else {
                Some(preset.distribution.trim().to_string())
            },
            rate_value: maybe_empty(strip_units(&preset.rate_value)),
            rate_unit: if preset.rate_unit.trim().is_empty() || preset.rate_unit == "none" {
                None
            } else {
                Some(preset.rate_unit.trim().to_string())
            },
            dir_delay: preset.dir_delay,
            dir_loss: preset.dir_loss,
            dir_reorder: preset.dir_reorder,
            dir_corrupt: preset.dir_corrupt,
            dir_duplicate: preset.dir_duplicate,
            dir_limit: preset.dir_limit,
            dir_rate: preset.dir_rate,
        }
    }
}

fn push_pct(
    parts: &mut Vec<String>,
    t: &dyn Fn(&str) -> String,
    label: &'static str,
    value: &Option<String>,
    corr: &Option<String>,
) {
    if let Some(v) = value {
        let mut s = format!("{}: {}%", t(label), v);
        if let Some(c) = corr {
            s.push_str(&format!(" ({}: {}%)", t("param.describe.correlation"), c));
        }
        parts.push(s);
    }
}

fn maybe_empty(s: String) -> Option<String> {
    if s.is_empty() {
        return None;
    }
    if s.parse::<f64>().is_ok_and(|v| v == 0.0) {
        return None;
    }
    Some(s)
}

fn keep_if_nonempty(s: String) -> Option<String> {
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

pub fn side_params(params: &ParsedParams, side: Side) -> ParsedParams {
    let keep = |d: Dir| side.allows(d);
    let mut p = params.clone();
    if !keep(params.dir_delay) {
        p.delay = "0".into();
        p.jitter = None;
        p.distribution = None;
        p.reorder = None;
        p.reorder_corr = None;
    }
    if !keep(params.dir_loss) {
        p.loss = None;
        p.loss_corr = None;
        p.loss_model = None;
        p.gemodel_p13 = None;
        p.gemodel_p31 = None;
        p.gemodel_p32 = None;
        p.gemodel_p23 = None;
    }
    if !keep(params.dir_reorder) {
        p.reorder = None;
        p.reorder_corr = None;
    }
    if !keep(params.dir_corrupt) {
        p.corrupt = None;
        p.corrupt_corr = None;
    }
    if !keep(params.dir_duplicate) {
        p.duplicate = None;
        p.duplicate_corr = None;
    }
    if !keep(params.dir_limit) {
        p.limit = None;
    }
    if !keep(params.dir_rate) {
        p.rate_value = None;
        p.rate_unit = None;
    }
    p
}

pub fn side_has_groups(params: &ParsedParams, side: Side) -> bool {
    let filtered = side_params(params, side);
    match crate::tc::build_netem_args(&filtered) {
        // An empty direction must not turn into a no-op `netem delay 0ms`.
        // Invalid input is considered present so validation reports it.
        Ok(args) => args.len() > 2 || args.get(1).is_some_and(|v| v != "0ms"),
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::Preset;

    #[test]
    fn from_preset_converts_units() {
        let preset = Preset {
            name: "Test".into(),
            delay: "50ms".into(),
            jitter: "10ms".into(),
            loss: "5%".into(),
            loss_corr: "0%".into(),
            reorder: "0%".into(),
            corrupt: "0".into(),
            corrupt_corr: "0.0%".into(),
            duplicate: "0.0".into(),
            duplicate_corr: "0ms".into(),
            limit: "1000".into(),
            distribution: "normal".into(),
            rate_value: "1".into(),
            rate_unit: "mbit".into(),
            ..Default::default()
        };
        let p = ParsedParams::from_preset(&preset);
        assert_eq!(p.delay, "50");
        assert_eq!(p.jitter, Some("10".into()));
        assert_eq!(p.loss, Some("5".into()));
        assert_eq!(p.limit, Some("1000".into()));
        assert_eq!(p.distribution, Some("normal".into()));
        assert_eq!(p.rate_value, Some("1".into()));
        assert_eq!(p.rate_unit, Some("mbit".into()));
    }

    #[test]
    fn from_preset_empty_limit_distribution() {
        let preset = Preset::default();
        let p = ParsedParams::from_preset(&preset);
        assert!(p.limit.is_none());
        assert!(p.distribution.is_none());
        assert!(p.rate_value.is_none());
        assert!(p.rate_unit.is_none());
    }

    #[test]
    fn describe_params() {
        let p = ParsedParams {
            delay: "50".into(),
            jitter: Some("10".into()),
            loss: Some("5".into()),
            loss_corr: Some("25".into()),
            ..Default::default()
        };
        let tr = |k: &str| k.to_string();
        let s = p.describe(&tr);
        assert!(s.contains("param.describe.delay: 50ms"));
        assert!(s.contains("param.describe.jitter: 10ms"));
        assert!(s.contains("param.describe.loss: 5% (param.describe.correlation: 25%)"));
    }

    #[test]
    fn describe_with_rate_and_distribution() {
        let p = ParsedParams {
            delay: "100".into(),
            jitter: Some("20".into()),
            distribution: Some("pareto".into()),
            rate_value: Some("2".into()),
            rate_unit: Some("mbit".into()),
            ..Default::default()
        };
        let s = p.describe(&|k| k.to_string());
        assert!(s.contains("param.describe.distribution: pareto"));
        assert!(s.contains("param.describe.rate: 2mbit"));
    }

    #[test]
    fn describe_gemodel() {
        let p = ParsedParams {
            delay: "0".into(),
            loss: Some("1".into()),
            loss_model: Some("gemodel".into()),
            gemodel_p13: Some("1".into()),
            gemodel_p31: Some("10".into()),
            gemodel_p32: Some("90".into()),
            gemodel_p23: Some("0.1".into()),
            ..Default::default()
        };
        let s = p.describe(&|k| k.to_string());
        assert!(s.contains("param.describe.loss_model: gemodel"));
    }

    #[test]
    fn describe_gemodel_shows_p_r_h_k() {
        let p = ParsedParams {
            delay: "0".into(),
            loss_model: Some("gemodel".into()),
            gemodel_p13: Some("1".into()),
            gemodel_p31: Some("10".into()),
            gemodel_p32: Some("90".into()),
            gemodel_p23: Some("0.1".into()),
            ..Default::default()
        };
        let s = p.describe(&|k| k.to_string());
        assert!(s.contains("p=1 r=10 1-h=90 1-k=0.1"), "got: {}", s);
    }

    #[test]
    fn describe_state_shows_p_labels() {
        let p = ParsedParams {
            delay: "0".into(),
            loss_model: Some("state".into()),
            gemodel_p13: Some("2".into()),
            ..Default::default()
        };
        let s = p.describe(&|k| k.to_string());
        assert!(s.contains("P13=2"), "got: {}", s);
    }

    #[test]
    fn from_preset_preserves_gemodel_p13_zero() {
        let preset = Preset {
            name: "G".into(),
            delay: "0ms".into(),
            loss_model: "gemodel".into(),
            gemodel_p13: "0%".into(),
            ..Default::default()
        };
        let p = ParsedParams::from_preset(&preset);
        assert_eq!(p.gemodel_p13, Some("0".into()));
    }

    #[test]
    fn from_preset_preserves_gemodel_zero_probs() {
        let preset = Preset {
            name: "G".into(),
            delay: "0ms".into(),
            loss_model: "state".into(),
            gemodel_p13: "10%".into(),
            gemodel_p31: "0%".into(),
            gemodel_p32: "0%".into(),
            gemodel_p23: "0%".into(),
            ..Default::default()
        };
        let p = ParsedParams::from_preset(&preset);
        assert_eq!(p.gemodel_p13, Some("10".into()));
        assert_eq!(p.gemodel_p31, Some("0".into()));
        assert_eq!(p.gemodel_p32, Some("0".into()));
        assert_eq!(p.gemodel_p23, Some("0".into()));
    }

    #[test]
    fn describe_empty_extras() {
        let p = ParsedParams {
            delay: "0".into(),
            ..Default::default()
        };
        let s = p.describe(&|k| k.to_string());
        assert_eq!(s, "param.describe.delay: 0ms");
    }

    #[test]
    fn dir_flags_roundtrip() {
        assert_eq!(Dir::from_flags(true, true), Dir::Both);
        assert_eq!(Dir::from_flags(true, false), Dir::In);
        assert_eq!(Dir::from_flags(false, true), Dir::Out);
        assert_eq!(Dir::from_flags(false, false), Dir::None);
        assert_eq!(Dir::default(), Dir::Both);
    }

    #[test]
    fn side_params_filters_groups() {
        let mut p = ParsedParams {
            delay: "50".into(),
            loss: Some("5".into()),
            ..Default::default()
        };
        p.dir_delay = Dir::In;
        p.dir_loss = Dir::In;
        p.dir_reorder = Dir::In;
        p.dir_corrupt = Dir::In;
        p.dir_duplicate = Dir::In;
        p.dir_limit = Dir::In;
        p.dir_rate = Dir::In;
        assert!(!side_has_groups(&p, Side::Out));
        let out = side_params(&p, Side::Out);
        assert_eq!(out.delay, "0");
        assert!(out.loss.is_none());
        let inf = side_params(&p, Side::In);
        assert_eq!(inf.delay, "50");
        assert_eq!(inf.loss, Some("5".into()));
        assert!(side_has_groups(&p, Side::In));
    }

    #[test]
    fn empty_opposite_direction_does_not_activate_netem() {
        let mut p = ParsedParams {
            delay: "50".into(),
            ..Default::default()
        };
        p.dir_delay = Dir::In;
        // Other direction flags may be Both, but their values are empty.
        assert!(!side_has_groups(&p, Side::Out));
        assert!(side_has_groups(&p, Side::In));

        p.delay = "0".into();
        assert!(!side_has_groups(&p, Side::Out));
        assert!(!side_has_groups(&p, Side::In));
    }

    #[test]
    fn side_params_drops_reorder_when_delay_excluded() {
        let mut p = ParsedParams {
            delay: "50".into(),
            reorder: Some("2".into()),
            ..Default::default()
        };
        p.dir_delay = Dir::In;
        p.dir_reorder = Dir::Both;
        let out = side_params(&p, Side::Out);
        assert_eq!(out.delay, "0");
        assert!(out.reorder.is_none());
        assert!(crate::tc::build_netem_args(&out).is_ok());

        p.dir_delay = Dir::Out;
        let inf = side_params(&p, Side::In);
        assert!(inf.reorder.is_none());
        assert!(crate::tc::build_netem_args(&inf).is_ok());
    }

    #[test]
    fn default_profile_delay_one_side_builds_both_sides() {
        let preset = crate::presets::default_preset();
        let mut p = ParsedParams::from_preset(&preset);
        assert!(p.reorder.is_some());
        p.dir_delay = Dir::Out;
        let out = side_params(&p, Side::Out);
        assert!(crate::tc::build_netem_args(&out).is_ok());
        let inf = side_params(&p, Side::In);
        assert!(crate::tc::build_netem_args(&inf).is_ok());
        p.dir_delay = Dir::In;
        let out = side_params(&p, Side::Out);
        assert!(crate::tc::build_netem_args(&out).is_ok());
        let inf = side_params(&p, Side::In);
        assert!(crate::tc::build_netem_args(&inf).is_ok());
    }

    fn full_valid_params() -> ParsedParams {
        ParsedParams {
            delay: "50".into(),
            jitter: Some("5".into()),
            loss: Some("2".into()),
            loss_corr: Some("25".into()),
            loss_model: Some("random".into()),
            reorder: Some("1".into()),
            reorder_corr: Some("50".into()),
            corrupt: Some("1".into()),
            corrupt_corr: Some("10".into()),
            duplicate: Some("2".into()),
            duplicate_corr: Some("20".into()),
            limit: Some("1000".into()),
            distribution: Some("normal".into()),
            rate_value: Some("1".into()),
            rate_unit: Some("mbit".into()),
            ..Default::default()
        }
    }

    fn full_valid_params_gemodel() -> ParsedParams {
        ParsedParams {
            loss_model: Some("gemodel".into()),
            gemodel_p13: Some("10".into()),
            gemodel_p31: Some("20".into()),
            gemodel_p32: Some("30".into()),
            gemodel_p23: Some("5".into()),
            ..full_valid_params()
        }
    }

    fn dirs_label(p: &ParsedParams) -> String {
        let d = |x: Dir| match x {
            Dir::Both => "both",
            Dir::Out => "out",
            Dir::In => "in",
            Dir::None => "none",
        };
        format!(
            "delay={} loss={} reorder={} corrupt={} duplicate={} limit={} rate={}",
            d(p.dir_delay),
            d(p.dir_loss),
            d(p.dir_reorder),
            d(p.dir_corrupt),
            d(p.dir_duplicate),
            d(p.dir_limit),
            d(p.dir_rate)
        )
    }

    fn assert_all_direction_splits_build(base: &ParsedParams, name: &str) {
        let dir_of = |d: u32| match d {
            0 => Dir::Both,
            1 => Dir::Out,
            2 => Dir::In,
            _ => Dir::None,
        };
        for mask in 0..4u32.pow(7) {
            let mut p = base.clone();
            p.dir_delay = dir_of(mask & 3);
            p.dir_loss = dir_of((mask >> 2) & 3);
            p.dir_reorder = dir_of((mask >> 4) & 3);
            p.dir_corrupt = dir_of((mask >> 6) & 3);
            p.dir_duplicate = dir_of((mask >> 8) & 3);
            p.dir_limit = dir_of((mask >> 10) & 3);
            p.dir_rate = dir_of((mask >> 12) & 3);

            for side in [Side::Out, Side::In] {
                if !side_has_groups(&p, side) {
                    continue;
                }
                let sp = side_params(&p, side);
                let label = format!("[{name}] {} side={:?}", dirs_label(&p), side);
                if sp.reorder.is_some() {
                    assert_ne!(sp.delay, "0", "reorder without delay: {label}");
                }
                if sp.distribution.is_some() {
                    assert_ne!(sp.delay, "0", "distribution without delay: {label}");
                    assert!(sp.jitter.is_some(), "distribution without jitter: {label}");
                }
                let res = crate::tc::build_netem_args(&sp);
                assert!(res.is_ok(), "build failed: {label} -> {res:?}");
            }
        }
    }

    #[test]
    fn exhaustive_direction_split_random_loss() {
        assert_all_direction_splits_build(&full_valid_params(), "random");
    }

    #[test]
    fn exhaustive_direction_split_gemodel_loss() {
        assert_all_direction_splits_build(&full_valid_params_gemodel(), "gemodel");
    }

    #[test]
    fn dir_none_excluded_from_both_sides() {
        let mut p = ParsedParams {
            delay: "50".into(),
            ..Default::default()
        };
        p.dir_delay = Dir::None;
        p.dir_loss = Dir::None;
        p.dir_reorder = Dir::None;
        p.dir_corrupt = Dir::None;
        p.dir_duplicate = Dir::None;
        p.dir_limit = Dir::None;
        p.dir_rate = Dir::None;
        assert!(!side_has_groups(&p, Side::Out));
        assert!(!side_has_groups(&p, Side::In));
        assert_eq!(side_params(&p, Side::Out).delay, "0");
    }
}
