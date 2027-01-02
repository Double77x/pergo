//! Available versions for the per-package options picker.

use crate::managers::{self, LIST_TIMEOUT, WINGET_LIST_TIMEOUT, command, output_with_timeout};
use serde_json::Value;
use std::cmp::Ordering;

/// Most versions returned by [`list_versions`].
pub const MAX_VERSIONS: usize = 50;

/// True when a version string carries a prerelease suffix (`1.2.0-rc.1`).
pub fn is_prerelease(version: &str) -> bool {
    version.contains('-')
}

/// Available versions for one package, newest first, at most [`MAX_VERSIONS`].
/// Scoop has no version list and returns an empty list.
pub fn list_versions(source: &str, id: &str) -> Result<Vec<String>, String> {
    let id = id.trim();
    if id.is_empty() {
        return Err("Package id is empty.".to_string());
    }
    let raw = match source {
        "winget" => {
            let mut cmd = command("winget");
            cmd.args([
                "show",
                "--id",
                id,
                "--exact",
                "--versions",
                "--disable-interactivity",
                "--accept-source-agreements",
            ]);
            let out = output_with_timeout(&mut cmd, WINGET_LIST_TIMEOUT)?;
            parse_winget_versions(&String::from_utf8_lossy(&out.stdout))
        }
        "choco" => {
            let mut cmd = command("choco");
            cmd.args(["search", id, "--exact", "--all-versions", "--limit-output"]);
            let out = output_with_timeout(&mut cmd, LIST_TIMEOUT)?;
            parse_choco_versions(&String::from_utf8_lossy(&out.stdout))
        }
        "npm" | "pnpm" | "yarn" | "bun" => {
            let url = format!(
                "https://registry.npmjs.org/{}",
                crate::sources::catalog::url_encode(id)
            );
            let value = managers::curl_json(&url)
                .ok_or_else(|| "Could not load versions from the npm registry.".to_string())?;
            object_keys(&value, "versions")
        }
        "pip" | "uv" | "pipx" | "uvtool" => {
            let url = format!(
                "https://pypi.org/pypi/{}/json",
                crate::sources::catalog::url_encode(id)
            );
            let value = managers::curl_json(&url)
                .ok_or_else(|| "Could not load versions from PyPI.".to_string())?;
            object_keys(&value, "releases")
        }
        "dotnet" => {
            let url = format!(
                "https://api.nuget.org/v3-flatcontainer/{}/index.json",
                id.to_lowercase()
            );
            let value = managers::curl_json(&url)
                .ok_or_else(|| "Could not load versions from NuGet.".to_string())?;
            array_strings(&value, "versions")
        }
        "cargo" => {
            let url = format!("https://crates.io/api/v1/crates/{id}/versions");
            let value = managers::curl_json(&url)
                .ok_or_else(|| "Could not load versions from crates.io.".to_string())?;
            crate_versions(&value)
        }
        "vscode" => managers::vscode::marketplace_versions(id)
            .ok_or_else(|| "Could not load versions from the VS Code Marketplace.".to_string())?,
        "scoop" => Vec::new(),
        other => return Err(format!("Version list is not available for {other}.")),
    };
    Ok(finalize(raw))
}

fn parse_winget_versions(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut after_separator = false;
    for line in text.lines() {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.starts_with("---") {
            after_separator = true;
            continue;
        }
        if !after_separator || trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
            continue;
        }
        out.push(trimmed.to_string());
    }
    out
}

