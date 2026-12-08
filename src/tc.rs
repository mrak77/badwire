use crate::config;
use crate::i18n::Translator;
use crate::parameter_entries::ParsedParams;
use std::path::PathBuf;
use std::process::Command;
use thiserror::Error;

pub const BADWIRE_HANDLE: &str = "bad0";

#[derive(Error, Debug)]
pub enum TcError {
    #[error("Failed to execute tc: {0}")]
    Io(#[from] std::io::Error),
    #[error("tc command failed with exit code {0}: {1}")]
    Command(i32, String),
    #[error("Root privileges required. Please authenticate.")]
    AuthRequired,
}

impl TcError {
    pub fn message(&self, tr: &Translator) -> String {
        match self {
            TcError::Io(e) => tr.t_with("tc.error.io", &[("error", &e.to_string())]),
            TcError::Command(code, stderr) => tr.t_with(
                "tc.error.command",
                &[("code", &code.to_string()), ("stderr", stderr)],
            ),
            TcError::AuthRequired => tr.t("tc.error.auth"),
        }
    }
}

fn tc_binary() -> PathBuf {
    for p in ["/usr/sbin/tc", "/sbin/tc", "/usr/bin/tc", "/bin/tc"] {
        if std::path::Path::new(p).exists() {
            return PathBuf::from(p);
        }
    }
    PathBuf::from("tc")
}

pub fn run_tc(args: &[&str]) -> Result<String, TcError> {
    if nix::unistd::geteuid().is_root() {
        run_tc_direct(args)
    } else {
        run_tc_via_pkexec(args)
    }
}

fn run_tc_readonly(args: &[&str]) -> Result<String, TcError> {
    run_tc_direct(args)
}

fn run_tc_direct(args: &[&str]) -> Result<String, TcError> {
    tracing::debug!(binary = %tc_binary().display(), args = ?args, "invoking tc directly");
    let output = Command::new(tc_binary())
        .args(args)
        .output()
        .map_err(TcError::Io)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let code = output.status.code().unwrap_or(-1);
        tracing::warn!(code, stderr = %stderr, "tc direct failed");
        Err(TcError::Command(code, stderr))
    }
}

fn run_tc_via_pkexec(args: &[&str]) -> Result<String, TcError> {
    let helper = config::helper_path();
    tracing::debug!(helper = %helper.display(), args = ?args, "invoking pkexec tc helper");
    let mut cmd = Command::new("pkexec");
    cmd.arg(&helper);
    for arg in args {
        cmd.arg(arg);
    }
    let output = cmd.output().map_err(TcError::Io)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let code = output.status.code().unwrap_or(-1);
        tracing::warn!(code, stderr = %stderr, "pkexec tc failed");
        // 126 — отклонено polkit/аутентификация. 127 (helper не найден) НЕ
        // маппим в AuthRequired: это отсутствующий/сломанный helper, а не auth.
        if code == 126 {
            Err(TcError::AuthRequired)
        } else {
            Err(TcError::Command(code, stderr))
        }
    }
}

pub fn is_our_qdisc(iface: &str) -> Result<bool, TcError> {
    let out = run_tc_readonly(&["qdisc", "show", "dev", iface])?;
    let marker = format!("{}:", BADWIRE_HANDLE);
    for line in out.lines() {
        if line.contains("netem") && line.split_whitespace().any(|w| w == marker) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn normalize_number(s: &str) -> Result<String, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("Empty number".into());
    }
    let v: f64 = s.parse().map_err(|_| format!("Invalid number: {}", s))?;
    if !v.is_finite() || v < 0.0 {
        return Err(format!("Invalid number: {}", s));
    }
    Ok(format!("{}", v))
}

fn validate_pct(name: &str, value: &str) -> Result<String, String> {
    let v = normalize_number(value).map_err(|_| format!("Invalid {}: {}", name, value))?;
    let vf: f64 = v.parse().map_err(|_| format!("Invalid {}", name))?;
    if !(0.0..=100.0).contains(&vf) {
        return Err(format!("Invalid {}: {} (must be 0-100)", name, value));
    }
    Ok(v)
}

