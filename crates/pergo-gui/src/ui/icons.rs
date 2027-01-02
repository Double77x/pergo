//! Application icon extraction for table rows.

use pergo_core::base::model::{AutorunEntry, AutorunKind, JunkGroup, Package};
use pergo_core::base::util;
use pergo_core::managers::curl_bytes;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Request the shell Recycle Bin icon instead of a file icon.
const RECYCLE_BIN_ICON: i32 = -2;
/// Fetch a package website's icon or a remote image from its markdown docs
/// for the package folder at `path`.
const REMOTE_SITE_ICON: i32 = -3;
/// Counter for unique temporary ICO files on icon worker threads.
static NEXT_TEMP_ICON_ID: AtomicU64 = AtomicU64::new(0);

/// A request to extract one icon on a background thread.
#[derive(Clone, Debug)]
pub struct IconRequest {
    /// Key under which the PNG bytes are stored in the GUI.
    pub key: String,
    /// File or folder to read the icon from.
    pub path: String,
    /// Icon index. `0` or higher extracts that icon from `path`; `-1` reads a
    /// Store app logo from the folder at `path`; `-2` is the shell Recycle Bin
    /// icon; `-3` fetches the website icon or a markdown document image for
    /// the package folder at `path`.
    pub index: i32,
}

/// Parse a `DisplayIcon` value such as `"C:\App\app.exe",0` or
/// `C:\App\icon.ico`.
pub fn parse_display_icon(raw: &str) -> Option<(String, i32)> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    let (path, index) = split_icon_index(text).unwrap_or_else(|| (text.to_string(), 0));
    let path = util::expand_env(path.trim().trim_matches('"'));
    if path.is_empty() {
        None
    } else {
        Some((path, index))
    }
}

fn split_icon_index(text: &str) -> Option<(String, i32)> {
    let comma = text.rfind(',')?;
    let suffix = text[comma + 1..].trim();
    let index: i32 = suffix.parse().ok()?;
    let left = text[..comma].trim();
    if left.is_empty() {
        None
    } else {
        Some((left.to_string(), index))
    }
}

fn normalized(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect()
}

/// True for stems that belong to helpers shipped beside the real program:
/// crash reporters, installers, updaters, editors, generic launchers. Their
/// icons (or lack of them) must not stand in for the program's own.
fn is_helper_stem(stem_lower: &str) -> bool {
    const PARTS: &[&str] = &[
        "unins",
        "uninst",
        "setup",
        "install",
        "crash",
        "bugreport",
        "reporter",
        "updater",
        "patcher",
        "redist",
        "vcredist",
        "dxsetup",
        "helper",
        "editor",
        "burner",
    ];
    if PARTS.iter().any(|part| stem_lower.contains(part)) {
        return true;
    }
    // Known helpers whose abbreviated stems betray nothing: BugSplat's crash
    // reporter (`BsSndRpt64.exe` ships beside many games), crash handlers.
    let exact = stem_lower.strip_suffix("64").unwrap_or(stem_lower);
    matches!(
        exact,
        "bssndrpt" | "bugsplat" | "crashpad_handler" | "crashreporter" | "werfault"
    )
}

/// True when the file at `path` is a generic host executable.
fn is_generic_host_path(path: &str) -> bool {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    is_generic_host_stem(&stem)
}

/// True for generic host executables whose icon says nothing about the
/// program (Steam client, MSIEXEC, script hosts).
fn is_generic_host_stem(stem_lower: &str) -> bool {
    is_helper_stem(stem_lower)
        || matches!(
            stem_lower,
            "steam"
                | "msiexec"
                | "rundll32"
                | "cmd"
                | "powershell"
                | "pwsh"
                | "wscript"
                | "cscript"
                | "dotnet"
        )
}

/// Find the main executable inside an install folder. Preference order:
/// a name-matching exe, then the first non-helper exe whose version info
/// matches the program name, then the first non-helper exe, then any helper
/// exe. Directory entries are classified from their names and `file_type`
/// (no per-entry stat), and each folder scan is capped.
pub fn exe_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    let target = normalized(name);
    let mut main_candidates: Vec<PathBuf> = Vec::new();
    let mut first_helper: Option<PathBuf> = None;
    for base in [dir.to_path_buf(), dir.join("bin"), dir.join("app")] {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut scanned = 0usize;
        for entry in entries.flatten() {
            scanned += 1;
            if scanned > 400 {
                break;
            }
            let fname = entry.file_name();
            let Some(fname) = fname.to_str() else {
                continue;
            };
            let Some(dot) = fname.rfind('.') else {
                continue;
            };
            if !fname[dot + 1..].eq_ignore_ascii_case("exe") {
                continue;
            }
            if !entry.file_type().is_ok_and(|ft| ft.is_file()) {
                continue;
            }
            let stem_lower = fname[..dot].to_ascii_lowercase();
            if !target.is_empty() {
                let norm = normalized(&stem_lower);
                if !norm.is_empty() && (target.contains(&norm) || norm.contains(&target)) {
                    return Some(entry.path());
                }
            }
            let path = entry.path();
            if is_helper_stem(&stem_lower) {
                if first_helper.is_none() {
                    first_helper = Some(path);
                }
            } else if main_candidates.len() < 4 {
                main_candidates.push(path);
            }
        }
    }
    if target.is_empty() {
        return main_candidates.into_iter().next().or(first_helper);
    }
    if main_candidates.len() > 1 {
        for candidate in &main_candidates {
            let path_text = candidate.to_string_lossy();
            for field in ["FileDescription", "ProductName"] {
                if let Some(info) = util::file_version_string(&path_text, field) {
                    let norm = normalized(&info);
                    if !norm.is_empty() && (norm.contains(&target) || target.contains(&norm)) {
                        return Some(candidate.clone());
                    }
                }
            }
        }
    }
    main_candidates.into_iter().next().or(first_helper)
}

fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G'])
}

/// True when `bytes` look like SVG data, ignoring a UTF-8 BOM, leading
/// whitespace, an XML declaration, or comments.
pub fn is_svg(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let head = &bytes[..bytes.len().min(4096)];
    let lower = String::from_utf8_lossy(head)
        .trim_start()
        .to_ascii_lowercase();
    lower.starts_with("<svg")
        || ((lower.starts_with("<?xml") || lower.starts_with("<!--")) && lower.contains("<svg"))
}

/// True when `bytes` are a PNG or SVG icon.
fn is_icon_bytes(bytes: &[u8]) -> bool {
    is_png(bytes) || is_svg(bytes)
}

/// True when `path` ends in `extension`, ignoring ASCII case.
fn has_extension(path: &str, extension: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
}

/// True when the executable is a generic script runtime or wrapper whose
/// embedded icon belongs to the runtime, not the package. Bun-compiled CLIs,
/// for example, keep the Bun logo and Bun version info.
fn is_runtime_exe(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let field = |name: &str| {
        util::file_version_string(&text, name)
            .map(|value| value.trim().to_ascii_lowercase())
            .filter(|value| !value.is_empty())
    };
    let product = field("ProductName")
        .or_else(|| field("FileDescription"))
        .unwrap_or_default();
    matches!(
        product.as_str(),
        "bun" | "node" | "node.js" | "electron" | "deno"
    ) || product.starts_with("bun ")
}

/// Value of an XML attribute such as `Square44x44Logo="logos\SmallLogo.png"`
/// in manifest text, matched case-insensitively.
fn manifest_attribute(text: &str, attribute: &str) -> Option<String> {
    let start = util::find_ascii_ci(text, attribute)?;
    let rest = text[start + attribute.len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let value = &rest[1..];
    let end = value.find(quote)?;
    Some(value[..end].to_string())
}

/// Logo declared by the package manifest (`AppxManifest.xml`) in `dir`, if
/// any. Xbox installs keep it in `Content\appxmanifest.xml` with logos under
/// `logos\`, which the fixed candidate names below would miss.
fn manifest_logo(dir: &Path) -> Option<Vec<u8>> {
    let entries = std::fs::read_dir(dir).ok()?;
    let manifest = entries.flatten().find_map(|entry| {
        let path = entry.path();
        let is_manifest = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("appxmanifest.xml"));
        is_manifest.then_some(path)
    })?;
    let text = std::fs::read_to_string(manifest).ok()?;
    for attribute in [
        "Square44x44Logo",
        "Square150x150Logo",
        "Wide310x150Logo",
        "Logo",
    ] {
        if let Some(relative) = manifest_attribute(&text, attribute) {
            let path = dir.join(relative.replace('/', "\\"));
            if let Ok(bytes) = std::fs::read(&path)
                && is_png(&bytes)
            {
                return Some(bytes);
            }
        }
    }
    None
}

/// Preference rank for a logo file name (lower is better).
fn logo_rank(lower_name: &str) -> Option<u32> {
    if Path::new(lower_name).extension() != Some(std::ffi::OsStr::new("png"))
        || !lower_name.contains("logo")
    {
        return None;
    }
    Some(if lower_name.contains("square44x44logo.targetsize-48") {
        0
    } else if lower_name.contains("square44x44logo") {
        1
    } else if lower_name.contains("storelogo") {
        2
    } else if lower_name.contains("square150x150logo") {
        3
    } else if lower_name.contains("wide310x150logo") {
        4
    } else if lower_name.contains("smalllogo") {
        5
    } else if lower_name.contains("graphicslogo") {
        6
    } else {
        7
    })
}

