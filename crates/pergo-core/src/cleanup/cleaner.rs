//! History and trace cleaners: Browsers Cleaner, Microsoft Office Cleaner,
//! and Windows Cleaner.

use crate::base::model::{CleanAction, CleanItem, RegValueBatch};
use crate::base::util;
use crate::system::registry::{self, Root, View};
use std::path::{Path, PathBuf};

/// Which cleaner to scan or clean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanKind {
    /// Browser history, cookies, cache, sessions, and form data.
    Browsers,
    /// Microsoft Office recent document lists.
    Office,
    /// Windows history, recent lists, temp files, and Recycle Bin.
    Windows,
}

fn push_item(items: &mut Vec<CleanItem>, id: &str, name: &str, detail: &str, files: Vec<PathBuf>) {
    let mut existing = Vec::new();
    let mut size = 0u64;
    let mut count = 0usize;
    for path in files {
        if existing.contains(&path) {
            continue;
        }
        existing.push(path.clone());
        if path.is_file() {
            if let Ok(meta) = path.metadata() {
                size += meta.len();
                count += 1;
            }
        } else if path.is_dir() {
            let (bytes, entries) = util::dir_stats(&path);
            if entries > 0 {
                size += bytes;
                count += entries;
            }
        }
    }
    if count == 0 && size == 0 {
        return;
    }
    items.push(CleanItem {
        id: id.to_string(),
        name: name.to_string(),
        detail: detail.to_string(),
        size,
        files: count,
        selected: true,
        action: CleanAction::DeletePaths(existing),
    });
}

fn profile_dirs(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n == "Default" || n.starts_with("Profile "))
        })
        .collect();
    out.sort();
    out
}

fn chromium_browser(
    items: &mut Vec<CleanItem>,
    id: &str,
    browser: &str,
    data_root: Option<&Path>,
    cache_root: Option<&Path>,
) {
    let mut histories = Vec::new();
    let mut cookies = Vec::new();
    let mut forms = Vec::new();
    let mut sessions = Vec::new();
    let mut caches = Vec::new();
    let mut profiles = Vec::new();
    if let Some(root) = data_root {
        profiles = profile_dirs(root);
        if profiles.is_empty() && root.is_dir() {
            profiles.push(root.to_path_buf());
        }
    }
    for profile in &profiles {
        histories.push(profile.join("History"));
        histories.push(profile.join("History-journal"));
        cookies.push(profile.join("Cookies"));
        cookies.push(profile.join("Cookies-journal"));
        cookies.push(profile.join("Network").join("Cookies"));
        cookies.push(profile.join("Network").join("Cookies-journal"));
        forms.push(profile.join("Web Data"));
        forms.push(profile.join("Web Data-journal"));
        sessions.push(profile.join("Current Session"));
        sessions.push(profile.join("Current Tabs"));
        sessions.push(profile.join("Last Session"));
        sessions.push(profile.join("Last Tabs"));
        sessions.push(profile.join("Sessions"));
        caches.push(profile.join("Cache"));
        caches.push(profile.join("Code Cache"));
        caches.push(profile.join("GPUCache"));
        caches.push(profile.join("Service Worker").join("CacheStorage"));
    }
    if let Some(root) = cache_root {
        if profile_dirs(root).is_empty() && root.is_dir() {
            caches.push(root.join("Cache"));
            caches.push(root.join("Code Cache"));
        }
        for profile in profile_dirs(root) {
            caches.push(profile.join("Cache"));
            caches.push(profile.join("Code Cache"));
        }
    }
    push_item(
        items,
        &format!("{id}-history"),
        &format!("{browser} browsing history"),
        "Visited pages, address bar, and download history",
        histories,
    );
    push_item(
        items,
        &format!("{id}-cookies"),
        &format!("{browser} cookies"),
        "Stored website cookies",
        cookies,
    );
    push_item(
        items,
        &format!("{id}-forms"),
        &format!("{browser} form history"),
        "Saved form and search entries",
        forms,
    );
    push_item(
        items,
        &format!("{id}-sessions"),
        &format!("{browser} session history"),
        "Open tabs and session restore data",
        sessions,
    );
    push_item(
        items,
        &format!("{id}-cache"),
        &format!("{browser} cache"),
        "Temporary web cache files",
        caches,
    );
}

