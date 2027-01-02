//! Per-user cache of the installed item list so the Installed tab can show
//! data at once on start, plus the release-info cache and recent uninstall
//! history. Updates are always scanned fresh.

use crate::base::model::{InstalledItem, Package};
use crate::sources::release::ReleaseInfo;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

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

/// Cache file path in the data folder.
pub fn path() -> PathBuf {
    crate::base::storage::dir().join("cache.json")
}

/// Folder holding every Pergo cache file: the installed list cache, the
/// release-info cache, the uninstall history, the cached icons subfolder,
/// the autorun snapshot, and the disk-usage snapshots subfolder.
pub fn dir() -> PathBuf {
    crate::base::storage::dir()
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
    freed += remove_counting(&folder.join("autorun-cache.json"));
    for subdir in ["icons", "disk-cache"] {
        if let Ok(entries) = std::fs::read_dir(folder.join(subdir)) {
            for entry in entries.flatten() {
                freed += remove_counting(&entry.path());
            }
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
    let _ = crate::base::util::write_json_atomic(&path(), &CacheView { installed });
}

/// One successful uninstall kept so leftovers can be scanned later.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UninstallRecord {
    /// Unix timestamp in seconds when the uninstall completed.
    pub uninstalled_at: u64,
    /// Installed row captured before the uninstall.
    #[serde(default)]
    pub item: InstalledItem,
}

/// Maximum number of uninstall records kept on disk.
pub const UNINSTALL_HISTORY_MAX: usize = 100;

/// Current uninstall-history file format version.
const UNINSTALL_CACHE_VERSION: u32 = 1;

/// On-disk uninstall-history file.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct UninstallCacheFile {
    version: u32,
    #[serde(default)]
    records: Vec<UninstallRecord>,
}

static UNINSTALL_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn uninstall_lock() -> MutexGuard<'static, ()> {
    UNINSTALL_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Uninstall-history file path next to [`path`].
fn uninstalled_path() -> PathBuf {
    path().with_file_name("uninstalled.json")
}

/// Drop empty, duplicate, and excess records, newest first.
fn normalize_uninstalled(records: &mut Vec<UninstallRecord>) {
    records.retain(|r| !r.item.id.trim().is_empty() && !r.item.name.trim().is_empty());
    records.sort_by_key(|r| std::cmp::Reverse(r.uninstalled_at));
    let mut seen: HashSet<(String, String)> = HashSet::new();
    records.retain(|r| seen.insert((r.item.source.clone(), r.item.id.clone())));
    records.truncate(UNINSTALL_HISTORY_MAX);
}