fn read_store_logo(dir: &Path) -> Option<Vec<u8>> {
    if let Some(bytes) = manifest_logo(dir) {
        return Some(bytes);
    }
    let mut candidates: Vec<(u32, PathBuf)> = Vec::new();
    for base in [dir.to_path_buf(), dir.join("Assets"), dir.join("logos")] {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if let Some(rank) = logo_rank(&name) {
                candidates.push((rank, entry.path()));
            }
        }
    }
    candidates.sort_by_key(|(rank, _)| *rank);
    candidates
        .into_iter()
        .find_map(|(_, path)| std::fs::read(&path).ok().filter(|b| is_png(b)))
}

/// Stable icon cache key for one Installed inventory row.
pub fn item_key(item: &pergo_core::base::model::InstalledItem) -> String {
    if item.icon_key.is_empty() {
        format!("{}|{}", item.source, item.id)
    } else {
        item.icon_key.clone()
    }
}

/// Stable icon cache key for one autorun entry.
pub fn autorun_key(entry: &AutorunEntry) -> String {
    format!("auto|{}", entry.id)
}

/// Build an icon request for one Installed inventory row.
pub fn item_request(item: &pergo_core::base::model::InstalledItem) -> Option<IconRequest> {
    item_request_with_drives(item, &util::drive_letters())
}

/// Build an icon request for one Installed row. If a recorded path is gone,
/// try the same path on each mounted drive, because a drive letter can change
/// after installation while the registry keeps the old letter.
fn item_request_with_drives(
    item: &pergo_core::base::model::InstalledItem,
    drives: &[char],
) -> Option<IconRequest> {
    let key = item_key(item);
    if item.store_app {
        let dir = util::expand_env(item.install_location.trim());
        if dir.is_empty() {
            return None;
        }
        let path = util::find_across_drives(Path::new(&dir), drives, Path::is_dir)
            .map_or(dir, |path| path.to_string_lossy().into_owned());
        return Some(IconRequest {
            key,
            path,
            index: -1,
        });
    }
    if let Some((path, index)) = parse_display_icon(&item.display_icon)
        && let Some(resolved) = util::find_across_drives(Path::new(&path), drives, Path::is_file)
    {
        let resolved = resolved.to_string_lossy().into_owned();
        if !is_generic_host_path(&resolved) {
            return Some(IconRequest {
                key,
                path: resolved,
                index,
            });
        }
    }
    let location = util::expand_env(item.install_location.trim().trim_matches('"'));
    if !location.is_empty()
        && let Some(dir) = util::find_across_drives(Path::new(&location), drives, Path::is_dir)
        && let Some(exe) = exe_in_dir(&dir, &item.name)
        && !is_runtime_exe(&exe)
    {
        return Some(IconRequest {
            key,
            path: exe.to_string_lossy().into_owned(),
            index: 0,
        });
    }
    let program = item.to_program();
    let cmd = pergo_core::sources::programs::effective_command(&program);
    let (exe, _) = util::parse_command_line(&cmd);
    let exe = util::expand_env(exe.trim_matches('"'));
    if !exe.is_empty()
        && let Some(resolved) = util::find_across_drives(Path::new(&exe), drives, Path::is_file)
        && !is_runtime_exe(&resolved)
        && !resolved
            .to_string_lossy()
            .to_ascii_lowercase()
            .ends_with("msiexec.exe")
    {
        return Some(IconRequest {
            key,
            path: resolved.to_string_lossy().into_owned(),
            index: 0,
        });
    }
    if let Some(dir) = pergo_core::sources::programs::fallback_program_location(&program)
        && let Some(exe) = exe_in_dir(&dir, &item.name)
        && !is_runtime_exe(&exe)
    {
        return Some(IconRequest {
            key,
            path: exe.to_string_lossy().into_owned(),
            index: 0,
        });
    }
    None
}

/// Stable icon cache key for one Updates package row. Installed rows from the
/// same package manager use the same key, so one icon serves both tables.
pub fn package_key(pkg: &Package) -> String {
    package_key_for(&pkg.source, &pkg.id)
}

/// Stable icon cache key for one package source and id.
pub fn package_key_for(source: &str, id: &str) -> String {
    format!("{source}|{id}")
}

fn find_ci_dir(parent: &Path, name: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(parent).ok()?;
    entries.flatten().find_map(|entry| {
        let matches = entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(name);
        (matches && entry.path().is_dir()).then(|| entry.path())
    })
}

/// Candidate Scoop apps folders, for the current user or a system install.
fn scoop_apps_dirs(env: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(root) = env("SCOOP") {
        out.push(root.join("apps"));
    }
    if let Some(profile) = env("USERPROFILE") {
        out.push(profile.join("scoop").join("apps"));
    }
    out.push(PathBuf::from(r"C:\ProgramData\scoop\apps"));
    out
}

/// Candidate install folders for one package, from manager conventions:
/// Scoop `apps/<id>/current`, Winget `WinGet/Packages/<id>_*`, and Chocolatey
/// `lib/<id>/tools`.
fn package_dirs(source: &str, id: &str, env: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    match source {
        "scoop" => {
            for apps in scoop_apps_dirs(env) {
                if let Some(app) = find_ci_dir(&apps, id) {
                    let current = app.join("current");
                    out.push(if current.is_dir() { current } else { app });
                }
            }
        }
        "winget" => {
            let mut roots = Vec::new();
            if let Some(local) = env("LOCALAPPDATA") {
                roots.push(local.join("Microsoft").join("WinGet").join("Packages"));
            }
            if let Some(program_files) = env("ProgramFiles") {
                roots.push(program_files.join("WinGet").join("Packages"));
            }
            let id_lower = id.to_ascii_lowercase();
            for root in roots {
                let Ok(entries) = std::fs::read_dir(&root) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    let matches = name == id_lower
                        || name
                            .strip_prefix(&id_lower)
                            .is_some_and(|rest| rest.starts_with('_'));
                    if matches && entry.path().is_dir() {
                        out.push(entry.path());
                    }
                }
            }
        }
        "choco" => {
            let base = env("ChocolateyInstall")
                .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\chocolatey"));
            if let Some(dir) = find_ci_dir(&base.join("lib"), id) {
                out.push(dir);
            }
        }
        "vscode" => {
            // Extension folders are `<publisher.name>-<version>` under the
            // editor's user extensions root (`code` today).
            if let Some(profile) = env("USERPROFILE") {
                let root = profile.join(".vscode").join("extensions");
                let prefix = format!("{}-", id.to_ascii_lowercase());
                if let Ok(entries) = std::fs::read_dir(&root) {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                        if name.starts_with(&prefix) && entry.path().is_dir() {
                            out.push(entry.path());
                        }
                    }
                }
            }
        }
        "pnpm" => {
            for base in ["LOCALAPPDATA", "APPDATA"] {
                let Some(global) = env(base).map(|root| root.join("pnpm").join("global")) else {
                    continue;
                };
                for modules in pnpm_node_modules_dirs(&global) {
                    let dir = package_child(&modules, id);
                    if dir.is_dir() {
                        out.push(dir);
                    }
                }
            }
        }
        "npm" => {
            let mut roots = Vec::new();
            if let Some(prefix) = env("npm_config_prefix") {
                roots.push(prefix.join("node_modules"));
            }
            if let Some(appdata) = env("APPDATA") {
                roots.push(appdata.join("npm").join("node_modules"));
            }
            if let Some(local) = env("LOCALAPPDATA") {
                roots.push(local.join("npm").join("node_modules"));
            }
            for modules in roots {
                let dir = package_child(&modules, id);
                if dir.is_dir() {
                    out.push(dir);
                }
            }
        }
        _ => {}
    }
    out
}

/// Join a package id (including scoped ids such as `@scope/name`) under a
/// `node_modules` folder.
fn package_child(root: &Path, id: &str) -> PathBuf {
    id.split('/')
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

/// Global `node_modules` folders under a pnpm global root. Current pnpm uses
/// `global/<version>/<hash>/node_modules`; older versions use
/// `global/<version>/node_modules`.
fn pnpm_node_modules_dirs(global: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(global) else {
        return out;
    };
    for entry in entries.flatten() {
        let version = entry.path();
        if !version.is_dir() {
            continue;
        }
        let direct = version.join("node_modules");
        if direct.is_dir() {
            out.push(direct);
        }
        let Ok(hashes) = std::fs::read_dir(&version) else {
            continue;
        };
        for hash in hashes.flatten() {
            if !hash.path().is_dir() || hash.file_type().is_ok_and(|ft| ft.is_symlink()) {
                continue;
            }
            let modules = hash.path().join("node_modules");
            if modules.is_dir() {
                out.push(modules);
            }
        }
    }
    out
}

/// Find the main executable in a package folder. Checks the folder itself and
/// its `bin` and `app` subfolders, then one level of child folders, because
/// archives often unpack into a versioned folder (for example
/// `ffmpeg-9.1-full_build/bin`).
fn exe_in_package_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    if let Some(exe) = exe_in_dir(dir, name) {
        return Some(exe);
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut scanned = 0usize;
    for entry in entries.flatten() {
        scanned += 1;
        if scanned > 40 {
            break;
        }
        let child = entry.path();
        if !child.is_dir() {
            continue;
        }
        let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "doc" | "docs" | "share" | "license" | "licenses" | "locales" | "presets"
        ) {
            continue;
        }
        if let Some(exe) = exe_in_dir(&child, name) {
            return Some(exe);
        }
    }
    None
}

