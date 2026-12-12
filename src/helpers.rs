use crate::parameter_entries::ParsedParams;
use crate::presets;
use gtk::prelude::*;
use std::collections::HashSet;
use std::fs;

pub fn get_network_interfaces() -> Vec<String> {
    let mut interfaces = HashSet::new();
    if let Ok(entries) = fs::read_dir("/sys/class/net") {
        interfaces.extend(
            entries
                .filter_map(Result::ok)
                .filter_map(|e| e.file_name().to_str().map(String::from))
                .filter(|name| name != "lo"),
        );
    }
    let mut result: Vec<String> = interfaces.into_iter().collect();
    result.sort();
    result.insert(0, "lo".to_string());
    result
}

pub fn strip_units(value: &str) -> String {
    value
        .trim()
        .trim_end_matches("ms")
        .trim_end_matches('s')
        .trim_end_matches('%')
        .trim()
        .to_string()
}

pub fn filter_numeric(text: &str) -> String {
    let mut result = String::new();
    let mut has_digit = false;
    let mut has_dot = false;
    for c in text.chars() {
        if c.is_ascii_digit() {
            result.push(c);
            has_digit = true;
        } else if c == '.' && !has_dot {
            result.push('.');
            has_dot = true;
        }
    }
    if !has_digit {
        return String::new();
    }
    result
}

pub fn check_dependencies() -> Vec<String> {
    let mut missing = Vec::new();

    if first_existing(&crate::tc::TC_PATHS).is_none() {
        missing.push("tc".to_string());
    }

    if nix::unistd::geteuid().is_root() {
        return missing;
    }

    let has_pkexec = which("pkexec").is_some();
    if !has_pkexec {
        missing.push("pkexec".to_string());
    }

    let helper = crate::config::helper_path();
    if !helper.exists() {
        missing.push(helper.display().to_string());
    }

    missing
}

pub fn first_existing(paths: &[&str]) -> Option<std::path::PathBuf> {
    paths
        .iter()
        .map(std::path::PathBuf::from)
        .find(|p| p.exists())
}

fn which(cmd: &str) -> Option<std::path::PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        let full = dir.join(cmd);
        if full.is_file() {
            return Some(full);
        }
    }
    None
}

