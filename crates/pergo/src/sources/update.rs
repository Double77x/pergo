//! Pergo self-update check and changelog from GitHub Releases.

use crate::managers::command;
use crate::tui::app::AppMsg;
use serde_json::Value;
use std::sync::mpsc::Sender;
use std::thread;

/// Installed version of this build.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Public releases page.
pub const RELEASES_URL: &str = "https://github.com/Double77x/pergo/releases";
/// Direct download of the latest portable exe.
pub const DOWNLOAD_URL: &str =
    "https://github.com/Double77x/pergo/releases/latest/download/pergo.exe";
/// Latest stable release from the GitHub API.
const LATEST_URL: &str = "https://api.github.com/repos/Double77x/pergo/releases/latest";
/// Recent releases from the GitHub API.
const RELEASES_API: &str = "https://api.github.com/repos/Double77x/pergo/releases?per_page=10";

/// One GitHub release shown in the update check and the changelog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppRelease {
    /// Version without the leading `v`, for example `0.1.1`.
    pub version: String,
    /// Release tag as published, for example `v0.1.1`.
    pub tag: String,
    /// Release title.
    pub title: String,
    /// Release page URL.
    pub url: String,
    /// Publish date as `YYYY-MM-DD`, or empty when unknown.
    pub date: String,
    /// Release notes in Markdown.
    pub notes: String,
}

/// Parse the numeric part of a version tag such as `v1.2.3` or `1.2`.
fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let trimmed = text.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = match parts.next() {
        Some(part) => part.parse::<u64>().ok()?,
        None => 0,
    };
    let patch = match parts.next() {
        Some(part) => part.parse::<u64>().ok()?,
        None => 0,
    };
    Some((major, minor, patch))
}

/// True when `latest` is a newer version than `current`. Invalid versions
/// never count as newer.
pub fn is_newer(current: &str, latest: &str) -> bool {
    let (Some(current), Some(latest)) = (parse_version(current), parse_version(latest)) else {
        return false;
    };
    latest > current
}

/// Read one release object. Drafts and prereleases are skipped.
fn parse_release(value: &Value) -> Option<AppRelease> {
    if value.get("draft").and_then(Value::as_bool) == Some(true)
        || value.get("prerelease").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let tag = value.get("tag_name")?.as_str()?.trim();
    if tag.is_empty() {
        return None;
    }
    let title = value
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(tag)
        .to_string();
    let url = value
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("{RELEASES_URL}/tag/{tag}"), ToString::to_string);
    let date = value
        .get("published_at")
        .and_then(Value::as_str)
        .map_or_else(String::new, |s| s.chars().take(10).collect::<String>());
    let notes = value
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some(AppRelease {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        tag: tag.to_string(),
        title,
        url,
        date,
        notes,
    })
}

/// Parse the response of the latest-release endpoint.
pub fn parse_latest(text: &str) -> Result<AppRelease, String> {
    let value: Value = serde_json::from_str(text)
        .map_err(|_| "GitHub returned an unreadable response.".to_string())?;
    if let Some(message) = value.get("message").and_then(Value::as_str) {
        return Err(format!("GitHub: {message}"));
    }
    parse_release(&value).ok_or_else(|| "No release was found.".to_string())
}

/// Parse the response of the releases list endpoint.
pub fn parse_releases(text: &str) -> Result<Vec<AppRelease>, String> {
    let value: Value = serde_json::from_str(text)
        .map_err(|_| "GitHub returned an unreadable response.".to_string())?;
    if let Some(message) = value.get("message").and_then(Value::as_str) {
        return Err(format!("GitHub: {message}"));
    }
    let items = value
        .as_array()
        .ok_or_else(|| "GitHub returned an unreadable response.".to_string())?;
    Ok(items.iter().filter_map(parse_release).collect())
}

/// Download JSON text from GitHub with the bundled curl. Child processes run
/// hidden through [`command`].
fn fetch_json(url: &str) -> Result<String, String> {
    let mut cmd = command("curl.exe");
    cmd.args([
        "-s",
        "-L",
        "--max-time",
        "12",
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        "User-Agent: pergo",
        url,
    ]);
    let out = cmd
        .output()
        .map_err(|e| format!("could not run curl: {e}"))?;
    if !out.status.success() {
        return Err("GitHub could not be reached.".to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Ask GitHub Releases for the latest Pergo release.
pub fn check_latest() -> Result<AppRelease, String> {
    fetch_json(LATEST_URL).and_then(|text| parse_latest(&text))
}

/// Load recent stable releases for the changelog.
pub fn fetch_releases() -> Result<Vec<AppRelease>, String> {
    fetch_json(RELEASES_API).and_then(|text| parse_releases(&text))
}

/// Run the update check on a background thread and send the result.
pub fn spawn_check(tx: Sender<AppMsg>) {
    thread::spawn(move || {
        let _ = tx.send(AppMsg::AppUpdate(check_latest()));
    });
}

/// Load the changelog on a background thread and send the result.
pub fn spawn_changelog(tx: Sender<AppMsg>) {
    thread::spawn(move || {
        let _ = tx.send(AppMsg::AppChangelog(fetch_releases()));
    });
}

#[cfg(test)]
mod tests {
    use super::{is_newer, parse_latest, parse_releases, parse_version};

    #[test]
    fn version_compare_handles_tags_and_short_versions() {
        assert!(is_newer("0.1.0", "v0.1.1"));
        assert!(is_newer("0.1.9", "0.1.10"));
        assert!(is_newer("0.1", "0.2.0"));
        assert!(!is_newer("0.1.1", "v0.1.1"));
        assert!(!is_newer("0.2.0", "v0.1.9"));
        assert!(!is_newer("0.1.0", "nightly"));
        assert_eq!(parse_version("v1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_version("2.0"), Some((2, 0, 0)));
    }

    #[test]
    fn latest_release_parses_and_reports_api_errors() {
        let json = r###"{"tag_name":"v0.2.0","name":"Pergo v0.2.0","html_url":"https://github.com/Double77x/pergo/releases/tag/v0.2.0","published_at":"2026-12-28T10:00:00Z","body":"## Changes\n* Added updates","draft":false,"prerelease":false}"###;
        let release = parse_latest(json).unwrap_or_default();
        assert_eq!(release.version, "0.2.0");
        assert_eq!(release.tag, "v0.2.0");
        assert_eq!(release.date, "2026-12-28");
        assert_eq!(release.notes, "## Changes\n* Added updates");
        assert!(parse_latest(r#"{"message":"Not Found"}"#).is_err());
        assert!(parse_latest("<html>").is_err());
    }

    #[test]
    fn release_list_skips_drafts_and_prereleases() {
        let json = r#"[
            {"tag_name":"v0.3.0-rc.1","name":"RC","draft":false,"prerelease":true},
            {"tag_name":"v0.2.0","name":"Pergo v0.2.0","draft":false,"prerelease":false},
            {"tag_name":"v0.1.1","name":"Pergo v0.1.1","draft":true,"prerelease":false},
            {"tag_name":"v0.1.0","name":"Pergo v0.1.0","draft":false,"prerelease":false}
        ]"#;
        let list = parse_releases(json).unwrap_or_default();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].version, "0.2.0");
        assert_eq!(list[1].version, "0.1.0");
    }
}
