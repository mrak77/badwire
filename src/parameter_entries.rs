#[derive(Debug, Clone, Default)]
pub struct ParsedParams {
    pub delay: String,
    pub jitter: Option<String>,
    pub loss: Option<String>,
    pub loss_corr: Option<String>,
    pub reorder: Option<String>,
    pub reorder_corr: Option<String>,
    pub corrupt: Option<String>,
    pub corrupt_corr: Option<String>,
    pub duplicate: Option<String>,
    pub duplicate_corr: Option<String>,
    pub limit: Option<String>,
    pub distribution: Option<String>,
}

impl ParsedParams {
    pub fn describe(&self, t: &dyn Fn(&str) -> String) -> String {
        let mut parts = vec![format!("{}: {}ms", t("param.describe.delay"), self.delay)];
        if let Some(j) = &self.jitter {
            parts.push(format!("{}: {}ms", t("param.describe.jitter"), j));
        }
        if let Some(l) = &self.loss {
            let mut s = format!("{}: {}%", t("param.describe.loss"), l);
            if let Some(c) = &self.loss_corr {
                s.push_str(&format!(" ({}: {}%)", t("param.describe.correlation"), c));
            }
            parts.push(s);
        }
        if let Some(r) = &self.reorder {
            let mut s = format!("{}: {}%", t("param.describe.reorder"), r);
            if let Some(c) = &self.reorder_corr {
                s.push_str(&format!(" ({}: {}%)", t("param.describe.correlation"), c));
            }
            parts.push(s);
        }
        if let Some(c) = &self.corrupt {
            let mut s = format!("{}: {}%", t("param.describe.corrupt"), c);
            if let Some(co) = &self.corrupt_corr {
                s.push_str(&format!(" ({}: {}%)", t("param.describe.correlation"), co));
            }
            parts.push(s);
        }
        if let Some(d) = &self.duplicate {
            let mut s = format!("{}: {}%", t("param.describe.duplicate"), d);
            if let Some(c) = &self.duplicate_corr {
                s.push_str(&format!(" ({}: {}%)", t("param.describe.correlation"), c));
            }
            parts.push(s);
        }
        if let Some(l) = &self.limit {
            parts.push(format!("{}: {}", t("param.describe.limit"), l));
        }
        if let Some(d) = &self.distribution {
            parts.push(format!("{}: {}", t("param.describe.distribution"), d));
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
        }
    }
}

fn maybe_empty(s: String) -> Option<String> {
    if s.is_empty() {
        return None;
    }
    match s.parse::<f64>() {
        Ok(v) if v == 0.0 => None,
        _ => Some(s),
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
            ..Default::default()
        };
        let p = ParsedParams::from_preset(&preset);
        assert_eq!(p.delay, "50");
        assert_eq!(p.jitter, Some("10".into()));
        assert_eq!(p.loss, Some("5".into()));
        assert!(p.loss_corr.is_none());
        assert!(p.reorder.is_none());
        assert!(p.corrupt.is_none());
        assert!(p.duplicate.is_none());
        assert_eq!(p.limit, Some("1000".into()));
        assert_eq!(p.distribution, Some("normal".into()));
    }

    #[test]
    fn from_preset_empty_limit_distribution() {
        let preset = Preset::default();
        let p = ParsedParams::from_preset(&preset);
        assert!(p.limit.is_none());
        assert!(p.distribution.is_none());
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
    fn describe_with_limit_and_distribution() {
        let p = ParsedParams {
            delay: "100".into(),
            jitter: Some("20".into()),
            distribution: Some("pareto".into()),
            limit: Some("500".into()),
            ..Default::default()
        };
        let s = p.describe(&|k| k.to_string());
        assert!(s.contains("param.describe.distribution: pareto"));
        assert!(s.contains("param.describe.limit: 500"));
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
}