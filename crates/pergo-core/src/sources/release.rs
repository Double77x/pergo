//! Release dates and extra package metadata for the table columns.

use crate::base::model::Package;
use crate::base::util;
use crate::managers::{command, curl_json, curl_text, json_slice, strip_ansi};
use crate::messages::AppMsg;
use crate::sources::cache::{self, ReleaseCacheEntry};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

/// Extra information shown in the optional table columns.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseInfo {
    pub release_date: Option<String>,
    /// First release or creation date, `YYYY-MM-DD`.
    pub created: Option<String>,
    /// Download count text, for example `1.2B/mo` or `20.2M total`.
    pub downloads: Option<String>,
    pub publisher: Option<String>,
    pub homepage: Option<String>,
    pub description: Option<String>,
    /// Registry deprecation message for the available version, when the
    /// registry marks that version deprecated (npm, `NuGet`). `Some` is the
    /// flag; the text is shown in the preview pane.
    #[serde(default)]
    pub deprecated: Option<String>,
    /// True when the registry yanked or unlisted the available version
    /// (crates.io, `PyPI`, `NuGet`).
    #[serde(default)]
    pub yanked: bool,
}

impl ReleaseInfo {
    /// Short badge label for a deprecated or yanked available version.
    /// Deprecation wins when both are set. `None` means no badge.
    pub fn flag_label(&self) -> Option<&'static str> {
        if self.deprecated.is_some() {
            Some("Deprecated")
        } else if self.yanked {
            Some("Yanked")
        } else {
            None
        }
    }
}

/// Map key for one package's [`ReleaseInfo`].
pub fn info_key(source: &str, id: &str) -> String {
    format!("{source}\u{1f}{id}")
}

/// Maximum number of packages looked up at the same time.
const LOOKUP_WORKERS: usize = 8;

/// Packages that need a release lookup: one per source and id, with an
/// available version.
fn lookup_items(packages: Vec<Package>) -> Vec<Package> {
    let mut seen = HashSet::new();
    packages
        .into_iter()
        .filter(|p| !p.available.trim().is_empty() && seen.insert(info_key(&p.source, &p.id)))
        .collect()
}

/// Disk-cache key for one lookup. Unlike [`info_key`] this also includes the
/// available version, so a new version is looked up again.
fn cache_key(source: &str, id: &str, available: &str) -> String {
    format!("{source}\u{1f}{id}\u{1f}{available}")
}

/// True when a lookup returned at least one piece of information. Empty
/// results are failures and are never cached.
fn has_release_info(info: &ReleaseInfo) -> bool {
    info.release_date.is_some()
        || info.created.is_some()
        || info.downloads.is_some()
        || info.publisher.is_some()
        || info.homepage.is_some()
        || info.description.is_some()
        || info.deprecated.is_some()
        || info.yanked
}

/// Look up release info for each package on worker threads. Each result is
/// sent as soon as its lookup finishes.
pub fn spawn_lookup(tx: Sender<AppMsg>, packages: Vec<Package>) {
    thread::spawn(move || {
        let items = lookup_items(packages);
        if items.is_empty() {
            return;
        }
        let mut cache = cache::load_release_cache();
        let mut misses = Vec::new();
        for item in items {
            let key = cache_key(&item.source, &item.id, &item.available);
            if let Some(entry) = cache.get(&key) {
                let _ = tx.send(AppMsg::ReleaseInfo {
                    source: item.source.clone(),
                    id: item.id.clone(),
                    info: entry.info.clone(),
                });
            } else {
                misses.push(item);
            }
        }
        if misses.is_empty() {
            return;
        }
        let workers = misses.len().min(LOOKUP_WORKERS);
        let next = AtomicUsize::new(0);
        let (cache_tx, cache_rx) = channel::<(String, ReleaseInfo)>();
        thread::scope(|scope| {
            for _ in 0..workers {
                let tx = tx.clone();
                let cache_tx = cache_tx.clone();
                let items = &misses;
                let next = &next;
                scope.spawn(move || {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(p) = items.get(index) else {
                            break;
                        };
                        let info = lookup(&p.source, &p.id, &p.available);
                        let key = cache_key(&p.source, &p.id, &p.available);
                        let _ = cache_tx.send((key, info.clone()));
                        let _ = tx.send(AppMsg::ReleaseInfo {
                            source: p.source.clone(),
                            id: p.id.clone(),
                            info,
                        });
                    }
                });
            }
        });
        drop(cache_tx);
        let fetched_at = util::now_secs();
        let mut added = false;
        for (key, info) in &cache_rx {
            if has_release_info(&info) {
                cache.insert(key, ReleaseCacheEntry { fetched_at, info });
                added = true;
            }
        }
        if added {
            cache::save_release_cache(&cache);
        }
    });
}

