use crate::config;
use crate::helpers;
use crate::i18n::Translator;
use crate::parameter_entries::ParsedParams;
use serde::Deserialize;
use std::path::PathBuf;
use std::process::Command;
use thiserror::Error;

pub const BADWIRE_HANDLE: &str = "bad0";
pub const IFB_DEV: &str = "bwifb0";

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

fn stderr_indicates_absent(stderr: &str) -> bool {
    stderr.contains("No such file or directory")
        || stderr.contains("Нет такого файла или каталога")
        || stderr.contains("Cannot find device")
        || stderr.contains("Cannot find specified qdisc on specified device")
        || stderr.contains("Invalid handle")
}

pub fn is_not_found(err: &TcError) -> bool {
    match err {
        TcError::Command(_, stderr) => stderr_indicates_absent(stderr),
        _ => false,
    }
}

pub const TC_PATHS: [&str; 4] = ["/usr/sbin/tc", "/sbin/tc", "/usr/bin/tc", "/bin/tc"];
pub const IP_PATHS: [&str; 4] = ["/usr/sbin/ip", "/sbin/ip", "/usr/bin/ip", "/bin/ip"];
pub const MODPROBE_PATHS: [&str; 4] = [
    "/sbin/modprobe",
    "/usr/sbin/modprobe",
    "/usr/bin/modprobe",
    "/bin/modprobe",
];

fn binary_for(args: &[&str]) -> PathBuf {
    let (paths, fallback) = match args.first().copied() {
        Some("ip") => (&IP_PATHS[..], "ip"),
        Some("modprobe") => (&MODPROBE_PATHS[..], "modprobe"),
        _ => (&TC_PATHS[..], "tc"),
    };
    helpers::first_existing(paths).unwrap_or_else(|| PathBuf::from(fallback))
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
    let binary = binary_for(args);
    tracing::debug!(binary = %binary.display(), args = ?args, "invoking command directly");
    let output = Command::new(binary)
        .args(args)
        .output()
        .map_err(TcError::Io)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let code = output.status.code().unwrap_or(-1);
        if stderr_indicates_absent(&stderr) {
            tracing::debug!(code, stderr = %stderr, "tc target already absent");
        } else {
            tracing::warn!(code, stderr = %stderr, "tc direct failed");
        }
        Err(TcError::Command(code, stderr))
    }
}

fn run_tc_via_pkexec(args: &[&str]) -> Result<String, TcError> {
    let helper = config::helper_path();
    tracing::debug!(helper = %helper.display(), args = ?args, "invoking pkexec helper");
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
        if code != 126 && stderr_indicates_absent(&stderr) {
            tracing::debug!(code, stderr = %stderr, "tc target already absent");
        } else {
            tracing::warn!(code, stderr = %stderr, "pkexec helper failed");
        }
        if code == 126 {
            Err(TcError::AuthRequired)
        } else {
            Err(TcError::Command(code, stderr))
        }
    }
}

#[derive(Deserialize)]
struct QdiscInfo {
    kind: String,
    #[serde(default)]
    handle: Option<String>,
    #[serde(default)]
    root: Option<bool>,
}

fn parse_qdiscs(json: &str) -> Result<Vec<QdiscInfo>, TcError> {
    serde_json::from_str(json)
        .map_err(|e| TcError::Command(-1, format!("cannot parse tc JSON output: {e}")))
}

fn trimmed_nonempty(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|t| !t.is_empty())
}

fn is_our_qdisc_in_json(json: &str) -> Result<bool, TcError> {
    let qdiscs = parse_qdiscs(json)?;
    let marker = format!("{BADWIRE_HANDLE}:");
    Ok(qdiscs
        .iter()
        .any(|q| q.kind == "netem" && q.handle.as_deref() == Some(marker.as_str())))
}

pub fn is_our_qdisc(iface: &str) -> Result<bool, TcError> {
    let out = run_tc_readonly(&["-j", "qdisc", "show", "dev", iface])?;
    is_our_qdisc_in_json(&out)
}

