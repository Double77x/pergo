//! Package catalog search for the Install tab.
//!
//! npm, `PyPI`, `crates.io` and `NuGet` use their public HTTP APIs through
//! `curl.exe`. winget, scoop and choco use their installed command line.

use crate::base::model::Package;
use crate::managers::{self, command, strip_ansi};
use crate::messages::AppMsg;
use crate::sources::release::{self, ReleaseInfo};
use serde_json::Value;
use std::fmt::Write as _;
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

/// One package found by the Install tab search.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct InstallCandidate {
    /// Display name.
    pub name: String,
    /// Package id used by the install command.
    pub id: String,
    /// Latest version reported by the source.
    pub version: String,
    /// Package manager name: winget, scoop, choco, npm, pnpm, pip or uv.
    pub source: String,
    /// Short description, empty until details are loaded.
    pub description: String,
    /// Publisher or author, empty until details are loaded.
    pub publisher: String,
    /// Homepage URL, empty until details are loaded.
    pub homepage: String,
    /// Release date as `YYYY-MM-DD`, empty when unknown.
    pub release_date: String,
    /// First release or creation date as `YYYY-MM-DD`, empty when unknown.
    pub created: String,
    /// Download count text, for example `1.2B/mo`, empty when unknown.
    pub downloads: String,
    /// Registry deprecation message for this version, empty when the
    /// version is not deprecated or details are not loaded yet.
    pub deprecated: String,
    /// True when the registry yanked or unlisted this version.
    pub yanked: bool,
    /// True when this package is already installed (matched from the
    /// installed/update lists at search time, or installed during this
    /// session). The GUI greys its Install button out.
    pub installed: bool,
}

impl InstallCandidate {
    /// Convert the candidate to the package shape used by install jobs.
    pub fn to_package(&self) -> Package {
        Package {
            name: self.name.clone(),
            id: self.id.clone(),
            current: String::new(),
            available: self.version.clone(),
            source: self.source.clone(),
            selected: false,
        }
    }

    /// True when any detail field is still empty, so a release lookup
    /// could add information (the npm search API, for example, reports no
    /// creation date, and the CLI managers report no details at all).
    pub fn needs_details(&self) -> bool {
        self.description.trim().is_empty()
            || self.publisher.trim().is_empty()
            || self.homepage.trim().is_empty()
            || self.release_date.trim().is_empty()
            || self.created.trim().is_empty()
            || self.downloads.trim().is_empty()
    }

    /// Short badge label when this version is deprecated or yanked,
    /// mirroring `ReleaseInfo::flag_label`.
    pub fn flag_label(&self) -> Option<&'static str> {
        if !self.deprecated.trim().is_empty() {
            Some("Deprecated")
        } else if self.yanked {
            Some("Yanked")
        } else {
            None
        }
    }

    /// Fill detail fields that were empty after the search.
    pub fn merge_details(&mut self, info: &ReleaseInfo) {
        merge_field(&mut self.description, info.description.as_deref());
        merge_field(&mut self.publisher, info.publisher.as_deref());
        merge_field(&mut self.homepage, info.homepage.as_deref());
        merge_field(&mut self.release_date, info.release_date.as_deref());
        merge_field(&mut self.created, info.created.as_deref());
        merge_field(&mut self.downloads, info.downloads.as_deref());
        merge_field(&mut self.deprecated, info.deprecated.as_deref());
        if info.yanked {
            self.yanked = true;
        }
    }
}

fn merge_field(slot: &mut String, value: Option<&str>) {
    if slot.trim().is_empty()
        && let Some(value) = value
        && !value.trim().is_empty()
    {
        *slot = value.trim().to_string();
    }
}

/// Sources the Install tab searches, in display order.
const SEARCH_SOURCES: [&str; 14] = [
    "winget", "scoop", "choco", "npm", "pnpm", "yarn", "bun", "pip", "uv", "pipx", "uvtool",
    "dotnet", "cargo", "vscode",
];

