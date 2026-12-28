//! Per-user cache of the installed item list so the Installed tab can show
//! data at once on start. Updates are always scanned fresh.

use crate::base::model::{InstalledItem, Package};
use crate::sources::release::ReleaseInfo;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One cache row: the current format, or an old `Package` row.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum CacheRow {
    Old(Package),
    New(Box<InstalledItem>),
}

/// Saved copy of the Installed list.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ScanCache {
    #[serde(default)]
    pub installed: Vec<InstalledItem>,
}

/// Cache file path in the user's app data folder.
pub fn path() -> PathBuf {
    std::env::var("APPDATA").map_or_else(
        |_| crate::base::config::Config::dir().join("cache.json"),
        |base| PathBuf::from(base).join("pergo").join("cache.json"),
    )
}

/// Folder holding every Pergo cache file: the installed list cache, the
/// release-info cache, and the cached icons subfolder.
pub fn dir() -> PathBuf {
    path()
        .parent()
        .map_or_else(crate::base::config::Config::dir, Path::to_path_buf)
}

fn remove_counting(file: &Path) -> u64 {
    let size = std::fs::metadata(file).map_or(0, |meta| meta.len());
    if size > 0 && std::fs::remove_file(file).is_ok() {
        size
    } else {
        0
    }
}

/// Delete every cache file in `folder` and return the bytes freed. Files
/// that cannot be removed are skipped.
fn clear_in(folder: &Path) -> u64 {
    let mut freed = remove_counting(&folder.join("cache.json"));
    freed += remove_counting(&folder.join("release-cache.json"));
    if let Ok(entries) = std::fs::read_dir(folder.join("icons")) {
        for entry in entries.flatten() {
            freed += remove_counting(&entry.path());
        }
    }
    freed
}

/// Clear all Pergo caches (see [`dir`]). Returns the bytes freed.
pub fn clear() -> u64 {
    clear_in(&dir())
}

/// Read the last saved installed list. Returns `None` when there is no usable
/// cache. Old cache files with `Package` rows load as minimal Installed rows.
pub fn load() -> Option<ScanCache> {
    let text = std::fs::read_to_string(path()).ok()?;
    let raw: RawCache = serde_json::from_str(&text).ok()?;
    let installed = raw
        .installed
        .into_iter()
        .map(|row| match row {
            CacheRow::Old(pkg) => InstalledItem::from_package(&pkg),
            CacheRow::New(mut item) => {
                item.install_date = crate::base::util::date_label(&item.install_date);
                *item
            }
        })
        .collect();
    Some(ScanCache { installed })
}

/// Intermediate form so the old and new row shapes both parse.
#[derive(Deserialize)]
struct RawCache {
    #[serde(default)]
    installed: Vec<CacheRow>,
}

/// Borrowed view of the cache for writing, so saving does not clone the list.
#[derive(Serialize)]
struct CacheView<'a> {
    installed: &'a [InstalledItem],
}

/// Write the installed list to the cache. Errors are ignored; the cache is
/// optional.
pub fn save(installed: &[InstalledItem]) {
    let file = path();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok((temp, writer)) = crate::base::util::atomic_temp_file(&file) else {
        return;
    };
    if serde_json::to_writer(writer, &CacheView { installed }).is_err() {
        let _ = std::fs::remove_file(&temp);
        return;
    }
    let _ = crate::base::util::commit_atomic_file(&temp, &file);
}

/// How long a release-info entry stays valid, in seconds (30 days).
pub const RELEASE_CACHE_TTL_SECS: u64 = 30 * 24 * 3600;

/// Maximum number of release-info entries kept on disk.
pub const RELEASE_CACHE_MAX_ENTRIES: usize = 10_000;

/// Current release-cache file format version.
const RELEASE_CACHE_VERSION: u32 = 1;

/// One cached release-info lookup.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReleaseCacheEntry {
    /// Unix timestamp in seconds when the lookup completed.
    pub fetched_at: u64,
    /// Release metadata returned by the lookup.
    pub info: ReleaseInfo,
}

/// On-disk release-cache file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReleaseCacheFile {
    /// File format version (1).
    pub version: u32,
    /// Entries keyed by source, id and available version.
    pub entries: HashMap<String, ReleaseCacheEntry>,
}

/// Release-cache file path next to [`path`].
fn release_cache_path() -> PathBuf {
    path().with_file_name("release-cache.json")
}

/// True when an entry fetched at `fetched_at` is still fresh at `now`.
fn release_entry_is_fresh(fetched_at: u64, now: u64) -> bool {
    now.saturating_sub(fetched_at) <= RELEASE_CACHE_TTL_SECS
}