/// Local icon file in a package folder, preferring `.ico` files and icon- or
/// logo-named `.png` and `.svg` files. Checks the package root and common
/// asset folders.
fn icon_file_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    let target = normalized(name);
    let mut best: Option<(u8, PathBuf)> = None;
    for sub in [
        "",
        "assets",
        "icons",
        "resources",
        "images",
        "media",
        "share",
        "bin",
        "app",
        "tools",
    ] {
        let base = if sub.is_empty() {
            dir.to_path_buf()
        } else {
            dir.join(sub)
        };
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut scanned = 0usize;
        for entry in entries.flatten() {
            scanned += 1;
            if scanned > 200 {
                break;
            }
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let stem = fname.rsplit_once('.').map_or(fname.as_str(), |(s, _)| s);
            let norm = normalized(stem);
            let named_icon = matches!(norm.as_str(), "icon" | "appicon" | "favicon")
                || (norm.ends_with("icon") && norm.len() >= 5);
            let named_logo = norm.contains("logo");
            let named_package = !target.is_empty()
                && (norm == target
                    || (norm.len() >= 3 && (target.contains(&norm) || norm.contains(&target))));
            let is_ico = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("ico"));
            let is_png = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
            let is_svg = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
            let rank = if is_ico {
                if named_icon {
                    0
                } else if named_package {
                    1
                } else {
                    2
                }
            } else if is_png || is_svg {
                if named_icon || named_logo || named_package {
                    3
                } else {
                    continue;
                }
            } else {
                continue;
            };
            if best.as_ref().is_none_or(|(best_rank, _)| rank < *best_rank) {
                best = Some((rank, path));
            }
        }
    }
    best.map(|(_, path)| path)
}

/// Icon path declared in a Scoop manifest when it points at a local file.
fn scoop_manifest_icon(dir: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let icon = value.get("icon")?.as_str()?.trim();
    if icon.is_empty()
        || icon.starts_with("http://")
        || icon.starts_with("https://")
        || icon.starts_with("//")
    {
        return None;
    }
    let path = dir.join(icon.replace('/', "\\"));
    let local = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("ico")
                || ext.eq_ignore_ascii_case("png")
                || ext.eq_ignore_ascii_case("svg")
        });
    (path.is_file() && local).then_some(path)
}

/// True when the folder holds an `AppxManifest.xml` package manifest.
fn has_appx_manifest(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            entry.path().is_file()
                && entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("appxmanifest.xml")
        })
    })
}

/// Find the install folder for one package from manager folder conventions.
/// The Updates context menu uses it to open the package location.
pub fn package_location(source: &str, id: &str) -> Option<PathBuf> {
    package_dirs(source, id, &util::env_path).into_iter().next()
}

/// Build an icon request for one Updates package row from its manager's
/// package folders. Checks local icon files and local images in markdown
/// documents first, then the main executable, then the website or remote
/// document images.
pub fn package_request(pkg: &Package) -> Option<IconRequest> {
    package_request_for(&pkg.source, &pkg.id, &pkg.name)
}

/// Build an icon request for one Updates row, using manager package folders
/// first and then a matching Installed row from any source. Winget update
/// rows for MSI/EXE apps live under EXE installs, so this reuses their icon.
pub fn package_request_with_item(
    pkg: &Package,
    installed: Option<&pergo_core::base::model::InstalledItem>,
) -> Option<IconRequest> {
    if let Some(request) = package_request(pkg) {
        return Some(request);
    }
    let mut request = item_request(installed?)?;
    request.key = package_key(pkg);
    Some(request)
}

/// Build an icon request for a package from its manager, id, and name. Used
/// for Updates rows and as a fallback for Installed rows whose own lookup
/// found nothing.
pub fn package_request_for(source: &str, id: &str, name: &str) -> Option<IconRequest> {
    package_icon_request(source, id, name, &util::env_path)
}

fn package_icon_request(
    source: &str,
    id: &str,
    name: &str,
    env: &dyn Fn(&str) -> Option<PathBuf>,
) -> Option<IconRequest> {
    let key = format!("{source}|{id}");
    let dirs = package_dirs(source, id, env);
    for dir in &dirs {
        let icon = (source == "scoop")
            .then(|| scoop_manifest_icon(dir))
            .flatten()
            .or_else(|| icon_file_in_dir(dir, id))
            .or_else(|| icon_file_in_dir(dir, name));
        if let Some(path) = icon {
            return Some(IconRequest {
                key,
                path: path.to_string_lossy().into_owned(),
                index: 0,
            });
        }
        if has_appx_manifest(dir) {
            return Some(IconRequest {
                key,
                path: dir.to_string_lossy().into_owned(),
                index: -1,
            });
        }
        if let Some(path) = doc_images_in_dir(dir)
            .into_iter()
            .find_map(|image| match image {
                DocImage::Local(path) => Some(path),
                DocImage::Remote(_) => None,
            })
        {
            return Some(IconRequest {
                key,
                path: path.to_string_lossy().into_owned(),
                index: 0,
            });
        }
    }
    for dir in &dirs {
        if let Some(exe) = exe_in_package_dir(dir, id).or_else(|| exe_in_package_dir(dir, name))
            && !is_runtime_exe(&exe)
        {
            return Some(IconRequest {
                key,
                path: exe.to_string_lossy().into_owned(),
                index: 0,
            });
        }
    }
    for dir in &dirs {
        if dir.join("package.json").is_file() || !doc_files(dir).is_empty() {
            return Some(IconRequest {
                key,
                path: dir.to_string_lossy().into_owned(),
                index: REMOTE_SITE_ICON,
            });
        }
    }
    None
}

/// One image reference from a package document.
#[derive(Clone, Debug, PartialEq, Eq)]
enum DocImage {
    /// Local image file inside the package folder.
    Local(PathBuf),
    /// HTTP(S) image URL.
    Remote(String),
}

/// Markdown documents at a package root and in its `docs` folder, README
/// first, capped so a scan stays fast.
fn doc_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for base in [dir.to_path_buf(), dir.join("docs")] {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut files: Vec<(u8, PathBuf)> = Vec::new();
        for entry in entries.flatten().take(200) {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !(has_extension(&name, "md")
                || has_extension(&name, "markdown")
                || has_extension(&name, "mdx"))
            {
                continue;
            }
            let rank = if name.starts_with("readme") {
                0
            } else if name.starts_with("changelog")
                || name.starts_with("contributing")
                || name.starts_with("license")
            {
                2
            } else {
                1
            };
            files.push((rank, path));
        }
        files.sort_by_key(|(rank, _)| *rank);
        out.extend(files.into_iter().map(|(_, path)| path));
        if out.len() >= 6 {
            break;
        }
    }
    out.truncate(6);
    out
}

/// Read the start of one markdown document, capped at 128 KiB.
fn read_doc_text(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    let mut limited = file.take(128 * 1024);
    let mut bytes = Vec::new();
    limited.read_to_end(&mut bytes).ok()?;
    (!bytes.is_empty()).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// True for badge, status, and sponsor images that should not become icons.
fn is_badge_image(target: &str, alt: &str) -> bool {
    const BLOCKED: &[&str] = &[
        "badge",
        "shields.io",
        "badgen.net",
        "codecov",
        "coveralls",
        "travis-ci",
        "circleci",
        "appveyor",
        "discord",
        "opencollective",
        "ko-fi",
        "buymeacoffee",
        "star-history",
        "profile-count",
        "visitor-badge",
        "hits.seeyoufarm",
        "packagephobia",
        "bundlephobia",
        "snyk.io",
        "david-dm",
        "nodei.co",
        "liberapay",
        "patreon",
        "saythanks.io",
        "awesome.re/badge",
        "stargazers",
        "last-commit",
    ];
    let text = format!("{target} {alt}").to_ascii_lowercase();
    if BLOCKED.iter().any(|word| text.contains(word)) {
        return true;
    }
    let alt = alt.to_ascii_lowercase();
    [
        "badge",
        "status",
        "coverage",
        "license",
        "downloads",
        "workflow",
    ]
    .iter()
    .any(|word| alt.contains(word))
}

/// Lower score means a better icon candidate.
fn doc_image_score(target: &str, alt: &str) -> u8 {
    let text = format!("{target} {alt}").to_ascii_lowercase();
    if ["logo", "brand", "brandmark", "brand-mark"]
        .iter()
        .any(|word| text.contains(word))
    {
        0
    } else if ["icon", "favicon", "mascot", "symbol"]
        .iter()
        .any(|word| text.contains(word))
    {
        1
    } else {
        2
    }
}

/// Image references from HTML tags in a markdown document.
fn html_image_refs(text: &str) -> Vec<(String, String)> {
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    for tag in ["<img", "<source"] {
        let mut from = 0;
        while let Some(offset) = lower[from..].find(tag) {
            let start = from + offset;
            let after = start + tag.len();
            from = after;
            let boundary = lower.as_bytes().get(after).is_some_and(|b| {
                *b == b' ' || *b == b'\t' || *b == b'\r' || *b == b'\n' || *b == b'>'
            });
            if !boundary {
                continue;
            }
            let Some(close) = lower[after..].find('>') else {
                break;
            };
            let end = after + close;
            let elem = &text[start..end];
            from = end + 1;
            let target = html_attribute(elem, "src").or_else(|| {
                html_attribute(elem, "srcset").and_then(|value| {
                    value
                        .split_whitespace()
                        .next()
                        .map(|url| url.trim_end_matches(',').to_string())
                })
            });
            if let Some(target) = target {
                let alt = html_attribute(elem, "alt").unwrap_or_default();
                out.push((alt, target));
            }
        }
    }
    out
}

/// Image references from markdown syntax and reference definitions.
fn markdown_image_refs(text: &str, refs: &[(String, String)]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(offset) = text[from..].find("![") {
        let start = from + offset + 2;
        from = start;
        let Some(alt_end) = text[start..].find(']') else {
            break;
        };
        let alt = text[start..start + alt_end].to_string();
        let after = start + alt_end + 1;
        let rest = text[after..].trim_start();
        if let Some(link) = rest.strip_prefix('(') {
            let end = link.find(')').unwrap_or(link.len());
            let target = link[..end]
                .trim()
                .trim_matches('<')
                .trim_matches('>')
                .split_whitespace()
                .next()
                .unwrap_or("");
            if !target.is_empty() {
                out.push((alt, target.to_string()));
            }
        } else if let Some(link) = rest.strip_prefix('[') {
            let end = link.find(']').unwrap_or(link.len());
            let label = link[..end].trim().to_ascii_lowercase();
            if let Some((_, target)) = refs.iter().find(|(name, _)| *name == label) {
                out.push((alt, target.clone()));
            }
        }
    }
    out
}

/// Image references in a package's markdown documents, best first. Local
/// files must exist; badges and unsupported formats are skipped.
fn doc_images_in_dir(dir: &Path) -> Vec<DocImage> {
    let mut scored: Vec<(u8, DocImage)> = Vec::new();
    for doc in doc_files(dir) {
        let Some(text) = read_doc_text(&doc) else {
            continue;
        };
        let base = doc.parent().unwrap_or(dir).to_path_buf();
        let mut refs: Vec<(String, String)> = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix('[')
                && let Some((label, target)) = rest.split_once("]:")
            {
                let label = label.trim().to_ascii_lowercase();
                let target = target.trim().trim_matches(['<', '>']);
                if !label.is_empty() && !target.is_empty() {
                    refs.push((label, target.to_string()));
                }
            }
        }
        let mut raw = html_image_refs(&text);
        raw.extend(markdown_image_refs(&text, &refs));
        for (alt, target) in raw {
            let target = target.trim().trim_matches(['<', '>']).trim();
            if target.is_empty() || target.starts_with("data:") || is_badge_image(target, &alt) {
                continue;
            }
            let lower = target.to_ascii_lowercase();
            let is_remote = lower.starts_with("http://")
                || lower.starts_with("https://")
                || lower.starts_with("//");
            let image = if is_remote {
                let path = lower.split(['?', '#']).next().unwrap_or(lower.as_str());
                let ext = path
                    .rsplit('/')
                    .next()
                    .and_then(|name| name.rsplit_once('.'))
                    .map(|(_, e)| e);
                if ext.is_some_and(|ext| !matches!(ext, "png" | "ico" | "svg")) {
                    continue;
                }
                let url = target
                    .strip_prefix("//")
                    .map_or_else(|| target.to_string(), |rest| format!("https://{rest}"));
                DocImage::Remote(url)
            } else {
                let clean = target.split(['?', '#']).next().unwrap_or(target);
                let local = base.join(clean.replace('/', "\\"));
                let ext_ok = local
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        matches!(ext.to_ascii_lowercase().as_str(), "png" | "ico" | "svg")
                    });
                if !ext_ok || !local.is_file() {
                    continue;
                }
                DocImage::Local(local)
            };
            let score = doc_image_score(target, &alt);
            if let Some((existing_score, _)) =
                scored.iter_mut().find(|(_, existing)| *existing == image)
            {
                *existing_score = (*existing_score).min(score);
            } else {
                scored.push((score, image));
            }
        }
    }
    scored.sort_by_key(|(score, _)| *score);
    scored.into_iter().map(|(_, image)| image).collect()
}