pub fn build_netem_args(params: &ParsedParams) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = Vec::new();

    let delay_norm = normalize_number(&params.delay)
        .map_err(|_| "Delay must be a valid non-negative number".to_string())?;
    args.push("delay".into());
    args.push(format!("{}ms", delay_norm));

    if let Some(j) = &params.jitter {
        let v = normalize_number(j).map_err(|_| format!("Invalid jitter: {}", j))?;
        args.push(format!("{}ms", v));
    }

    if let Some(dist) = &params.distribution {
        let d = dist.trim();
        if !d.is_empty() {
            if !matches!(d, "normal" | "pareto" | "paretonormal") {
                return Err(format!(
                    "Invalid distribution: {} (allowed: normal, pareto, paretonormal)",
                    d
                ));
            }
            let has_jitter = params
                .jitter
                .as_deref()
                .map(|j| !j.trim().is_empty())
                .unwrap_or(false);
            if !has_jitter {
                return Err("Distribution requires jitter to be set (add Jitter (ms))".into());
            }
            args.push("distribution".into());
            args.push(d.to_string());
        }
    }

    let loss_model = params.loss_model.as_deref().unwrap_or("random");
    match loss_model {
        "random" => {
            if let Some(l) = &params.loss {
                add_random_loss(&mut args, l, params.loss_corr.as_deref())?;
            }
        }
        "gemodel" | "state" => {
            let p13 = params
                .gemodel_p13
                .as_deref()
                .ok_or_else(|| format!("{} requires P13", loss_model))?;
            let p13n = validate_pct("P13", p13)?;
            let mut vals = vec![p13n];
            for (name, opt) in [
                ("P31", &params.gemodel_p31),
                ("P32", &params.gemodel_p32),
                ("P23", &params.gemodel_p23),
            ] {
                if let Some(v) = opt {
                    if !v.trim().is_empty() {
                        vals.push(validate_pct(name, v)?);
                    }
                }
            }
            args.push("loss".into());
            args.push(loss_model.to_string());
            args.extend(vals);
        }
        other => {
            return Err(format!(
                "Invalid loss model: {} (allowed: random, gemodel, state)",
                other
            ));
        }
    }

    if let Some(r) = &params.reorder {
        add_pct_pair(&mut args, "reorder", r, params.reorder_corr.as_deref())?;
    }
    if let Some(c) = &params.corrupt {
        add_pct_pair(&mut args, "corrupt", c, params.corrupt_corr.as_deref())?;
    }
    if let Some(d) = &params.duplicate {
        add_pct_pair(&mut args, "duplicate", d, params.duplicate_corr.as_deref())?;
    }

    if let Some(l) = &params.limit {
        let s = l.trim();
        if !s.is_empty() && s != "0" && s != "0.0" {
            let v: u64 = s
                .parse()
                .map_err(|_| format!("Invalid limit: {} (must be positive integer)", s))?;
            if v == 0 {
                return Err(format!("Invalid limit: {} (must be > 0)", s));
            }
            args.push("limit".into());
            args.push(v.to_string());
        }
    }

    if let Some(u) = &params.rate_unit {
        let unit = u.trim();
        if !unit.is_empty() && unit != "none" {
            if !matches!(unit, "bit" | "kbit" | "mbit" | "gbit") {
                return Err(format!("Invalid rate unit: {}", unit));
            }
            let vv = params
                .rate_value
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .to_string();
            if vv.is_empty() {
                return Err("Rate unit requires a numeric value".into());
            }
            let n = normalize_number(&vv).map_err(|_| format!("Invalid rate value: {}", vv))?;
            let nf: f64 = n.parse().map_err(|_| "Invalid rate".to_string())?;
            if nf <= 0.0 {
                return Err("Rate value must be > 0".into());
            }
            args.push("rate".into());
            args.push(format!("{}{}", n, unit));
        }
    }

    Ok(args)
}

fn add_random_loss(
    args: &mut Vec<String>,
    value: &str,
    correlation: Option<&str>,
) -> Result<(), String> {
    let v = validate_pct("loss", value)?;
    args.push("loss".into());
    args.push("random".into());
    args.push(v);
    if let Some(c) = correlation {
        if !c.trim().is_empty() {
            args.push(validate_pct("loss correlation", c)?);
        }
    }
    Ok(())
}