/// Look up release metadata for one package.
pub fn lookup(source: &str, id: &str, available: &str) -> ReleaseInfo {
    match source {
        "winget" | "msstore" => lookup_text({
            let mut cmd = command("winget");
            cmd.args([
                "show",
                "--id",
                id,
                "--exact",
                "--accept-source-agreements",
                "--disable-interactivity",
            ]);
            if source == "msstore" {
                cmd.args(["--source", "msstore"]);
            }
            cmd
        }),
        "choco" => {
            let mut info = lookup_text({
                let mut cmd = command("choco");
                cmd.args(["info", id]);
                cmd
            });
            add_choco_site(&mut info, id);
            info
        }
        "scoop" => lookup_scoop(id),
        "npm" | "pnpm" | "yarn" | "bun" => lookup_npm(id, available),
        "uv" if id == "uv-self" => ReleaseInfo::default(),
        "pip" | "uv" | "pipx" | "uvtool" => lookup_pypi(id, available),
        "dotnet" => lookup_nuget(id, available),
        "cargo" => lookup_cargo(id, available),
        "vscode" => crate::managers::vscode::extension_info(id, available),
        _ => ReleaseInfo::default(),
    }
}

fn lookup_text(cmd: std::process::Command) -> ReleaseInfo {
    parse_key_values(&strip_ansi(&run_text(cmd)))
}

/// Run a metadata command and return its combined output text.
fn run_text(mut cmd: std::process::Command) -> String {
    let Some(out) = cmd.output().ok() else {
        return String::new();
    };
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    text
}

/// Scoop metadata from `scoop info`, plus the creation date: the first
/// commit that added the manifest to its bucket's git history. Scoop
/// publishes no download counts, so downloads stays empty for this source.
fn lookup_scoop(id: &str) -> ReleaseInfo {
    let mut cmd = command("cmd");
    cmd.args(["/c", "scoop", "info", id]);
    let raw = run_text(cmd);
    let text = strip_ansi(&raw);
    let mut info = parse_key_values(&text);
    if info.created.is_none() {
        info.created = scoop_created(&text, id);
    }
    info
}

/// The bucket `scoop info` resolved a manifest from, from its `Source` line.
fn scoop_info_bucket(text: &str) -> Option<String> {
    text.lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == "Source").then(|| value.trim().to_string())
        })
        .filter(|bucket| !bucket.is_empty())
}

/// Local clone of one Scoop bucket, when it is present on disk.
fn scoop_bucket_repo(bucket: &str) -> Option<PathBuf> {
    let mut roots = Vec::new();
    if let Some(root) = util::env_path("SCOOP") {
        roots.push(root);
    }
    if let Some(profile) = util::env_path("USERPROFILE") {
        roots.push(profile.join("scoop"));
    }
    roots.push(PathBuf::from(r"C:\ProgramData\scoop"));
    roots
        .into_iter()
        .map(|root| root.join("buckets").join(bucket))
        .find(|repo| repo.is_dir())
}

/// Date the manifest first entered its bucket, from local git history.
fn scoop_created(info_text: &str, id: &str) -> Option<String> {
    let repo = scoop_bucket_repo(&scoop_info_bucket(info_text)?)?;
    let mut cmd = command("git");
    cmd.arg("-C").arg(&repo).args([
        "log",
        "--reverse",
        "--diff-filter=A",
        "--format=%cs",
        "--",
        &format!("bucket/{id}.json"),
    ]);
    run_text(cmd)
        .lines()
        .find_map(|line| normalize_date(line.trim()))
}

/// Read package metadata from the npm registry. Public registry data matches
/// `npm view` output and avoids starting a Node process for every package.
fn lookup_npm(id: &str, version: &str) -> ReleaseInfo {
    let url = format!(
        "https://registry.npmjs.org/{}",
        crate::sources::catalog::url_encode(id)
    );
    parse_npm_like(&curl_text(&url).unwrap_or_default(), version)
}

fn lookup_pypi(id: &str, version: &str) -> ReleaseInfo {
    let url = format!("https://pypi.org/pypi/{id}/json");
    let (text, downloads) = thread::scope(|scope| {
        let stats = scope.spawn(|| pypistats_downloads(id));
        let text = curl_text(&url).unwrap_or_default();
        (text, stats.join().ok().flatten())
    });
    let mut info = parse_pypi(&text, version);
    info.downloads = downloads;
    info
}

/// crates.io metadata for one crate version: total downloads, crate
/// creation date, and the requested version's publish date.
fn lookup_cargo(id: &str, version: &str) -> ReleaseInfo {
    let url = format!("https://crates.io/api/v1/crates/{id}");
    let owners_url = format!("https://crates.io/api/v1/crates/{id}/owners");
    // The crate record and its owners are independent fetches.
    let (value, owners) = thread::scope(|scope| {
        let owners = scope.spawn(|| curl_json(&owners_url).unwrap_or(Value::Null));
        let value = curl_json(&url);
        let owners = owners.join().ok().unwrap_or(Value::Null);
        (value, owners)
    });
    let Some(value) = value else {
        return ReleaseInfo::default();
    };
    parse_cargo_info(&value, &owners, version)
}