const DEFAULT_ROOT_KINDS: [&str; 7] = [
    "fq",
    "fq_codel",
    "pfifo_fast",
    "sfq",
    "mq",
    "prio",
    "noqueue",
];

fn foreign_from_qdisc_json(out: &str) -> Option<String> {
    let qdiscs = match parse_qdiscs(out) {
        Ok(q) => q,
        Err(e) => {
            tracing::warn!(error = %e, "cannot parse tc JSON output; assuming no foreign root qdisc");
            return None;
        }
    };
    let ours = format!("{BADWIRE_HANDLE}:");
    qdiscs.iter().find_map(|q| {
        if q.root != Some(true) || q.kind == "ingress" {
            return None;
        }
        let handle = q.handle.as_deref().unwrap_or("");
        if handle == ours || DEFAULT_ROOT_KINDS.contains(&q.kind.as_str()) {
            return None;
        }
        Some(format!("{} {}", q.kind, handle))
    })
}

pub fn foreign_root_qdisc(iface: &str) -> Result<Option<String>, TcError> {
    let out = run_tc_readonly(&["-j", "qdisc", "show", "dev", iface])?;
    Ok(foreign_from_qdisc_json(&out))
}

fn normalize_number(s: &str) -> Result<String, ()> {
    let s = s.trim();
    if s.is_empty() {
        return Err(());
    }
    let v: f64 = s.parse().map_err(|_| ())?;
    if !v.is_finite() || v < 0.0 {
        return Err(());
    }
    Ok(format!("{}", v))
}