fn scan_browsers() -> Vec<CleanItem> {
    let mut items = Vec::new();
    if let Some(local) = util::env_path("LOCALAPPDATA") {
        chromium_browser(
            &mut items,
            "edge",
            "Microsoft Edge",
            Some(
                local
                    .join("Microsoft")
                    .join("Edge")
                    .join("User Data")
                    .as_path(),
            ),
            None,
        );
        chromium_browser(
            &mut items,
            "chrome",
            "Google Chrome",
            Some(
                local
                    .join("Google")
                    .join("Chrome")
                    .join("User Data")
                    .as_path(),
            ),
            None,
        );
        chromium_browser(
            &mut items,
            "brave",
            "Brave",
            Some(
                local
                    .join("BraveSoftware")
                    .join("Brave-Browser")
                    .join("User Data")
                    .as_path(),
            ),
            None,
        );
        chromium_browser(
            &mut items,
            "vivaldi",
            "Vivaldi",
            Some(local.join("Vivaldi").join("User Data").as_path()),
            None,
        );
        chromium_browser(
            &mut items,
            "opera",
            "Opera",
            util::env_path("APPDATA")
                .map(|p| p.join("Opera Software").join("Opera Stable"))
                .as_deref(),
            Some(local.join("Opera Software").join("Opera Stable").as_path()),
        );
        let ie_cache = local.join("Microsoft").join("Windows").join("INetCache");
        let ie_history = local.join("Microsoft").join("Windows").join("History");
        let ie_cookies = local.join("Microsoft").join("Windows").join("INetCookies");
        push_item(
            &mut items,
            "ie-cache",
            "Internet Explorer cache",
            "Temporary Internet files",
            vec![ie_cache],
        );
        push_item(
            &mut items,
            "ie-history",
            "Internet Explorer history",
            "Visited pages and address bar history",
            vec![ie_history],
        );
        push_item(
            &mut items,
            "ie-cookies",
            "Internet Explorer cookies",
            "Stored website cookies",
            vec![ie_cookies],
        );
        let firefox_cache_root = local.join("Mozilla").join("Firefox").join("Profiles");
        let Ok(entries) = std::fs::read_dir(&firefox_cache_root) else {
            return items;
        };
        let mut caches = Vec::new();
        for entry in entries.flatten() {
            caches.push(entry.path().join("cache2"));
        }
        push_item(
            &mut items,
            "firefox-cache",
            "Firefox cache",
            "Temporary web cache files",
            caches,
        );
    }
    if let Some(roaming) = util::env_path("APPDATA") {
        let profiles_root = roaming.join("Mozilla").join("Firefox").join("Profiles");
        let Ok(entries) = std::fs::read_dir(&profiles_root) else {
            return items;
        };
        let mut histories = Vec::new();
        let mut cookies = Vec::new();
        let mut forms = Vec::new();
        let mut sessions = Vec::new();
        for entry in entries.flatten() {
            let profile = entry.path();
            if !profile.is_dir() {
                continue;
            }
            histories.push(profile.join("places.sqlite"));
            histories.push(profile.join("places.sqlite-wal"));
            histories.push(profile.join("places.sqlite-shm"));
            cookies.push(profile.join("cookies.sqlite"));
            cookies.push(profile.join("cookies.sqlite-wal"));
            cookies.push(profile.join("cookies.sqlite-shm"));
            forms.push(profile.join("formhistory.sqlite"));
            sessions.push(profile.join("sessionstore-backups"));
            sessions.push(profile.join("sessionstore.jsonlz4"));
        }
        push_item(
            &mut items,
            "firefox-history",
            "Firefox browsing history",
            "Visited pages, address bar, and download history",
            histories,
        );
        push_item(
            &mut items,
            "firefox-cookies",
            "Firefox cookies",
            "Stored website cookies",
            cookies,
        );
        push_item(
            &mut items,
            "firefox-forms",
            "Firefox form history",
            "Saved form and search entries",
            forms,
        );
        push_item(
            &mut items,
            "firefox-sessions",
            "Firefox session history",
            "Open tabs and session restore data",
            sessions,
        );
    }
    items
}

fn is_mru_key_name(name: &str) -> bool {
    name.to_ascii_uppercase().contains("MRU")
}

fn collect_mru_batches(root: Root, key_path: &str, depth: usize, batches: &mut Vec<RegValueBatch>) {
    if depth > 3 {
        return;
    }
    let Some(key) = registry::open(root, key_path, View::Bit64) else {
        return;
    };
    for sub in registry::subkeys(&key) {
        let child_path = format!("{key_path}\\{sub}");
        let Some(child) = registry::open(root, &child_path, View::Bit64) else {
            continue;
        };
        if is_mru_key_name(&sub) {
            let names: Vec<String> = registry::values(&child)
                .into_iter()
                .map(|(name, _)| name)
                .filter(|name| !name.is_empty())
                .collect();
            if !names.is_empty() {
                batches.push(RegValueBatch {
                    root,
                    key_path: child_path.clone(),
                    view: View::Bit64,
                    names,
                });
            }
        }
        collect_mru_batches(root, &child_path, depth + 1, batches);
    }
}