/// How long a search waits for slow sources before it shows what it has.
const SEARCH_TIMEOUT: Duration = Duration::from_secs(30);

/// Enabled search sources, in display order.
pub fn search_sources(enabled: &[String]) -> Vec<String> {
    SEARCH_SOURCES
        .iter()
        .filter(|s| enabled.iter().any(|e| e == *s))
        .map(|s| (*s).to_string())
        .collect()
}

/// Search the enabled managers on one thread per manager. Each manager sends
/// its rows as soon as it finishes, so slow sources do not hold up the rest.
pub fn spawn_search(tx: Sender<AppMsg>, search_id: u64, query: String, enabled: Vec<String>) {
    std::thread::spawn(move || {
        let sources = search_sources(&enabled);
        let (done_tx, done_rx) = mpsc::channel::<String>();
        for source in &sources {
            let tx = tx.clone();
            let done_tx = done_tx.clone();
            let query = query.clone();
            let source = source.clone();
            std::thread::spawn(move || {
                let available = managers::all_managers()
                    .iter()
                    .any(|m| m.name() == source && managers::manager_available(m.as_ref()));
                let (results, errors) = if available {
                    match search_source(&source, &query) {
                        Ok(results) => (results, Vec::new()),
                        Err(e) => (Vec::new(), vec![format!("{source}: {e}")]),
                    }
                } else {
                    (Vec::new(), Vec::new())
                };
                let _ = tx.send(AppMsg::InstallSearchChunk {
                    search_id,
                    source: source.clone(),
                    results,
                    errors,
                });
                let _ = done_tx.send(source);
            });
        }
        drop(done_tx);
        let deadline = Instant::now() + SEARCH_TIMEOUT;
        let mut finished = Vec::new();
        for _ in &sources {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(source) = done_rx.recv_timeout(remaining) else {
                break;
            };
            finished.push(source);
        }
        let timed_out: Vec<String> = sources
            .into_iter()
            .filter(|s| !finished.iter().any(|f| f == s))
            .collect();
        let _ = tx.send(AppMsg::InstallSearchDone {
            search_id,
            timed_out,
        });
    });
}

/// Detail lookups running right now. Clicking through search results spawns
/// one thread (plus subprocesses) per row, so at most four run at once.
static DETAILS_IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
const MAX_DETAILS_IN_FLIGHT: usize = 4;

/// Look up full details for one search result on a worker thread. Returns
/// false when the in-flight cap is reached, so the caller can clear its
/// loading state instead of waiting on a lookup that will never arrive.
pub fn spawn_details(tx: Sender<AppMsg>, source: String, id: String, version: String) -> bool {
    use std::sync::atomic::Ordering;
    if DETAILS_IN_FLIGHT.fetch_add(1, Ordering::SeqCst) >= MAX_DETAILS_IN_FLIGHT {
        DETAILS_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
        return false;
    }
    std::thread::spawn(move || {
        let info = release::lookup(&source, &id, &version);
        DETAILS_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
        let _ = tx.send(AppMsg::InstallDetails { source, id, info });
    });
    true
}

fn search_source(source: &str, query: &str) -> Result<Vec<InstallCandidate>, String> {
    match source {
        "winget" => winget_search(query),
        "scoop" => scoop_search(query),
        "choco" => choco_search(query),
        "npm" | "pnpm" | "yarn" | "bun" => npm_search(query, source),
        "pip" | "uv" | "pipx" | "uvtool" => pypi_search(query, source),
        "dotnet" => nuget_search(query),
        "cargo" => cargo_search(query),
        "vscode" => vscode_search(query),
        _ => Ok(Vec::new()),
    }
}

fn find_substr(hay: &[char], needle: &str) -> Option<usize> {
    let n: Vec<char> = needle.chars().collect();
    if n.is_empty() {
        return Some(0);
    }
    (0..hay.len()).find(|&i| hay[i..].starts_with(&n))
}

