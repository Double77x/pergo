//! Scan and delete leftover registry keys, registry values, files, and folders
//! after an uninstall. The matcher uses the shared leftover rules (see
//! [`leftover_scan`]). Microsoft Store package data is handled separately.

#[cfg(test)]
use crate::base::model::InstalledProgram;
use crate::base::model::{CleanupTarget, InstalledItem, LeftoverItem, LeftoverKind};
use crate::base::util;
use crate::cleanup::leftover_scan;
use crate::system::backup;
use crate::system::registry;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Search tokens built from the program names and publishers.
#[cfg(test)]
pub fn tokens_for(programs: &[InstalledProgram]) -> Vec<String> {
    let mut out = Vec::new();
    for p in programs {
        for token in leftover_scan::Tokens::for_program(p).flattened() {
            if !out.contains(&token) {
                out.push(token);
            }
        }
    }
    out.sort_by_key(|t| std::cmp::Reverse(t.len()));
    out
}

#[cfg(test)]
fn contains_token(text: &str, tokens: &[String]) -> bool {
    let lower = text.to_ascii_lowercase();
    tokens.iter().any(|t| lower.contains(t.as_str()))
}

/// Delete one leftover item. Registry keys and values are backed up first when
/// enabled; files and folders go to the Recycle Bin. Already missing items are
/// treated as successfully removed.
pub fn delete_item(
    item: &LeftoverItem,
    backup_enabled: bool,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    match item.kind {
        LeftoverKind::RegistryKey => {
            let Some(root) = item.root else {
                return Err("The registry key has no root hive.".to_string());
            };
            if !registry::key_exists(root, &item.key_path, item.view)? {
                out("Already removed".to_string());
                return Ok(());
            }
            if backup_enabled {
                let label = item.path.rsplit('\\').next().unwrap_or("key");
                match backup::create_registry_backup(&item.path, label) {
                    Ok(entry) => out(format!("Backup: {}", entry.file)),
                    Err(e) => return Err(format!("backup failed, key not deleted: {e}")),
                }
            }
            registry::delete_key(root, &item.key_path, item.view)
        }
        LeftoverKind::RegistryValue => {
            let Some(root) = item.root else {
                return Err("The registry value has no root hive.".to_string());
            };
            if !registry::value_exists(root, &item.key_path, &item.value_name, item.view)? {
                out("Already removed".to_string());
                return Ok(());
            }
            if backup_enabled {
                let source = format!("{}\\{}", root.short(), item.key_path);
                let label = item.path.rsplit('\\').next().unwrap_or("value");
                match backup::create_registry_backup(&source, label) {
                    Ok(entry) => out(format!("Backup: {}", entry.file)),
                    Err(e) => return Err(format!("backup failed, value not deleted: {e}")),
                }
            }
            registry::delete_value(root, &item.key_path, &item.value_name, item.view)
        }
        LeftoverKind::Folder | LeftoverKind::File => {
            let path = Path::new(&item.path);
            if std::fs::symlink_metadata(path).is_err() {
                out("Already removed".to_string());
                return Ok(());
            }
            util::recycle_path(path)
        }
    }
}

const PROTECTED_ENV_VARS: &[&str] = &[
    "ProgramFiles",
    "ProgramFiles(x86)",
    "PROGRAMDATA",
    "WINDIR",
    "SystemRoot",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PUBLIC",
];

const SHARED_SUBDIRS: &[&str] = &[
    "apps",
    "persist",
    "shims",
    "buckets",
    "cache",
    "lib",
    "bin",
    "tools",
    "logs",
    "node_modules",
];