fn registry_item(
    items: &mut Vec<CleanItem>,
    id: &str,
    name: &str,
    detail: &str,
    batches: Vec<RegValueBatch>,
) {
    let count: usize = batches.iter().map(|b| b.names.len()).sum();
    if count == 0 {
        return;
    }
    items.push(CleanItem {
        id: id.to_string(),
        name: name.to_string(),
        detail: detail.to_string(),
        size: 0,
        files: count,
        selected: true,
        action: CleanAction::DeleteRegValues(batches),
    });
}

fn scan_office() -> Vec<CleanItem> {
    let mut items = Vec::new();
    let base = "Software\\Microsoft\\Office";
    let Some(office) = registry::open(Root::Hkcu, base, View::Bit64) else {
        return items;
    };
    let versions: Vec<String> = registry::subkeys(&office)
        .into_iter()
        .filter(|name| name.chars().any(|c| c == '.'))
        .collect();
    for (app_key, label) in [
        ("Word", "Word"),
        ("Excel", "Excel"),
        ("PowerPoint", "PowerPoint"),
        ("Access", "Access"),
        ("FrontPage", "FrontPage"),
    ] {
        let mut batches = Vec::new();
        for version in &versions {
            let path = format!("{base}\\{version}\\{app_key}");
            collect_mru_batches(Root::Hkcu, &path, 0, &mut batches);
        }
        registry_item(
            &mut items,
            &format!("office-{}", app_key.to_ascii_lowercase()),
            &format!("Microsoft {label} recent documents"),
            "Clear the recent file list",
            batches,
        );
    }
    items
}

fn collect_values_batch(
    root: Root,
    key_path: &str,
    only: Option<&str>,
    batches: &mut Vec<RegValueBatch>,
) {
    let Some(key) = registry::open(root, key_path, View::Bit64) else {
        return;
    };
    let names: Vec<String> = registry::values(&key)
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| !name.is_empty())
        .filter(|name| only.is_none_or(|wanted| name.eq_ignore_ascii_case(wanted)))
        .collect();
    if !names.is_empty() {
        batches.push(RegValueBatch {
            root,
            key_path: key_path.to_string(),
            view: View::Bit64,
            names,
        });
    }
}

fn scan_windows_cleaner() -> Vec<CleanItem> {
    let mut items = Vec::new();
    let explorer = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer";
    if let Some(roaming) = util::env_path("APPDATA") {
        let recent = roaming.join("Microsoft").join("Windows").join("Recent");
        push_item(
            &mut items,
            "win-recent",
            "Recent documents",
            "Files listed in the Recent folder",
            vec![recent],
        );
    }
    let mut run = Vec::new();
    collect_values_batch(Root::Hkcu, &format!("{explorer}\\RunMRU"), None, &mut run);
    registry_item(
        &mut items,
        "win-run",
        "Start menu Run history",
        "Commands typed in the Run box",
        run,
    );
    let mut find = Vec::new();
    collect_values_batch(
        Root::Hkcu,
        &format!("{explorer}\\Doc Find Spec MRU"),
        None,
        &mut find,
    );
    collect_values_batch(
        Root::Hkcu,
        &format!("{explorer}\\FindComputerMRU"),
        None,
        &mut find,
    );
    registry_item(
        &mut items,
        "win-find",
        "Find file and computer history",
        "Recent searches from the Find dialog",
        find,
    );
    let mut regedit = Vec::new();
    collect_values_batch(
        Root::Hkcu,
        "Software\\Microsoft\\Windows\\CurrentVersion\\Applets\\Regedit",
        Some("LastKey"),
        &mut regedit,
    );
    registry_item(
        &mut items,
        "win-regedit",
        "Registry Editor history",
        "Last opened registry key",
        regedit,
    );
    let mut paint = Vec::new();
    collect_values_batch(
        Root::Hkcu,
        "Software\\Microsoft\\Windows\\CurrentVersion\\Applets\\Paint\\Recent File List",
        None,
        &mut paint,
    );
    registry_item(
        &mut items,
        "win-paint",
        "Paint recent files",
        "Recent file list of MS Paint",
        paint,
    );
    let mut wordpad = Vec::new();
    collect_values_batch(
        Root::Hkcu,
        "Software\\Microsoft\\Windows\\CurrentVersion\\Applets\\Wordpad\\Recent File List",
        None,
        &mut wordpad,
    );
    registry_item(
        &mut items,
        "win-wordpad",
        "WordPad recent files",
        "Recent file list of WordPad",
        wordpad,
    );
    let mut dialog = Vec::new();
    for sub in ["OpenSavePidlMRU", "OpenSaveMRU", "LastVisitedPidlMRU"] {
        let path = format!("{explorer}\\ComDlg32\\{sub}");
        collect_values_batch(Root::Hkcu, &path, None, &mut dialog);
        if let Some(key) = registry::open(Root::Hkcu, &path, View::Bit64) {
            for child in registry::subkeys(&key) {
                collect_values_batch(Root::Hkcu, &format!("{path}\\{child}"), None, &mut dialog);
            }
        }
    }
    registry_item(
        &mut items,
        "win-dialog",
        "Open and Save history",
        "Recent folders and files from common dialogs",
        dialog,
    );
    if let Some(temp) = util::env_path("TEMP") {
        push_item(
            &mut items,
            "win-temp",
            "Temporary files",
            "Files in the current user temp folder",
            vec![temp],
        );
    }
    items.push(CleanItem {
        id: "win-recycle".to_string(),
        name: "Recycle Bin".to_string(),
        detail: "Empty the Recycle Bin".to_string(),
        size: 0,
        files: 0,
        selected: true,
        action: CleanAction::EmptyRecycleBin,
    });
    items
}