/// Stable icon cache key for one Caches junk group.
pub fn junk_key(group: &JunkGroup) -> String {
    format!("junk|{}", group.id)
}

/// Candidate executables and DLLs that carry the icon of a cache target.
fn junk_icon_candidates(id: &str, lookup: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let program_files = lookup("ProgramFiles");
    let program_files_x86 = lookup("ProgramFiles(x86)");
    let local = lookup("LOCALAPPDATA");
    let system_root = lookup("SystemRoot");
    let mut out = Vec::new();
    let mut push = |base: Option<PathBuf>, parts: &[&str]| {
        if let Some(mut path) = base {
            for part in parts {
                path.push(part);
            }
            out.push(path);
        }
    };
    match id {
        "edge-cache" => {
            push(
                program_files_x86.clone(),
                &["Microsoft", "Edge", "Application", "msedge.exe"],
            );
            push(
                program_files.clone(),
                &["Microsoft", "Edge", "Application", "msedge.exe"],
            );
            push(
                local.clone(),
                &["Microsoft", "Edge", "Application", "msedge.exe"],
            );
        }
        "chrome-cache" => {
            push(
                program_files.clone(),
                &["Google", "Chrome", "Application", "chrome.exe"],
            );
            push(
                program_files_x86.clone(),
                &["Google", "Chrome", "Application", "chrome.exe"],
            );
            push(
                local.clone(),
                &["Google", "Chrome", "Application", "chrome.exe"],
            );
        }
        "brave-cache" => {
            push(
                program_files.clone(),
                &["BraveSoftware", "Brave-Browser", "Application", "brave.exe"],
            );
            push(
                program_files_x86.clone(),
                &["BraveSoftware", "Brave-Browser", "Application", "brave.exe"],
            );
            push(
                local.clone(),
                &["BraveSoftware", "Brave-Browser", "Application", "brave.exe"],
            );
        }
        "vivaldi-cache" => {
            push(local.clone(), &["Vivaldi", "Application", "vivaldi.exe"]);
            push(
                program_files.clone(),
                &["Vivaldi", "Application", "vivaldi.exe"],
            );
        }
        "firefox-cache-local" | "firefox-cache-roaming" => {
            push(program_files.clone(), &["Mozilla Firefox", "firefox.exe"]);
            push(
                program_files_x86.clone(),
                &["Mozilla Firefox", "firefox.exe"],
            );
            push(local.clone(), &["Mozilla Firefox", "firefox.exe"]);
        }
        "opera-cache" => {
            push(local.clone(), &["Programs", "Opera", "opera.exe"]);
            push(local.clone(), &["Programs", "Opera", "launcher.exe"]);
            push(local.clone(), &["Programs", "Opera GX", "opera.exe"]);
            push(local.clone(), &["Programs", "Opera GX", "launcher.exe"]);
        }
        "windows-update-cache" => {
            push(system_root.clone(), &["System32", "usoclient.exe"]);
            push(system_root.clone(), &["System32", "wuaueng.dll"]);
        }
        "system-dumps" | "crash-dumps" => {
            push(system_root.clone(), &["System32", "WerFault.exe"]);
        }
        "explorer-cache" | "recent-files" => {
            push(system_root.clone(), &["explorer.exe"]);
        }
        "inet-cache" | "low-internet-cache" | "feeds-cache" => {
            push(
                program_files.clone(),
                &["Internet Explorer", "iexplore.exe"],
            );
            push(
                program_files_x86.clone(),
                &["Internet Explorer", "iexplore.exe"],
            );
            push(
                program_files_x86.clone(),
                &["Microsoft", "Edge", "Application", "msedge.exe"],
            );
        }
        "shader-cache" => {
            push(system_root.clone(), &["System32", "dxdiag.exe"]);
        }
        _ => {}
    }
    out
}

/// Build an icon request for one Caches junk group. Browser caches use the
/// browser icon, system caches use their Windows tool icon, other folder
/// caches use the folder icon, and the Recycle Bin uses the shell icon.
/// Unknown groups return `None`, so the row keeps the broom fallback.
pub fn junk_request(group: &JunkGroup) -> Option<IconRequest> {
    let key = junk_key(group);
    if group.id == "recycle-bin" {
        return Some(IconRequest {
            key,
            path: String::new(),
            index: RECYCLE_BIN_ICON,
        });
    }
    if group.id == "junk-extensions" {
        return None;
    }
    if let Some(path) = junk_icon_candidates(&group.id, &util::env_path)
        .into_iter()
        .find(|path| path.is_file())
    {
        return Some(IconRequest {
            key,
            path: path.to_string_lossy().into_owned(),
            index: 0,
        });
    }
    let folder = group
        .paths
        .iter()
        .find(|path| path.is_dir())
        .map(|path| path.to_string_lossy().into_owned())?;
    Some(IconRequest {
        key,
        path: folder,
        index: 0,
    })
}

/// Build an icon request for one autorun entry.
pub fn autorun_request(entry: &AutorunEntry) -> Option<IconRequest> {
    let mut path = match entry.kind {
        AutorunKind::StartupFile => entry.command.clone(),
        AutorunKind::Run
        | AutorunKind::RunOnce
        | AutorunKind::Service
        | AutorunKind::ScheduledTask => {
            let (exe, _) = util::parse_command_line(&entry.command);
            util::expand_env(exe.trim_matches('"'))
        }
    };
    if path.to_ascii_lowercase().starts_with("\\systemroot\\")
        && let Ok(root) = std::env::var("SystemRoot")
    {
        path = format!("{root}{}", &path["\\systemroot".len()..]);
    }
    if path.trim().is_empty() {
        return None;
    }
    Some(IconRequest {
        key: autorun_key(entry),
        path,
        index: 0,
    })
}

/// Folder holding cached icon PNGs, in the Pergo data folder.
fn icon_cache_dir() -> Option<PathBuf> {
    Some(pergo_core::base::storage::dir().join("icons"))
}

/// Stable cache file for one icon key (FNV-1a 64-bit, hex). The version
/// prefix invalidates icons cached by older search logic (which could hold
/// a helper exe's icon, miss a path on another drive, lack markdown and SVG
/// support, or miss a cross-source or PATH match), at the cost of one
/// re-extraction per icon.
fn icon_cache_file(key: &str, extension: &str) -> Option<PathBuf> {
    let mut bytes = Vec::with_capacity(3 + key.len());
    bytes.extend_from_slice(b"v6:");
    bytes.extend_from_slice(key.as_bytes());
    let hash = pergo_core::base::util::fnv1a64(&bytes);
    Some(icon_cache_dir()?.join(format!("{hash:016x}.{extension}")))
}