fn add_pct_pair(
    args: &mut Vec<String>,
    name: &str,
    value: &str,
    correlation: Option<&str>,
) -> Result<(), String> {
    let v = validate_pct(name, value)?;
    args.push(name.to_string());
    args.push(v);

    if let Some(corr) = correlation {
        if !corr.trim().is_empty() {
            args.push(validate_pct(&format!("{} correlation", name), corr)?);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> ParsedParams {
        ParsedParams {
            delay: "100".into(),
            ..Default::default()
        }
    }

    #[test]
    fn delay_only() {
        let a = build_netem_args(&base()).unwrap();
        assert_eq!(a, vec!["delay", "100ms"]);
    }

    #[test]
    fn delay_with_jitter() {
        let mut p = base();
        p.jitter = Some("50".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms", "50ms"]);
    }

    #[test]
    fn random_loss_with_corr() {
        let mut p = base();
        p.loss = Some("10".into());
        p.loss_corr = Some("20".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms", "loss", "random", "10", "20"]);
    }

    #[test]
    fn gemodel_loss() {
        let mut p = base();
        p.loss_model = Some("gemodel".into());
        p.gemodel_p13 = Some("1".into());
        p.gemodel_p31 = Some("10".into());
        p.gemodel_p32 = Some("90".into());
        p.gemodel_p23 = Some("0.1".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(
            a,
            vec!["delay", "100ms", "loss", "gemodel", "1", "10", "90", "0.1"]
        );
    }

    #[test]
    fn state_loss() {
        let mut p = base();
        p.loss_model = Some("state".into());
        p.gemodel_p13 = Some("1".into());
        p.gemodel_p31 = Some("10".into());
        p.gemodel_p32 = Some("90".into());
        p.gemodel_p23 = Some("0.1".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(
            a,
            vec!["delay", "100ms", "loss", "state", "1", "10", "90", "0.1"]
        );
    }

    #[test]
    fn gemodel_requires_p13() {
        let mut p = base();
        p.loss_model = Some("gemodel".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn full_args() {
        let mut p = base();
        p.delay = "150".into();
        p.jitter = Some("30".into());
        p.loss = Some("5".into());
        p.loss_corr = Some("25".into());
        p.reorder = Some("2".into());
        p.reorder_corr = Some("50".into());
        p.corrupt = Some("1".into());
        p.corrupt_corr = Some("75".into());
        p.duplicate = Some("3".into());
        p.duplicate_corr = Some("80".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(
            a,
            vec![
                "delay",
                "150ms",
                "30ms",
                "loss",
                "random",
                "5",
                "25",
                "reorder",
                "2",
                "50",
                "corrupt",
                "1",
                "75",
                "duplicate",
                "3",
                "80",
            ]
        );
    }

    #[test]
    fn rejects_empty_delay() {
        let mut p = base();
        p.delay = "".into();
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn rejects_bad_jitter() {
        let mut p = base();
        p.jitter = Some("abc".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn rejects_out_of_range_loss() {
        let mut p = base();
        p.loss = Some("150".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn normalizes_numbers() {
        let mut p = base();
        p.delay = " 5. ".into();
        p.jitter = Some(".5".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "5ms", "0.5ms"]);
    }

    #[test]
    fn rejects_negative() {
        let mut p = base();
        p.delay = "-5".into();
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn rejects_nan_infinity() {
        let mut p = base();
        p.delay = "inf".into();
        assert!(build_netem_args(&p).is_err());
        p.delay = "NaN".into();
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn with_limit() {
        let mut p = base();
        p.limit = Some("500".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms", "limit", "500"]);
    }

    #[test]
    fn limit_zero_ignored() {
        let mut p = base();
        p.limit = Some("0".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms"]);
    }

    #[test]
    fn limit_invalid() {
        let mut p = base();
        p.limit = Some("10.5".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn with_distribution() {
        let mut p = base();
        p.jitter = Some("20".into());
        p.distribution = Some("normal".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms", "20ms", "distribution", "normal"]);
    }

    #[test]
    fn distribution_without_jitter_fails() {
        let mut p = base();
        p.distribution = Some("pareto".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn invalid_distribution() {
        let mut p = base();
        p.jitter = Some("20".into());
        p.distribution = Some("xyz".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn with_rate() {
        let mut p = base();
        p.rate_value = Some("1".into());
        p.rate_unit = Some("mbit".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms", "rate", "1mbit"]);
    }

    #[test]
    fn rate_without_unit_ignored() {
        let mut p = base();
        p.rate_value = Some("1".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(a, vec!["delay", "100ms"]);
    }

    #[test]
    fn rate_without_value_fails() {
        let mut p = base();
        p.rate_unit = Some("mbit".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn rate_empty_value_with_unit_fails() {
        let mut p = base();
        p.rate_value = Some("".into());
        p.rate_unit = Some("mbit".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn invalid_rate_unit() {
        let mut p = base();
        p.rate_value = Some("1".into());
        p.rate_unit = Some("xyz".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn invalid_rate_value() {
        let mut p = base();
        p.rate_value = Some("abc".into());
        p.rate_unit = Some("mbit".into());
        assert!(build_netem_args(&p).is_err());
    }

    #[test]
    fn distribution_and_limit_and_rate_combined() {
        let mut p = base();
        p.delay = "150".into();
        p.jitter = Some("30".into());
        p.distribution = Some("paretonormal".into());
        p.limit = Some("1000".into());
        p.rate_value = Some("2".into());
        p.rate_unit = Some("mbit".into());
        let a = build_netem_args(&p).unwrap();
        assert_eq!(
            a,
            vec![
                "delay",
                "150ms",
                "30ms",
                "distribution",
                "paretonormal",
                "limit",
                "1000",
                "rate",
                "2mbit",
            ]
        );
    }
}
