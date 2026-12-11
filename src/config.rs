use std::path::PathBuf;

const DEFAULT_HELPER: &str = "/usr/lib/badwire/badwire-tc-helper";

pub fn helper_path() -> PathBuf {
    std::env::var("BADWIRE_HELPER")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(DEFAULT_HELPER))
}

pub fn is_valid_iface_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name.len() <= 15
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '@' | '_' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iface_names_valid() {
        assert!(is_valid_iface_name("lo"));
        assert!(is_valid_iface_name("eth0"));
        assert!(is_valid_iface_name("wlan-1"));
        assert!(is_valid_iface_name("br0.9"));
    }

    #[test]
    fn iface_names_invalid() {
        assert!(!is_valid_iface_name(""));
        assert!(!is_valid_iface_name("-h"));
        assert!(!is_valid_iface_name("eth 0"));
        assert!(!is_valid_iface_name("eth;rm"));
        assert!(!is_valid_iface_name("a".repeat(16).as_str()));
    }
}
