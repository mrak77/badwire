use crate::i18n::Translator;
use std::path::PathBuf;
use std::process::Command;
use thiserror::Error;

const HELPER_PATH: &str = "/usr/lib/badwire/badwire-tc-helper";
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

fn run_tc_direct(args: &[&str]) -> Result<String, TcError> {
    let output = Command::new(tc_binary())
        .args(args)
        .output()
        .map_err(TcError::Io)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(TcError::Command(output.status.code().unwrap_or(-1), stderr))
    }
}

fn run_tc_via_pkexec(args: &[&str]) -> Result<String, TcError> {
    let mut cmd = Command::new("pkexec");
    cmd.arg(HELPER_PATH);
    for arg in args {
        cmd.arg(arg);
    }
    let output = cmd.output().map_err(TcError::Io)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let code = output.status.code().unwrap_or(-1);
        if code == 126 || code == 127 {
            Err(TcError::AuthRequired)
        } else {
            Err(TcError::Command(code, stderr))
        }
    }
}

pub fn is_our_qdisc(iface: &str) -> Result<bool, TcError> {
    let out = run_tc(&["qdisc", "show", "dev", iface])?;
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

pub fn build_netem_args(
    delay: &str,
    jitter: Option<&str>,
    loss: Option<&str>,
    loss_corr: Option<&str>,
    reorder: Option<&str>,
    reorder_corr: Option<&str>,
    corrupt: Option<&str>,
    corrupt_corr: Option<&str>,
    duplicate: Option<&str>,
    duplicate_corr: Option<&str>,
    limit: Option<&str>,
    distribution: Option<&str>,
) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = Vec::new();

    let delay_norm = normalize_number(delay)
        .map_err(|_| "Delay must be a valid non-negative number".to_string())?;
    args.push("delay".into());
    args.push(format!("{}ms", delay_norm));

    if let Some(j) = jitter {
        let v = normalize_number(j).map_err(|_| format!("Invalid jitter: {}", j))?;
        args.push(format!("{}ms", v));
    }

    if let Some(dist) = distribution {
        let d = dist.trim();
        if !d.is_empty() {
            if !matches!(d, "normal" | "pareto" | "paretonormal") {
                return Err(format!(
                    "Invalid distribution: {} (allowed: normal, pareto, paretonormal)",
                    d
                ));
            }
            let has_jitter = jitter.map(|j| !j.trim().is_empty()).unwrap_or(false);
            if !has_jitter {
                return Err("Distribution requires jitter to be set (add Jitter (ms))".into());
            }
            args.push("distribution".into());
            args.push(d.to_string());
        }
    }

    if let Some(l) = loss {
        add_percent_param(&mut args, "loss", l, loss_corr, true)?;
    }
    if let Some(r) = reorder {
        add_percent_param(&mut args, "reorder", r, reorder_corr, false)?;
    }
    if let Some(c) = corrupt {
        add_percent_param(&mut args, "corrupt", c, corrupt_corr, false)?;
    }
    if let Some(d) = duplicate {
        add_percent_param(&mut args, "duplicate", d, duplicate_corr, false)?;
    }

    if let Some(l) = limit {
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

    Ok(args)
}

fn add_percent_param(
    args: &mut Vec<String>,
    name: &str,
    value: &str,
    correlation: Option<&str>,
    insert_random: bool,
) -> Result<(), String> {
    let v = normalize_number(value)
        .map_err(|_| format!("Invalid {}: {} (must be 0-100)", name, value))?;
    let vf: f64 = v.parse().map_err(|_| format!("Invalid {}", name))?;
    if !(0.0..=100.0).contains(&vf) {
        return Err(format!("Invalid {}: {} (must be 0-100)", name, value));
    }
    args.push(name.to_string());
    if insert_random {
        args.push("random".to_string());
    }
    args.push(v);

    if let Some(corr) = correlation {
        let cv =
            normalize_number(corr).map_err(|_| format!("Invalid {} correlation: {}", name, corr))?;
        let cf: f64 = cv
            .parse()
            .map_err(|_| format!("Invalid {} correlation", name))?;
        if !(0.0..=100.0).contains(&cf) {
            return Err(format!(
                "Invalid {} correlation: {} (must be 0-100)",
                name, corr
            ));
        }
        args.push(cv);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_full(
        delay: &str,
        jitter: Option<&str>,
        loss: Option<&str>,
        loss_corr: Option<&str>,
        reorder: Option<&str>,
        reorder_corr: Option<&str>,
        corrupt: Option<&str>,
        corrupt_corr: Option<&str>,
        duplicate: Option<&str>,
        duplicate_corr: Option<&str>,
    ) -> Result<Vec<String>, String> {
        build_netem_args(
            delay, jitter, loss, loss_corr, reorder, reorder_corr, corrupt, corrupt_corr,
            duplicate, duplicate_corr, None, None,
        )
    }

    #[test]
    fn delay_only() {
        let a = build_full("100", None, None, None, None, None, None, None, None, None).unwrap();
        assert_eq!(a, vec!["delay", "100ms"]);
    }

    #[test]
    fn delay_with_jitter() {
        let a = build_full("200", Some("50"), None, None, None, None, None, None, None, None)
            .unwrap();
        assert_eq!(a, vec!["delay", "200ms", "50ms"]);
    }

    #[test]
    fn loss_only() {
        let a = build_full(
            "0",
            None,
            Some("10"),
            Some("20"),
            None,
            None,
            None,
            None,
            None,
            None,
        )
            .unwrap();
        assert_eq!(a, vec!["delay", "0ms", "loss", "random", "10", "20"]);
    }

    #[test]
    fn full_args() {
        let a = build_full(
            "150",
            Some("30"),
            Some("5"),
            Some("25"),
            Some("2"),
            Some("50"),
            Some("1"),
            Some("75"),
            Some("3"),
            Some("80"),
        )
            .unwrap();
        assert_eq!(
            a,
            vec![
                "delay", "150ms", "30ms", "loss", "random", "5", "25", "reorder", "2", "50",
                "corrupt", "1", "75", "duplicate", "3", "80",
            ]
        );
    }

    #[test]
    fn rejects_empty_delay() {
        assert!(
            build_full("", None, None, None, None, None, None, None, None, None).is_err()
        );
    }

    #[test]
    fn rejects_bad_jitter() {
        assert!(build_full(
            "10",
            Some("abc"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None
        )
            .is_err());
    }

    #[test]
    fn rejects_bad_loss() {
        assert!(build_full(
            "10",
            None,
            Some("nope"),
            None,
            None,
            None,
            None,
            None,
            None,
            None
        )
            .is_err());
    }

    #[test]
    fn rejects_out_of_range() {
        assert!(build_full(
            "10",
            None,
            Some("150"),
            None,
            None,
            None,
            None,
            None,
            None,
            None
        )
            .is_err());
    }

    #[test]
    fn normalizes_trailing_dot() {
        let a = build_full("5.", None, None, None, None, None, None, None, None, None).unwrap();
        assert_eq!(a, vec!["delay", "5ms"]);
    }

    #[test]
    fn normalizes_spaces() {
        let a = build_full(" 5 ", None, None, None, None, None, None, None, None, None).unwrap();
        assert_eq!(a, vec!["delay", "5ms"]);
    }

    #[test]
    fn normalizes_leading_dot() {
        let a = build_full(".5", None, None, None, None, None, None, None, None, None).unwrap();
        assert_eq!(a, vec!["delay", "0.5ms"]);
    }

    #[test]
    fn rejects_negative() {
        assert!(
            build_full("-5", None, None, None, None, None, None, None, None, None).is_err()
        );
    }

    #[test]
    fn percent_trims_and_bounds() {
        let a = build_full(
            "0",
            None,
            Some(" 10.0 "),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
        )
            .unwrap();
        assert_eq!(a, vec!["delay", "0ms", "loss", "random", "10"]);
        assert!(build_full(
            "0",
            None,
            Some("100.1"),
            None,
            None,
            None,
            None,
            None,
            None,
            None
        )
            .is_err());
    }

    #[test]
    fn with_limit() {
        let a = build_netem_args(
            "10", None, None, None, None, None, None, None, None, None, Some("500"), None,
        )
            .unwrap();
        assert_eq!(a, vec!["delay", "10ms", "limit", "500"]);
    }

    #[test]
    fn limit_zero_is_ignored() {
        let a = build_netem_args(
            "10", None, None, None, None, None, None, None, None, None, Some("0"), None,
        )
            .unwrap();
        assert_eq!(a, vec!["delay", "10ms"]);
    }

    #[test]
    fn limit_empty_is_ignored() {
        let a = build_netem_args(
            "10", None, None, None, None, None, None, None, None, None, Some(""), None,
        )
            .unwrap();
        assert_eq!(a, vec!["delay", "10ms"]);
    }

    #[test]
    fn limit_invalid_non_integer() {
        assert!(build_netem_args(
            "10", None, None, None, None, None, None, None, None, None, Some("10.5"), None,
        )
            .is_err());
    }

    #[test]
    fn limit_invalid_text() {
        assert!(build_netem_args(
            "10", None, None, None, None, None, None, None, None, None, Some("abc"), None,
        )
            .is_err());
    }

    #[test]
    fn with_distribution() {
        let a = build_netem_args(
            "100",
            Some("20"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some("normal"),
        )
            .unwrap();
        assert_eq!(a, vec!["delay", "100ms", "20ms", "distribution", "normal"]);
    }

    #[test]
    fn distribution_without_jitter_fails() {
        assert!(build_netem_args(
            "100",
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some("pareto"),
        )
            .is_err());
    }

    #[test]
    fn invalid_distribution() {
        assert!(build_netem_args(
            "100",
            Some("20"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some("xyz"),
        )
            .is_err());
    }

    #[test]
    fn empty_distribution_ignored() {
        let a = build_netem_args(
            "100",
            Some("20"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(""),
        )
            .unwrap();
        assert_eq!(a, vec!["delay", "100ms", "20ms"]);
    }

    #[test]
    fn distribution_and_limit_combined() {
        let a = build_netem_args(
            "150",
            Some("30"),
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            Some("1000"),
            Some("paretonormal"),
        )
            .unwrap();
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
            ]
        );
    }
}