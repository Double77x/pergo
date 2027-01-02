//! VS Code-family extension management.
//!
//! The manager drives the editor CLI (`code --list-extensions`,
//! `--install-extension <publisher.name@version>`,
//! `--uninstall-extension`). There is no editor-side update command and no
//! latest-version lookup, so upgrades are resolved through the Marketplace
//! gallery query API (a POST with no GET equivalent), following the
//! installed-list-plus-latest pattern the cargo and dotnet managers use.
//!
//! The gallery filter types below were verified against the live API:
//! 8 = target product, 7 = full `publisher.name` extension name,
//! 10 = free-text search, 12 = exclude-with-flags (4096 = unpublished).
//! Query flags 914 ask for the latest version per platform plus statistics;
//! 402 asks for every version (the options version picker).

use crate::base::model::{InstalledItem, Package};
use crate::base::package_options::PackageOptions;
use crate::base::util;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, listing_output, map_parallel, pin_at,
    post_json, run_checked, validate_cli_value,
};
use crate::sources::release::{ReleaseInfo, format_compact};
use crate::sources::versions::{compare_versions, is_newer_version};
use serde_json::Value;
use std::cmp::Ordering;
use std::path::PathBuf;

/// Manager and source name for VS Code extensions.
pub const SOURCE: &str = "vscode";

const GALLERY_QUERY_URL: &str = "https://marketplace.visualstudio.com/_apis/public/gallery/extensionquery?api-version=3.0-preview.1";

/// Gallery target-product criterion value for VS Code extensions.
const TARGET_PRODUCT: &str = "Microsoft.VisualStudio.Code";

/// Gallery filter type: target product.
const FILTER_TARGET: u32 = 8;
/// Gallery filter type: full `publisher.name` extension name (exact match).
const FILTER_EXTENSION_NAME: u32 = 7;
/// Gallery filter type: free-text search.
const FILTER_SEARCH_TEXT: u32 = 10;
/// Gallery filter type: exclude extensions carrying these flags.
const FILTER_EXCLUDE_WITH_FLAGS: u32 = 12;
/// Exclude-with-flags value for unpublished extensions.
const EXCLUDE_UNPUBLISHED: &str = "4096";

/// Gallery flags: latest version only (per platform) plus statistics and
/// asset URIs.
const FLAGS_LATEST: u64 = 914;
/// Gallery flags: every version plus statistics and asset URIs.
const FLAGS_ALL_VERSIONS: u64 = 402;

/// Every extension folder of every supported editor on this machine:
/// user installs under the profile (`~/.vscode/extensions` and friends)
/// plus built-in extensions under each editor install folder. Used by the
/// GUI theme discovery; the manager itself reads only the one root its
/// program owns (see [`user_extensions_root`]).
pub fn editor_extension_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut add = |path: PathBuf| {
        if path.is_dir() && !roots.contains(&path) {
            roots.push(path);
        }
    };
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let home = PathBuf::from(home);
        for dir in [
            ".vscode/extensions",
            ".vscode-insiders/extensions",
            ".cursor/extensions",
            ".windsurf/extensions",
            ".vscode-oss/extensions",
        ] {
            add(home.join(dir));
        }
    }
    let install_names = [
        "Microsoft VS Code",
        "Microsoft VS Code Insiders",
        "Cursor",
        "Windsurf",
        "VSCodium",
    ];
    for base_env in ["LOCALAPPDATA", "PROGRAMFILES", "PROGRAMFILES(X86)"] {
        let Some(base) = std::env::var_os(base_env) else {
            continue;
        };
        let base = PathBuf::from(base);
        let parent = if base_env == "LOCALAPPDATA" {
            base.join("Programs")
        } else {
            base
        };
        for name in install_names {
            let install = parent.join(name);
            let direct = install.join("resources").join("app").join("extensions");
            if direct.is_dir() {
                add(direct);
                continue;
            }
            // Newer builds keep the app in a version folder.
            let Ok(entries) = std::fs::read_dir(&install) else {
                continue;
            };
            for entry in entries.flatten() {
                let candidate = entry
                    .path()
                    .join("resources")
                    .join("app")
                    .join("extensions");
                if candidate.is_dir() {
                    add(candidate);
                    break;
                }
            }
        }
    }
    roots
}

