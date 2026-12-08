use std::path::PathBuf;

const DEFAULT_HELPER: &str = "/usr/lib/badwire/badwire-tc-helper";

pub fn helper_path() -> PathBuf {
    std::env::var("BADWIRE_HELPER")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_HELPER))
}

pub fn is_valid_iface_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 15
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '@' | '_' | '-'))
}