/// How long a failed icon lookup stays cached before it is retried.
const NEGATIVE_ICON_TTL: std::time::Duration = std::time::Duration::from_hours(24 * 7);

/// True when `key` failed to produce an icon recently (see
/// [`store_negative_icon`]); probing is skipped until the marker ages out.
pub fn icon_cache_negative(key: &str) -> bool {
    let Some(path) = icon_cache_file(key, "none") else {
        return false;
    };
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age < NEGATIVE_ICON_TTL))
}

/// Remember that `key` produced no icon, so later launches skip the search.
pub fn store_negative_icon(key: &str) {
    let Some(path) = icon_cache_file(key, "none") else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, b"");
}

/// Cached PNG or SVG bytes for `key`, when a previous run extracted this icon.
pub fn cached_icon(key: &str) -> Option<Vec<u8>> {
    let bytes = std::fs::read(icon_cache_file(key, "img")?).ok()?;
    is_icon_bytes(&bytes).then_some(bytes)
}

/// Store PNG or SVG bytes under `key` for the next run. Best effort.
pub fn store_icon(key: &str, bytes: &[u8]) {
    use std::io::Write as _;
    let Some(path) = icon_cache_file(key, "img") else {
        return;
    };
    if let Some(negative) = icon_cache_file(key, "none") {
        let _ = std::fs::remove_file(negative);
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok((temp, mut file)) = util::atomic_temp_file(&path) else {
        return;
    };
    if file.write_all(bytes).is_ok() {
        let _ = util::commit_atomic_file(&temp, &path);
    }
}

fn is_http_url(text: &str) -> bool {
    text.starts_with("https://") || text.starts_with("http://")
}

/// Scheme and host of an HTTP URL, without a trailing slash.
fn origin_of(url: &str) -> Option<&str> {
    let (scheme, rest) = url.split_once("://")?;
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if host_end == 0 {
        return None;
    }
    Some(&url[..scheme.len() + 3 + host_end])
}

/// Resolve an HTML `href` value against the page URL.
fn resolve_url(base: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if is_http_url(href) {
        return Some(href.to_string());
    }
    let origin = origin_of(base)?;
    if let Some(rest) = href.strip_prefix("//") {
        let scheme = base.split_once("://")?.0;
        return Some(format!("{scheme}://{rest}"));
    }
    if href.starts_with('/') {
        return Some(format!("{origin}{href}"));
    }
    let clean_base = base.split(['?', '#']).next().unwrap_or(base);
    let dir = match clean_base.rsplit_once('/') {
        Some((prefix, _)) if prefix.contains("://") => format!("{prefix}/"),
        _ => format!("{clean_base}/"),
    };
    let href = href.strip_prefix("./").unwrap_or(href);
    Some(format!("{dir}{href}"))
}

/// Read one attribute from a single HTML tag, ignoring ASCII case in the name.
fn html_attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = name.to_ascii_lowercase();
    let mut from = 0;
    while let Some(offset) = lower[from..].find(&needle) {
        let start = from + offset;
        let after = start + needle.len();
        let boundary = start == 0
            || (!lower.as_bytes()[start - 1].is_ascii_alphanumeric()
                && !matches!(lower.as_bytes()[start - 1], b'-' | b'_'));
        if boundary {
            let rest = tag[after..].trim_start();
            if let Some(value) = rest.strip_prefix('=') {
                let value = value.trim_start();
                let quote = *value.as_bytes().first()?;
                if quote == b'"' || quote == b'\'' {
                    let body = &value[1..];
                    let end = body.as_bytes().iter().position(|b| *b == quote)?;
                    return Some(body[..end].to_string());
                }
                let end = value
                    .find(|c: char| c.is_whitespace() || c == '>')
                    .unwrap_or(value.len());
                return Some(value[..end].to_string());
            }
        }
        from = after;
    }
    None
}

/// Icon URLs from `<link rel="icon">` tags, best first. PNG icons come before
/// ICO icons and plain icons before apple-touch icons.
fn site_icon_candidates(base: &str, html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut scored: Vec<(u8, String)> = Vec::new();
    let mut from = 0;
    while let Some(offset) = lower[from..].find("<link") {
        let start = from + offset;
        let after = start + 5;
        from = after;
        let boundary = lower
            .as_bytes()
            .get(after)
            .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'/'));
        if !boundary {
            continue;
        }
        let Some(close) = lower[after..].find('>') else {
            break;
        };
        let end = after + close;
        let tag = &html[start..end];
        from = end + 1;
        let Some(rel) = html_attribute(tag, "rel") else {
            continue;
        };
        let rel_lower = rel.to_ascii_lowercase();
        if !rel_lower.contains("icon") {
            continue;
        }
        let Some(href) = html_attribute(tag, "href") else {
            continue;
        };
        let href = href.trim();
        if href.is_empty() || href.starts_with("data:") {
            continue;
        }
        let Some(url) = resolve_url(base, href) else {
            continue;
        };
        if scored.iter().any(|(_, existing)| existing == &url) {
            continue;
        }
        let icon_type = html_attribute(tag, "type")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let path_lower = url
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_png = icon_type.contains("png") || has_extension(&path_lower, "png");
        let is_svg = icon_type.contains("svg") || has_extension(&path_lower, "svg");
        let plain_icon = rel_lower.split_whitespace().any(|part| part == "icon");
        let rank = if plain_icon && (is_png || is_svg) {
            0
        } else if is_png || is_svg {
            1
        } else if plain_icon {
            2
        } else {
            3
        };
        scored.push((rank, url));
    }
    scored.sort_by_key(|(rank, _)| *rank);
    scored.into_iter().map(|(_, url)| url).collect()
}

/// Convert ICO file bytes to PNG through the Windows icon extractor.
fn ico_bytes_to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    if !bytes.starts_with(&[0, 0, 1, 0]) {
        return None;
    }
    let id = NEXT_TEMP_ICON_ID.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("pergo-icon-{}-{id}.ico", std::process::id()));
    std::fs::write(&path, bytes).ok()?;
    let png = extract_exe_icon_png(&path.to_string_lossy(), 0);
    let _ = std::fs::remove_file(&path);
    png
}

/// Convert downloaded bytes to icon bytes: PNG and SVG pass through, ICO is
/// converted to PNG.
fn icon_from_download(bytes: Vec<u8>) -> Option<Vec<u8>> {
    if is_png(&bytes) || is_svg(&bytes) {
        return Some(bytes);
    }
    ico_bytes_to_png(&bytes)
}

