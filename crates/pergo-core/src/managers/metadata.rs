//! Metadata helpers that fill Installed details for package manager rows.

use crate::base::model::{InstalledItem, Package};
use crate::base::util;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Base Installed row with an installer name and uninstall command.
pub(super) fn base_item(
    pkg: &Package,
    installer: &str,
    uninstall_command: String,
) -> InstalledItem {
    let mut item = InstalledItem::from_package(pkg);
    item.installer = installer.to_string();
    item.uninstall_command = uninstall_command;
    item
}

/// Short single-line metadata text.
pub(super) fn clean_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(512));
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.chars().count() > 300 {
            break;
        }
    }
    if out.chars().count() > 300 {
        let short: String = out.chars().take(297).collect();
        format!("{short}...")
    } else {
        out
    }
}

/// Website URL when it looks like a link.
pub(super) fn clean_url(text: &str) -> String {
    let value = text.trim().trim_start_matches("git+");
    if value.starts_with("http://") || value.starts_with("https://") {
        value.to_string()
    } else {
        String::new()
    }
}

fn date_label(time: SystemTime) -> String {
    let Ok(delta) = time.duration_since(UNIX_EPOCH) else {
        return String::new();
    };
    util::timestamp_label(delta.as_secs())
        .split(' ')
        .next()
        .unwrap_or("")
        .to_string()
}

/// Install date from a folder's creation time (date only).
pub(super) fn folder_date(path: &Path) -> String {
    let Ok(meta) = std::fs::metadata(path) else {
        return String::new();
    };
    meta.created()
        .or_else(|_| meta.modified())
        .map_or_else(|_| String::new(), date_label)
}

/// Lowercased user-profile bases, read from the environment once per process.
fn scope_bases() -> &'static [String] {
    static BASES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    BASES.get_or_init(|| {
        ["USERPROFILE", "LOCALAPPDATA", "APPDATA"]
            .iter()
            .filter_map(|var| util::env_path(var))
            .map(|base| base.to_string_lossy().to_ascii_lowercase())
            .filter(|base| !base.is_empty())
            .collect()
    })
}

/// "Current user" when a path is under the user profile, else "All users".
pub(super) fn scope_for_path(path: &Path) -> String {
    if path.as_os_str().is_empty() {
        return String::new();
    }
    let text = path.to_string_lossy().to_ascii_lowercase();
    if scope_bases()
        .iter()
        .any(|base| text.starts_with(base.as_str()))
    {
        return "Current user".to_string();
    }
    "All users".to_string()
}

/// Fill location, scope and install date from a folder. Size is not walked
/// here: the GUI fills it asynchronously after the scan (see
/// `workers::spawn_size_fill`).
pub(super) fn apply_folder(item: &mut InstalledItem, dir: &Path) {
    item.install_location = dir.to_string_lossy().into_owned();
    item.scope = scope_for_path(dir);
    item.install_date = folder_date(dir);
}

/// Find a child folder by name, ignoring case.
pub(super) fn find_dir_ci(parent: &Path, name: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(parent).ok()?;
    entries.flatten().find_map(|entry| {
        let matches = entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(name);
        (matches && entry.path().is_dir()).then(|| entry.path())
    })
}

/// Text inside a simple XML tag, ignoring tag-name case.
fn xml_tag(text: &str, tag: &str) -> String {
    let open = format!("<{tag}>");
    let Some(start) = util::find_ascii_ci(text, &open) else {
        return String::new();
    };
    let after = start + open.len();
    let close = format!("</{tag}>");
    let Some(end) = util::find_ascii_ci(&text[after..], &close) else {
        return String::new();
    };
    text[after..after + end].trim().to_string()
}

