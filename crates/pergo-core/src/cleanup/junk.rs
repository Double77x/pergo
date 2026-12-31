//! Junk Files Cleaner: scan safe cache, temp, and junk-extension locations,
//! then clean them.
//!
//! The targets cover safe cache, dump, browser, and Windows cleanup locations.
//! On top of those fixed roots, `junk_rules` applies junk extension patterns,
//! exclude patterns, and a 24-hour last-access rule to safe application-data
//! roots (up to `junk_rules::MAX_DEPTH` levels deep). Already-covered cache and
//! temp roots are skipped. This module never walks whole drives and does not
//! clean drive-root `file*.chk` fragments. Cleaning removes the contents of
//! each resolved root, skips symlinks, and counts failed deletes.

use super::junk_rules;
use super::junk_targets::{TargetDef, targets};
use crate::base::model::{JunkCategory, JunkGroup};
use crate::base::util;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::SystemTime;

fn resolve_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for root in roots {
        let display = root.to_string_lossy();
        let found = if display.contains('*') || display.contains('?') {
            util::expand_glob(root)
        } else if root.exists() {
            vec![root.clone()]
        } else {
            Vec::new()
        };
        for path in found {
            if seen.insert(path.clone()) {
                out.push(path);
            }
        }
    }
    out
}

/// Scan one target definition. Returns `None` for an empty non-recycle
/// group; the recycle group is always returned.
fn scan_target(def: &TargetDef) -> Option<JunkGroup> {
    if def.recycle {
        let (size, files) = util::recycle_bin_stats();
        return Some(JunkGroup {
            id: def.id.to_string(),
            name: def.name.to_string(),
            category: def.category,
            detail: "Empty the Recycle Bin".to_string(),
            size,
            files,
            paths: Vec::new(),
            recycle: true,
            selected: false,
        });
    }
    let mut paths = Vec::new();
    let mut size = 0u64;
    let mut files = 0usize;
    for root in resolve_roots(&def.roots) {
        if root.is_dir() {
            let (bytes, count) = util::dir_stats_with_empty(&root);
            if count > 0 || bytes > 0 {
                size += bytes;
                files += count;
                paths.push(root);
            }
        } else if root.is_file()
            && let Ok(meta) = root.metadata()
        {
            size += meta.len();
            files += 1;
            paths.push(root);
        }
    }
    if files == 0 && size == 0 {
        return None;
    }
    let detail = paths
        .iter()
        .take(2)
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Some(JunkGroup {
        id: def.id.to_string(),
        name: def.name.to_string(),
        category: def.category,
        detail,
        size,
        files,
        paths,
        recycle: false,
        selected: def.selected_by_default(),
    })
}

/// Scan all junk locations and return the non-empty groups.
pub fn scan() -> Vec<JunkGroup> {
    use rayon::prelude::*;

    let defs = targets();
    // Targets keep definition order; the global rayon pool also serves the
    // nested folder walks in `dir_stats_with_empty`.
    let mut groups: Vec<JunkGroup> = defs.par_iter().filter_map(scan_target).collect();
    let covered: Vec<PathBuf> = groups
        .iter()
        .filter(|group| !group.recycle)
        .flat_map(|group| group.paths.iter().cloned())
        .collect();
    let rules = junk_rules::JunkRules::defaults(&util::env_path);
    let roots = junk_rules::safe_roots(&util::env_path);
    let found = junk_rules::scan_roots(&roots, &rules, SystemTime::now(), &covered);
    if found.files > 0 || found.size > 0 {
        let detail = found
            .paths
            .iter()
            .take(2)
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        groups.push(JunkGroup {
            id: "junk-extensions".to_string(),
            name: "Junk files by type".to_string(),
            category: JunkCategory::JunkFiles,
            detail,
            size: found.size,
            files: found.files,
            paths: found.paths,
            recycle: false,
            selected: true,
        });
    }
    groups
}