/// Load the release-info cache, dropping expired entries. A missing or
/// corrupt file returns an empty map.
pub fn load_release_cache() -> HashMap<String, ReleaseCacheEntry> {
    load_release_cache_from(&release_cache_path())
}

/// Load the release-info cache from `file_path`.
fn load_release_cache_from(file_path: &Path) -> HashMap<String, ReleaseCacheEntry> {
    let Ok(text) = std::fs::read_to_string(file_path) else {
        return HashMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<ReleaseCacheFile>(&text) else {
        return HashMap::new();
    };
    if parsed.version != RELEASE_CACHE_VERSION {
        return HashMap::new();
    }
    let now = crate::base::util::now_secs();
    parsed
        .entries
        .into_iter()
        .filter(|(_, entry)| release_entry_is_fresh(entry.fetched_at, now))
        .collect()
}

/// Save release-info entries, pruning expired entries and keeping only the
/// newest [`RELEASE_CACHE_MAX_ENTRIES`]. Errors are ignored; the cache is
/// optional.
pub fn save_release_cache(entries: &HashMap<String, ReleaseCacheEntry>) {
    save_release_cache_to(&release_cache_path(), entries);
}

/// Save release-info entries to `file_path`.
fn save_release_cache_to(file_path: &Path, entries: &HashMap<String, ReleaseCacheEntry>) {
    let now = crate::base::util::now_secs();
    let mut kept: Vec<(&String, &ReleaseCacheEntry)> = entries
        .iter()
        .filter(|(_, entry)| release_entry_is_fresh(entry.fetched_at, now))
        .collect();
    if kept.len() > RELEASE_CACHE_MAX_ENTRIES {
        kept.sort_unstable_by_key(|(_, entry)| std::cmp::Reverse(entry.fetched_at));
        kept.truncate(RELEASE_CACHE_MAX_ENTRIES);
    }
    let pruned: HashMap<String, ReleaseCacheEntry> = kept
        .into_iter()
        .map(|(key, entry)| (key.clone(), entry.clone()))
        .collect();
    if let Some(dir) = file_path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok((temp, writer)) = crate::base::util::atomic_temp_file(file_path) else {
        return;
    };
    let file = ReleaseCacheFile {
        version: RELEASE_CACHE_VERSION,
        entries: pruned,
    };
    if serde_json::to_writer(writer, &file).is_err() {
        let _ = std::fs::remove_file(&temp);
        return;
    }
    let _ = crate::base::util::commit_atomic_file(&temp, file_path);
}

#[cfg(test)]
mod tests {
    use super::{
        CacheRow, InstalledItem, RawCache, ReleaseCacheEntry, ReleaseCacheFile,
        load_release_cache_from, save_release_cache_to,
    };
    use crate::sources::release::ReleaseInfo;
    use std::collections::HashMap;
    use std::path::PathBuf;

    fn test_dir(suffix: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "pergo-release-cache-test-{}-{suffix}",
            std::process::id()
        ))
    }

    #[test]
    fn loads_old_cache_with_updates_fields() {
        let old = r#"{"saved_at": 1, "packages": [], "installed": [], "info": {}}"#;
        let raw: RawCache = serde_json::from_str(old).unwrap_or(RawCache { installed: vec![] });
        assert!(raw.installed.is_empty());
    }

    #[test]
    fn old_package_rows_load_as_installed_rows() {
        let old = r#"{"installed":[{"name":"PowerShell","id":"Microsoft.PowerShell","current":"7.6","available":"7.7","source":"winget","selected":false}]}"#;
        let raw: RawCache = serde_json::from_str(old).unwrap_or(RawCache { installed: vec![] });
        assert_eq!(raw.installed.len(), 1);
        let row = raw.installed.into_iter().next().map(|r| match r {
            CacheRow::Old(pkg) => InstalledItem::from_package(&pkg),
            CacheRow::New(item) => *item,
        });
        let row = row.unwrap_or_default();
        assert_eq!(row.name, "PowerShell");
        assert_eq!(row.version, "7.6");
        assert_eq!(row.source, "winget");
    }

    #[test]
    fn new_rows_roundtrip() {
        let item = InstalledItem {
            source: "programs".to_string(),
            name: "Example".to_string(),
            version: "1.0".to_string(),
            ..InstalledItem::default()
        };
        let text = serde_json::to_string(&vec![item.clone()]).unwrap_or_default();
        let raw: RawCache = serde_json::from_str(&format!(r#"{{"installed":{text}}}"#))
            .unwrap_or(RawCache { installed: vec![] });
        assert_eq!(raw.installed.len(), 1);
        let row = raw.installed.into_iter().next().map(|r| match r {
            CacheRow::Old(pkg) => InstalledItem::from_package(&pkg),
            CacheRow::New(item) => *item,
        });
        assert_eq!(row.unwrap_or_default().version, "1.0");
    }

    #[test]
    fn clear_in_removes_cache_files_and_counts_bytes() {
        let dir = test_dir("clear");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            std::fs::create_dir_all(dir.join("icons")).is_ok(),
            "create temp cache dir for clear test"
        );
        for (file, bytes) in [
            (dir.join("cache.json"), 10usize),
            (dir.join("release-cache.json"), 20usize),
            (dir.join("icons").join("abc.png"), 30usize),
            (dir.join("keep.txt"), 40usize),
        ] {
            assert!(
                std::fs::write(&file, vec![b'x'; bytes]).is_ok(),
                "write temp cache file for clear test"
            );
        }
        assert_eq!(super::clear_in(&dir), 60);
        assert!(!dir.join("cache.json").exists());
        assert!(!dir.join("release-cache.json").exists());
        assert!(!dir.join("icons").join("abc.png").exists());
        assert!(dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn release_cache_roundtrip() {
        let dir = test_dir("roundtrip");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            std::fs::create_dir_all(&dir).is_ok(),
            "create temp dir for release cache test"
        );
        let file_path = dir.join("release-cache.json");
        let fetched_at = crate::base::util::now_secs();
        let key = "winget\u{1f}Example\u{1f}2.0".to_string();
        let mut entries = HashMap::new();
        entries.insert(
            key.clone(),
            ReleaseCacheEntry {
                fetched_at,
                info: ReleaseInfo {
                    release_date: Some("2026-12-20".to_string()),
                    publisher: Some("Example Ltd".to_string()),
                    ..Default::default()
                },
            },
        );
        save_release_cache_to(&file_path, &entries);
        let loaded = load_release_cache_from(&file_path);
        assert_eq!(loaded.len(), 1, "saved release entry should load back");
        assert!(
            loaded.contains_key(&key),
            "loaded release cache should contain the saved key"
        );
        let entry = loaded.get(&key).cloned();
        let entry = entry.unwrap_or(ReleaseCacheEntry {
            fetched_at: 0,
            info: ReleaseInfo::default(),
        });
        assert_eq!(entry.fetched_at, fetched_at);
        assert_eq!(
            entry.info.release_date,
            Some("2026-12-20".to_string()),
            "release date should roundtrip"
        );
        assert_eq!(
            entry.info.publisher,
            Some("Example Ltd".to_string()),
            "publisher should roundtrip"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn release_cache_filters_expired_entries_on_load() {
        let dir = test_dir("expired");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            std::fs::create_dir_all(&dir).is_ok(),
            "create temp dir for release cache test"
        );
        let file_path = dir.join("release-cache.json");
        let now = crate::base::util::now_secs();
        let expired_key = "winget\u{1f}Old\u{1f}1.0".to_string();
        let fresh_key = "winget\u{1f}Example\u{1f}2.0".to_string();
        let mut entries = HashMap::new();
        entries.insert(
            expired_key.clone(),
            ReleaseCacheEntry {
                fetched_at: 0,
                info: ReleaseInfo {
                    publisher: Some("Old Ltd".to_string()),
                    ..Default::default()
                },
            },
        );
        entries.insert(
            fresh_key.clone(),
            ReleaseCacheEntry {
                fetched_at: now,
                info: ReleaseInfo {
                    publisher: Some("Example Ltd".to_string()),
                    ..Default::default()
                },
            },
        );
        // Write the file directly so the load filter is exercised (save
        // would prune expired entries before they reached disk).
        let file = ReleaseCacheFile {
            version: 1,
            entries,
        };
        let text = serde_json::to_string(&file).unwrap_or_default();
        assert!(!text.is_empty(), "serialise release cache fixture");
        assert!(
            std::fs::write(&file_path, text).is_ok(),
            "write release cache fixture"
        );
        let loaded = load_release_cache_from(&file_path);
        assert_eq!(loaded.len(), 1, "expired entry should be filtered on load");
        assert!(
            loaded.contains_key(&fresh_key),
            "fresh entry should remain after load filtering"
        );
        assert!(
            !loaded.contains_key(&expired_key),
            "expired entry should not remain after load filtering"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