/// Name part of an npm author string, without email or URL.
fn author_name(text: &str) -> String {
    let mut out = String::new();
    let mut depth = 0i32;
    for ch in text.chars() {
        match ch {
            '<' | '(' => depth += 1,
            '>' | ')' => depth = (depth - 1).max(0),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    clean_text(&out)
}

/// The fields of package.json this loader needs; everything else is skipped
/// without building a DOM.
#[derive(serde::Deserialize)]
struct PackageJsonMeta {
    author: Option<PackageAuthor>,
    homepage: Option<String>,
    repository: Option<PackageRepository>,
    description: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum PackageAuthor {
    Text(String),
    Obj { name: Option<String> },
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum PackageRepository {
    Text(String),
    Obj { url: Option<String> },
}

/// Publisher, website and description from an npm-style package.json.
pub(super) fn package_json_meta(dir: &Path) -> (String, String, String) {
    let empty = (String::new(), String::new(), String::new());
    let Ok(text) = std::fs::read_to_string(dir.join("package.json")) else {
        return empty;
    };
    let Ok(value) = serde_json::from_str::<PackageJsonMeta>(&text) else {
        return empty;
    };
    let publisher = match value.author {
        Some(PackageAuthor::Text(text)) => author_name(&text),
        Some(PackageAuthor::Obj { name }) => name.map_or_else(String::new, |n| clean_text(&n)),
        None => String::new(),
    };
    let mut website = value.homepage.map_or_else(String::new, |h| clean_url(&h));
    if website.is_empty() {
        website = match value.repository {
            Some(PackageRepository::Text(text)) => clean_url(&text),
            Some(PackageRepository::Obj { url }) => url.map_or_else(String::new, |u| clean_url(&u)),
            None => String::new(),
        };
    }
    let comment = value
        .description
        .map_or_else(String::new, |d| clean_text(&d));
    (publisher, website, comment)
}

/// Fill details for one global npm or pnpm package folder.
pub(super) fn enrich_node(item: &mut InstalledItem, dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    apply_folder(item, dir);
    let (publisher, website, comment) = package_json_meta(dir);
    if !publisher.is_empty() {
        item.publisher = publisher;
    }
    if !website.is_empty() {
        item.website = website;
    }
    if !comment.is_empty() {
        item.comment = comment;
    }
}

/// The fields of an editor extension's `package.json` this loader needs.
#[derive(serde::Deserialize)]
struct EditorPackageJson {
    publisher: Option<String>,
    name: Option<String>,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
    description: Option<String>,
    homepage: Option<String>,
    repository: Option<PackageRepository>,
}

/// Localized strings from an extension's `package.nls.json`, keyed by the
/// `%key%` an extension may use for its name and description.
fn editor_nls(dir: &Path) -> HashMap<String, String> {
    let Ok(text) = std::fs::read_to_string(dir.join("package.nls.json")) else {
        return HashMap::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return HashMap::new();
    };
    value.as_object().map_or_else(HashMap::new, |obj| {
        obj.iter()
            .filter_map(|(key, value)| value.as_str().map(|text| (key.clone(), text.to_string())))
            .collect()
    })
}

fn localize_editor<'a>(text: &'a str, nls: &'a HashMap<String, String>) -> &'a str {
    let Some(key) = text
        .strip_prefix('%')
        .and_then(|rest| rest.strip_suffix('%'))
    else {
        return text;
    };
    nls.get(key).map_or(text, String::as_str)
}

/// Fill details for one editor extension folder (VS Code family): display
/// name, publisher, website and description from its `package.json`.
pub(super) fn enrich_editor(item: &mut InstalledItem, dir: &Path) {
    if !dir.is_dir() {
        return;
    }
    apply_folder(item, dir);
    let Ok(text) = std::fs::read_to_string(dir.join("package.json")) else {
        return;
    };
    let Ok(value) = serde_json::from_str::<EditorPackageJson>(&text) else {
        return;
    };
    let nls = editor_nls(dir);
    let display = value
        .display_name
        .as_deref()
        .map(|text| localize_editor(text, &nls))
        .or_else(|| {
            value
                .name
                .as_deref()
                .map(|text| localize_editor(text, &nls))
        });
    if let Some(display) = display.map(clean_text).filter(|s| !s.is_empty()) {
        item.name = display;
    }
    if let Some(publisher) = value
        .publisher
        .as_deref()
        .map(clean_text)
        .filter(|s| !s.is_empty())
    {
        item.publisher = publisher;
    }
    let mut website = value
        .homepage
        .as_deref()
        .map_or_else(String::new, clean_url);
    if website.is_empty() {
        website = match value.repository {
            Some(PackageRepository::Text(text)) => clean_url(&text),
            Some(PackageRepository::Obj { url }) => url.map_or_else(String::new, |u| clean_url(&u)),
            None => String::new(),
        };
    }
    if !website.is_empty() {
        item.website = website;
    }
    if let Some(comment) = value
        .description
        .as_deref()
        .map(|text| localize_editor(text, &nls))
        .map(clean_text)
        .filter(|s| !s.is_empty())
    {
        item.comment = comment;
    }
}

/// Global `node_modules` folder for npm or pnpm.
pub(super) fn node_global_root(manager: &str) -> Option<PathBuf> {
    let out = super::command(manager).args(["root", "-g"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then(|| PathBuf::from(text))
}

fn add_site_dir(out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>, path: PathBuf) {
    if path.is_dir() && seen.insert(path.clone()) {
        out.push(path);
    }
}

fn venv_site_dirs(root: &Path, out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>) {
    add_site_dir(out, seen, root.join("Lib").join("site-packages"));
    for site in util::expand_glob(&root.join("lib").join("python*").join("site-packages")) {
        add_site_dir(out, seen, site);
    }
}

/// Candidate Python site-packages folders, from the pip path, envs and Python.
pub(super) fn python_site_dirs(extra: Option<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(dir) = extra {
        add_site_dir(&mut out, &mut seen, dir);
    }
    for var in ["VIRTUAL_ENV", "CONDA_PREFIX", "UV_PROJECT_ENVIRONMENT"] {
        if let Some(root) = util::env_path(var) {
            venv_site_dirs(&root, &mut out, &mut seen);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        venv_site_dirs(&cwd.join(".venv"), &mut out, &mut seen);
    }
    if let Ok(output) = super::command("python")
        .args([
            "-c",
            "import site; print('\\n'.join(site.getsitepackages() + [site.getusersitepackages()]))",
        ])
        .output()
        && output.status.success()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let line = line.trim();
            if !line.is_empty() {
                add_site_dir(&mut out, &mut seen, PathBuf::from(line));
            }
        }
    }
    out
}

fn norm_py(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '-' | '.' => '_',
            _ => c.to_ascii_lowercase(),
        })
        .collect()
}

fn dist_info_matches(stem: &str, target: &str, version: &str) -> bool {
    let target = norm_py(target);
    for (idx, ch) in stem.char_indices() {
        if ch != '-' {
            continue;
        }
        if norm_py(&stem[..idx]) != target {
            continue;
        }
        let ver = &stem[idx + 1..];
        if version.is_empty() || ver == version || ver.starts_with(&format!("{version}-")) {
            return true;
        }
    }
    !version.is_empty() && norm_py(stem) == target
}

fn python_headers(text: &str) -> (String, String, String, String, String) {
    let (mut summary, mut author, mut email, mut home, mut project) = (
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
    );
    for line in text.lines() {
        if line.trim().is_empty() {
            break;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        let key = key.trim();
        if key.eq_ignore_ascii_case("summary") {
            summary = value.to_string();
        } else if key.eq_ignore_ascii_case("author") {
            author = value.to_string();
        } else if key.eq_ignore_ascii_case("author-email") {
            email = value.to_string();
        } else if key.eq_ignore_ascii_case("home-page") {
            home = value.to_string();
        } else if key.eq_ignore_ascii_case("project-url") && project.is_empty() {
            project = value
                .split_once(',')
                .map_or_else(|| value.to_string(), |(_, url)| url.trim().to_string());
        }
    }
    (summary, author, email, home, project)
}

/// Module folder or file named in a dist-info `top_level.txt` file.
fn python_top_level(site: &Path, meta: &Path) -> Option<PathBuf> {
    if !meta.is_dir() {
        return None;
    }
    let text = std::fs::read_to_string(meta.join("top_level.txt")).ok()?;
    for line in text.lines() {
        let name = line.trim();
        if name.is_empty() {
            continue;
        }
        let dir = site.join(name);
        if dir.is_dir() {
            return Some(dir);
        }
        let file = site.join(format!("{name}.py"));
        if file.is_file() {
            return Some(file);
        }
    }
    None
}

fn apply_python_match(item: &mut InstalledItem, site: &Path, meta: &Path, name: &str) {
    let is_dist = meta.file_name().is_some_and(|n| {
        n.to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".dist-info")
    });
    let package = find_dir_ci(site, name)
        .filter(|dir| {
            let fname = dir
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let lower = fname.to_ascii_lowercase();
            !lower.ends_with(".dist-info") && !lower.ends_with(".egg-info")
        })
        .or_else(|| {
            std::fs::read_dir(site).ok().and_then(|entries| {
                let target = norm_py(name);
                entries.flatten().find_map(|entry| {
                    let path = entry.path();
                    let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    let package_dir = path.is_dir()
                        && !lower.ends_with(".dist-info")
                        && !lower.ends_with(".egg-info");
                    (package_dir
                        && (lower == name.to_ascii_lowercase() || norm_py(&lower) == target))
                        .then_some(path)
                })
            })
        })
        .or_else(|| python_top_level(site, meta));
    let meta_file = if meta.is_dir() {
        let metadata = meta.join("METADATA");
        if metadata.is_file() {
            metadata
        } else {
            meta.join("PKG-INFO")
        }
    } else {
        meta.to_path_buf()
    };
    let Ok(text) = std::fs::read_to_string(&meta_file) else {
        return;
    };
    let (summary, author, email, home, project) = python_headers(&text);
    let location = package.clone().unwrap_or_else(|| meta.to_path_buf());
    item.install_location = location.to_string_lossy().into_owned();
    item.scope = scope_for_path(&location);
    item.comment = clean_text(&summary);
    item.publisher = if author.is_empty() {
        author_name(&email)
    } else {
        clean_text(&author)
    };
    let website = clean_url(&home);
    item.website = if website.is_empty() {
        clean_url(&project)
    } else {
        website
    };
    item.install_date = folder_date(if is_dist { meta } else { &location });
}

/// One dist-info / egg-info entry found in a site-packages folder.
struct PythonEntry {
    site: PathBuf,
    meta: PathBuf,
    stem: String,
    kind: PythonEntryKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PythonEntryKind {
    DistDir,
    EggDir,
    EggFile,
}

/// Index of every dist-info / egg-info entry in the given site-packages
/// folders, keyed by normalised package name. Built once per scan so each
/// package lookup is a map hit instead of a fresh directory listing.
pub(super) struct PythonIndex {
    entries: Vec<PythonEntry>,
    by_name: HashMap<String, Vec<usize>>,
}

/// Build a [`PythonIndex`] from site-packages folders, in the same order the
/// old per-package scan visited them (per folder: dist/egg dirs, then raw
/// egg-info files).
pub(super) fn python_index(site_dirs: &[PathBuf]) -> PythonIndex {
    let mut index = PythonIndex {
        entries: Vec::new(),
        by_name: HashMap::new(),
    };
    for site in site_dirs {
        let Ok(entries) = std::fs::read_dir(site) else {
            continue;
        };
        let collected: Vec<(PathBuf, String)> = entries
            .flatten()
            .map(|e| (e.path(), e.file_name().to_string_lossy().into_owned()))
            .collect();
        for (path, fname) in &collected {
            let lower = fname.to_ascii_lowercase();
            let is_dist = lower.ends_with(".dist-info") && path.is_dir();
            let is_egg = lower.ends_with(".egg-info") && path.is_dir();
            if is_dist || is_egg {
                let suffix_len = if is_dist { 10 } else { 9 };
                let stem = &fname[..fname.len() - suffix_len];
                push_py_entry(
                    &mut index,
                    site,
                    path.clone(),
                    stem,
                    if is_dist {
                        PythonEntryKind::DistDir
                    } else {
                        PythonEntryKind::EggDir
                    },
                );
            }
        }
        // Raw `.egg-info` files use `<name>.egg-info`.
        for (path, fname) in &collected {
            let lower = fname.to_ascii_lowercase();
            if path.is_file() && lower.ends_with(".egg-info") {
                push_py_entry(
                    &mut index,
                    site,
                    path.clone(),
                    &fname[..fname.len() - 9],
                    PythonEntryKind::EggFile,
                );
            }
        }
    }
    index
}

fn push_py_entry(
    index: &mut PythonIndex,
    site: &Path,
    meta: PathBuf,
    stem: &str,
    kind: PythonEntryKind,
) {
    let idx = index.entries.len();
    index.entries.push(PythonEntry {
        site: site.to_path_buf(),
        meta,
        stem: stem.to_string(),
        kind,
    });
    // A dist-info stem is `<name>-<version>`: index it under the whole
    // normalised stem and under every `-`-prefix, mirroring the splits
    // `dist_info_matches` tries. Raw egg-info files match by whole stem only.
    let mut keys = vec![norm_py(stem)];
    if kind != PythonEntryKind::EggFile {
        for (pos, ch) in stem.char_indices() {
            if ch == '-' {
                let key = norm_py(&stem[..pos]);
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
    }
    for key in keys {
        index.by_name.entry(key).or_default().push(idx);
    }
}

/// Fill details for one Python package from dist-info metadata.
pub(super) fn apply_python_meta(item: &mut InstalledItem, index: &PythonIndex) {
    let name = item.id.clone();
    let version = item.version.clone();
    let target = norm_py(&name);
    let Some(bucket) = index.by_name.get(&target) else {
        return;
    };
    for &idx in bucket {
        let entry = &index.entries[idx];
        let matches = match entry.kind {
            PythonEntryKind::DistDir => dist_info_matches(&entry.stem, &target, &version),
            PythonEntryKind::EggDir => {
                dist_info_matches(&entry.stem, &target, &version) || norm_py(&entry.stem) == target
            }
            PythonEntryKind::EggFile => norm_py(&entry.stem) == target,
        };
        if matches {
            apply_python_match(item, &entry.site, &entry.meta, &name);
            return;
        }
    }
}

/// Chocolatey lib folder.
pub(super) fn choco_lib_dir() -> PathBuf {
    util::env_path("ChocolateyInstall")
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\chocolatey"))
        .join("lib")
}

/// Fill details for one Chocolatey package from its local nuspec.
pub(super) fn enrich_choco(item: &mut InstalledItem, lib: &Path) {
    let Some(dir) = find_dir_ci(lib, &item.id) else {
        return;
    };
    apply_folder(item, &dir);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let Some(nuspec) = entries.flatten().map(|e| e.path()).find(|p| {
        p.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("nuspec"))
    }) else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(&nuspec) else {
        return;
    };
    let authors = clean_text(&xml_tag(&text, "authors"));
    let owners = clean_text(&xml_tag(&text, "owners"));
    if !authors.is_empty() {
        item.publisher = authors;
    } else if !owners.is_empty() {
        item.publisher = owners;
    }
    let website = clean_url(&xml_tag(&text, "projectUrl"));
    if !website.is_empty() {
        item.website = website;
    }
    let comment = clean_text(&xml_tag(&text, "description"));
    if !comment.is_empty() {
        item.comment = comment;
    }
}

/// Scoop apps folder, for the current user or a system install.
pub(super) fn scoop_apps_dir() -> PathBuf {
    if let Some(root) = util::env_path("SCOOP") {
        return root.join("apps");
    }
    let apps = util::env_path("USERPROFILE").map_or_else(
        || PathBuf::from(r"C:\Users"),
        |p| p.join("scoop").join("apps"),
    );
    if apps.is_dir() {
        return apps;
    }
    let global = PathBuf::from(r"C:\ProgramData\scoop\apps");
    if global.is_dir() { global } else { apps }
}

fn scoop_arch(value: &Value) -> String {
    let Some(arch) = value.get("architecture") else {
        return String::new();
    };
    let pick = |key: &str| match key {
        "64bit" => "64-bit",
        "32bit" => "32-bit",
        "arm64" => "ARM64",
        _ => "",
    };
    match arch {
        Value::Object(map) => ["64bit", "arm64", "32bit"]
            .into_iter()
            .find(|key| map.contains_key(*key))
            .map_or("", pick)
            .to_string(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(pick)
            .find(|label| !label.is_empty())
            .unwrap_or("")
            .to_string(),
        _ => String::new(),
    }
}

/// Fill details for one Scoop package from its manifest.
pub(super) fn enrich_scoop(item: &mut InstalledItem, apps: &Path) {
    let Some(app_dir) = find_dir_ci(apps, &item.id) else {
        return;
    };
    let current = app_dir.join("current");
    let target = if current.is_dir() { current } else { app_dir };
    apply_folder(item, &target);
    let Ok(text) = std::fs::read_to_string(target.join("manifest.json")) else {
        return;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let comment = value
        .get("description")
        .and_then(Value::as_str)
        .map_or_else(String::new, clean_text);
    if !comment.is_empty() {
        item.comment = comment;
    }
    let website = value
        .get("homepage")
        .and_then(Value::as_str)
        .map_or_else(String::new, clean_url);
    if !website.is_empty() {
        item.website = website;
    }
    let arch = scoop_arch(&value);
    if !arch.is_empty() {
        item.arch = arch;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_author_email_and_url() {
        assert_eq!(
            author_name("Jane Doe <jane@example.com> (https://x)"),
            "Jane Doe"
        );
        assert_eq!(
            clean_url("git+https://example.com/a"),
            "https://example.com/a"
        );
        assert_eq!(clean_url("not a url"), "");
    }

    #[test]
    fn reads_simple_xml_tags() {
        let xml = "<package><authors>Jane, Joe</authors><projectUrl>https://example.com</projectUrl></package>";
        assert_eq!(xml_tag(xml, "authors"), "Jane, Joe");
        assert_eq!(xml_tag(xml, "projectUrl"), "https://example.com");
    }

    #[test]
    fn matches_dist_info_names() {
        assert!(dist_info_matches("requests-2.31.0", "requests", "2.31.0"));
        assert!(dist_info_matches(
            "typing_extensions-4.9.0",
            "typing-extensions",
            "4.9.0"
        ));
        assert!(!dist_info_matches("requests-2.31.0", "requests", "2.32.0"));
    }

    #[test]
    fn fills_python_package_details_from_dist_info() {
        let base = std::env::temp_dir().join(format!("pergo-py-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let site = base.join("site-packages");
        let info = site.join("sample_pkg-1.2.3.dist-info");
        assert!(std::fs::create_dir_all(info.join(".")).is_ok());
        assert!(std::fs::create_dir_all(site.join("sample_pkg")).is_ok());
        assert!(std::fs::write(site.join("sample_pkg").join("__init__.py"), "x").is_ok());
        assert!(
            std::fs::write(
                info.join("METADATA"),
                "Metadata-Version: 2.1\nName: sample-pkg\nVersion: 1.2.3\nSummary: Sample library\nAuthor: Jane Doe\nHome-page: https://example.com/sample\n\nBody"
            )
            .is_ok()
        );
        let mut item = InstalledItem {
            source: "pip".to_string(),
            id: "sample-pkg".to_string(),
            version: "1.2.3".to_string(),
            installer: "pip".to_string(),
            ..InstalledItem::default()
        };
        let index = python_index(std::slice::from_ref(&site));
        apply_python_meta(&mut item, &index);
        assert_eq!(item.publisher, "Jane Doe");
        assert_eq!(item.website, "https://example.com/sample");
        assert_eq!(item.comment, "Sample library");
        assert!(item.install_location.ends_with("sample_pkg"));
        assert_ne!(item.install_date, "");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn reads_python_headers_and_package_json() {
        let headers = python_headers(
            "Summary: HTTP library\nAuthor: Jane Doe\nAuthor-email: jane@example.com\nHome-page: https://example.com\n\nBody",
        );
        assert_eq!(headers.0, "HTTP library");
        assert_eq!(headers.1, "Jane Doe");
        assert_eq!(headers.3, "https://example.com");
        let dir = std::env::temp_dir().join(format!("pergo-node-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());
        assert!(
            std::fs::write(
                dir.join("package.json"),
                r#"{"author":"Jane <jane@example.com>","homepage":"https://example.com","description":"Tool"}"#
            )
            .is_ok()
        );
        let (publisher, website, comment) = package_json_meta(&dir);
        assert_eq!(publisher, "Jane");
        assert_eq!(website, "https://example.com");
        assert_eq!(comment, "Tool");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fills_editor_extension_details_with_localized_name() {
        let dir = std::env::temp_dir().join(format!("pergo-editor-meta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());
        assert!(
            std::fs::write(
                dir.join("package.json"),
                r#"{"publisher":"esbenp","name":"prettier-vscode","displayName":"%displayName%","description":"%description%","repository":{"url":"https://github.com/prettier/prettier-vscode"}}"#
            )
            .is_ok()
        );
        assert!(
            std::fs::write(
                dir.join("package.nls.json"),
                r#"{"displayName":"Prettier - Code formatter","description":"Code formatter using prettier"}"#
            )
            .is_ok()
        );
        let mut item = InstalledItem {
            source: "vscode".to_string(),
            id: "esbenp.prettier-vscode".to_string(),
            name: "esbenp.prettier-vscode".to_string(),
            version: "12.4.0".to_string(),
            installer: "VS Code".to_string(),
            ..InstalledItem::default()
        };
        enrich_editor(&mut item, &dir);
        assert_eq!(item.name, "Prettier - Code formatter");
        assert_eq!(item.publisher, "esbenp");
        assert_eq!(item.website, "https://github.com/prettier/prettier-vscode");
        assert_eq!(item.comment, "Code formatter using prettier");
        assert!(item.install_location.contains("pergo-editor-meta"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