fn parse_cargo_info(value: &Value, owners: &Value, version: &str) -> ReleaseInfo {
    let mut info = ReleaseInfo::default();
    let Some(krate) = value.get("crate") else {
        return info;
    };
    if let Some(n) = krate.get("downloads").and_then(Value::as_u64) {
        info.downloads = Some(format!("{} total", format_compact(n)));
    }
    info.created = krate
        .get("created_at")
        .and_then(Value::as_str)
        .and_then(normalize_date);
    info.description = krate
        .get("description")
        .and_then(Value::as_str)
        .and_then(clean_value);
    info.homepage = krate
        .get("homepage")
        .and_then(Value::as_str)
        .and_then(clean_value);
    info.publisher = owners
        .get("users")
        .and_then(Value::as_array)
        .and_then(|users| users.first())
        .and_then(|u| {
            u.get("name")
                .and_then(Value::as_str)
                .or_else(|| u.get("login").and_then(Value::as_str))
        })
        .and_then(clean_value);
    let wanted = version.trim_start_matches('v');
    let found = value
        .get("versions")
        .and_then(Value::as_array)
        .and_then(|versions| {
            versions.iter().find(|v| {
                v.get("num")
                    .and_then(Value::as_str)
                    .is_some_and(|num| num.trim_start_matches('v') == wanted)
            })
        });
    info.release_date = found
        .and_then(|v| v.get("created_at"))
        .and_then(Value::as_str)
        .and_then(normalize_date);
    info.yanked = found
        .and_then(|v| v.get("yanked"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    info
}

/// `NuGet` metadata for one package version: total downloads and publisher
/// from the search API, publish dates from the registration catalog.
fn lookup_nuget(id: &str, version: &str) -> ReleaseInfo {
    let mut info = ReleaseInfo::default();
    let lower = id.to_lowercase();
    let search_url = format!(
        "https://azuresearch-usnc.nuget.org/query?q=packageid:{}&prerelease=true&take=1",
        crate::sources::catalog::url_encode(&lower)
    );
    let index_url = format!("https://api.nuget.org/v3/registration5-semver1/{lower}/index.json");
    // Search (downloads and publisher) and the registration index (dates)
    // are independent fetches, so they run at the same time.
    let (value, index) = thread::scope(|scope| {
        let index = scope.spawn(|| curl_json(&index_url));
        let value = curl_json(&search_url);
        (value, index.join().ok().flatten())
    });
    if let Some(value) = value
        && let Some(pkg) = value
            .get("data")
            .and_then(Value::as_array)
            .and_then(|data| data.first())
    {
        if let Some(n) = pkg.get("totalDownloads").and_then(Value::as_u64) {
            info.downloads = Some(format!("{} total", format_compact(n)));
        }
        info.publisher = match pkg.get("owners") {
            Some(Value::Array(owners)) => {
                owners.first().and_then(Value::as_str).and_then(clean_value)
            }
            Some(other) => other.as_str().and_then(clean_value),
            None => None,
        };
        info.homepage = pkg
            .get("projectUrl")
            .and_then(Value::as_str)
            .and_then(clean_value);
        info.description = pkg
            .get("description")
            .and_then(Value::as_str)
            .and_then(clean_value)
            .or_else(|| {
                pkg.get("summary")
                    .and_then(Value::as_str)
                    .and_then(clean_value)
            });
    }
    if let Some(index) = index {
        let (first_leaf, target_leaf) = nuget_leaf_urls(&index, version);
        // One catalog-entry fetch per leaf: publish date, plus (for the
        // target version) the listed/deprecation flags.
        let leaf_info = |leaf: &Option<String>| -> (Option<String>, bool, Option<String>) {
            let Some(entry) = leaf.as_deref().and_then(curl_json) else {
                return (None, false, None);
            };
            let published = entry
                .get("published")
                .and_then(Value::as_str)
                .and_then(normalize_date);
            let yanked = entry.get("listed").and_then(Value::as_bool) == Some(false);
            let deprecated = entry.get("deprecation").and_then(parse_nuget_deprecation);
            (published, yanked, deprecated)
        };
        // The first-version and target-version leaves are independent.
        let (created, released, yanked, deprecated) = thread::scope(|scope| {
            let first = scope.spawn(|| leaf_info(&first_leaf));
            let (published, yanked, deprecated) = leaf_info(&target_leaf);
            let (created, _, _) = first.join().unwrap_or_default();
            (created, published, yanked, deprecated)
        });
        info.created = created;
        info.release_date = released;
        info.yanked = yanked;
        info.deprecated = deprecated;
    }
    info
}

/// Deprecation text from a `NuGet` catalog entry's `deprecation` object:
/// the registry message when present, otherwise a summary of its reasons
/// (`Legacy`, `CriticalBugs`, …). `Some` whenever the object exists.
fn parse_nuget_deprecation(value: &Value) -> Option<String> {
    let obj = value.as_object()?;
    if let Some(message) = obj
        .get("message")
        .and_then(Value::as_str)
        .and_then(clean_value)
    {
        return Some(message);
    }
    let reasons: Vec<&str> =
        obj.get("reasons")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|r| !r.is_empty())
                    .collect()
            });
    if reasons.is_empty() {
        Some("Deprecated on NuGet".to_string())
    } else {
        Some(format!("Deprecated on NuGet ({})", reasons.join(", ")))
    }
}