/// True for shared system or package manager roots that cleanup must never
/// select as a leftover.
pub(crate) fn is_protected_path(path: &Path) -> bool {
    let text = norm_path(path);
    if text.len() <= 3 && text.ends_with(':') {
        return true;
    }
    for var in PROTECTED_ENV_VARS {
        let Ok(base) = std::env::var(var) else {
            continue;
        };
        let base = norm_path(Path::new(&base));
        if base.is_empty() {
            continue;
        }
        if text == base {
            return true;
        }
        if (*var == "WINDIR" || *var == "SystemRoot")
            && text
                .strip_prefix(base.as_str())
                .is_some_and(|rest| rest.starts_with('\\'))
        {
            return true;
        }
    }
    let shared = [
        util::env_path("USERPROFILE").map(|p| p.join("scoop")),
        util::env_path("PROGRAMDATA").map(|p| p.join("chocolatey")),
        util::env_path("APPDATA").map(|p| p.join("npm")),
    ];
    for root in shared.into_iter().flatten() {
        let root = norm_path(&root);
        if text == root {
            return true;
        }
        if let Some(sub) = text
            .strip_prefix(root.as_str())
            .and_then(|rest| rest.strip_prefix('\\'))
            && SHARED_SUBDIRS.contains(&sub)
        {
            return true;
        }
    }
    false
}

/// Lowercase path with forward slashes changed to backslashes and no trailing
/// backslash. Shared by leftover cleanup, the leftover scan, and junk coverage.
pub(crate) fn norm_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn shim_files(dir: &Path, id: &str) -> Vec<PathBuf> {
    let base = id.rsplit('/').next().unwrap_or(id);
    let mut out = Vec::new();
    for ext in ["", ".exe", ".cmd", ".bat", ".ps1", "-shim.exe"] {
        let path = dir.join(format!("{base}{ext}"));
        if path.is_file() {
            out.push(path);
        }
    }
    out
}

fn global_node_roots(manager: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(output) = util::hidden_command(manager).args(["root", "-g"]).output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !text.is_empty() {
            roots.push(PathBuf::from(text));
        }
    }
    if roots.is_empty() {
        if manager == "npm" {
            if let Some(roaming) = util::env_path("APPDATA") {
                roots.push(roaming.join("npm"));
            }
        } else if let Some(local) = util::env_path("LOCALAPPDATA") {
            roots.push(local.join("pnpm").join("global"));
        }
    }
    roots
}

/// Source-specific folders that belong to one manager package. Shared roots,
/// stores, caches, and interpreters are never included.
pub fn source_paths(source: &str, id: &str) -> Vec<PathBuf> {
    let id = id.trim();
    if id.is_empty() {
        return Vec::new();
    }
    let name = id.rsplit('/').next().unwrap_or(id);
    let mut out: Vec<PathBuf> = Vec::new();
    match source {
        "scoop" => {
            if let Some(profile) = util::env_path("USERPROFILE") {
                let scoop = profile.join("scoop");
                out.push(scoop.join("apps").join(name));
                out.push(scoop.join("persist").join(name));
                out.extend(shim_files(&scoop.join("shims"), name));
            }
        }
        "choco" => {
            if let Some(pd) = util::env_path("PROGRAMDATA") {
                let choco = pd.join("chocolatey");
                out.push(choco.join("lib").join(name));
                out.extend(shim_files(&choco.join("bin"), name));
            }
        }
        "npm" | "pnpm" => {
            for root in global_node_roots(source) {
                let modules = if root.ends_with("node_modules") {
                    root.clone()
                } else {
                    root.join("node_modules")
                };
                out.push(modules.join(id));
                if source == "npm"
                    && let Some(bin) = modules.parent()
                {
                    out.extend(shim_files(bin, name));
                }
            }
            if source == "pnpm"
                && let Some(bin) = util::env_path("PNPM_HOME")
                    .or_else(|| util::env_path("LOCALAPPDATA").map(|local| local.join("pnpm")))
            {
                out.extend(shim_files(&bin, name));
            }
        }
        "bun" => {
            let root = util::env_path("BUN_INSTALL")
                .or_else(|| util::env_path("USERPROFILE").map(|profile| profile.join(".bun")));
            if let Some(root) = root {
                out.push(
                    root.join("install")
                        .join("global")
                        .join("node_modules")
                        .join(id),
                );
                out.extend(shim_files(&root.join("bin"), name));
            }
        }
        "yarn" => {
            if let Some(local) = util::env_path("LOCALAPPDATA") {
                let global = local.join("Yarn").join("global");
                out.push(global.join("node_modules").join(id));
                out.extend(shim_files(&global, name));
            }
        }
        "pip" => {
            if let Some(roaming) = util::env_path("APPDATA") {
                for site in
                    util::expand_glob(&roaming.join("Python").join("*").join("site-packages"))
                {
                    out.push(site.join(name));
                    out.extend(util::expand_glob(&site.join(format!("{name}-*.dist-info"))));
                }
            }
        }
        "uv" => {
            if let Some(local) = util::env_path("LOCALAPPDATA") {
                out.push(local.join("uv").join("tools").join(name));
            }
        }
        _ => {}
    }
    out.retain(|p| {
        p.exists()
            && !is_protected_path(p)
            && !std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
    });
    out.sort();
    out.dedup();
    out
}