/// The user extensions folder one editor program installs into
/// (`code` → `~/.vscode/extensions`). `None` for unknown programs.
pub fn user_extensions_root(program: &str) -> Option<PathBuf> {
    let dir = match program {
        "code" => ".vscode/extensions",
        "code-insiders" => ".vscode-insiders/extensions",
        "cursor" => ".cursor/extensions",
        "windsurf" => ".windsurf/extensions",
        "codium" | "vscodium" => ".vscode-oss/extensions",
        _ => return None,
    };
    util::env_path("USERPROFILE").map(|home| home.join(dir))
}

/// Display name for an editor program, for Installed rows.
fn program_label(program: &str) -> &'static str {
    match program {
        "code-insiders" => "VS Code Insiders",
        "cursor" => "Cursor",
        "windsurf" => "Windsurf",
        "codium" | "vscodium" => "VSCodium",
        _ => "VS Code",
    }
}

/// One Marketplace search hit, as the Install catalog needs it.
#[derive(Clone, Debug, Default)]
pub(crate) struct MarketplaceHit {
    /// Full `publisher.name` extension id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Publisher display name (or id when unknown).
    pub publisher: String,
    /// Short description.
    pub description: String,
    /// Latest version string (first platform entry; display only).
    pub version: String,
    /// Publish date of that version, `YYYY-MM-DD`.
    pub release_date: String,
    /// Download count text, for example `73.8M total`.
    pub downloads: String,
}

/// Build one gallery query request body. Pure; tested without network.
fn query_body(criteria: &[(u32, &str)], flags: u64, page_size: u32) -> String {
    let criteria: Vec<Value> = criteria
        .iter()
        .map(
            |(filter_type, value)| serde_json::json!({ "filterType": filter_type, "value": value }),
        )
        .collect();
    serde_json::json!({
        "filters": [{
            "criteria": criteria,
            "direction": 2,
            "pageSize": page_size,
            "pageNumber": 1,
            "sortBy": 0,
            "sortOrder": 2,
            "pagingDirection": 2
        }],
        "assetTypes": [],
        "flags": flags
    })
    .to_string()
}

/// Run one gallery query and return its extension objects.
fn gallery_query(criteria: &[(u32, &str)], flags: u64, page_size: u32) -> Option<Vec<Value>> {
    let body = query_body(criteria, flags, page_size);
    let value = post_json(
        GALLERY_QUERY_URL,
        &body,
        &[("Accept", "application/json;api-version=3.0-preview.1")],
    )?;
    let extensions = value
        .get("results")?
        .as_array()?
        .first()?
        .get("extensions")?
        .as_array()?;
    Some(extensions.clone())
}

/// `{publisher}.{name}` id of one gallery extension object.
fn extension_id(ext: &Value) -> Option<String> {
    let publisher = ext.get("publisher")?.get("publisherName")?.as_str()?.trim();
    let name = ext.get("extensionName")?.as_str()?.trim();
    if publisher.is_empty() || name.is_empty() {
        return None;
    }
    Some(format!("{publisher}.{name}"))
}

/// Total install count from an extension object's statistics.
fn install_count(ext: &Value) -> Option<u64> {
    ext.get("statistics")?
        .as_array()?
        .iter()
        .find(|s| s.get("statisticName").and_then(Value::as_str) == Some("install"))
        .and_then(|s| s.get("value"))
        .and_then(Value::as_u64)
        .or_else(|| {
            ext.get("statistics")?
                .as_array()?
                .iter()
                .find(|s| s.get("statisticName").and_then(Value::as_str) == Some("install"))
                .and_then(|s| s.get("value"))
                .and_then(Value::as_f64)
                .map(|v| v as u64)
        })
}