/// Clean all selected groups. Returns `(files, bytes, errors)`.
pub fn clean(groups: &[JunkGroup], out: &mut dyn FnMut(String)) -> (usize, u64, usize) {
    let mut errors = 0usize;
    let mut roots: Vec<PathBuf> = Vec::new();
    for group in groups.iter().filter(|g| g.selected) {
        if crate::base::cancel::is_cancelled() {
            break;
        }
        out(format!("Cleaning {}", group.name));
        if group.recycle {
            match util::empty_recycle_bin() {
                Ok(()) => out("Recycle Bin emptied.".to_string()),
                Err(e) => {
                    errors += 1;
                    out(format!("    FAIL {e}"));
                }
            }
            continue;
        }
        roots.extend(group.paths.iter().cloned());
    }
    // One parallel batch across every selected group and root, so small
    // roots do not take turns on a single thread.
    let outcome = super::purge::purge_roots(&roots);
    (
        outcome.files + outcome.empty_dirs,
        outcome.bytes,
        errors + outcome.failures.len(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleanup::junk_targets::{
        browser_cache_roots, chromium_profile_cache_roots, targets_with,
    };
    use std::path::Path;

    #[test]
    fn includes_recycle_bin_target() {
        let list = targets();
        assert!(list.iter().any(|t| t.recycle));
    }

    #[test]
    fn junk_extension_category_is_in_display_order() {
        let cat = JunkCategory::JunkFiles;
        assert_eq!(cat.label(), "Loose junk files");
        assert!(JunkCategory::ALL.contains(&cat));
    }

    #[test]
    fn browser_roots_use_user_data_profiles() {
        let roots = browser_cache_roots(Path::new("C:\\Local"), &["Google", "Chrome"]);
        assert!(roots[0].ends_with("User Data\\*\\Cache\\Cache_Data"));
    }

    #[test]
    fn chromium_roots_include_profile_cache_locations() {
        let roots = chromium_profile_cache_roots(Path::new("C:\\Profile"));
        let has = |suffix: &str| roots.iter().any(|root| root.ends_with(suffix));
        assert!(has("History Provider Cache"));
        assert!(has("Service Worker\\ScriptCache"));
        assert!(has("ShaderCache"));
        assert!(has("GrShaderCache"));
        assert!(has("GraphiteDawnCache"));
    }

    #[test]
    fn covers_update_shader_and_browser_caches() {
        let env = |name: &str| Some(PathBuf::from(format!("C:\\{name}")));
        let list = targets_with(&env);
        let id = |id: &str| list.iter().find(|t| t.id == id).map(|t| t.category);
        assert_eq!(id("windows-update-cache"), Some(JunkCategory::UpdateCache));
        assert_eq!(id("windows-setup-temp"), Some(JunkCategory::UpdateCache));
        assert_eq!(id("windows-old"), Some(JunkCategory::UpdateCache));
        let setup = list
            .iter()
            .find(|t| t.id == "windows-setup-temp")
            .unwrap_or_else(|| panic!("windows-setup-temp target"));
        for name in [
            "$WINDOWS.~BT",
            "$WINDOWS.~WS",
            "$WinREAgent",
            "ESD",
            "Windows10Upgrade",
        ] {
            assert!(
                setup.roots.iter().any(|root| root.ends_with(name)),
                "missing setup root {name}: {:?}",
                setup.roots
            );
        }
        assert!(setup.selected_by_default());
        let old = list
            .iter()
            .find(|t| t.id == "windows-old")
            .unwrap_or_else(|| panic!("windows-old target"));
        assert!(!old.selected_by_default());
        assert_eq!(id("shader-cache"), Some(JunkCategory::ShaderCache));
        assert_eq!(id("vivaldi-cache"), Some(JunkCategory::BrowserCache));
        assert_eq!(id("opera-cache"), Some(JunkCategory::BrowserCache));
        assert_eq!(id("inet-cache"), Some(JunkCategory::BrowserCache));
        assert_eq!(id("feeds-cache"), Some(JunkCategory::BrowserCache));
        assert_eq!(id("system-dumps"), Some(JunkCategory::CrashDumps));
        assert_eq!(id("low-internet-cache"), Some(JunkCategory::BrowserCache));
        assert_eq!(id("profile-cache"), Some(JunkCategory::ProfileCache));
        let profile_cache = list
            .iter()
            .find(|t| t.id == "profile-cache")
            .unwrap_or_else(|| panic!("profile-cache target"));
        assert!(
            profile_cache
                .roots
                .iter()
                .any(|root| root.ends_with(".cache")),
            "roots: {:?}",
            profile_cache.roots
        );
        assert!(id("windows-temp").is_some());
        for dev_id in [
            "go-build-cache",
            "playwright-cache",
            "cypress-cache",
            "poetry-cache",
            "jetbrains-cache",
            "gradle-cache",
            "maven-repository",
            "nuget-packages",
            "vscode-cache",
            "cursor-cache",
            "discord-cache",
        ] {
            assert_eq!(id(dev_id), Some(JunkCategory::DevCache), "{dev_id}");
        }
        let jetbrains = list
            .iter()
            .find(|t| t.id == "jetbrains-cache")
            .unwrap_or_else(|| panic!("jetbrains-cache target"));
        assert!(
            jetbrains
                .roots
                .iter()
                .any(|root| root.to_string_lossy().contains('*')),
            "jetbrains roots glob product folders: {:?}",
            jetbrains.roots
        );
    }

    #[test]
    fn targets_without_user_profile_have_only_absolute_roots() {
        let env = |name: &str| match name {
            "SystemRoot" => Some(PathBuf::from("C:\\Windows")),
            "LOCALAPPDATA" => Some(PathBuf::from("C:\\Users\\Me\\AppData\\Local")),
            _ => None,
        };
        let list = targets_with(&env);
        assert!(list.iter().all(|target| target.id != "low-internet-cache"));
        for target in list {
            for root in target.roots {
                assert!(root.is_absolute(), "relative junk root: {}", root.display());
            }
        }
    }

    #[test]
    fn clean_empties_root_and_removes_subfolders() {
        let _guard = crate::base::cancel::TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::base::cancel::reset();
        let base = std::env::temp_dir().join(format!("pergo-junk-clean-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for index in 0..16 {
            let dir = base.join(format!("cache-{index}")).join("deep");
            assert!(std::fs::create_dir_all(&dir).is_ok());
            assert!(std::fs::write(dir.join("junk.bin"), b"junk").is_ok());
        }
        assert!(std::fs::write(base.join("loose.bin"), b"loose").is_ok());
        let group = JunkGroup {
            id: "test".to_string(),
            name: "Test".to_string(),
            category: JunkCategory::JunkFiles,
            detail: String::new(),
            size: 0,
            files: 0,
            paths: vec![base.clone()],
            recycle: false,
            selected: true,
        };
        let (files, _bytes, errors) = clean(&[group], &mut |_| {});
        assert_eq!(errors, 0);
        assert!(files >= 17, "deleted files: {files}");
        assert!(base.is_dir(), "the junk root itself stays");
        assert!(
            std::fs::read_dir(&base).is_ok_and(|mut entries| entries.next().is_none()),
            "root is empty after cleaning"
        );
        let _ = std::fs::remove_dir_all(&base);
        crate::base::cancel::reset();
    }

    #[test]
    fn scan_counts_empty_folders() {
        let base = std::env::temp_dir().join(format!("pergo-junk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        assert!(std::fs::create_dir_all(base.join("empty")).is_ok());
        let (bytes, count) = util::dir_stats_with_empty(&base);
        assert_eq!((bytes, count), (0, 1));
        let _ = std::fs::remove_dir_all(&base);
    }
}