/// Download the best icon from a website: `<link rel="icon">` candidates
/// first, then `/favicon.ico`.
fn fetch_site_icon(site: &str) -> Option<Vec<u8>> {
    let base = site.trim();
    if !is_http_url(base) {
        return None;
    }
    let html = curl_bytes(base).map_or_else(String::new, |bytes| {
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let mut candidates = site_icon_candidates(base, &html);
    if let Some(origin) = origin_of(base) {
        let fallback = format!("{origin}/favicon.ico");
        if !candidates.iter().any(|url| url == &fallback) {
            candidates.push(fallback);
        }
    }
    for candidate in candidates.into_iter().take(4) {
        let Some(bytes) = curl_bytes(&candidate) else {
            continue;
        };
        if let Some(icon) = icon_from_download(bytes) {
            return Some(icon);
        }
    }
    None
}

/// Read a GitHub repository owner and name from a repository URL.
fn github_repo(url: &str) -> Option<(String, String)> {
    let text = url.trim().trim_start_matches("git+");
    let path = if let Some(rest) = text.strip_prefix("github:") {
        rest
    } else if let Some(rest) = text.strip_prefix(concat!("git", "@github.com:")) {
        rest
    } else {
        let (_, after_scheme) = text.split_once("://")?;
        let after_auth = after_scheme
            .rsplit_once('@')
            .map_or(after_scheme, |(_, rest)| rest);
        let (host, rest) = after_auth.split_once('/')?;
        let host = host.split_once(':').map_or(host, |(host, _)| host);
        if !host.eq_ignore_ascii_case("github.com") && !host.eq_ignore_ascii_case("www.github.com")
        {
            return None;
        }
        rest
    };
    let path = path.split(['#', '?']).next().unwrap_or(path);
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let owner = repo_part(parts.next()?)?;
    let repo = repo_part(parts.next()?)?;
    Some((owner, repo))
}

fn repo_part(part: &str) -> Option<String> {
    let cleaned = part.trim().trim_end_matches(".git");
    (!cleaned.is_empty()
        && cleaned
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
    .then(|| cleaned.to_string())
}

/// Homepage field of a GitHub repository, when it is set.
fn github_homepage(owner: &str, repo: &str) -> Option<String> {
    let url = format!("https://api.github.com/repos/{owner}/{repo}");
    let bytes = curl_bytes(&url)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let homepage = value.get("homepage")?.as_str()?.trim();
    is_http_url(homepage).then(|| homepage.trim_end_matches('/').to_string())
}

/// Website URL for a node package folder, from `package.json`. A GitHub
/// repository resolves through the GitHub API to its homepage field.
fn package_web_url(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("package.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let homepage = value
        .get("homepage")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|url| !url.is_empty());
    if let Some(url) = homepage {
        if let Some((owner, repo)) = github_repo(url) {
            return github_homepage(&owner, &repo);
        }
        if is_http_url(url) {
            return Some(url.trim_end_matches('/').to_string());
        }
    }
    let repository = match value.get("repository") {
        Some(serde_json::Value::String(url)) => Some(url.trim()),
        Some(serde_json::Value::Object(obj)) => obj
            .get("url")
            .and_then(serde_json::Value::as_str)
            .map(str::trim),
        _ => None,
    }?;
    let (owner, repo) = github_repo(repository)?;
    github_homepage(&owner, &repo)
}

/// Fetch a package's remote icon: the website icon from `package.json` first,
/// then the first supported remote image in its markdown documents.
fn remote_package_icon(dir: &Path) -> Option<Vec<u8>> {
    if let Some(site) = package_web_url(dir)
        && let Some(bytes) = fetch_site_icon(&site)
    {
        return Some(bytes);
    }
    for image in doc_images_in_dir(dir) {
        let DocImage::Remote(url) = image else {
            continue;
        };
        if let Some(bytes) = curl_bytes(&url).and_then(icon_from_download) {
            return Some(bytes);
        }
    }
    None
}

/// Convert one icon request to PNG or SVG bytes. Returns `None` when no icon
/// is found.
pub fn load_icon(request: &IconRequest) -> Option<Vec<u8>> {
    if request.index == REMOTE_SITE_ICON {
        return remote_package_icon(Path::new(&request.path));
    }
    if request.index == RECYCLE_BIN_ICON {
        return recycle_bin_icon_png();
    }
    if request.index < 0 {
        let dir = Path::new(&request.path);
        if let Some(bytes) = read_store_logo(dir) {
            return Some(bytes);
        }
        let exe = exe_in_dir(dir, "")?;
        return extract_exe_icon_png(&exe.to_string_lossy(), 0);
    }
    if has_extension(&request.path, "png") {
        let bytes = std::fs::read(&request.path).ok()?;
        return is_png(&bytes).then_some(bytes);
    }
    if has_extension(&request.path, "svg") {
        let bytes = std::fs::read(&request.path).ok()?;
        return is_svg(&bytes).then_some(bytes);
    }
    extract_exe_icon_png(&request.path, request.index)
}

#[cfg(windows)]
fn recycle_bin_icon_png() -> Option<Vec<u8>> {
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{
        FOLDERID_RecycleBinFolder, ILFree, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_PIDL,
        SHGetFileInfoW, SHGetKnownFolderIDList,
    };
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
    use windows::core::PCWSTR;
    let folder_id = FOLDERID_RecycleBinFolder;
    let pidl = {
        #[allow(unsafe_code)]
        unsafe {
            SHGetKnownFolderIDList(&raw const folder_id, 0, None)
        }
    }
    .ok()?;
    let mut info = SHFILEINFOW::default();
    let result = {
        #[allow(unsafe_code)]
        unsafe {
            SHGetFileInfoW(
                PCWSTR(pidl.cast()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&raw mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_PIDL | SHGFI_ICON | SHGFI_LARGEICON,
            )
        }
    };
    {
        #[allow(unsafe_code)]
        unsafe {
            ILFree(Some(pidl.cast()));
        }
    }
    if result == 0 || info.hIcon.is_invalid() {
        return None;
    }
    let png = hicon_to_png(info.hIcon);
    {
        #[allow(unsafe_code)]
        unsafe {
            let _ = DestroyIcon(info.hIcon);
        }
    }
    png
}

#[cfg(not(windows))]
fn recycle_bin_icon_png() -> Option<Vec<u8>> {
    None
}

fn extract_exe_icon_png(path: &str, index: i32) -> Option<Vec<u8>> {
    let hicon = load_hicon(path, index)?;
    let result = hicon_to_png(hicon);
    #[allow(unsafe_code)]
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(hicon);
    }
    result
}

#[cfg(windows)]
fn load_hicon(path: &str, index: i32) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{
        ExtractIconExW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW,
    };
    use windows::Win32::UI::WindowsAndMessaging::HICON;
    use windows::core::PCWSTR;
    let wide = util::wide(path);
    if index >= 0 {
        let mut large = HICON::default();
        let count = {
            #[allow(unsafe_code)]
            unsafe {
                ExtractIconExW(PCWSTR(wide.as_ptr()), index, Some(&raw mut large), None, 1)
            }
        };
        if count > 0 && !large.is_invalid() {
            return Some(large);
        }
    }
    let mut info = SHFILEINFOW::default();
    let result = {
        #[allow(unsafe_code)]
        unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&raw mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            )
        }
    };
    (result != 0 && !info.hIcon.is_invalid()).then_some(info.hIcon)
}

#[cfg(not(windows))]
fn load_hicon(_path: &str, _index: i32) -> Option<()> {
    None
}

#[cfg(windows)]
fn hicon_to_png(hicon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, GetDIBits, GetObjectW, HGDIOBJ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};
    let mut info = ICONINFO::default();
    let got_info = {
        #[allow(unsafe_code)]
        unsafe {
            GetIconInfo(hicon, &raw mut info).is_ok()
        }
    };
    if !got_info {
        return None;
    }
    let result = (|| {
        let mut bmp = BITMAP::default();
        let got = {
            #[allow(unsafe_code)]
            unsafe {
                GetObjectW(
                    HGDIOBJ(info.hbmColor.0),
                    std::mem::size_of::<BITMAP>() as i32,
                    Some((&raw mut bmp).cast()),
                )
            }
        };
        if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight == 0 {
            return None;
        }
        let width = bmp.bmWidth as u32;
        let height = bmp.bmHeight.unsigned_abs();
        let dc = {
            #[allow(unsafe_code)]
            unsafe {
                CreateCompatibleDC(None)
            }
        };
        if dc.is_invalid() {
            return None;
        }
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let lines = {
            #[allow(unsafe_code)]
            unsafe {
                GetDIBits(
                    dc,
                    info.hbmColor,
                    0,
                    height,
                    Some(pixels.as_mut_ptr().cast()),
                    &raw mut bi,
                    DIB_RGB_COLORS,
                )
            }
        };
        let has_alpha = lines > 0 && pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
        if lines > 0 && !has_alpha && !info.hbmMask.is_invalid() {
            let row_bytes = width.div_ceil(32) * 4;
            let mut mask_bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 1,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut mask = vec![0u8; (row_bytes * height) as usize];
            let mask_lines = {
                #[allow(unsafe_code)]
                unsafe {
                    GetDIBits(
                        dc,
                        info.hbmMask,
                        0,
                        height,
                        Some(mask.as_mut_ptr().cast()),
                        &raw mut mask_bi,
                        DIB_RGB_COLORS,
                    )
                }
            };
            if mask_lines > 0 {
                for y in 0..height {
                    for x in 0..width {
                        let bit = (mask[(y * row_bytes + x / 8) as usize] >> (7 - (x % 8))) & 1;
                        let offset = ((y * width + x) * 4 + 3) as usize;
                        pixels[offset] = if bit == 1 { 0 } else { 255 };
                    }
                }
            }
        }
        {
            #[allow(unsafe_code)]
            unsafe {
                let _ = DeleteDC(dc);
            }
        }
        if lines == 0 {
            return None;
        }
        for px in pixels.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().ok()?;
            writer.write_image_data(&pixels).ok()?;
        }
        Some(out)
    })();
    #[allow(unsafe_code)]
    unsafe {
        if !info.hbmColor.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
        }
        if !info.hbmMask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
        }
    }
    result
}