fn parse_choco_versions(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("version") {
            continue;
        }
        if let Some((_, version)) = trimmed.rsplit_once('|') {
            let version = version.trim();
            if !version.is_empty() {
                out.push(version.to_string());
            }
        } else if !trimmed.contains(char::is_whitespace) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn object_keys(value: &Value, key: &str) -> Vec<String> {
    let Some(map) = value.get(key).and_then(Value::as_object) else {
        return Vec::new();
    };
    map.keys().cloned().collect()
}

fn array_strings(value: &Value, key: &str) -> Vec<String> {
    let Some(items) = value.get(key).and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn crate_versions(value: &Value) -> Vec<String> {
    let Some(items) = value.get("versions").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| item.get("num").and_then(Value::as_str))
        .map(str::to_string)
        .collect()
}

/// Core version and optional prerelease text, without a leading `v` or build
/// metadata (`+...`).
fn version_parts(version: &str) -> (&str, Option<&str>) {
    let version = version.trim().trim_start_matches(['v', 'V']);
    let version = version.split('+').next().unwrap_or(version);
    match version.split_once('-') {
        Some((core, pre)) if !core.is_empty() && !pre.is_empty() => (core, Some(pre)),
        _ => (version, None),
    }
}

/// Compare one dot-separated core segment (for example `01`, `3`, `3a`).
fn compare_segment(left: &str, right: &str) -> Ordering {
    if let (Ok(left), Ok(right)) = (left.parse::<u64>(), right.parse::<u64>()) {
        return left.cmp(&right);
    }
    compare_tokens(left, right)
}

/// Compare digit and text runs, so `1a` is ordered as `1` then `a`.
fn compare_tokens(left: &str, right: &str) -> Ordering {
    let left = left.to_ascii_lowercase();
    let right = right.to_ascii_lowercase();
    let mut l = left.chars().peekable();
    let mut r = right.chars().peekable();
    loop {
        match (l.peek().copied(), r.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(a), Some(b)) => {
                if a.is_ascii_digit() && b.is_ascii_digit() {
                    let mut an = String::new();
                    while l.peek().is_some_and(char::is_ascii_digit) {
                        if let Some(c) = l.next() {
                            an.push(c);
                        }
                    }
                    let mut bn = String::new();
                    while r.peek().is_some_and(char::is_ascii_digit) {
                        if let Some(c) = r.next() {
                            bn.push(c);
                        }
                    }
                    let order = match (an.parse::<u64>(), bn.parse::<u64>()) {
                        (Ok(a), Ok(b)) => a.cmp(&b),
                        _ => an
                            .trim_start_matches('0')
                            .len()
                            .cmp(&bn.trim_start_matches('0').len()),
                    };
                    if order != Ordering::Equal {
                        return order;
                    }
                } else {
                    let order = a.cmp(&b);
                    l.next();
                    r.next();
                    if order != Ordering::Equal {
                        return order;
                    }
                }
            }
        }
    }
}

/// Rank common prerelease labels so `alpha < beta < rc < release`.
fn prerelease_rank(label: &str) -> u8 {
    match label {
        "dev" | "nightly" | "snapshot" | "a" | "alpha" => 0,
        "b" | "beta" => 1,
        "c" | "pre" | "preview" => 2,
        "rc" => 3,
        _ => 4,
    }
}

fn compare_prerelease(left: &str, right: &str) -> Ordering {
    let left: Vec<&str> = left.split(['.', '-']).filter(|s| !s.is_empty()).collect();
    let right: Vec<&str> = right.split(['.', '-']).filter(|s| !s.is_empty()).collect();
    for index in 0..left.len().max(right.len()) {
        let (Some(a), Some(b)) = (left.get(index), right.get(index)) else {
            return left.len().cmp(&right.len());
        };
        let order = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => prerelease_rank(&a.to_ascii_lowercase())
                .cmp(&prerelease_rank(&b.to_ascii_lowercase()))
                .then_with(|| compare_tokens(a, b)),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    Ordering::Equal
}

/// Compare two version strings as package managers order them.
///
/// Trailing zero components are equal (`1.0` == `1.0.0`). A prerelease sorts
/// before its release (`1.0.0-rc.1 < 1.0.0`). Build metadata is ignored.
pub(crate) fn compare_versions(a: &str, b: &str) -> Ordering {
    let (core_a, pre_a) = version_parts(a);
    let (core_b, pre_b) = version_parts(b);
    let parts_a: Vec<&str> = core_a.split('.').collect();
    let parts_b: Vec<&str> = core_b.split('.').collect();
    for index in 0..parts_a.len().max(parts_b.len()) {
        let left = parts_a.get(index).copied().unwrap_or("0");
        let right = parts_b.get(index).copied().unwrap_or("0");
        let order = compare_segment(left, right);
        if order != Ordering::Equal {
            return order;
        }
    }
    match (pre_a, pre_b) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(left), Some(right)) => compare_prerelease(left, right),
    }
}