/// Load uninstall records from `file_path`.
fn load_uninstalled_from(file_path: &Path) -> Vec<UninstallRecord> {
    let Ok(text) = std::fs::read_to_string(file_path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<UninstallCacheFile>(&text) else {
        return Vec::new();
    };
    if parsed.version != UNINSTALL_CACHE_VERSION {
        return Vec::new();
    }
    let mut records = parsed.records;
    normalize_uninstalled(&mut records);
    records
}

/// Save uninstall records to `file_path`. Errors are ignored; the cache is
/// optional.
fn save_uninstalled_to(file_path: &Path, records: &[UninstallRecord]) {
    let file = UninstallCacheFile {
        version: UNINSTALL_CACHE_VERSION,
        records: records.to_vec(),
    };
    let _ = crate::base::util::write_json_atomic(file_path, &file);
}

/// Read saved uninstall records, newest first.
pub fn load_uninstalled() -> Vec<UninstallRecord> {
    load_uninstalled_from(&uninstalled_path())
}

/// Add successful uninstalls to `file_path`, newest first. Returns the saved
/// list.
fn record_uninstalled_at(
    file_path: &Path,
    items: &[InstalledItem],
    now: u64,
) -> Vec<UninstallRecord> {
    let mut records = load_uninstalled_from(file_path);
    for item in items.iter().rev() {
        if item.name.trim().is_empty() || item.id.trim().is_empty() {
            continue;
        }
        let mut item = item.clone();
        item.selected = false;
        records.retain(|r| !(r.item.source == item.source && r.item.id == item.id));
        records.insert(
            0,
            UninstallRecord {
                uninstalled_at: now,
                item,
            },
        );
    }
    normalize_uninstalled(&mut records);
    save_uninstalled_to(file_path, &records);
    records
}

/// Add successful uninstalls to the saved history. Returns the updated list,
/// newest first.
pub fn record_uninstalled(items: &[InstalledItem]) -> Vec<UninstallRecord> {
    let _guard = uninstall_lock();
    record_uninstalled_at(&uninstalled_path(), items, crate::base::util::now_secs())
}

/// Remove one saved uninstall by source and ID. Returns the updated list.
pub fn remove_uninstalled(source: &str, id: &str) -> Vec<UninstallRecord> {
    let _guard = uninstall_lock();
    let file_path = uninstalled_path();
    let mut records = load_uninstalled_from(&file_path);
    let before = records.len();
    records.retain(|r| !(r.item.source == source && r.item.id == id));
    if records.len() != before {
        save_uninstalled_to(&file_path, &records);
    }
    records
}

/// Remove every saved uninstall record.
pub fn clear_uninstalled() {
    let _guard = uninstall_lock();
    let _ = std::fs::remove_file(uninstalled_path());
}

/// Drop records for programs that are installed again. Returns the updated
/// list. An empty installed list is ignored so a failed scan cannot wipe the
/// history.
fn prune_uninstalled_at(file_path: &Path, installed: &[InstalledItem]) -> Vec<UninstallRecord> {
    let mut records = load_uninstalled_from(file_path);
    if installed.is_empty() {
        return records;
    }
    let keys: HashSet<(&str, &str)> = installed
        .iter()
        .map(|item| (item.source.as_str(), item.id.as_str()))
        .collect();
    let before = records.len();
    records.retain(|r| !keys.contains(&(r.item.source.as_str(), r.item.id.as_str())));
    if records.len() != before {
        save_uninstalled_to(file_path, &records);
    }
    records
}

/// Drop saved uninstalls for programs that are installed again. Returns the
/// updated list.
pub fn prune_uninstalled_for_installed(installed: &[InstalledItem]) -> Vec<UninstallRecord> {
    let _guard = uninstall_lock();
    prune_uninstalled_at(&uninstalled_path(), installed)
}

/// How long a release-info entry stays valid, in seconds (30 days).
pub const RELEASE_CACHE_TTL_SECS: u64 = 30 * 24 * 3600;

/// Maximum number of release-info entries kept on disk.
pub const RELEASE_CACHE_MAX_ENTRIES: usize = 10_000;

/// Current release-cache file format version. Version 2 adds the
/// deprecated/yanked flags to `ReleaseInfo`, so v1 entries refetch promptly
/// instead of showing no badge for up to the 30-day TTL.
const RELEASE_CACHE_VERSION: u32 = 2;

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
    /// File format version (see `RELEASE_CACHE_VERSION`).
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
pub fn save_release_cache<S: std::hash::BuildHasher>(
    entries: &HashMap<String, ReleaseCacheEntry, S>,
) {
    save_release_cache_to(&release_cache_path(), entries);
}

/// Save release-info entries to `file_path`.
fn save_release_cache_to<S: std::hash::BuildHasher>(
    file_path: &Path,
    entries: &HashMap<String, ReleaseCacheEntry, S>,
) {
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
    let file = ReleaseCacheFile {
        version: RELEASE_CACHE_VERSION,
        entries: pruned,
    };
    let _ = crate::base::util::write_json_atomic(file_path, &file);
}

#[cfg(test)]
mod tests {
    use super::{
        CacheRow, InstalledItem, RELEASE_CACHE_VERSION, RawCache, ReleaseCacheEntry,
        ReleaseCacheFile, UNINSTALL_HISTORY_MAX, load_release_cache_from, load_uninstalled_from,
        prune_uninstalled_at, record_uninstalled_at, save_release_cache_to,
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
        assert!(
            std::fs::create_dir_all(dir.join("disk-cache")).is_ok(),
            "create temp disk-cache dir for clear test"
        );
        for (file, bytes) in [
            (dir.join("cache.json"), 10usize),
            (dir.join("release-cache.json"), 20usize),
            (dir.join("autorun-cache.json"), 15usize),
            (dir.join("icons").join("abc.png"), 30usize),
            (dir.join("disk-cache").join("snapshot.bin"), 25usize),
            (dir.join("uninstalled.json"), 40usize),
            (dir.join("keep.txt"), 50usize),
        ] {
            assert!(
                std::fs::write(&file, vec![b'x'; bytes]).is_ok(),
                "write temp cache file for clear test"
            );
        }
        assert_eq!(super::clear_in(&dir), 100);
        assert!(!dir.join("cache.json").exists());
        assert!(!dir.join("release-cache.json").exists());
        assert!(!dir.join("autorun-cache.json").exists());
        assert!(!dir.join("icons").join("abc.png").exists());
        assert!(!dir.join("disk-cache").join("snapshot.bin").exists());
        assert!(dir.join("uninstalled.json").exists());
        assert!(dir.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn uninstall_item(source: &str, id: &str, name: &str) -> InstalledItem {
        InstalledItem {
            source: source.to_string(),
            id: id.to_string(),
            name: name.to_string(),
            selected: true,
            ..InstalledItem::default()
        }
    }

    #[test]
    fn uninstalled_history_roundtrip_dedupes_and_sorts_newest_first() {
        let dir = test_dir("uninstalled");
        let _ = std::fs::remove_dir_all(&dir);
        let file_path = dir.join("uninstalled.json");
        let alpha = uninstall_item("programs", "{ALPHA}", "Alpha");
        let beta = uninstall_item("winget", "Beta.App", "Beta");
        let records = record_uninstalled_at(&file_path, &[alpha.clone(), beta.clone()], 100);
        assert_eq!(records.len(), 2);
        assert!(!records[0].item.selected);

        let mut alpha_new = alpha.clone();
        alpha_new.name = "Alpha New".to_string();
        alpha_new.version = "2.0".to_string();
        let records = record_uninstalled_at(&file_path, &[alpha_new], 200);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].item.id, "{ALPHA}");
        assert_eq!(records[0].item.name, "Alpha New");
        assert_eq!(records[0].uninstalled_at, 200);
        assert_eq!(records[1].item.id, "Beta.App");

        let loaded = load_uninstalled_from(&file_path);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].item.name, "Alpha New");
        assert_eq!(loaded[1].item.name, "Beta");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uninstalled_history_keeps_newest_max() {
        let dir = test_dir("uninstalled-max");
        let _ = std::fs::remove_dir_all(&dir);
        let file_path = dir.join("uninstalled.json");
        let items: Vec<InstalledItem> = (0..UNINSTALL_HISTORY_MAX + 5)
            .map(|i| uninstall_item("programs", &format!("{{ID-{i}}}"), &format!("App {i}")))
            .collect();
        let records = record_uninstalled_at(&file_path, &items, 500);
        assert_eq!(records.len(), UNINSTALL_HISTORY_MAX);
        assert_eq!(records[0].item.id, "{ID-0}");
        assert_eq!(records.last().map(|r| r.item.id.as_str()), Some("{ID-99}"));
        assert_eq!(
            load_uninstalled_from(&file_path).len(),
            UNINSTALL_HISTORY_MAX
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn uninstalled_history_drops_programs_that_are_installed_again() {
        let dir = test_dir("uninstalled-prune");
        let _ = std::fs::remove_dir_all(&dir);
        let file_path = dir.join("uninstalled.json");
        let alpha = uninstall_item("programs", "{ALPHA}", "Alpha");
        let beta = uninstall_item("winget", "Beta.App", "Beta");
        record_uninstalled_at(&file_path, &[alpha.clone(), beta.clone()], 100);

        let kept = prune_uninstalled_at(&file_path, &[alpha]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].item.id, "Beta.App");
        assert_eq!(load_uninstalled_from(&file_path).len(), 1);

        let untouched = prune_uninstalled_at(&file_path, &[]);
        assert_eq!(untouched.len(), 1);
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
                    deprecated: Some("Use the replacement instead".to_string()),
                    yanked: true,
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
        assert_eq!(
            entry.info.deprecated,
            Some("Use the replacement instead".to_string()),
            "deprecated message should roundtrip"
        );
        assert!(entry.info.yanked, "yanked flag should roundtrip");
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
            version: RELEASE_CACHE_VERSION,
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