#[cfg(not(windows))]
fn hicon_to_png(_hicon: ()) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::{IconRequest, load_icon, normalized, parse_display_icon};

    #[test]
    fn parses_display_icon_with_index() {
        let parsed = parse_display_icon("\"C:\\Program Files\\App, Inc\\app.exe\",2");
        assert_eq!(
            parsed,
            Some(("C:\\Program Files\\App, Inc\\app.exe".to_string(), 2))
        );
    }

    #[test]
    fn parses_plain_icon_path() {
        let parsed = parse_display_icon("C:\\App\\icon.ico");
        assert_eq!(parsed, Some(("C:\\App\\icon.ico".to_string(), 0)));
    }

    #[test]
    fn rejects_empty_icon() {
        assert_eq!(parse_display_icon("   "), None);
    }

    #[test]
    fn normalizes_names_for_matching() {
        assert_eq!(normalized("Visual Studio Code"), "visualstudiocode");
    }

    #[cfg(windows)]
    #[test]
    fn extracts_png_icon_from_shell_dll() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let request = IconRequest {
            key: "test".to_string(),
            path: format!("{root}\\System32\\shell32.dll"),
            index: 0,
        };
        let png = load_icon(&request);
        assert!(png.is_some_and(|bytes| bytes.starts_with(&[0x89, b'P', b'N', b'G'])));
    }

    #[cfg(windows)]
    #[test]
    fn loads_recycle_bin_shell_icon() {
        let request = IconRequest {
            key: "junk|recycle-bin".to_string(),
            path: String::new(),
            index: -2,
        };
        let png = load_icon(&request);
        assert!(png.is_some_and(|bytes| bytes.starts_with(&[0x89, b'P', b'N', b'G'])));
    }

    #[test]
    fn cache_groups_pick_app_icons_and_keep_broom_fallback() {
        use super::{junk_icon_candidates, junk_key, junk_request};
        use pergo_core::base::model::{JunkCategory, JunkGroup};
        use std::path::{Path, PathBuf};
        let env = |key: &str| match key {
            "ProgramFiles" => Some(PathBuf::from(r"C:\PF")),
            "ProgramFiles(x86)" => Some(PathBuf::from(r"C:\PF86")),
            "LOCALAPPDATA" => Some(PathBuf::from(r"C:\Local")),
            "SystemRoot" => Some(PathBuf::from(r"C:\Win")),
            _ => None,
        };
        let edge = junk_icon_candidates("edge-cache", &env);
        assert_eq!(
            edge.first().map(PathBuf::as_path),
            Some(Path::new(r"C:\PF86\Microsoft\Edge\Application\msedge.exe"))
        );
        let firefox = junk_icon_candidates("firefox-cache-roaming", &env);
        assert!(firefox.first().is_some_and(|path| {
            path.to_string_lossy()
                .ends_with(r"Mozilla Firefox\firefox.exe")
        }));
        let update = junk_icon_candidates("windows-update-cache", &env);
        assert_eq!(
            update.first().map(PathBuf::as_path),
            Some(Path::new(r"C:\Win\System32\usoclient.exe"))
        );
        let group = |id: &str| JunkGroup {
            id: id.to_string(),
            name: id.to_string(),
            category: JunkCategory::UserTemp,
            detail: String::new(),
            size: 0,
            files: 0,
            paths: Vec::new(),
            recycle: false,
            selected: false,
        };
        assert!(junk_request(&group("junk-extensions")).is_none());
        let key = junk_key(&group("recycle-bin"));
        let recycle = junk_request(&group("recycle-bin"));
        assert_eq!(
            recycle
                .as_ref()
                .map(|request| (request.key.as_str(), request.index)),
            Some((key.as_str(), -2))
        );
    }

    fn temp_icon_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pergo-icons-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            std::fs::create_dir_all(&dir).is_ok(),
            "create icon test dir"
        );
        dir
    }

    #[test]
    fn exe_in_dir_skips_helper_exes_and_matches_by_name() {
        use super::exe_in_dir;
        let dir = temp_icon_dir("exe");
        for name in ["BsSndRpt.exe", "RelicCardinal.exe", "gamelaunchhelper.exe"] {
            assert!(std::fs::write(dir.join(name), b"").is_ok(), "write {name}");
        }
        // No name target: first non-helper exe wins over crash reporters.
        assert_eq!(
            exe_in_dir(&dir, "")
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
            Some("RelicCardinal.exe".to_string())
        );
        // Name match beats everything.
        assert!(std::fs::write(dir.join("AgeOfEmpiresIV.exe"), b"").is_ok());
        assert_eq!(
            exe_in_dir(&dir, "Age of Empires IV")
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
            Some("AgeOfEmpiresIV.exe".to_string())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_logo_comes_from_the_manifest() {
        use super::read_store_logo;
        let dir = temp_icon_dir("logo");
        let logos = dir.join("logos");
        assert!(std::fs::create_dir_all(&logos).is_ok(), "create logos dir");
        let png = b"\x89PNG\r\n\x1a\nfake";
        assert!(std::fs::write(logos.join("SmallLogo.png"), png).is_ok());
        assert!(std::fs::write(logos.join("GraphicsLogo.png"), b"other").is_ok());
        assert!(
            std::fs::write(
                dir.join("appxmanifest.xml"),
                r#"<Package><Applications><Application Id="Game"><uap:VisualElements Square44x44Logo="logos\SmallLogo.png" Square150x150Logo="logos\GraphicsLogo.png"/></Application></Applications></Package>"#,
            )
            .is_ok(),
            "write manifest"
        );
        assert_eq!(read_store_logo(&dir), Some(png.to_vec()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generic_hosts_are_not_display_icons() {
        use super::is_generic_host_path;
        assert!(is_generic_host_path(r"C:\Steam\steam.exe"));
        assert!(is_generic_host_path(r"C:\Windows\System32\msiexec.exe"));
        assert!(!is_generic_host_path(r"D:\Games\AoE4\RelicCardinal.exe"));
    }

    #[test]
    fn package_icon_uses_matching_installed_row() {
        use super::package_request_with_item;
        use pergo_core::base::model::{InstalledItem, Package};
        let dir = temp_icon_dir("pkg-installed");
        let exe = dir.join("photocraft.exe");
        assert!(std::fs::write(&exe, b"").is_ok(), "write exe");
        let pkg = Package {
            name: "PhotoCraft".to_string(),
            id: "ArtCraft.PhotoCraft".to_string(),
            current: "0.24.6".to_string(),
            available: "0.25.0".to_string(),
            source: "winget".to_string(),
            selected: false,
        };
        let item = InstalledItem {
            source: "programs".to_string(),
            id: r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PhotoCraft".to_string(),
            name: "PhotoCraft".to_string(),
            install_location: dir.to_string_lossy().into_owned(),
            ..InstalledItem::default()
        };
        let Some(request) = package_request_with_item(&pkg, Some(&item)) else {
            panic!("installed row icon");
        };
        assert_eq!(request.key, "winget|ArtCraft.PhotoCraft");
        assert!(request.path.ends_with("photocraft.exe"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn package_icons_check_manager_folders() {
        use super::{package_icon_request, package_key};
        use pergo_core::base::model::{InstalledItem, Package};
        let base = temp_icon_dir("pkg");
        let env = |key: &str| match key {
            "SCOOP" => Some(base.join("scoop")),
            "USERPROFILE" => Some(base.join("profile")),
            "LOCALAPPDATA" => Some(base.join("local")),
            "ChocolateyInstall" => Some(base.join("choco")),
            _ => None,
        };
        // Scoop app: a local icon in the manifest wins over the executable.
        let scoop_current = base
            .join("scoop")
            .join("apps")
            .join("example")
            .join("current");
        assert!(std::fs::create_dir_all(scoop_current.join("bin")).is_ok());
        assert!(std::fs::write(scoop_current.join("bin").join("example.exe"), b"").is_ok());
        assert!(std::fs::write(scoop_current.join("example.ico"), b"ico").is_ok());
        assert!(
            std::fs::write(
                scoop_current.join("manifest.json"),
                r#"{"icon":"example.ico"}"#
            )
            .is_ok()
        );
        let scoop = package_icon_request("scoop", "Example", "Example", &env);
        assert!(
            scoop
                .as_ref()
                .is_some_and(|r| r.index == 0 && r.path.ends_with("example.ico")),
            "scoop icon from manifest"
        );

        // Winget portable package unpacked into a child folder with bin/tool.exe.
        let winget_bin = base
            .join("local")
            .join("Microsoft")
            .join("WinGet")
            .join("Packages")
            .join("Vendor.Tool_Microsoft.Winget.Source_8wekyb3d8bbwe")
            .join("tool-1.0")
            .join("bin");
        assert!(std::fs::create_dir_all(&winget_bin).is_ok());
        assert!(std::fs::write(winget_bin.join("tool.exe"), b"").is_ok());
        let winget = package_icon_request("winget", "Vendor.Tool", "Tool 1.0", &env);
        assert!(
            winget
                .as_ref()
                .is_some_and(|r| r.path.ends_with("tool.exe")),
            "winget nested exe"
        );

        // Winget package with an Appx manifest uses the logo reader on the folder.
        let appx_dir = base
            .join("local")
            .join("Microsoft")
            .join("WinGet")
            .join("Packages")
            .join("Vendor.App_Microsoft.Winget.Source_8wekyb3d8bbwe");
        assert!(std::fs::create_dir_all(&appx_dir).is_ok());
        assert!(std::fs::write(appx_dir.join("AppxManifest.xml"), "<Package/>").is_ok());
        let appx = package_icon_request("winget", "Vendor.App", "App", &env);
        assert!(
            appx.as_ref().is_some_and(|r| r.index == -1
                && r.path
                    .ends_with("Vendor.App_Microsoft.Winget.Source_8wekyb3d8bbwe")),
            "winget appx manifest folder"
        );

        // Chocolatey package exe in tools.
        let choco_tools = base.join("choco").join("lib").join("tool").join("tools");
        assert!(std::fs::create_dir_all(&choco_tools).is_ok());
        assert!(std::fs::write(choco_tools.join("tool.exe"), b"").is_ok());
        let choco = package_icon_request("choco", "tool", "Tool", &env);
        assert!(
            choco.as_ref().is_some_and(|r| r.path.ends_with("tool.exe")),
            "choco exe"
        );

        // pnpm global package with package.json but no icon: website fallback.
        let pnpm_pkg = base
            .join("local")
            .join("pnpm")
            .join("global")
            .join("v11")
            .join("81fc-18f3992b66a8ac3c-0")
            .join("node_modules")
            .join("@opencode")
            .join("cli");
        assert!(std::fs::create_dir_all(&pnpm_pkg).is_ok());
        assert!(
            std::fs::write(
                pnpm_pkg.join("package.json"),
                r#"{"repository":{"type":"git","url":"git+https://github.com/anomalyco/opencode.git"}}"#
            )
            .is_ok()
        );
        let remote = package_icon_request("pnpm", "@opencode/cli", "@opencode/cli", &env);
        assert!(
            remote
                .as_ref()
                .is_some_and(|r| r.index == -3 && r.path.ends_with("cli")),
            "pnpm package uses website icon request"
        );
        assert!(
            super::package_dirs("pnpm", "@opencode/cli", &env)
                .first()
                .is_some_and(|dir| dir
                    .to_string_lossy()
                    .replace('\\', "/")
                    .ends_with("node_modules/@opencode/cli")),
            "pnpm package location"
        );
        let web_dir = base.join("web");
        assert!(std::fs::create_dir_all(&web_dir).is_ok());
        assert!(
            std::fs::write(
                web_dir.join("package.json"),
                r#"{"homepage":"https://example.com/app/"}"#
            )
            .is_ok()
        );
        assert_eq!(
            super::package_web_url(&web_dir).as_deref(),
            Some("https://example.com/app")
        );

        assert!(package_icon_request("pip", "numpy", "numpy", &env).is_none());
        let pkg = Package {
            name: "Tool 1.0".to_string(),
            id: "Vendor.Tool".to_string(),
            current: "1.0".to_string(),
            available: "2.0".to_string(),
            source: "winget".to_string(),
            selected: false,
        };
        assert_eq!(package_key(&pkg), "winget|Vendor.Tool");
        assert_eq!(
            package_key(&pkg),
            super::item_key(&InstalledItem::from_package(&pkg))
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn item_request_finds_gog_icon_on_another_drive() {
        use super::item_request_with_drives;
        use pergo_core::base::model::InstalledItem;
        let base = temp_icon_dir("gog-drive");
        let game = base.join("Games [OFFLINE]").join("Cyberpunk 2077");
        assert!(std::fs::create_dir_all(&game).is_ok());
        let icon = game.join("goggame-1423049311.ico");
        assert!(std::fs::write(&icon, b"ico").is_ok());
        let actual = icon.to_string_lossy().into_owned();
        let real_drive = actual.chars().next().unwrap_or('C');
        let fake_drive = if real_drive.eq_ignore_ascii_case(&'Z') {
            'Y'
        } else {
            'Z'
        };
        let fake_dir = format!("{fake_drive}{}", &game.to_string_lossy()[1..]);
        let item = InstalledItem {
            source: "programs".to_string(),
            id: "HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\1423049311_is1"
                .to_string(),
            name: "Cyberpunk 2077".to_string(),
            install_location: fake_dir.clone(),
            display_icon: format!("{fake_dir}\\goggame-1423049311.ico"),
            ..InstalledItem::default()
        };
        let Some(request) = item_request_with_drives(&item, &[real_drive]) else {
            panic!("expected an icon request");
        };
        assert_eq!(request.key, super::item_key(&item));
        assert_eq!(std::path::Path::new(&request.path), icon.as_path());
        assert_eq!(request.index, 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn item_request_uses_install_folder_on_another_drive() {
        use super::item_request_with_drives;
        use pergo_core::base::model::InstalledItem;
        let base = temp_icon_dir("gog-exe-drive");
        let game = base.join("Games [OFFLINE]").join("Phantom Liberty");
        assert!(std::fs::create_dir_all(&game).is_ok());
        let exe = game.join("Cyberpunk2077.exe");
        assert!(std::fs::write(&exe, b"").is_ok());
        let game_text = game.to_string_lossy().into_owned();
        let real_drive = game_text.chars().next().unwrap_or('C');
        let fake_drive = if real_drive.eq_ignore_ascii_case(&'Z') {
            'Y'
        } else {
            'Z'
        };
        let fake_dir = format!("{fake_drive}{}", &game_text[1..]);
        let item = InstalledItem {
            source: "programs".to_string(),
            id: "HKLM\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\1256837418_is1"
                .to_string(),
            name: "Cyberpunk 2077: Phantom Liberty".to_string(),
            install_location: fake_dir,
            ..InstalledItem::default()
        };
        let Some(request) = item_request_with_drives(&item, &[real_drive]) else {
            panic!("expected an exe icon request");
        };
        assert_eq!(std::path::Path::new(&request.path), exe.as_path());
        assert_eq!(request.index, 0);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(windows)]
    #[test]
    fn extracts_png_icon_from_ico_file() {
        // The app icon fixture lives with the binary crate (it is embedded
        // into pergo.exe by its build script).
        let path =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pergo/assets/icon.ico");
        let request = IconRequest {
            key: "test-ico".to_string(),
            path: path.to_string_lossy().into_owned(),
            index: 0,
        };
        let png = load_icon(&request);
        assert!(png.is_some_and(|bytes| bytes.starts_with(&[0x89, b'P', b'N', b'G'])));
    }

    #[test]
    fn detects_svg_icon_bytes() {
        use super::is_svg;
        assert!(is_svg(b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"));
        assert!(is_svg(
            b"\xEF\xBB\xBF  <?xml version=\"1.0\"?>\n<!-- logo -->\n<svg></svg>"
        ));
        assert!(!is_svg(b"<html><body>no</body></html>"));
        assert!(!is_svg(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn markdown_docs_find_logo_and_skip_badges() {
        use super::{DocImage, doc_images_in_dir};
        let dir = temp_icon_dir("docs-remote");
        let readme = r#"<p align="center"><picture>
<source media="(prefers-color-scheme: dark)" srcset="https://oxc.rs/oxc-light.svg">
<source media="(prefers-color-scheme: light)" srcset="https://oxc.rs/oxc-dark.svg">
<img alt="Oxc logo" src="https://oxc.rs/oxc-dark.svg" height="60">
</picture></p>

[![MIT licensed][license-badge]][license-url]
[![CI][ci-badge]][ci-url]

[license-badge]: https://img.shields.io/badge/license-MIT-blue.svg
[ci-badge]: https://github.com/example/repo/actions/workflows/ci.yml/badge.svg
"#;
        assert!(std::fs::write(dir.join("README.md"), readme).is_ok());
        let images = doc_images_in_dir(&dir);
        assert_eq!(
            images.first(),
            Some(&DocImage::Remote("https://oxc.rs/oxc-dark.svg".to_string()))
        );
        assert_eq!(images.len(), 2);
        assert!(images.iter().all(|image| match image {
            DocImage::Remote(url) => !url.contains("shields.io") && !url.contains("badge"),
            DocImage::Local(_) => false,
        }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn package_icon_request_reads_markdown_images() {
        use super::{DocImage, doc_images_in_dir, package_icon_request};
        let base = temp_icon_dir("docs-pkg");
        let env = |key: &str| match key {
            "SCOOP" => Some(base.join("scoop")),
            "USERPROFILE" => Some(base.join("profile")),
            "LOCALAPPDATA" => Some(base.join("local")),
            "ChocolateyInstall" => Some(base.join("choco")),
            _ => None,
        };
        let pnpm_root = base
            .join("local")
            .join("pnpm")
            .join("global")
            .join("v11")
            .join("abcdef-0")
            .join("node_modules");
        // Local image referenced from README wins; no explicit icon file.
        let local_pkg = pnpm_root.join("doc-tool");
        let assets = local_pkg.join("assets");
        assert!(std::fs::create_dir_all(&assets).is_ok());
        assert!(
            std::fs::write(
                assets.join("brand.svg"),
                r#"<svg xmlns="http://www.w3.org/2000/svg"></svg>"#
            )
            .is_ok()
        );
        assert!(
            std::fs::write(
                local_pkg.join("README.md"),
                "![Doc tool logo](assets/brand.svg)\n"
            )
            .is_ok()
        );
        let request = package_icon_request("pnpm", "doc-tool", "doc-tool", &env);
        assert!(
            request
                .as_ref()
                .is_some_and(|r| r.index == 0 && r.path.ends_with("brand.svg")),
            "local markdown icon"
        );
        assert!(request.as_ref().and_then(super::load_icon).is_some());

        // A local SVG named like a logo is also a direct icon file.
        let svg_pkg = pnpm_root.join("svg-tool");
        assert!(std::fs::create_dir_all(&svg_pkg).is_ok());
        assert!(
            std::fs::write(
                svg_pkg.join("logo.svg"),
                r#"<svg xmlns="http://www.w3.org/2000/svg"></svg>"#
            )
            .is_ok()
        );
        let svg = package_icon_request("pnpm", "svg-tool", "svg-tool", &env);
        assert!(
            svg.as_ref()
                .is_some_and(|r| r.index == 0 && r.path.ends_with("logo.svg")),
            "local svg icon"
        );

        // A README-only package with a remote logo uses the remote request.
        let remote_pkg = pnpm_root.join("remote-tool");
        assert!(std::fs::create_dir_all(&remote_pkg).is_ok());
        assert!(
            std::fs::write(
                remote_pkg.join("README.md"),
                "<img alt=\"Remote tool logo\" src=\"https://example.test/logo.svg\">\n"
            )
            .is_ok()
        );
        let remote_docs = doc_images_in_dir(&remote_pkg);
        assert_eq!(
            remote_docs.first(),
            Some(&DocImage::Remote(
                "https://example.test/logo.svg".to_string()
            ))
        );
        let remote = package_icon_request("pnpm", "remote-tool", "remote-tool", &env);
        assert!(
            remote
                .as_ref()
                .is_some_and(|r| r.index == -3 && r.path.ends_with("remote-tool")),
            "README remote icon request"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn finds_site_icon_links_and_github_repos() {
        use super::{github_repo, resolve_url, site_icon_candidates};
        let html = r#"<html><head><link rel="icon" type="image/png" href="/favicon-96x96-v3.png" sizes="96x96"/><link rel="shortcut icon" href="/favicon-v3.ico"/><link rel="apple-touch-icon" href="https://example.com/apple.png"/><link rel="icon" type="image/svg+xml" href="/logo-without-border.svg"/></head></html>"#;
        let candidates = site_icon_candidates("https://opencode.ai/", html);
        assert_eq!(
            candidates.first().map(String::as_str),
            Some("https://opencode.ai/favicon-96x96-v3.png")
        );
        assert!(
            candidates
                .iter()
                .any(|url| url.ends_with("logo-without-border.svg"))
        );
        assert_eq!(
            resolve_url("https://opencode.ai/", "assets/icon.png").as_deref(),
            Some("https://opencode.ai/assets/icon.png")
        );
        assert_eq!(
            resolve_url("https://opencode.ai", "//cdn.example.com/icon.png").as_deref(),
            Some("https://cdn.example.com/icon.png")
        );
        assert_eq!(
            github_repo("git+https://github.com/anomalyco/opencode.git"),
            Some(("anomalyco".to_string(), "opencode".to_string()))
        );
        assert_eq!(
            github_repo("https://github.com/anomalyco/opencode#readme"),
            Some(("anomalyco".to_string(), "opencode".to_string()))
        );
        assert_eq!(github_repo("https://example.com/tool"), None);
    }
}