/// True only when `available` is strictly newer than `current`.
pub fn is_newer_version(current: &str, available: &str) -> bool {
    let current = current.trim();
    let available = available.trim();
    if current.is_empty() || available.is_empty() {
        return false;
    }
    compare_versions(current, available) == Ordering::Less
}

fn finalize(versions: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for version in versions {
        let trimmed = version.trim();
        if trimmed.is_empty() || out.iter().any(|existing| existing == trimmed) {
            continue;
        }
        out.push(trimmed.to_string());
    }
    out.sort_by(|a, b| compare_versions(b, a));
    out.truncate(MAX_VERSIONS);
    out
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_VERSIONS, array_strings, crate_versions, finalize, is_prerelease, object_keys,
        parse_choco_versions, parse_winget_versions,
    };

    #[test]
    fn parses_winget_and_choco_version_output() {
        let winget = "Found Tool [Vendor.Tool]\nVersion\n-------\n2.0.0\n1.5.0\n";
        assert_eq!(
            parse_winget_versions(winget),
            vec!["2.0.0".to_string(), "1.5.0".to_string()]
        );
        let choco = "tool|2.0.0\ntool|1.5.0\nChocolatey v2.3.0\n";
        assert_eq!(
            parse_choco_versions(choco),
            vec!["2.0.0".to_string(), "1.5.0".to_string()]
        );
    }

    #[test]
    fn reads_json_version_shapes() {
        let npm: serde_json::Value = serde_json::from_str(
            r#"{"versions":{"2.0.0":{},"1.0.0":{}},"dist-tags":{"latest":"2.0.0"}}"#,
        )
        .unwrap_or(serde_json::Value::Null);
        let mut keys = object_keys(&npm, "versions");
        keys.sort();
        assert_eq!(keys, vec!["1.0.0".to_string(), "2.0.0".to_string()]);
        let nuget: serde_json::Value =
            serde_json::from_str(r#"{"versions":["1.0.0","2.0.0-beta"]}"#)
                .unwrap_or(serde_json::Value::Null);
        assert_eq!(array_strings(&nuget, "versions").len(), 2);
        let crates: serde_json::Value =
            serde_json::from_str(r#"{"versions":[{"num":"1.2.0"},{"num":"1.3.0"}]}"#)
                .unwrap_or(serde_json::Value::Null);
        assert_eq!(
            crate_versions(&crates),
            vec!["1.2.0".to_string(), "1.3.0".to_string()]
        );
    }

    #[test]
    fn orders_prereleases_and_normalizes_zero_components() {
        use super::{compare_versions, is_newer_version};
        use std::cmp::Ordering;
        assert_eq!(compare_versions("1.0", "1.0.0"), Ordering::Equal);
        assert_eq!(
            compare_versions("1.0.0-alpha", "1.0.0-beta"),
            Ordering::Less
        );
        assert_eq!(compare_versions("1.0.0-beta", "1.0.0-rc.1"), Ordering::Less);
        assert_eq!(compare_versions("1.0.0-rc.1", "1.0.0"), Ordering::Less);
        assert_eq!(compare_versions("1.0.0+build.5", "1.0.0"), Ordering::Equal);
        assert!(is_newer_version("1.0.0", "1.0.1"));
        assert!(!is_newer_version("2.0.0-rc.1", "1.9.0"));
        assert!(!is_newer_version("1.0", "1.0.0"));
        assert!(!is_newer_version("", "2.0.0"));
    }

    #[test]
    fn sorts_newest_first_keeps_prereleases_and_caps() {
        let sorted = finalize(vec![
            "1.0.0".to_string(),
            "2.0.0".to_string(),
            "1.10.0".to_string(),
            "1.2.0".to_string(),
            "3.0.0-rc.1".to_string(),
            "1.0.0".to_string(),
        ]);
        assert_eq!(
            sorted,
            vec!["3.0.0-rc.1", "2.0.0", "1.10.0", "1.2.0", "1.0.0"]
        );
        assert!(is_prerelease("3.0.0-rc.1"));
        assert!(!is_prerelease("3.0.0"));
        let many: Vec<String> = (0..80).map(|index| format!("1.0.{index}")).collect();
        let capped = finalize(many);
        assert_eq!(capped.len(), MAX_VERSIONS);
        assert_eq!(capped[0], "1.0.79");
    }
}