/// Version entries of one extension object.
fn version_entries(ext: &Value) -> &[Value] {
    ext.get("versions")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn version_str(entry: &Value) -> Option<&str> {
    entry.get("version").and_then(Value::as_str)
}

/// True when a version entry is a prerelease build: its version string
/// carries a `-` suffix or its flags include `preview`.
fn entry_is_prerelease(entry: &Value) -> bool {
    let flagged = entry
        .get("flags")
        .and_then(Value::as_str)
        .is_some_and(|flags| flags.split(',').any(|f| f.trim() == "preview"));
    flagged || version_str(entry).is_some_and(|v| v.split('+').next().unwrap_or(v).contains('-'))
}

/// Platform preference rank for one version entry on this machine:
/// universal (no platform) first, then the matching Windows platform,
/// then other Windows platforms, then everything else.
fn platform_rank(entry: &Value) -> u8 {
    match entry.get("targetPlatform").and_then(Value::as_str) {
        None | Some("") => 0,
        Some("win32-x64") if cfg!(target_arch = "x86_64") => 1,
        Some("win32-arm64") if cfg!(target_arch = "aarch64") => 1,
        Some(platform) if platform.starts_with("win32") => 2,
        Some(_) => 3,
    }
}

/// Best downloadable version entry: lowest platform rank, then highest
/// version. Prerelease entries are skipped unless `current` is itself a
/// prerelease. Entries with no Windows/universal build report `None`
/// through the rank check in the caller-visible helper below.
fn pick_version<'a>(versions: &'a [Value], current: Option<&str>) -> Option<&'a Value> {
    let keep_prerelease = current.is_some_and(|v| v.split('+').next().unwrap_or(v).contains('-'));
    let mut best: Option<&Value> = None;
    for entry in versions {
        let Some(version) = version_str(entry) else {
            continue;
        };
        if version.trim().is_empty() || (!keep_prerelease && entry_is_prerelease(entry)) {
            continue;
        }
        let better = match best {
            None => true,
            Some(current_best) => {
                let rank = platform_rank(entry);
                let best_rank = platform_rank(current_best);
                rank < best_rank
                    || (rank == best_rank
                        && compare_versions(version, version_str(current_best).unwrap_or(""))
                            == Ordering::Greater)
            }
        };
        if better {
            best = Some(entry);
        }
    }
    best.filter(|entry| platform_rank(entry) <= 2)
}

/// The exact-match extension object for `publisher.name`, if the gallery
/// returns one.
fn extension_by_id(id: &str, flags: u64) -> Option<Value> {
    let extensions = gallery_query(
        &[
            (FILTER_TARGET, TARGET_PRODUCT),
            (FILTER_EXTENSION_NAME, id),
            (FILTER_EXCLUDE_WITH_FLAGS, EXCLUDE_UNPUBLISHED),
        ],
        flags,
        1,
    )?;
    extensions
        .into_iter()
        .find(|ext| extension_id(ext).is_some_and(|found| found.eq_ignore_ascii_case(id)))
}

/// Latest downloadable version of one extension for this machine.
/// Prereleases are offered only when `current` is one.
pub(crate) fn latest_version(id: &str, current: &str) -> Option<String> {
    let ext = extension_by_id(id, FLAGS_LATEST)?;
    let entry = pick_version(version_entries(&ext), Some(current))?;
    version_str(entry).map(str::to_string)
}

/// Every published version of one extension, newest-first input order
/// from the gallery (the caller sorts and caps). `None` when the gallery
/// could not be reached; `Some(vec![])` when the extension is unknown.
pub(crate) fn marketplace_versions(id: &str) -> Option<Vec<String>> {
    let ext = extension_by_id(id, FLAGS_ALL_VERSIONS)?;
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for entry in version_entries(&ext) {
        if let Some(version) = version_str(entry)
            && seen.insert(version.to_string())
        {
            out.push(version.to_string());
        }
    }
    Some(out)
}