/// Capture cleanup data for an installed row before it is uninstalled.
pub fn target_for(item: &InstalledItem) -> CleanupTarget {
    let mut install_locations = Vec::new();
    let loc = util::expand_env(item.install_location.trim().trim_matches('"'));
    if !loc.is_empty() {
        let path = PathBuf::from(loc);
        if !is_protected_path(&path) {
            install_locations.push(path);
        }
    }
    let mut uninstall_commands = Vec::new();
    for cmd in [&item.uninstall_command, &item.quiet_uninstall_command] {
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            continue;
        }
        uninstall_commands.push(trimmed.to_string());
        let (exe, _) = util::parse_command_line(trimmed);
        let exe = util::expand_env(exe.trim_matches('"'));
        let lower = exe.to_ascii_lowercase();
        let is_exe = Path::new(&exe)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
        if is_exe
            && !lower.ends_with("msiexec.exe")
            && let Some(dir) = Path::new(&exe).parent()
            && dir.is_dir()
            && !is_protected_path(dir)
        {
            install_locations.push(dir.to_path_buf());
        }
    }
    install_locations.sort();
    install_locations.dedup();
    let mut registry_keys = Vec::new();
    if let Some(r) = &item.registry_ref {
        registry_keys.push(r.clone());
    }
    let store_family = item
        .store_app
        .then(|| item.package_family_name.trim().to_string())
        .filter(|s| !s.is_empty());
    let store_full = item
        .store_app
        .then(|| item.package_full_name.trim().to_string())
        .filter(|s| !s.is_empty());
    let source_roots = source_paths(&item.source, &item.id);
    let tokens = leftover_scan::tokens_for_registry(&item.name, &item.publisher);
    CleanupTarget {
        source: item.source.clone(),
        name: item.name.clone(),
        id: item.id.clone(),
        publisher: item.publisher.clone(),
        version: item.version.clone(),
        install_locations,
        uninstall_commands,
        registry_keys,
        store_family,
        store_full_name: store_full,
        source_roots,
        tokens,
    }
}