/// Scan one cleaner and return the non-empty items.
pub fn scan(kind: CleanKind) -> Vec<CleanItem> {
    match kind {
        CleanKind::Browsers => scan_browsers(),
        CleanKind::Office => scan_office(),
        CleanKind::Windows => scan_windows_cleaner(),
    }
}

fn clear_dir(path: &Path, ok: &mut usize, errors: &mut usize, out: &mut dyn FnMut(String)) {
    let Ok(entries) = std::fs::read_dir(path) else {
        *errors += 1;
        return;
    };
    for entry in entries.flatten() {
        let child = entry.path();
        let Ok(ft) = entry.file_type() else {
            *errors += 1;
            continue;
        };
        if ft.is_dir() && !ft.is_symlink() {
            clear_dir(&child, ok, errors, out);
            let _ = std::fs::remove_dir(&child);
        } else {
            match std::fs::remove_file(&child) {
                Ok(()) => *ok += 1,
                Err(e) => {
                    *errors += 1;
                    out(format!("    FAIL {}: {e}", child.display()));
                }
            }
        }
    }
}

/// Clean the selected items. Returns `(removed, errors)`.
pub fn clean(items: &[CleanItem], out: &mut dyn FnMut(String)) -> (usize, usize) {
    let mut ok = 0usize;
    let mut errors = 0usize;
    for item in items.iter().filter(|i| i.selected) {
        if crate::base::cancel::is_cancelled() {
            break;
        }
        out(format!("Cleaning {}", item.name));
        match &item.action {
            CleanAction::DeletePaths(paths) => {
                for path in paths {
                    if crate::base::cancel::is_cancelled() {
                        break;
                    }
                    if path.is_file() {
                        match std::fs::remove_file(path) {
                            Ok(()) => ok += 1,
                            Err(e) => {
                                errors += 1;
                                out(format!("    FAIL {}: {e}", path.display()));
                            }
                        }
                    } else if path.is_dir() {
                        clear_dir(path, &mut ok, &mut errors, out);
                    }
                }
            }
            CleanAction::DeleteRegValues(batches) => {
                for batch in batches {
                    for name in &batch.names {
                        if crate::base::cancel::is_cancelled() {
                            return (ok, errors);
                        }
                        match registry::delete_value(batch.root, &batch.key_path, name, batch.view)
                        {
                            Ok(()) => ok += 1,
                            Err(e) => {
                                errors += 1;
                                out(format!("    FAIL {name}: {e}"));
                            }
                        }
                    }
                }
            }
            CleanAction::EmptyRecycleBin => match util::empty_recycle_bin() {
                Ok(()) => {
                    ok += 1;
                    out("Recycle Bin emptied.".to_string());
                }
                Err(e) => {
                    errors += 1;
                    out(format!("    FAIL {e}"));
                }
            },
        }
    }
    (ok, errors)
}

#[cfg(test)]
mod tests {
    use super::{CleanKind, is_mru_key_name, scan};

    #[test]
    fn recognizes_mru_keys() {
        assert!(is_mru_key_name("File MRU"));
        assert!(is_mru_key_name("PlaceMRU"));
        assert!(!is_mru_key_name("Options"));
    }

    #[test]
    fn windows_cleaner_always_lists_recycle_bin() {
        let items = scan(CleanKind::Windows);
        assert!(items.iter().any(|i| i.id == "win-recycle"));
    }
}