/// Parse a gallery date. The gallery formats dates US-style
/// (`MM/DD/YYYY HH:MM:SS`), unlike `util::normalize_date`'s DD/MM default
/// for ambiguous slash dates, so it needs its own parser.
fn gallery_date(raw: &str) -> Option<String> {
    let token = raw.split_whitespace().next()?;
    let mut parts = token.split('/');
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    let year: i32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    util::format_date(year, month, day)
}

/// One search hit from a gallery extension object.
fn hit_from(ext: &Value) -> Option<MarketplaceHit> {
    let id = extension_id(ext)?;
    let name = ext
        .get("displayName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            ext.get("extensionName")
                .and_then(Value::as_str)
                .unwrap_or(&id)
        })
        .to_string();
    let publisher_obj = ext.get("publisher");
    let publisher = publisher_obj
        .and_then(|p| p.get("displayName"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            publisher_obj
                .and_then(|p| p.get("publisherName"))
                .and_then(Value::as_str)
        })
        .unwrap_or_default()
        .to_string();
    let first = version_entries(ext).first();
    Some(MarketplaceHit {
        id,
        name,
        publisher,
        description: ext
            .get("shortDescription")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
        version: first.and_then(version_str).unwrap_or_default().to_string(),
        release_date: first
            .and_then(|v| v.get("lastUpdated"))
            .and_then(Value::as_str)
            .and_then(gallery_date)
            .unwrap_or_default(),
        downloads: install_count(ext)
            .map_or_else(String::new, |n| format!("{} total", format_compact(n))),
    })
}

/// Search the Marketplace for VS Code extensions. `None` when the gallery
/// could not be reached.
pub(crate) fn search_marketplace(query: &str) -> Option<Vec<MarketplaceHit>> {
    let extensions = gallery_query(
        &[
            (FILTER_TARGET, TARGET_PRODUCT),
            (FILTER_SEARCH_TEXT, query),
            (FILTER_EXCLUDE_WITH_FLAGS, EXCLUDE_UNPUBLISHED),
        ],
        FLAGS_LATEST,
        25,
    )?;
    Some(extensions.iter().filter_map(hit_from).collect::<Vec<_>>())
}