/// Scan leftovers for several targets and remove duplicate paths.
pub fn scan_targets(targets: &[CleanupTarget]) -> Vec<LeftoverItem> {
    let mut items: Vec<LeftoverItem> = Vec::new();
    let mut seen = HashSet::new();
    for item in leftover_scan::scan_targets(targets) {
        let id = format!("{}|{}", item.kind.label(), item.path.to_ascii_lowercase());
        if seen.insert(id) {
            items.push(item);
        }
    }
    items.sort_by(|a, b| {
        a.kind
            .order()
            .cmp(&b.kind.order())
            .then_with(|| util::cmp_ascii_lowercase(&a.path, &b.path))
    });
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::registry::{Root, View};

    fn sample(name: &str, publisher: &str, location: &str) -> InstalledProgram {
        InstalledProgram {
            name: name.to_string(),
            publisher: publisher.to_string(),
            version: String::new(),
            install_date: String::new(),
            size_kb: 0,
            install_location: location.to_string(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            display_icon: String::new(),
            website: String::new(),
            comment: String::new(),
            installer: String::new(),
            store_app: false,
            package_full_name: String::new(),
            package_family_name: String::new(),
            registry_key: String::new(),
            key_path: String::new(),
            root: Root::Hklm,
            view: View::Bit64,
            scope: "All users",
            arch: "64-bit",
            system_component: false,
            windows_installer: false,
            selected: false,
        }
    }

    #[test]
    fn tokens_skip_common_words() {
        let p = sample(
            "Example App Pro",
            "Example Corporation",
            "C:\\Program Files\\ExampleApp",
        );
        let tokens = tokens_for(&[p]);
        assert!(tokens.contains(&"example".to_string()));
        assert!(tokens.contains(&"example app pro".to_string()));
        assert!(tokens.contains(&"exampleapppro".to_string()));
        assert!(!tokens.contains(&"app".to_string()));
        assert!(!tokens.contains(&"pro".to_string()));
        assert!(!tokens.contains(&"corporation".to_string()));
        assert!(!tokens.contains(&"launcher".to_string()));
    }

    #[test]
    fn token_match_is_case_insensitive() {
        let tokens = vec!["example".to_string()];
        assert!(contains_token("Example Product", &tokens));
        assert!(!contains_token("Other Product", &tokens));
    }

    #[test]
    fn store_package_tokens_are_added() {
        let mut p = sample(
            "Calculator",
            "Microsoft",
            "C:\\Program Files\\WindowsApps\\calc",
        );
        p.store_app = true;
        p.package_family_name = "Microsoft.WindowsCalculator_8wekyb3d8bbwe".to_string();
        p.package_full_name = "Microsoft.WindowsCalculator_11_x64__8wekyb3d8bbwe".to_string();
        let tokens = tokens_for(&[p]);
        assert!(tokens.contains(&"windowscalculator".to_string()));
        assert!(tokens.contains(&"calculator".to_string()));
    }

    #[test]
    fn target_captures_store_and_command_data() {
        let mut item = InstalledItem::from_program(&sample(
            "Calculator",
            "Microsoft",
            "C:\\Program Files\\WindowsApps\\calc",
        ));
        item.source = "ms_store".to_string();
        item.store_app = true;
        item.package_family_name = "Microsoft.WindowsCalculator_8wekyb3d8bbwe".to_string();
        item.package_full_name = "Microsoft.WindowsCalculator_11_x64__8wekyb3d8bbwe".to_string();
        item.uninstall_command = "\"C:\\Apps\\Calc\\uninst.exe\" /S".to_string();
        let target = target_for(&item);
        assert_eq!(target.source, "ms_store");
        assert_eq!(
            target.store_family.as_deref(),
            Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe")
        );
        assert_eq!(target.uninstall_commands.len(), 1);
        assert_eq!(target.tokens, vec!["calculator".to_string()]);
    }

    #[test]
    fn target_tokens_follow_leftover_rules_for_artcraft() {
        let item = InstalledItem {
            source: "programs".to_string(),
            id: "{77E8719D-B207-41DC-AE63-E775A660700A}".to_string(),
            name: "ArtCraft Launcher".to_string(),
            publisher: "Learning Machines LLC".to_string(),
            ..InstalledItem::default()
        };
        let target = target_for(&item);
        assert!(target.tokens.contains(&"artcraft".to_string()));
        assert!(target.tokens.contains(&"artcraft launcher".to_string()));
        assert!(target.tokens.contains(&"artcraftlauncher".to_string()));
        assert!(!target.tokens.contains(&"launcher".to_string()));
        assert!(!target.tokens.contains(&"learning machines llc".to_string()));
    }

    #[test]
    fn protected_paths_skip_shared_roots() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        assert!(is_protected_path(Path::new(&root)));
        assert!(is_protected_path(Path::new(&format!("{root}\\System32"))));
        assert!(is_protected_path(Path::new("C:\\")));
        assert!(!is_protected_path(Path::new(
            "C:\\Program Files\\ExampleApp"
        )));
    }

    #[test]
    fn scan_targets_deduplicates_items() {
        let item = InstalledItem {
            source: "programs".to_string(),
            id: "Demo".to_string(),
            name: "Pergo Unlikely Leftover Demo".to_string(),
            ..InstalledItem::default()
        };
        let target = target_for(&item);
        let items = scan_targets(&[target.clone(), target]);
        let mut keys: Vec<String> = items
            .iter()
            .map(|i| format!("{}|{}", i.kind.label(), i.path.to_ascii_lowercase()))
            .collect();
        let before = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(before, keys.len());
    }
}