/// The catalog-entry URLs of a package's first registered version and of
/// `version` in a `NuGet` registration index. Pages carry their leaves
/// inline or reference them by page URL, which is fetched on demand.
fn nuget_leaf_urls(index: &Value, version: &str) -> (Option<String>, Option<String>) {
    let mut first = None;
    let mut target = None;
    let wanted = format!("/{}.json", version.trim_start_matches('v').to_lowercase());
    let Some(pages) = index.get("items").and_then(Value::as_array) else {
        return (None, None);
    };
    for page in pages {
        let leaves = if let Some(items) = page.get("items").and_then(Value::as_array) {
            items.clone()
        } else {
            let Some(page_url) = page.get("@id").and_then(Value::as_str) else {
                continue;
            };
            let Some(fetched) =
                curl_json(page_url).and_then(|v| v.get("items").and_then(Value::as_array).cloned())
            else {
                continue;
            };
            fetched
        };
        for leaf in &leaves {
            let Some(entry_url) = leaf.get("catalogEntry").and_then(Value::as_str) else {
                continue;
            };
            if first.is_none() {
                first = Some(entry_url.to_string());
            }
            if entry_url.to_lowercase().ends_with(&wanted) {
                target = Some(entry_url.to_string());
            }
        }
        if target.is_some() {
            break;
        }
    }
    (first, target)
}

/// Last-month download count from the public pypistats.org API, for example
/// `1.5B/mo`.
pub(crate) fn pypistats_downloads(id: &str) -> Option<String> {
    let url = format!("https://pypistats.org/api/packages/{id}/recent");
    parse_pypistats(&curl_text(&url)?)
}

fn parse_pypistats(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text.trim()).ok()?;
    let month = value.get("data")?.get("last_month")?.as_u64()?;
    Some(format!("{}/mo", format_compact(month)))
}