fn column_get(lc: &[char], a: usize, b: usize) -> String {
    let end = b.min(lc.len());
    let start = a.min(end);
    lc[start..end].iter().collect::<String>().trim().to_string()
}

fn winget_search(query: &str) -> Result<Vec<InstallCandidate>, String> {
    let out = command("winget")
        .args([
            "search",
            "--query",
            query,
            "--source",
            "winget",
            "--count",
            "30",
            "--accept-source-agreements",
            "--disable-interactivity",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let rows = parse_winget_search(&strip_ansi(&stdout));
    if rows.is_empty() && !out.status.success() {
        let raw = String::from_utf8_lossy(&out.stderr);
        let stderr = strip_ansi(&raw);
        let msg = stderr.trim();
        if !msg.is_empty() {
            let first = msg.lines().next().unwrap_or(msg);
            return Err(first.to_string());
        }
    }
    Ok(rows)
}

/// Parse `winget search` output: Name, Id, Version and an optional Match column.
fn parse_winget_search(text: &str) -> Vec<InstallCandidate> {
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    let Some(hi) = lines
        .iter()
        .position(|l| l.contains("Name") && l.contains("Id") && l.contains("Version"))
    else {
        return Vec::new();
    };
    let header: Vec<char> = lines[hi].chars().collect();
    let Some(i_name) = find_substr(&header, "Name") else {
        return Vec::new();
    };
    let Some(i_id) = find_substr(&header[i_name..], "Id").map(|x| x + i_name) else {
        return Vec::new();
    };
    let Some(i_ver) = find_substr(&header[i_id..], "Version").map(|x| x + i_id) else {
        return Vec::new();
    };
    let i_match = find_substr(&header[i_ver..], "Match").map(|x| x + i_ver);
    let mut out = Vec::new();
    for line in &lines[hi + 1..] {
        let t = line.trim();
        if t.is_empty() || t.chars().all(|c| c == '-' || c == ' ') {
            continue;
        }
        if t.starts_with('<') || t.contains("packages found") || t.contains("No package found") {
            continue;
        }
        let lc: Vec<char> = line.chars().collect();
        let name = column_get(&lc, i_name, i_id);
        let id = column_get(&lc, i_id, i_ver);
        let version = column_get(&lc, i_ver, i_match.unwrap_or(lc.len()));
        if id.is_empty() {
            continue;
        }
        out.push(InstallCandidate {
            name,
            id,
            version,
            source: "winget".to_string(),
            ..Default::default()
        });
    }
    out
}

fn scoop_search(query: &str) -> Result<Vec<InstallCandidate>, String> {
    let out = command("cmd")
        .args(["/c", "scoop", "search", query])
        .output()
        .map_err(|e| e.to_string())?;
    let raw = String::from_utf8_lossy(&out.stdout);
    let stdout = strip_ansi(&raw);
    let rows = parse_scoop_search(&stdout);
    if rows.is_empty() && !out.status.success() {
        let raw = String::from_utf8_lossy(&out.stderr);
        let stderr = strip_ansi(&raw);
        let msg = stderr.trim();
        if !msg.is_empty() {
            let first = msg.lines().next().unwrap_or(msg);
            return Err(first.to_string());
        }
    }
    Ok(rows)
}

/// Parse `scoop search` output: Name, Version, Source and Binaries.
fn parse_scoop_search(text: &str) -> Vec<InstallCandidate> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(hi) = lines
        .iter()
        .position(|l| l.contains("Name") && l.contains("Version") && l.contains("Source"))
    else {
        return Vec::new();
    };
    let header: Vec<char> = lines[hi].chars().collect();
    let Some(i_name) = find_substr(&header, "Name") else {
        return Vec::new();
    };
    let Some(i_ver) = find_substr(&header[i_name..], "Version").map(|x| x + i_name) else {
        return Vec::new();
    };
    let Some(i_src) = find_substr(&header[i_ver..], "Source").map(|x| x + i_ver) else {
        return Vec::new();
    };
    let i_bin = find_substr(&header[i_src..], "Binaries").map(|x| x + i_src);
    let mut out = Vec::new();
    for line in &lines[hi + 1..] {
        let t = line.trim();
        if t.is_empty()
            || t.chars().all(|c| c == '-' || c == ' ')
            || t.starts_with("WARN")
            || t.starts_with("INFO")
        {
            continue;
        }
        let lc: Vec<char> = line.chars().collect();
        let name = column_get(&lc, i_name, i_ver);
        let version = column_get(&lc, i_ver, i_src);
        let _bucket = column_get(&lc, i_src, i_bin.unwrap_or(lc.len()));
        if name.is_empty() || name == "Name" {
            continue;
        }
        out.push(InstallCandidate {
            name: name.clone(),
            id: name,
            version,
            source: "scoop".to_string(),
            ..Default::default()
        });
        if out.len() >= 30 {
            break;
        }
    }
    out
}

fn choco_search(query: &str) -> Result<Vec<InstallCandidate>, String> {
    let out = command("choco")
        .args(["search", query, "--limit-output", "--page-size", "25"])
        .output()
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let rows = parse_choco_search(&stdout);
    if rows.is_empty() && !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let msg = stderr.trim();
        if !msg.is_empty() {
            let first = msg.lines().next().unwrap_or(msg);
            return Err(first.to_string());
        }
    }
    Ok(rows)
}

