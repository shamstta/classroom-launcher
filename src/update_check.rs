//! Looks for a newer portal release on GitHub, at most once a day.

// Portal releases are published as prereleases, which /releases/latest leaves out.
const RELEASES: &str = "https://api.github.com/repos/shamstta/classroom-launcher/releases?per_page=10";
pub const RELEASE_PAGE: &str = "https://github.com/shamstta/classroom-launcher/releases";

/// Numeric version parts, ignoring a leading "v".
fn parts(version: &str) -> Vec<u64> {
    version.trim().trim_start_matches('v').split('.').map(|part| part.parse().unwrap_or(0)).collect()
}

pub fn newer(candidate: &str, current: &str) -> bool { parts(candidate) > parts(current) }

/// The newer version and its page, or None when this one is current or GitHub can't be reached.
pub fn check() -> Option<(String, String)> {
    let stamp = crate::diagnostics::folder().map(|folder| folder.join("update-check-shamstta.txt"));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    if let Some(text) = stamp.as_ref().and_then(|path| std::fs::read_to_string(path).ok()) {
        let mut lines = text.lines();
        let when: u64 = lines.next().and_then(|line| line.parse().ok()).unwrap_or(0);
        if now.saturating_sub(when) < 86_400 {
            let version = lines.next().unwrap_or_default().to_owned();
            let page = lines.next().unwrap_or(RELEASE_PAGE).to_owned();
            return newer(&version, env!("CARGO_PKG_VERSION")).then_some((version, page));
        }
    }
    let agent = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(10)).build();
    let list: serde_json::Value = agent.get(RELEASES)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", "tta-ai-portal")
        .call().ok()?.into_json().ok()?;
    // The highest published version that has a Windows download.
    let value = list.as_array()?.iter()
        .filter(|release| release["draft"] != true && release["assets"].as_array().is_some_and(|assets|
            assets.iter().any(|asset| asset["name"].as_str().is_some_and(|name| name.contains("windows")))))
        .max_by(|a, b| parts(a["tag_name"].as_str().unwrap_or("0")).cmp(&parts(b["tag_name"].as_str().unwrap_or("0"))))?
        .clone();
    let version = value["tag_name"].as_str()?.trim_start_matches('v').to_owned();
    let page = value["html_url"].as_str().filter(|url| url.starts_with("https://github.com/shamstta/classroom-launcher/releases/tag/")).unwrap_or(RELEASE_PAGE).to_owned();
    if let Some(path) = stamp { let _ = std::fs::write(path, format!("{now}\n{version}\n{page}\n")); }
    crate::diagnostics::log(&format!("Update check: latest release {version}"));
    newer(&version, env!("CARGO_PKG_VERSION")).then_some((version, page))
}

#[cfg(test)]
mod tests {
    #[test]
    fn compares_release_tags_with_this_version() {
        assert!(super::newer("v0.1.30", "0.1.24"));
        assert!(super::newer("0.2.0", "0.1.99"));
        assert!(!super::newer("v0.1.24", "0.1.24"));
        assert!(!super::newer("0.1.9", "0.1.24"));
    }
}