/// Short text for a large count: `1_234_567` -> `1.2M`.
pub(crate) fn format_compact(n: u64) -> String {
    let f = n as f64;
    if n >= 1_000_000_000 {
        format!("{:.1}B", f / 1_000_000_000.0)
    } else if n >= 1_000_000 {
        format!("{:.1}M", f / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", f / 1_000.0)
    } else {
        n.to_string()
    }
}

/// Read the text of one XML tag, for example `<d:Created>`.
fn xml_tag(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = text.find(&open)?;
    let after = &text[start + open.len()..];
    let gt = after.find('>')?;
    let rest = &after[gt + 1..];
    let end = rest.find("</")?;
    let value = rest[..end].trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// Feed URLs for the latest version (downloads) and the first version (created
/// date) of a Chocolatey community package.
fn choco_site_urls(id: &str) -> (String, String) {
    let filter =
        crate::sources::catalog::url_encode(&format!("Id eq '{}' and IsLatestVersion", id.trim()));
    let latest = format!(
        "https://community.chocolatey.org/api/v2/Packages()?$filter={filter}&$select=Created,DownloadCount"
    );
    let filter = crate::sources::catalog::url_encode(&format!("Id eq '{}'", id.trim()));
    let first = format!(
        "https://community.chocolatey.org/api/v2/Packages()?$filter={filter}&$orderby=Version%20asc&$top=1&$select=Created"
    );
    (latest, first)
}

/// Add total downloads and the first-version date from the Chocolatey
/// community package feed. Values stay empty when the feed has no data.
fn add_choco_site(info: &mut ReleaseInfo, id: &str) {
    let want_downloads = info.downloads.is_none();
    let want_created = info.created.is_none();
    if !want_downloads && !want_created {
        return;
    }
    let (latest_url, first_url) = choco_site_urls(id);
    let (latest, first) = thread::scope(|scope| {
        let first = scope.spawn(|| {
            if want_created {
                curl_text(&first_url)
            } else {
                None
            }
        });
        let latest = if want_downloads {
            curl_text(&latest_url)
        } else {
            None
        };
        (latest, first.join().ok().flatten())
    });
    if want_downloads
        && let Some(text) = latest
        && let Some(count) = xml_tag(&text, "d:DownloadCount").and_then(|v| v.parse::<u64>().ok())
        && count > 0
    {
        info.downloads = Some(format!("{} total", format_compact(count)));
    }
    if want_created && let Some(text) = first {
        info.created = xml_tag(&text, "d:Created").and_then(|v| normalize_date(&v));
    }
}

/// Parse `key: value` lines printed by `winget show`, `choco info` and
/// `scoop info`.
fn parse_key_values(text: &str) -> ReleaseInfo {
    let mut info = ReleaseInfo::default();
    for line in text.lines() {
        // Chocolatey puts several fields on one line, separated by `|`.
        for segment in line.split('|') {
            let Some((key, value)) = segment.split_once(':') else {
                continue;
            };
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            match key.trim().to_ascii_lowercase().as_str() {
                "release date" | "published" | "updated at" if info.release_date.is_none() => {
                    info.release_date = normalize_date(value);
                }
                "publisher" | "author" if info.publisher.is_none() => {
                    info.publisher = clean_value(value);
                }
                "homepage" | "software site" | "website" if info.homepage.is_none() => {
                    info.homepage = clean_value(value);
                }
                "description" | "summary" if info.description.is_none() => {
                    info.description = clean_value(value);
                }
                // Chocolatey prints the package-wide total on the same pipe
                // separated line as the published date.
                "number of downloads" if info.downloads.is_none() => {
                    info.downloads = value
                        .replace(',', "")
                        .parse::<u64>()
                        .ok()
                        .map(|n| format!("{} total", format_compact(n)));
                }
                _ => {}
            }
        }
    }
    info
}

fn clean_value(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn parse_json_value(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(value) = serde_json::from_str(trimmed) {
        return Some(value);
    }
    for (open, close) in [('[', ']'), ('{', '}')] {
        let slice = json_slice(text, open, close);
        if !slice.is_empty()
            && let Ok(value) = serde_json::from_str(slice)
        {
            return Some(value);
        }
    }
    None
}

fn parse_npm_like(text: &str, version: &str) -> ReleaseInfo {
    let Some(value) = parse_json_value(text) else {
        return ReleaseInfo::default();
    };
    let root = match &value {
        Value::Array(items) => items.first(),
        other => Some(other),
    };
    let Some(obj) = root.and_then(Value::as_object) else {
        return ReleaseInfo::default();
    };
    let mut info = ReleaseInfo::default();
    if let Some(time) = obj.get("time").and_then(Value::as_object) {
        info.release_date = [version, version.trim_start_matches('v')]
            .iter()
            .filter_map(|key| time.get(*key))
            .find_map(Value::as_str)
            .and_then(normalize_date);
        info.created = time
            .get("created")
            .and_then(Value::as_str)
            .and_then(normalize_date);
    }
    info.description = obj
        .get("description")
        .and_then(Value::as_str)
        .and_then(clean_value);
    info.homepage = obj
        .get("homepage")
        .and_then(Value::as_str)
        .and_then(clean_value);
    info.publisher = obj.get("author").and_then(author_name);
    // The packument marks a version deprecated with a per-version message.
    info.deprecated = obj
        .get("versions")
        .and_then(Value::as_object)
        .and_then(|versions| {
            versions
                .get(version)
                .or_else(|| versions.get(version.trim_start_matches('v')))
        })
        .and_then(|v| v.get("deprecated"))
        .and_then(Value::as_str)
        .and_then(clean_value);
    info
}

fn author_name(value: &Value) -> Option<String> {
    if let Some(name) = value.as_str() {
        return clean_value(name);
    }
    value
        .as_object()
        .and_then(|o| o.get("name"))
        .and_then(Value::as_str)
        .and_then(clean_value)
}

/// Parse a `PyPI` JSON response for one version.
pub(crate) fn parse_pypi(text: &str, version: &str) -> ReleaseInfo {
    let Some(value) = parse_json_value(text) else {
        return ReleaseInfo::default();
    };
    let mut info = ReleaseInfo::default();
    if let Some(obj) = value.get("info") {
        info.description = obj
            .get("summary")
            .and_then(Value::as_str)
            .and_then(clean_value);
        info.homepage = obj
            .get("home_page")
            .and_then(Value::as_str)
            .and_then(clean_value)
            .or_else(|| pypi_project_home(obj));
        info.publisher = obj
            .get("author")
            .and_then(Value::as_str)
            .and_then(clean_value)
            .or_else(|| {
                obj.get("author_email")
                    .and_then(Value::as_str)
                    .and_then(clean_value)
            });
    }
    let releases = value.get("releases").and_then(Value::as_object);
    // A version counts as yanked when any of its files is yanked.
    info.yanked = releases
        .and_then(|r| r.get(version))
        .and_then(Value::as_array)
        .is_some_and(|files| {
            files
                .iter()
                .any(|f| f.get("yanked").and_then(Value::as_bool) == Some(true))
        });
    info.release_date = releases
        .and_then(|r| r.get(version))
        .and_then(Value::as_array)
        .and_then(|files| {
            files.iter().find_map(|file| {
                file.get("upload_time_iso_8601")
                    .or_else(|| file.get("upload_time"))
                    .and_then(Value::as_str)
                    .and_then(normalize_date)
            })
        });
    info.created = releases
        .into_iter()
        .flat_map(|r| r.values())
        .filter_map(Value::as_array)
        .filter_map(|files| files.first())
        .filter_map(|file| {
            file.get("upload_time_iso_8601")
                .or_else(|| file.get("upload_time"))
                .and_then(Value::as_str)
        })
        .min()
        .and_then(normalize_date);
    info
}

fn pypi_project_home(obj: &Value) -> Option<String> {
    let urls = obj.get("project_urls")?.as_object()?;
    urls.iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("homepage"))
        .and_then(|(_, value)| value.as_str())
        .and_then(clean_value)
        .or_else(|| {
            urls.values()
                .filter_map(Value::as_str)
                .find_map(clean_value)
        })
}

pub(crate) use crate::base::util::normalize_date;

/// Days since 1970-01-01 for a civil date (UTC).
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(year);
    let month = i64::from(month);
    let day = i64::from(day);
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn today_days() -> Option<i64> {
    // Cached for the process: release ages are whole days and this runs per
    // package on every refresh. A run crossing midnight can be off by one
    // day until restart.
    static TODAY: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    let day = *TODAY.get_or_init(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(-1, |d| i64::try_from(d.as_secs() / 86_400).unwrap_or(-1))
    });
    (day >= 0).then_some(day)
}

/// True when a known release age is younger than the policy minimum.
/// Unknown release dates do not block an upgrade.
pub fn is_too_new(age_days: Option<i64>, min_days: u32) -> bool {
    min_days > 0 && age_days.is_some_and(|age| age < i64::from(min_days))
}

/// Number of days between a `YYYY-MM-DD` date and today (UTC).
pub fn days_old(ymd: &str) -> Option<i64> {
    let mut parts = ymd.split('-');
    let year = parts.next()?.parse::<i32>().ok()?;
    let month = parts.next()?.parse::<u32>().ok()?;
    let day = parts.next()?.parse::<u32>().ok()?;
    util::format_date(year, month, day)?;
    let today = today_days()?;
    Some((today - days_from_civil(year, month, day)).max(0))
}

#[cfg(test)]
mod tests {
    use super::{
        ReleaseInfo, days_from_civil, days_old, format_compact, has_release_info, is_too_new,
        lookup_items, normalize_date, nuget_leaf_urls, parse_cargo_info, parse_key_values,
        parse_npm_like, parse_nuget_deprecation, parse_pypi, parse_pypistats, scoop_info_bucket,
        today_days, xml_tag,
    };
    use crate::base::model::Package;
    use serde_json::Value;

    #[test]
    fn lookup_items_skip_empty_and_duplicates() {
        let pkg = |source: &str, id: &str, available: &str| Package {
            name: id.to_string(),
            id: id.to_string(),
            current: "1.0.0".to_string(),
            available: available.to_string(),
            source: source.to_string(),
            selected: false,
        };
        let items = lookup_items(vec![
            pkg("npm", "left-pad", "1.3.0"),
            pkg("npm", "left-pad", "1.3.0"),
            pkg("pip", "requests", ""),
            pkg("pnpm", "left-pad", "1.3.0"),
        ]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].source, "npm");
        assert_eq!(items[1].source, "pnpm");
    }

    #[test]
    fn normalizes_dates_from_managers() {
        assert_eq!(normalize_date("2026-12-22"), Some("2026-12-22".to_string()));
        assert_eq!(
            normalize_date("2026-12-22T10:11:12Z"),
            Some("2026-12-22".to_string())
        );
        assert_eq!(
            normalize_date("22/12/2026 10:11:12"),
            Some("2026-12-22".to_string())
        );
        assert_eq!(normalize_date("12/22/2026"), Some("2026-12-22".to_string()));
        assert_eq!(normalize_date("2026/12/22"), Some("2026-12-22".to_string()));
        assert_eq!(normalize_date("not a date"), None);
        assert_eq!(normalize_date("31/02/2026"), None);
    }

    #[test]
    fn counts_days_from_civil_dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(
            days_from_civil(2026, 12, 25) - days_from_civil(2026, 12, 22),
            3
        );
        assert_eq!(days_old("1970-01-01"), today_days());
    }

    #[test]
    fn applies_minimum_release_age_policy() {
        assert!(is_too_new(Some(6), 7));
        assert!(!is_too_new(Some(7), 7));
        assert!(!is_too_new(Some(1), 0));
        assert!(!is_too_new(None, 7));
    }

    #[test]
    fn parses_text_manager_metadata() {
        let winget = "Found Microsoft.PowerShell [Microsoft.PowerShell]\nPublisher: Microsoft Corporation\nDescription: PowerShell is a cross-platform task automation solution.\nHomepage: https://github.com/PowerShell/PowerShell\nRelease Date: 2026-12-18\n";
        let info = parse_key_values(winget);
        assert_eq!(info.release_date, Some("2026-12-18".to_string()));
        assert_eq!(info.publisher, Some("Microsoft Corporation".to_string()));
        assert_eq!(
            info.homepage,
            Some("https://github.com/PowerShell/PowerShell".to_string())
        );
        assert!(info.description.is_some());

        let choco = " Title: Useful Tool | Published: 19/12/2026 | Number of Downloads: 20185771 | Downloads for this version: 42\n Software Site: https://chocolatey.org/packages/foo\n Summary: A useful tool\n";
        let info = parse_key_values(choco);
        assert_eq!(info.release_date, Some("2026-12-19".to_string()));
        assert_eq!(info.downloads, Some("20.2M total".to_string()));
        assert_eq!(info.description, Some("A useful tool".to_string()));
        assert_eq!(
            info.homepage,
            Some("https://chocolatey.org/packages/foo".to_string())
        );

        let scoop = "Updated at : 20/12/2026 08:30:00\nDescription : Fast tool\nWebsite : https://example.com/tool\n";
        let info = parse_key_values(scoop);
        assert_eq!(info.release_date, Some("2026-12-20".to_string()));
        assert_eq!(info.description, Some("Fast tool".to_string()));
        assert_eq!(info.homepage, Some("https://example.com/tool".to_string()));
    }

    #[test]
    fn reads_scoop_info_bucket() {
        let text =
            "Name        : supabase\nSource      : main\nWebsite     : https://supabase.com\n";
        assert_eq!(scoop_info_bucket(text).as_deref(), Some("main"));
        assert_eq!(scoop_info_bucket("Name : x\n"), None);
        assert_eq!(scoop_info_bucket("Source :\n"), None);
    }

    #[test]
    fn parses_npm_like_metadata() {
        let npm = r#"[{"time":{"created":"2011-10-26T17:46:21.942Z","1.2.3":"2026-12-21T12:00:00Z"},"description":"A package","homepage":"https://example.com","author":{"name":"Jane"}}]"#;
        let info = parse_npm_like(npm, "1.2.3");
        assert_eq!(info.release_date, Some("2026-12-21".to_string()));
        assert_eq!(info.created, Some("2011-10-26".to_string()));
        assert_eq!(info.publisher, Some("Jane".to_string()));
        assert_eq!(info.description, Some("A package".to_string()));
        assert_eq!(info.homepage, Some("https://example.com".to_string()));

        let pnpm = r#"{"time":{"1.2.3":"2026-12-21T12:00:00Z"},"description":"A package","author":"John"}"#;
        let info = parse_npm_like(pnpm, "1.2.3");
        assert_eq!(info.publisher, Some("John".to_string()));
    }

    #[test]
    fn parses_cargo_metadata() {
        let value: Value = serde_json::from_str(
            r#"{"crate":{"downloads":20185771,"created_at":"2016-08-03T23:21:42Z","description":"Fast search","homepage":"https://example.com"},"versions":[{"num":"14.1.0","created_at":"2024-02-19T12:00:00Z"},{"num":"0.1.0","created_at":"2016-08-03T23:21:42Z"}]}"#,
        )
        .unwrap_or_default();
        let owners: Value =
            serde_json::from_str(r#"{"users":[{"name":"BurntSushi","login":"BurntSushi"}]}"#)
                .unwrap_or_default();
        let info = parse_cargo_info(&value, &owners, "14.1.0");
        assert_eq!(info.downloads, Some("20.2M total".to_string()));
        assert_eq!(info.created, Some("2016-08-03".to_string()));
        assert_eq!(info.release_date, Some("2024-02-19".to_string()));
        assert_eq!(info.publisher, Some("BurntSushi".to_string()));
    }

    #[test]
    fn finds_nuget_catalog_leaves() {
        let index: Value = serde_json::from_str(
            r#"{"items":[{"items":[{"catalogEntry":"https://api.nuget.org/v3/catalog0/data/1.0.0.json"},{"catalogEntry":"https://api.nuget.org/v3/catalog0/data/8.0.0.json"}]}]}"#,
        )
        .unwrap_or_default();
        let (first, target) = nuget_leaf_urls(&index, "8.0.0");
        assert_eq!(
            first.as_deref(),
            Some("https://api.nuget.org/v3/catalog0/data/1.0.0.json")
        );
        assert_eq!(
            target.as_deref(),
            Some("https://api.nuget.org/v3/catalog0/data/8.0.0.json")
        );
        assert_eq!(nuget_leaf_urls(&index, "9.9.9").1, None);
    }

    #[test]
    fn parses_pypi_metadata() {
        let pypi = r#"{"info":{"summary":"Requests","home_page":"https://requests.readthedocs.io","author":"Kenneth Reitz"},"releases":{"0.1.0":[{"upload_time_iso_8601":"2011-02-14T08:00:00Z"}],"2.32.0":[{"upload_time_iso_8601":"2026-12-20T09:00:00Z"}]}}"#;
        let info = parse_pypi(pypi, "2.32.0");
        assert_eq!(info.release_date, Some("2026-12-20".to_string()));
        assert_eq!(info.created, Some("2011-02-14".to_string()));
        assert_eq!(info.publisher, Some("Kenneth Reitz".to_string()));
        assert_eq!(info.description, Some("Requests".to_string()));
        assert_eq!(
            info.homepage,
            Some("https://requests.readthedocs.io".to_string())
        );
    }

    #[test]
    fn parses_deprecated_and_yanked_flags() {
        // npm: per-version deprecated message.
        let npm = r#"{"versions":{"1.2.3":{"deprecated":"Use other instead"},"2.0.0":{}},"time":{"1.2.3":"2026-12-21T12:00:00Z"}}"#;
        let info = parse_npm_like(npm, "1.2.3");
        assert_eq!(info.deprecated, Some("Use other instead".to_string()));
        assert!(!info.yanked);
        let info = parse_npm_like(npm, "2.0.0");
        assert_eq!(info.deprecated, None);

        // PyPI: any yanked file marks the version yanked.
        let pypi = r#"{"info":{},"releases":{"1.0.0":[{"yanked":true,"upload_time_iso_8601":"2026-01-01T00:00:00Z"}],"2.0.0":[{"yanked":false,"upload_time_iso_8601":"2026-02-01T00:00:00Z"}]}}"#;
        assert!(parse_pypi(pypi, "1.0.0").yanked);
        assert!(!parse_pypi(pypi, "2.0.0").yanked);

        // crates.io: yanked flag on the matched version object.
        let value: Value = serde_json::from_str(
            r#"{"crate":{"downloads":10},"versions":[{"num":"1.0.0","yanked":true,"created_at":"2026-01-01T00:00:00Z"},{"num":"2.0.0","yanked":false,"created_at":"2026-02-01T00:00:00Z"}]}"#,
        )
        .unwrap_or_default();
        let owners: Value = serde_json::from_str(r#"{"users":[]}"#).unwrap_or_default();
        assert!(parse_cargo_info(&value, &owners, "1.0.0").yanked);
        assert!(!parse_cargo_info(&value, &owners, "2.0.0").yanked);
    }

    #[test]
    fn parses_nuget_deprecation_shapes() {
        // Live catalog shape: message present.
        let with_message: Value = serde_json::from_str(
            r#"{"message":"This package has been deprecated","reasons":["Other","Legacy"]}"#,
        )
        .unwrap_or_default();
        assert_eq!(
            parse_nuget_deprecation(&with_message),
            Some("This package has been deprecated".to_string())
        );

        // Live catalog shape: reasons only, no message.
        let reasons_only: Value =
            serde_json::from_str(r#"{"reasons":["Legacy"]}"#).unwrap_or_default();
        assert_eq!(
            parse_nuget_deprecation(&reasons_only),
            Some("Deprecated on NuGet (Legacy)".to_string())
        );

        let empty: Value = serde_json::from_str("{}").unwrap_or_default();
        assert_eq!(
            parse_nuget_deprecation(&empty),
            Some("Deprecated on NuGet".to_string())
        );
        assert_eq!(parse_nuget_deprecation(&Value::Null), None);
    }

    #[test]
    fn flag_label_prefers_deprecated_and_flags_cache_themselves() {
        let both = ReleaseInfo {
            deprecated: Some("gone".to_string()),
            yanked: true,
            ..Default::default()
        };
        assert_eq!(both.flag_label(), Some("Deprecated"));
        assert!(has_release_info(&both));

        let yanked_only = ReleaseInfo {
            yanked: true,
            ..Default::default()
        };
        assert_eq!(yanked_only.flag_label(), Some("Yanked"));
        assert!(has_release_info(&yanked_only));

        let deprecated_only = ReleaseInfo {
            deprecated: Some("gone".to_string()),
            ..Default::default()
        };
        assert!(has_release_info(&deprecated_only));

        assert_eq!(ReleaseInfo::default().flag_label(), None);
        assert!(!has_release_info(&ReleaseInfo::default()));
    }

    #[test]
    fn formats_download_counts() {
        assert_eq!(format_compact(999), "999");
        assert_eq!(format_compact(12_345), "12.3K");
        assert_eq!(format_compact(1_234_567), "1.2M");
        assert_eq!(format_compact(20_185_771), "20.2M");
        assert_eq!(format_compact(2_018_577_100), "2.0B");
        let stats = r#"{"data":{"last_day":1,"last_month":33360119,"last_week":2}}"#;
        assert_eq!(parse_pypistats(stats), Some("33.4M/mo".to_string()));
        assert_eq!(parse_pypistats("not json"), None);
    }

    #[test]
    fn reads_chocolatey_feed_values() {
        let feed = r#"<entry><d:Created m:type="Edm.DateTime">2026-12-01T00:15:05.06</d:Created><d:DownloadCount m:type="Edm.Int32">20185771</d:DownloadCount></entry>"#;
        assert_eq!(
            xml_tag(feed, "d:Created").as_deref(),
            Some("2026-12-01T00:15:05.06")
        );
        assert_eq!(
            xml_tag(feed, "d:DownloadCount").as_deref(),
            Some("20185771")
        );
        assert_eq!(xml_tag(feed, "d:Missing"), None);
    }
}