#[derive(Debug, Clone)]
pub enum NetemError {
    DelayInvalid,
    JitterInvalid(String),
    PctInvalid(&'static str, String),
    PctOutOfRange(&'static str, String),
    DistInvalid(String),
    DistNeedsJitter,
    DistNeedsDelay,
    DistNeedsNonZeroJitter,
    LossModelInvalid(String),
    RequiresParam(String, &'static str),
    RequiresOrder(String, &'static str, &'static str),
    ReorderNeedsDelay,
    LimitInvalid(String),
    RateUnitInvalid(String),
    RateNeedsValue,
    RateInvalid(String),
    RateNonPositive,
}

impl NetemError {
    pub fn message(&self, tr: &Translator) -> String {
        match self {
            NetemError::DelayInvalid => tr.t("error.delay_invalid"),
            NetemError::JitterInvalid(v) => tr.t_with("error.jitter_invalid", &[("value", v)]),
            NetemError::PctInvalid(n, v) => {
                tr.t_with("error.pct_invalid", &[("name", &tr.t(n)), ("value", v)])
            }
            NetemError::PctOutOfRange(n, v) => tr.t_with(
                "error.pct_out_of_range",
                &[("name", &tr.t(n)), ("value", v)],
            ),
            NetemError::DistInvalid(v) => tr.t_with("error.dist_invalid", &[("value", v)]),
            NetemError::DistNeedsJitter => tr.t("error.distribution_needs_jitter"),
            NetemError::DistNeedsDelay => tr.t("error.dist_needs_delay"),
            NetemError::DistNeedsNonZeroJitter => tr.t("error.dist_needs_nonzero_jitter"),
            NetemError::LossModelInvalid(v) => {
                tr.t_with("error.loss_model_invalid", &[("value", v)])
            }
            NetemError::RequiresParam(m, p) => {
                tr.t_with("error.requires_param", &[("model", m), ("param", p)])
            }
            NetemError::RequiresOrder(m, a, b) => tr.t_with(
                "error.requires_order",
                &[("model", m), ("first", a), ("second", b)],
            ),
            NetemError::ReorderNeedsDelay => tr.t("error.reorder_needs_delay"),
            NetemError::LimitInvalid(v) => tr.t_with("error.limit_invalid", &[("value", v)]),
            NetemError::RateUnitInvalid(v) => tr.t_with("error.rate_unit_invalid", &[("value", v)]),
            NetemError::RateNeedsValue => tr.t("error.rate_needs_value"),
            NetemError::RateInvalid(v) => tr.t_with("error.rate_invalid", &[("value", v)]),
            NetemError::RateNonPositive => tr.t("error.rate_nonpositive"),
        }
    }
}

fn validate_pct(name: &'static str, value: &str) -> Result<String, NetemError> {
    let v = normalize_number(value).map_err(|_| NetemError::PctInvalid(name, value.to_string()))?;
    let vf: f64 = v
        .parse()
        .map_err(|_| NetemError::PctInvalid(name, value.to_string()))?;
    if !(0.0..=100.0).contains(&vf) {
        return Err(NetemError::PctOutOfRange(name, value.to_string()));
    }
    Ok(v)
}

pub fn build_netem_args(params: &ParsedParams) -> Result<Vec<String>, NetemError> {
    let mut args: Vec<String> = Vec::new();

    let delay_norm = normalize_number(&params.delay).map_err(|_| NetemError::DelayInvalid)?;
    let delay_zero = delay_norm == "0";
    args.push("delay".into());
    args.push(format!("{}ms", delay_norm));

    let mut jitter_zero = true;
    if let Some(j) = &params.jitter {
        let v = normalize_number(j).map_err(|_| NetemError::JitterInvalid(j.clone()))?;
        jitter_zero = v == "0";
        args.push(format!("{}ms", v));
    }

    if let Some(dist) = &params.distribution {
        let d = dist.trim();
        if !d.is_empty() {
            if !matches!(d, "normal" | "pareto" | "paretonormal") {
                return Err(NetemError::DistInvalid(d.to_string()));
            }
            let has_jitter = params
                .jitter
                .as_deref()
                .map(|j| !j.trim().is_empty())
                .unwrap_or(false);
            if !has_jitter {
                return Err(NetemError::DistNeedsJitter);
            }
            if delay_zero {
                return Err(NetemError::DistNeedsDelay);
            }
            if jitter_zero {
                return Err(NetemError::DistNeedsNonZeroJitter);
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
                .ok_or_else(|| NetemError::RequiresParam(loss_model.to_string(), "P13"))?;
            let p13n = validate_pct("P13", p13)?;
            let p31 = trimmed_nonempty(params.gemodel_p31.as_deref());
            let p32 = trimmed_nonempty(params.gemodel_p32.as_deref());
            let p23 = trimmed_nonempty(params.gemodel_p23.as_deref());
            if p32.is_some() && p31.is_none() {
                return Err(NetemError::RequiresOrder(
                    loss_model.to_string(),
                    "P31",
                    "P32",
                ));
            }
            if p23.is_some() && p32.is_none() {
                return Err(NetemError::RequiresOrder(
                    loss_model.to_string(),
                    "P32",
                    "P23",
                ));
            }
            let mut vals = vec![p13n];
            if let Some(v) = p31 {
                vals.push(validate_pct("P31", v)?);
            }
            if let Some(v) = p32 {
                vals.push(validate_pct("P32", v)?);
            }
            if let Some(v) = p23 {
                vals.push(validate_pct("P23", v)?);
            }
            args.push("loss".into());
            args.push(loss_model.to_string());
            args.extend(vals);
        }
        other => {
            return Err(NetemError::LossModelInvalid(other.to_string()));
        }
    }

    if let Some(r) = &params.reorder {
        if delay_zero {
            return Err(NetemError::ReorderNeedsDelay);
        }
        add_pct_pair(
            &mut args,
            "reorder",
            "param.reorder",
            "param.reorder_corr",
            r,
            params.reorder_corr.as_deref(),
        )?;
    }
    if let Some(c) = &params.corrupt {
        add_pct_pair(
            &mut args,
            "corrupt",
            "param.corrupt",
            "param.corrupt_corr",
            c,
            params.corrupt_corr.as_deref(),
        )?;
    }
    if let Some(d) = &params.duplicate {
        add_pct_pair(
            &mut args,
            "duplicate",
            "param.duplicate",
            "param.duplicate_corr",
            d,
            params.duplicate_corr.as_deref(),
        )?;
    }

    if let Some(l) = &params.limit {
        let s = l.trim();
        if !s.is_empty() && s != "0" && s != "0.0" {
            let v: u64 = s
                .parse()
                .map_err(|_| NetemError::LimitInvalid(s.to_string()))?;
            if v == 0 {
                return Err(NetemError::LimitInvalid(s.to_string()));
            }
            args.push("limit".into());
            args.push(v.to_string());
        }
    }

    if let Some(u) = &params.rate_unit {
        let unit = u.trim();
        if !unit.is_empty() && unit != "none" {
            if !matches!(unit, "bit" | "kbit" | "mbit" | "gbit") {
                return Err(NetemError::RateUnitInvalid(unit.to_string()));
            }
            let vv = params
                .rate_value
                .as_deref()
                .map(str::trim)
                .unwrap_or_default()
                .to_string();
            if vv.is_empty() {
                return Err(NetemError::RateNeedsValue);
            }
            let n = normalize_number(&vv).map_err(|_| NetemError::RateInvalid(vv.clone()))?;
            let nf: f64 = n.parse().map_err(|_| NetemError::RateInvalid(vv.clone()))?;
            if nf <= 0.0 {
                return Err(NetemError::RateNonPositive);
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
) -> Result<(), NetemError> {
    let v = validate_pct("param.loss", value)?;
    args.push("loss".into());
    args.push("random".into());
    args.push(v);
    if let Some(c) = correlation {
        if !c.trim().is_empty() {
            args.push(validate_pct("param.loss_corr", c)?);
        }
    }
    Ok(())
}

fn add_pct_pair(
    args: &mut Vec<String>,
    tc_name: &'static str,
    name_key: &'static str,
    corr_key: &'static str,
    value: &str,
    correlation: Option<&str>,
) -> Result<(), NetemError> {
    let v = validate_pct(name_key, value)?;
    args.push(tc_name.to_string());
    args.push(v);

    if let Some(corr) = correlation {
        if !corr.trim().is_empty() {
            args.push(validate_pct(corr_key, corr)?);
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
    fn reorder_requires_nonzero_delay() {
        let mut p = base();
        p.delay = "0".into();
        p.reorder = Some("2".into());
        assert!(build_netem_args(&p).is_err());
        p.delay = "10".into();
        assert!(build_netem_args(&p).is_ok());
    }

    #[test]
    fn distribution_requires_nonzero_delay_and_jitter() {
        let mut p = base();
        p.jitter = Some("20".into());
        p.distribution = Some("normal".into());
        assert!(build_netem_args(&p).is_ok());

        let mut p = p.clone();
        p.delay = "0".into();
        assert!(build_netem_args(&p).is_err());

        let mut q = base();
        q.jitter = Some("0".into());
        q.distribution = Some("normal".into());
        assert!(build_netem_args(&q).is_err());
    }

    #[test]
    fn foreign_from_json_defaults_and_ours() {
        let none = |s: &str| {
            assert!(
                foreign_from_qdisc_json(s).is_none(),
                "expected None for: {s}"
            )
        };
        none(r#"[{"kind":"fq_codel","handle":"0:","root":true}]"#);
        none(r#"[{"kind":"pfifo_fast","handle":"0:","root":true}]"#);
        none(r#"[{"kind":"netem","handle":"bad0:","root":true}]"#);
        none("[]");
        none("");
    }

    #[test]
    fn foreign_from_json_detects_user_qdisc() {
        let out = r#"[{"kind":"htb","handle":"1:","root":true},{"kind":"sfq","handle":"10:","parent":"1:10"}]"#;
        assert_eq!(foreign_from_qdisc_json(out).as_deref(), Some("htb 1:"));
    }

    #[test]
    fn foreign_from_json_ignores_children() {
        let out = r#"[{"kind":"fq_codel","handle":"0:","root":true},{"kind":"fq_codel","handle":"8001:","parent":"8001:"}]"#;
        assert!(foreign_from_qdisc_json(out).is_none());
    }

    #[test]
    fn foreign_from_json_ignores_ingress_qdisc() {
        let out = r#"[{"kind":"ingress","handle":"ffff:","parent":"ffff:"},{"kind":"fq_codel","handle":"0:","root":true}]"#;
        assert!(foreign_from_qdisc_json(out).is_none());
        let out = r#"[{"kind":"ingress","handle":"ffff:","parent":"ffff:"},{"kind":"htb","handle":"1:","root":true}]"#;
        assert_eq!(foreign_from_qdisc_json(out).as_deref(), Some("htb 1:"));
    }

    #[test]
    fn our_qdisc_json_detection() {
        let yes = |s: &str| assert!(is_our_qdisc_in_json(s).unwrap(), "expected Some for: {s}");
        let no = |s: &str| assert!(!is_our_qdisc_in_json(s).unwrap(), "expected None for: {s}");
        yes(r#"[{"kind":"netem","handle":"bad0:","root":true}]"#);
        no(r#"[{"kind":"netem","handle":"1:","root":true}]"#);
        no(r#"[{"kind":"fq_codel","handle":"0:","root":true}]"#);
        no("[]");
    }

    #[test]
    fn is_not_found_matches_only_missing_object() {
        let enoent = TcError::Command(
            2,
            "RTNETLINK answers: No such file or directory".to_string(),
        );
        assert!(is_not_found(&enoent));
        let ru = TcError::Command(
            2,
            "RTNETLINK answers: Нет такого файла или каталога".to_string(),
        );
        assert!(is_not_found(&ru));
        let no_dev = TcError::Command(1, "Cannot find device \"bwifb0\"".into());
        assert!(is_not_found(&no_dev));
        let no_qdisc = TcError::Command(
            2,
            "Error: Cannot find specified qdisc on specified device.".into(),
        );
        assert!(is_not_found(&no_qdisc));
        let noop = TcError::Command(2, "Error: Invalid handle.".into());
        assert!(is_not_found(&noop));
        let denied = TcError::Command(2, "RTNETLINK answers: Operation not permitted".into());
        assert!(!is_not_found(&denied));
        assert!(!is_not_found(&TcError::AuthRequired));
        assert!(!is_not_found(&TcError::Io(std::io::Error::other("x"))));
    }

    #[test]
    fn gemodel_requires_contiguous_params() {
        let mut p = base();
        p.loss_model = Some("gemodel".into());
        p.gemodel_p13 = Some("1".into());
        p.gemodel_p32 = Some("50".into());
        assert!(build_netem_args(&p).is_err(), "P32 without P31 must fail");

        let mut p = base();
        p.loss_model = Some("state".into());
        p.gemodel_p13 = Some("1".into());
        p.gemodel_p31 = Some("10".into());
        p.gemodel_p23 = Some("0.1".into());
        assert!(build_netem_args(&p).is_err(), "P23 without P32 must fail");

        let mut p = base();
        p.loss_model = Some("gemodel".into());
        p.gemodel_p13 = Some("1".into());
        assert!(build_netem_args(&p).is_ok(), "P13-only must be allowed");

        let mut p = base();
        p.loss_model = Some("gemodel".into());
        p.gemodel_p13 = Some("1".into());
        p.gemodel_p31 = Some("10".into());
        p.gemodel_p32 = Some("90".into());
        p.gemodel_p23 = Some("0.1".into());
        assert!(build_netem_args(&p).is_ok(), "contiguous params must pass");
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
