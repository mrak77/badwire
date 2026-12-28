use std::path::PathBuf;

const DEFAULT_HELPER: &str = "/usr/lib/badwire/badwire-tc-helper";

pub fn helper_path() -> PathBuf {
    PathBuf::from(DEFAULT_HELPER)
}

pub fn is_valid_iface_name(name: &str) -> bool {
    // bwifb0 is BadWire's internal IFB, never a user-selected target.
    !name.is_empty()
        && name != "bwifb0"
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
        assert!(!is_valid_iface_name("bwifb0"));
        assert!(!is_valid_iface_name("-h"));
        assert!(!is_valid_iface_name("eth 0"));
        assert!(!is_valid_iface_name("eth;rm"));
        assert!(!is_valid_iface_name("a".repeat(16).as_str()));
    }
}