/// Trimmed non-empty text, gallery-style.
fn clean_opt(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

/// Release metadata for one extension object (pure; network-free tests
/// feed canned gallery JSON through here).
fn info_from(ext: &Value, available: &str) -> ReleaseInfo {
    let publisher = ext
        .get("publisher")
        .and_then(|p| p.get("displayName"))
        .and_then(Value::as_str)
        .and_then(|s| clean_opt(Some(s)))
        .or_else(|| {
            clean_opt(
                ext.get("publisher")
                    .and_then(|p| p.get("publisherName"))
                    .and_then(Value::as_str),
            )
        });
    let mut info = ReleaseInfo {
        publisher,
        homepage: None,
        description: clean_opt(ext.get("shortDescription").and_then(Value::as_str)),
        downloads: install_count(ext).map(|n| format!("{} total", format_compact(n))),
        created: ext
            .get("publishedDate")
            .and_then(Value::as_str)
            .and_then(gallery_date),
        ..ReleaseInfo::default()
    };
    let versions = version_entries(ext);
    let entry = pick_version(versions, Some(available)).or_else(|| versions.first());
    info.release_date = entry
        .and_then(|v| v.get("lastUpdated"))
        .and_then(Value::as_str)
        .and_then(gallery_date);
    info
}

/// Release metadata for one extension by `publisher.name` id.
pub(crate) fn extension_info(id: &str, available: &str) -> ReleaseInfo {
    match extension_by_id(id, FLAGS_LATEST) {
        Some(ext) => info_from(&ext, available),
        None => ReleaseInfo::default(),
    }
}

/// Parse `code --list-extensions --show-versions` output: one
/// `publisher.name@version` per line. Non-matching lines (warnings,
/// progress text) are skipped; built-in extensions never appear here.
fn parse_installed_list(text: &str) -> Vec<Package> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((id, version)) = line.rsplit_once('@') else {
            continue;
        };
        let version = version.trim();
        let id = id.trim();
        let id_ok = id.contains('.')
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        if !id_ok || version.is_empty() || version.chars().any(char::is_whitespace) {
            continue;
        }
        out.push(Package {
            name: id.to_string(),
            id: id.to_string(),
            current: version.to_string(),
            available: String::new(),
            source: SOURCE.to_string(),
            selected: false,
        });
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

fn spec_with(pkg: &Package, opts: &PackageOptions) -> String {
    let version = opts.version.as_deref().unwrap_or(&pkg.available);
    pin_at(&pkg.id, version)
}

/// `code --install-extension <id@version>` plus saved extra arguments.
pub(super) fn build_install_args(
    pkg: &Package,
    opts: &PackageOptions,
    upgrade: bool,
) -> Vec<String> {
    let extra = if upgrade {
        &opts.update_args
    } else {
        &opts.install_args
    };
    let mut args = vec!["--install-extension".to_string(), spec_with(pkg, opts)];
    args.extend(extra.iter().cloned());
    args
}

/// `code --uninstall-extension <id>` plus saved extra arguments.
pub(super) fn build_uninstall_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec!["--uninstall-extension".to_string(), pkg.id.clone()];
    args.extend(opts.uninstall_args.iter().cloned());
    args
}

fn validate_vscode_package(pkg: &Package, opts: &PackageOptions) -> Result<(), String> {
    validate_cli_value("extension id", &pkg.id)?;
    if let Some(version) = opts.version.as_deref() {
        validate_cli_value("version", version)?;
    }
    Ok(())
}

/// Folder of one installed extension under its editor's user root:
/// `<publisher.name>-<version>`, matched case-insensitively, with a
/// prefix scan as fallback for folders carrying extra suffixes.
fn extension_dir(program: &str, id: &str, version: &str) -> Option<PathBuf> {
    let root = user_extensions_root(program)?;
    if let Some(dir) = super::metadata::find_dir_ci(&root, &format!("{id}-{version}")) {
        return Some(dir);
    }
    let prefix = format!("{id}-").to_ascii_lowercase();
    let entries = std::fs::read_dir(&root).ok()?;
    entries.flatten().find_map(|entry| {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        (name.starts_with(&prefix) && entry.path().is_dir()).then(|| entry.path())
    })
}

/// VS Code extension manager for one editor program (`code` today; the
/// program field lets Cursor/Windsurf sources follow the same shape).
pub struct VsCode {
    program: &'static str,
}

impl VsCode {
    /// Manager for one editor program name.
    pub const fn new(program: &'static str) -> Self {
        Self { program }
    }
}