/// Parse `choco search --limit-output` lines: `name|version`.
fn parse_choco_search(text: &str) -> Vec<InstallCandidate> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let Some((name, version)) = t.split_once('|') else {
            continue;
        };
        let name = name.trim();
        let version = version.trim();
        if name.is_empty()
            || version.is_empty()
            || name.contains(' ')
            || name.eq_ignore_ascii_case("Output is package name")
        {
            continue;
        }
        out.push(InstallCandidate {
            name: name.to_string(),
            id: name.to_string(),
            version: version.to_string(),
            source: "choco".to_string(),
            ..Default::default()
        });
    }
    out
}

fn curl_get(url: &str) -> Result<(u16, String), String> {
    crate::managers::curl_fetch(url)
}

pub(crate) fn url_encode(query: &str) -> String {
    let mut out = String::new();
    for byte in query.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn npm_search(query: &str, source: &str) -> Result<Vec<InstallCandidate>, String> {
    let url = format!(
        "https://registry.npmjs.org/-/v1/search?text={}&size=20",
        url_encode(query)
    );
    let (code, body) = curl_get(&url)?;
    if code != 200 {
        return Err(format!("HTTP {code}"));
    }
    Ok(parse_npm_search(&body, source))
}

/// Parse the npm registry search JSON.
fn parse_npm_search(text: &str, source: &str) -> Vec<InstallCandidate> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let Some(objects) = value.get("objects").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for obj in objects {
        let Some(pkg) = obj.get("package") else {
            continue;
        };
        let Some(name) = pkg.get("name").and_then(Value::as_str) else {
            continue;
        };
        let publisher = pkg
            .get("publisher")
            .and_then(|p| p.get("username"))
            .and_then(Value::as_str)
            .or_else(|| {
                pkg.get("maintainers")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(|m| m.get("username"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("");
        let links = pkg.get("links");
        let homepage = links
            .and_then(|l| l.get("homepage"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| links.and_then(|l| l.get("npm")).and_then(Value::as_str))
            .unwrap_or("");
        let release_date = pkg
            .get("date")
            .and_then(Value::as_str)
            .and_then(release::normalize_date)
            .unwrap_or_default();
        let downloads = obj
            .get("downloads")
            .and_then(|d| d.get("monthly"))
            .and_then(Value::as_u64)
            .map_or_default(|n| format!("{}/mo", release::format_compact(n)));
        out.push(InstallCandidate {
            name: name.to_string(),
            id: name.to_string(),
            version: str_field(pkg, "version"),
            source: source.to_string(),
            description: str_field(pkg, "description"),
            publisher: publisher.to_string(),
            homepage: homepage.to_string(),
            release_date,
            downloads,
            ..Default::default()
        });
    }
    out
}

fn str_field(obj: &Value, key: &str) -> String {
    obj.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn pypi_search(query: &str, source: &str) -> Result<Vec<InstallCandidate>, String> {
    let requested = query.trim();
    if requested.is_empty()
        || requested.len() > 100
        || !requested
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Ok(Vec::new());
    }
    let url = format!("https://pypi.org/pypi/{requested}/json");
    let (code, body) = curl_get(&url)?;
    if code == 404 {
        return Ok(Vec::new());
    }
    if code != 200 {
        return Err(format!("HTTP {code}"));
    }
    let Ok(value) = serde_json::from_str::<Value>(&body) else {
        return Ok(Vec::new());
    };
    let Some(info_obj) = value.get("info") else {
        return Ok(Vec::new());
    };
    let Some(version) = info_obj.get("version").and_then(Value::as_str) else {
        return Ok(Vec::new());
    };
    let info = release::parse_pypi(&body, version);
    let name = info_obj
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(requested)
        .to_string();
    Ok(vec![InstallCandidate {
        id: name.clone(),
        name: name.clone(),
        version: version.to_string(),
        source: source.to_string(),
        description: info.description.unwrap_or_default(),
        publisher: info.publisher.unwrap_or_default(),
        homepage: info.homepage.unwrap_or_default(),
        release_date: info.release_date.unwrap_or_default(),
        created: info.created.unwrap_or_default(),
        downloads: release::pypistats_downloads(&name).unwrap_or_default(),
        ..Default::default()
    }])
}

fn cargo_search(query: &str) -> Result<Vec<InstallCandidate>, String> {
    let url = format!(
        "https://crates.io/api/v1/crates?q={}&per_page=20",
        url_encode(query)
    );
    let (code, body) = curl_get(&url)?;
    if code != 200 {
        return Err(format!("HTTP {code}"));
    }
    Ok(parse_crates_search(&body))
}

/// Parse a `crates.io` search response. The search payload carries the
/// total download count and the crate's creation date, but no per-version
/// release date; that loads with the row's details.
fn parse_crates_search(text: &str) -> Vec<InstallCandidate> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let Some(crates) = value.get("crates").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for krate in crates {
        let Some(name) = krate.get("name").and_then(Value::as_str) else {
            continue;
        };
        let version = krate
            .get("max_stable_version")
            .and_then(Value::as_str)
            .or_else(|| krate.get("max_version").and_then(Value::as_str))
            .unwrap_or("");
        let downloads = krate
            .get("downloads")
            .and_then(Value::as_u64)
            .map_or_default(|n| format!("{} total", release::format_compact(n)));
        out.push(InstallCandidate {
            name: name.to_string(),
            id: name.to_string(),
            version: version.to_string(),
            source: "cargo".to_string(),
            description: str_field(krate, "description"),
            homepage: str_field(krate, "homepage"),
            created: krate
                .get("created_at")
                .and_then(Value::as_str)
                .and_then(release::normalize_date)
                .unwrap_or_default(),
            downloads,
            ..Default::default()
        });
    }
    out
}

/// VS Code extensions from the Marketplace gallery query API.
fn vscode_search(query: &str) -> Result<Vec<InstallCandidate>, String> {
    let hits = managers::vscode::search_marketplace(query)
        .ok_or_else(|| "Could not reach the VS Code Marketplace.".to_string())?;
    Ok(hits
        .into_iter()
        .map(|hit| InstallCandidate {
            name: hit.name,
            id: hit.id,
            version: hit.version,
            source: "vscode".to_string(),
            description: hit.description,
            publisher: hit.publisher,
            release_date: hit.release_date,
            downloads: hit.downloads,
            ..Default::default()
        })
        .collect())
}

fn nuget_search(query: &str) -> Result<Vec<InstallCandidate>, String> {
    let url = format!(
        "https://azuresearch-usnc.nuget.org/query?q={}&prerelease=false&take=20",
        url_encode(query)
    );
    let (code, body) = curl_get(&url)?;
    if code != 200 {
        return Err(format!("HTTP {code}"));
    }
    Ok(parse_nuget_search(&body))
}

/// Parse a `NuGet` search response. It carries each package's total
/// download count, but no publish dates; those load with the details.
fn parse_nuget_search(text: &str) -> Vec<InstallCandidate> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let Some(data) = value.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for pkg in data {
        let Some(id) = pkg.get("id").and_then(Value::as_str) else {
            continue;
        };
        let publisher = match pkg.get("owners") {
            Some(Value::Array(owners)) => owners
                .first()
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        let description = {
            let d = str_field(pkg, "description");
            if d.is_empty() {
                str_field(pkg, "summary")
            } else {
                d
            }
        };
        let downloads = pkg
            .get("totalDownloads")
            .and_then(Value::as_u64)
            .map_or_default(|n| format!("{} total", release::format_compact(n)));
        out.push(InstallCandidate {
            name: id.to_string(),
            id: id.to_string(),
            version: str_field(pkg, "version"),
            source: "dotnet".to_string(),
            description,
            publisher,
            homepage: str_field(pkg, "projectUrl"),
            downloads,
            ..Default::default()
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        InstallCandidate, parse_choco_search, parse_crates_search, parse_npm_search,
        parse_nuget_search, parse_scoop_search, parse_winget_search, search_sources, url_encode,
    };
    use crate::sources::release::ReleaseInfo;

    #[test]
    fn parses_winget_search_table() {
        let text = "Name                Id                      Version    Match\r\n\
                    --------------------------------------------------------------\r\n\
                    Git                 Git.Git                 2.56.1.2\r\n\
                    OpenCherry Desktop  4nrry.OpenCherryDesktop 0.0.1      Tag: git\r\n\
                    <additional entries truncated due to result limit>\r\n";
        let rows = parse_winget_search(text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "Git");
        assert_eq!(rows[0].id, "Git.Git");
        assert_eq!(rows[0].version, "2.56.1.2");
        assert_eq!(rows[0].source, "winget");
        assert_eq!(rows[1].id, "4nrry.OpenCherryDesktop");
        assert_eq!(rows[1].version, "0.0.1");
    }

    #[test]
    fn parses_scoop_search_table() {
        let text = "Results from local buckets...\n\n\
                    Name        Version      Source Binaries\n\
                    ----        -------      ------ --------\n\
                    git-crypt   0.7.0        main   \n\
                    git-lfs     3.8.0        main   git-lfs.exe\n";
        let rows = parse_scoop_search(text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "git-crypt");
        assert_eq!(rows[0].id, "git-crypt");
        assert_eq!(rows[0].version, "0.7.0");
        assert_eq!(rows[0].source, "scoop");
        assert_eq!(rows[1].version, "3.8.0");
    }

    #[test]
    fn parses_choco_search_lines() {
        let text = "act-cli|0.2.99\r\nargocd-autopilot|0.2.28\r\nbad line\r\n";
        let rows = parse_choco_search(text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "act-cli");
        assert_eq!(rows[0].version, "0.2.99");
        assert_eq!(rows[1].name, "argocd-autopilot");
    }

    #[test]
    fn parses_npm_registry_search_json() {
        let text = r#"{"objects":[{"downloads":{"monthly":1234567},"package":{"name":"simple-git","version":"4.3.0","description":"Simple GIT interface","publisher":{"username":"GitHub Actions"},"date":"2026-12-08T19:05:19.871Z","links":{"homepage":"https://example.com"}}}]}"#;
        let rows = parse_npm_search(text, "pnpm");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "simple-git");
        assert_eq!(rows[0].version, "4.3.0");
        assert_eq!(rows[0].source, "pnpm");
        assert_eq!(rows[0].description, "Simple GIT interface");
        assert_eq!(rows[0].publisher, "GitHub Actions");
        assert_eq!(rows[0].homepage, "https://example.com");
        assert_eq!(rows[0].release_date, "2026-12-08");
        assert_eq!(rows[0].downloads, "1.2M/mo");
    }

    #[test]
    fn parses_crates_io_search_json() {
        let text = r#"{"crates":[{"name":"ripgrep","max_stable_version":"14.1.0","max_version":"14.1.0","description":"Recursively searches directories","homepage":"https://github.com/BurntSushi/ripgrep","downloads":1234567,"created_at":"2016-08-03T23:21:42.857307+00:00"}]}"#;
        let rows = parse_crates_search(text);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "ripgrep");
        assert_eq!(rows[0].version, "14.1.0");
        assert_eq!(rows[0].source, "cargo");
        assert_eq!(rows[0].created, "2016-08-03");
        assert_eq!(rows[0].downloads, "1.2M total");
    }

    #[test]
    fn parses_nuget_search_json() {
        let text = r#"{"data":[{"id":"dotnet-ef","version":"8.0.0","description":"EF tools","owners":["Microsoft"],"projectUrl":"https://example.com/ef","totalDownloads":20185771}]}"#;
        let rows = parse_nuget_search(text);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "dotnet-ef");
        assert_eq!(rows[0].version, "8.0.0");
        assert_eq!(rows[0].source, "dotnet");
        assert_eq!(rows[0].publisher, "Microsoft");
        assert_eq!(rows[0].downloads, "20.2M total");
    }

    #[test]
    fn lists_enabled_search_sources() {
        let enabled = vec!["npm".to_string(), "winget".to_string(), "other".to_string()];
        assert_eq!(search_sources(&enabled), vec!["winget", "npm"]);
    }

    #[test]
    fn encodes_npm_search_queries() {
        assert_eq!(url_encode("git "), "git%20");
        assert_eq!(url_encode("a+b&c"), "a%2Bb%26c");
    }

    #[test]
    fn merges_loaded_details_into_empty_fields() {
        let mut candidate = InstallCandidate {
            description: "From search".to_string(),
            ..Default::default()
        };
        let info = ReleaseInfo {
            description: Some("From details".to_string()),
            publisher: Some("Jane".to_string()),
            homepage: None,
            release_date: Some("2026-12-20".to_string()),
            created: Some("2019-01-02".to_string()),
            downloads: Some("5.0K total".to_string()),
            deprecated: Some("Use the replacement instead".to_string()),
            yanked: true,
        };
        candidate.merge_details(&info);
        assert_eq!(candidate.description, "From search");
        assert_eq!(candidate.publisher, "Jane");
        assert_eq!(candidate.release_date, "2026-12-20");
        assert_eq!(candidate.created, "2019-01-02");
        assert_eq!(candidate.downloads, "5.0K total");
        assert_eq!(candidate.homepage, "");
        assert_eq!(candidate.deprecated, "Use the replacement instead");
        assert!(candidate.yanked);
        // Deprecated wins over yanked for the badge label.
        assert_eq!(candidate.flag_label(), Some("Deprecated"));
    }

    #[test]
    fn flags_candidates_with_missing_details() {
        // The npm search API fills downloads and release date but has no
        // creation date, so the row still needs its background lookup.
        let mut candidate = InstallCandidate {
            downloads: "1.2M/mo".to_string(),
            release_date: "2026-12-20".to_string(),
            ..Default::default()
        };
        assert!(candidate.needs_details());
        candidate.merge_details(&ReleaseInfo {
            created: Some("2019-01-02".to_string()),
            description: Some("A package".to_string()),
            publisher: Some("Jane".to_string()),
            homepage: Some("https://example.com".to_string()),
            ..Default::default()
        });
        assert!(!candidate.needs_details());
    }
}
