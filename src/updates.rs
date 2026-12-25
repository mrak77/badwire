const RELEASES_LATEST_URL: &str = "https://api.github.com/repos/mrak77/badwire/releases/latest";

pub struct ReleaseInfo {
    pub version: String,
    pub url: String,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn fetch_latest_release() -> Option<ReleaseInfo> {
    let output = std::process::Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            "--location",
            "--fail",
            "--max-time",
            "15",
            "--user-agent",
            "badwire-update-check",
            "--header",
            "Accept: application/vnd.github+json",
            RELEASES_LATEST_URL,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        tracing::debug!(status = %output.status, "update check request failed");
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let tag = json.get("tag_name")?.as_str()?;
    let url = json.get("html_url")?.as_str()?;
    Some(ReleaseInfo {
        version: strip_version_prefix(tag),
        url: url.to_string(),
    })
}

fn strip_version_prefix(tag: &str) -> String {
    tag.trim().trim_start_matches(['v', 'V']).to_string()
}

fn parse_version(s: &str) -> Option<[u64; 3]> {
    let s = strip_version_prefix(s);
    let mut parts = [0u64; 3];
    let mut it = s.split(['.', '-', '+', ' ']);
    for slot in parts.iter_mut() {
        match it.next() {
            Some(part) if !part.is_empty() => *slot = part.parse().ok()?,
            _ => break,
        }
    }
    Some(parts)
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_versions_detected() {
        assert!(is_newer("1.3.2", "1.3.1"));
        assert!(is_newer("v1.4.0", "1.3.99"));
        assert!(is_newer("2.0", "1.9.9"));
        assert!(is_newer("1.4.0-rc1", "1.3.9"));
    }

    #[test]
    fn equal_or_older_not_newer() {
        assert!(!is_newer("1.3.1", "1.3.1"));
        assert!(!is_newer("v1.3.1", "1.3.1"));
        assert!(!is_newer("1.3.1-rc1", "1.3.1"));
        assert!(!is_newer("1.3.0", "1.3.1"));
    }

    #[test]
    fn garbage_input_is_not_newer() {
        assert!(!is_newer("garbage", "1.3.1"));
        assert!(!is_newer("", "1.3.1"));
        assert!(!is_newer("1.3.1", "garbage"));
    }

    #[test]
    fn version_prefix_stripped() {
        assert_eq!(strip_version_prefix("v1.2.3"), "1.2.3");
        assert_eq!(strip_version_prefix("V1.2.3"), "1.2.3");
        assert_eq!(strip_version_prefix("1.2.3"), "1.2.3");
        assert_eq!(parse_version("v1.2"), Some([1, 2, 0]));
    }
}