pub fn fill_fields_from_preset(
    parameters: &crate::ui::parameter_grid::ParameterEntries,
    preset: &presets::Preset,
) {
    let params = ParsedParams::from_preset(preset);
    for (e, v) in [
        (&parameters.delay, Some(params.delay.as_str())),
        (&parameters.jitter, params.jitter.as_deref()),
        (&parameters.loss, params.loss.as_deref()),
        (&parameters.loss_corr, params.loss_corr.as_deref()),
        (&parameters.reorder, params.reorder.as_deref()),
        (&parameters.reorder_corr, params.reorder_corr.as_deref()),
        (&parameters.corrupt, params.corrupt.as_deref()),
        (&parameters.corrupt_corr, params.corrupt_corr.as_deref()),
        (&parameters.duplicate, params.duplicate.as_deref()),
        (&parameters.duplicate_corr, params.duplicate_corr.as_deref()),
        (&parameters.limit, params.limit.as_deref()),
        (&parameters.gemodel_p13, params.gemodel_p13.as_deref()),
        (&parameters.gemodel_p31, params.gemodel_p31.as_deref()),
        (&parameters.gemodel_p32, params.gemodel_p32.as_deref()),
        (&parameters.gemodel_p23, params.gemodel_p23.as_deref()),
        (&parameters.rate_value, params.rate_value.as_deref()),
    ] {
        e.set_text(&v.map(filter_numeric).unwrap_or_default());
    }

    match params.distribution.as_deref() {
        Some(d) if !d.is_empty() => {
            if !parameters.distribution.set_active_id(Some(d)) {
                parameters.distribution.set_active(Some(0));
            }
        }
        _ => {
            parameters.distribution.set_active(Some(0));
        }
    }

    match params.loss_model.as_deref() {
        Some(m) if matches!(m, "gemodel" | "state") => {
            parameters.loss_model.set_active_id(Some(m));
        }
        _ => {
            parameters.loss_model.set_active(Some(0));
        }
    }

    parameters.gemodel_p13.set_text(
        &params
            .gemodel_p13
            .as_deref()
            .map(filter_numeric)
            .unwrap_or_default(),
    );
    parameters.gemodel_p31.set_text(
        &params
            .gemodel_p31
            .as_deref()
            .map(filter_numeric)
            .unwrap_or_default(),
    );
    parameters.gemodel_p32.set_text(
        &params
            .gemodel_p32
            .as_deref()
            .map(filter_numeric)
            .unwrap_or_default(),
    );
    parameters.gemodel_p23.set_text(
        &params
            .gemodel_p23
            .as_deref()
            .map(filter_numeric)
            .unwrap_or_default(),
    );

    parameters.rate_value.set_text(
        &params
            .rate_value
            .as_deref()
            .map(filter_numeric)
            .unwrap_or_default(),
    );

    match params.rate_unit.as_deref() {
        Some(u) if !u.is_empty() && u != "none" => {
            if !parameters.rate_unit.set_active_id(Some(u)) {
                parameters.rate_unit.set_active(Some(0));
            }
        }
        _ => {
            parameters.rate_unit.set_active(Some(0));
        }
    }

    parameters.dir_delay.set(params.dir_delay);
    parameters.dir_loss.set(params.dir_loss);
    parameters.dir_reorder.set(params.dir_reorder);
    parameters.dir_corrupt.set(params.dir_corrupt);
    parameters.dir_duplicate.set(params.dir_duplicate);
    parameters.dir_limit.set(params.dir_limit);
    parameters.dir_rate.set(params.dir_rate);

    parameters.update_loss_visibility();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_units_variants() {
        assert_eq!(strip_units("50ms"), "50");
        assert_eq!(strip_units("0.1%"), "0.1");
        assert_eq!(strip_units("0s"), "0");
        assert_eq!(strip_units("100"), "100");
        assert_eq!(strip_units(""), "");
    }

    #[test]
    fn lo_first_and_nonempty() {
        let v = get_network_interfaces();
        assert!(!v.is_empty());
        assert_eq!(v[0], "lo");
    }

    #[test]
    fn no_duplicates() {
        let v = get_network_interfaces();
        let mut seen = HashSet::new();
        for i in &v {
            assert!(seen.insert(i), "duplicate: {}", i);
        }
    }

    #[test]
    fn lo_exactly_once() {
        let v = get_network_interfaces();
        assert_eq!(v.iter().filter(|&n| n == "lo").count(), 1);
    }

    #[test]
    fn check_dependencies_returns_vec() {
        let _ = check_dependencies();
    }

    #[test]
    fn empty_string() {
        assert_eq!(filter_numeric(""), "");
    }

    #[test]
    fn only_letters() {
        assert_eq!(filter_numeric("abc"), "");
    }

    #[test]
    fn only_digits() {
        assert_eq!(filter_numeric("12345"), "12345");
    }

    #[test]
    fn digits_with_text() {
        assert_eq!(filter_numeric("a1b2c3"), "123");
    }

    #[test]
    fn decimal_with_dot() {
        assert_eq!(filter_numeric("12.34"), "12.34");
    }

    #[test]
    fn multiple_dots() {
        assert_eq!(filter_numeric("1.2.3.4"), "1.234");
    }

    #[test]
    fn minus_ignored() {
        assert_eq!(filter_numeric("-42"), "42");
    }

    #[test]
    fn spaces_and_newlines() {
        assert_eq!(filter_numeric(" 1 2\n3.4 "), "123.4");
    }

    #[test]
    fn typical_netem_delay() {
        assert_eq!(filter_numeric("delay 10ms"), "10");
    }
}