impl PackageManager for VsCode {
    fn name(&self) -> &'static str {
        SOURCE
    }

    fn is_available(&self) -> bool {
        command(self.program)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }

    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command(self.program);
        cmd.args(["--list-extensions", "--show-versions"]);
        let out = listing_output(&mut cmd, LIST_TIMEOUT, &[])?;
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(parse_installed_list(&text))
    }

    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        let program = self.program;
        Ok(self
            .list_installed()?
            .iter()
            .map(|pkg| {
                let uninstall = format!("{program} --uninstall-extension {}", pkg.id);
                let mut item = super::metadata::base_item(pkg, program_label(program), uninstall);
                if let Some(dir) = extension_dir(program, &pkg.id, &pkg.current) {
                    super::metadata::enrich_editor(&mut item, &dir);
                }
                item
            })
            .collect())
    }

    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let installed = self.list_installed()?;
        let latests = map_parallel(&installed, |pkg| latest_version(&pkg.id, &pkg.current));
        let mut out = Vec::new();
        for (pkg, latest) in installed.into_iter().zip(latests) {
            let Some(latest) = latest else { continue };
            if !is_newer_version(&pkg.current, &latest) {
                continue;
            }
            out.push(Package {
                available: latest,
                ..pkg
            });
        }
        Ok(out)
    }

    fn clear_cache(&self, _out: &mut dyn FnMut(String)) -> Result<bool, String> {
        // The editor CLI has no cache-clear command; nothing to clear.
        Ok(false)
    }

    fn capabilities(&self) -> Capabilities {
        super::js_capabilities()
    }

    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        self.install_with(pkg, &PackageOptions::default(), out)
    }

    fn install_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        validate_vscode_package(pkg, opts)?;
        let mut cmd = command(self.program);
        cmd.args(build_install_args(pkg, opts, false));
        run_checked(&mut cmd, out)
    }

    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        validate_vscode_package(pkg, opts)?;
        let mut cmd = command(self.program);
        cmd.args(build_install_args(pkg, opts, true));
        run_checked(&mut cmd, out)
    }

    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        self.uninstall_with(pkg, &PackageOptions::default(), out)
    }

    fn uninstall_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        validate_vscode_package(pkg, opts)?;
        let mut cmd = command(self.program);
        cmd.args(build_uninstall_args(pkg, opts));
        run_checked(&mut cmd, out)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FLAGS_ALL_VERSIONS, FLAGS_LATEST, build_install_args, build_uninstall_args, hit_from,
        info_from, parse_installed_list, pick_version, query_body, version_str,
    };
    use crate::base::model::Package;
    use crate::base::package_options::PackageOptions;
    use serde_json::Value;

    fn sample_ext() -> Value {
        serde_json::json!({
            "publisher": { "publisherName": "esbenp", "displayName": "Prettier" },
            "extensionName": "prettier-vscode",
            "displayName": "Prettier - Code formatter",
            "shortDescription": "Code formatter using prettier",
            "publishedDate": "01/10/2017 19:52:02",
            "versions": [
                { "version": "12.4.0", "targetPlatform": "", "flags": "validated", "lastUpdated": "03/16/2026 19:18:07" },
                { "version": "12.3.0", "targetPlatform": "", "flags": "validated", "lastUpdated": "02/01/2026 10:00:00" }
            ],
            "statistics": [
                { "statisticName": "install", "value": 73_802_223 },
                { "statisticName": "averagerating", "value": 3.5 }
            ]
        })
    }

    #[test]
    fn parses_installed_extension_lines() {
        let text = "esbenp.prettier-vscode@12.4.0\nms-vscode.vscode-json@1.0.0\nwarning: something happened\nno-version-here\nbad id@1.0\n";
        let pkgs = parse_installed_list(text);
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].id, "esbenp.prettier-vscode");
        assert_eq!(pkgs[0].current, "12.4.0");
        assert_eq!(pkgs[0].source, "vscode");
    }

    #[test]
    fn install_specs_pin_exact_versions() {
        let pkg = Package {
            name: "Prettier".to_string(),
            id: "esbenp.prettier-vscode".to_string(),
            current: String::new(),
            available: "12.4.0".to_string(),
            source: "vscode".to_string(),
            selected: false,
        };
        assert_eq!(
            build_install_args(&pkg, &PackageOptions::default(), false),
            vec!["--install-extension", "esbenp.prettier-vscode@12.4.0"]
        );
        let bare = Package {
            available: String::new(),
            ..pkg.clone()
        };
        assert_eq!(
            build_install_args(&bare, &PackageOptions::default(), false),
            vec!["--install-extension", "esbenp.prettier-vscode"]
        );
        let pinned = PackageOptions {
            version: Some("9.0.0".to_string()),
            update_args: vec!["--force".to_string()],
            ..PackageOptions::default()
        };
        assert_eq!(
            build_install_args(&pkg, &pinned, true),
            vec![
                "--install-extension",
                "esbenp.prettier-vscode@9.0.0",
                "--force"
            ]
        );
        assert_eq!(
            build_uninstall_args(&pkg, &PackageOptions::default()),
            vec!["--uninstall-extension", "esbenp.prettier-vscode"]
        );
    }

    #[test]
    fn query_body_uses_verified_filter_types_and_flags() {
        let body = query_body(
            &[
                (8, "Microsoft.VisualStudio.Code"),
                (7, "esbenp.prettier-vscode"),
            ],
            FLAGS_LATEST,
            1,
        );
        let value: Value = serde_json::from_str(&body).unwrap_or_default();
        let criteria = value["filters"][0]["criteria"].clone();
        assert_eq!(criteria[0]["filterType"], 8);
        assert_eq!(criteria[0]["value"], "Microsoft.VisualStudio.Code");
        assert_eq!(criteria[1]["filterType"], 7);
        assert_eq!(criteria[1]["value"], "esbenp.prettier-vscode");
        assert_eq!(value["flags"], FLAGS_LATEST);
        assert_eq!(value["flags"], 914);
        assert_ne!(FLAGS_ALL_VERSIONS, FLAGS_LATEST);
    }

    #[test]
    fn pick_version_prefers_windows_and_skips_prereleases() {
        let versions: Vec<Value> = serde_json::json!([
            { "version": "0.4.3176", "targetPlatform": "darwin-arm64", "flags": "validated" },
            { "version": "0.4.3176", "targetPlatform": "win32-x64", "flags": "validated" },
            { "version": "0.5.0-beta.1", "targetPlatform": "win32-x64", "flags": "validated" },
            { "version": "0.5.0", "targetPlatform": "win32-x64", "flags": "preview" }
        ])
        .as_array()
        .cloned()
        .unwrap_or_default();
        let picked = pick_version(&versions, Some("0.4.0"));
        assert_eq!(
            picked.and_then(version_str),
            Some("0.4.3176"),
            "stable win32 build beats prerelease and other platforms"
        );
        let picked = pick_version(&versions, Some("0.5.0-beta.0"));
        assert_eq!(
            picked.and_then(version_str),
            Some("0.5.0"),
            "prerelease current keeps prerelease candidates, highest first"
        );

        let mac_only: Vec<Value> = serde_json::json!([
            { "version": "1.0.0", "targetPlatform": "darwin-arm64", "flags": "validated" }
        ])
        .as_array()
        .cloned()
        .unwrap_or_default();
        assert!(pick_version(&mac_only, Some("0.9.0")).is_none());
    }

    #[test]
    fn parses_marketplace_hit_and_info() {
        let ext = sample_ext();
        let hit = hit_from(&ext);
        let Some(hit) = hit else {
            panic!("sample extension must parse as a hit");
        };
        assert_eq!(hit.id, "esbenp.prettier-vscode");
        assert_eq!(hit.name, "Prettier - Code formatter");
        assert_eq!(hit.publisher, "Prettier");
        assert_eq!(hit.version, "12.4.0");
        assert_eq!(hit.release_date, "2026-03-16");
        assert_eq!(hit.downloads, "73.8M total");

        let info = info_from(&ext, "12.4.0");
        assert_eq!(info.publisher, Some("Prettier".to_string()));
        assert_eq!(info.created, Some("2017-01-10".to_string()));
        assert_eq!(info.release_date, Some("2026-03-16".to_string()));
        assert_eq!(info.downloads, Some("73.8M total".to_string()));
        assert_eq!(
            info.description,
            Some("Code formatter using prettier".to_string())
        );
    }
}
