//! Persistent snapshot cache for Autorun Manager entries.
//!
//! The cache stores the last scan's rows plus lightweight change stamps:
//! service registry key last-write times and scheduled-task XML fingerprints.
//! A smart scan shows the cached rows at once, then validates services and
//! tasks per record and rescans registry and startup entries directly. New
//! or changed records are rebuilt; removed records drop out. Explicit
//! Refresh ignores the cache and scans everything.

use crate::base::model::AutorunEntry;
use crate::base::{storage, util};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Cache format version; older formats are ignored.
const CACHE_VERSION: u32 = 1;
/// Largest cache file accepted on load. Reject corrupt or huge files early.
const MAX_CACHE_BYTES: u64 = 32 * 1024 * 1024;

/// Cached rows plus stamps used to revalidate slow sources per record.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AutorunCache {
    /// Format version. Saves always write the current version.
    pub version: u32,
    /// Last complete scan's rows.
    pub entries: Vec<AutorunEntry>,
    /// Last-write time of each service key, keyed by service name.
    #[serde(default)]
    pub service_stamps: BTreeMap<String, u64>,
    /// Fingerprint of each task's XML, keyed by task path.
    #[serde(default)]
    pub task_stamps: BTreeMap<String, u64>,
}

impl AutorunCache {
    /// Build a cache snapshot from freshly scanned rows and stamps.
    pub fn new(
        entries: Vec<AutorunEntry>,
        service_stamps: BTreeMap<String, u64>,
        task_stamps: BTreeMap<String, u64>,
    ) -> Self {
        Self {
            version: CACHE_VERSION,
            entries,
            service_stamps,
            task_stamps,
        }
    }
}

/// Path of the autorun snapshot in the data folder.
pub fn path() -> PathBuf {
    storage::dir().join("autorun-cache.json")
}

/// Load the cached autorun snapshot, if one exists and is valid.
pub fn load() -> Option<AutorunCache> {
    load_from(&path())
}

fn load_from(file_path: &Path) -> Option<AutorunCache> {
    let meta = fs::metadata(file_path).ok()?;
    if meta.len() == 0 || meta.len() > MAX_CACHE_BYTES {
        return None;
    }
    let text = fs::read_to_string(file_path).ok()?;
    let mut cache: AutorunCache = serde_json::from_str(&text).ok()?;
    if cache.version != CACHE_VERSION {
        return None;
    }
    for entry in &mut cache.entries {
        entry.selected = false;
    }
    Some(cache)
}

/// Save the autorun snapshot atomically. Best effort for callers.
pub fn save(cache: &AutorunCache) -> Result<(), String> {
    save_to(&path(), cache)
}

fn save_to(file_path: &Path, cache: &AutorunCache) -> Result<(), String> {
    if let Some(parent) = file_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
    }
    let mut snapshot = cache.clone();
    snapshot.version = CACHE_VERSION;
    for entry in &mut snapshot.entries {
        entry.selected = false;
    }
    let bytes = serde_json::to_vec(&snapshot)
        .map_err(|error| format!("could not encode autorun cache: {error}"))?;
    let (temp, mut file) = util::atomic_temp_file(file_path)
        .map_err(|error| format!("could not create {}: {error}", file_path.display()))?;
    if let Err(error) = file.write_all(&bytes).and_then(|()| file.flush()) {
        let _ = fs::remove_file(&temp);
        return Err(format!("could not write {}: {error}", file_path.display()));
    }
    drop(file);
    util::commit_atomic_file(&temp, file_path)
        .map_err(|error| format!("could not replace {}: {error}", file_path.display()))
}

#[cfg(test)]
mod tests {
    use super::{AutorunCache, load_from, save_to};
    use crate::base::model::{AutorunEntry, AutorunKind};
    use crate::system::registry::{Root, View};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn test_path(name: &str) -> (PathBuf, PathBuf) {
        let root = PathBuf::from("target")
            .join("test-autorun-cache")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        (root.clone(), root.join("autorun-cache.json"))
    }

    fn sample_entry() -> AutorunEntry {
        AutorunEntry {
            id: "svc|demo".to_string(),
            name: "Demo".to_string(),
            command: r"C:\demo.exe".to_string(),
            location: r"HKLM\SYSTEM\CurrentControlSet\Services\demo".to_string(),
            kind: AutorunKind::Service,
            user: "All users".to_string(),
            description: "Demo service".to_string(),
            publisher: "Demo Co".to_string(),
            status: "Running".to_string(),
            account: "LocalSystem".to_string(),
            root: Some(Root::Hklm),
            key_path: r"SYSTEM\CurrentControlSet\Services\demo".to_string(),
            value_name: String::new(),
            view: View::Bit64,
            service_name: "demo".to_string(),
            start: Some(2),
            enabled: true,
            trigger: String::new(),
            next_run: String::new(),
            task_path: String::new(),
            selected: true,
        }
    }

    #[test]
    fn roundtrip_keeps_entries_and_stamps_and_clears_selection() {
        let (root, path) = test_path("roundtrip");
        let mut entry = sample_entry();
        entry.selected = true;
        let cache = AutorunCache::new(
            vec![entry],
            BTreeMap::from([("demo".to_string(), 42)]),
            BTreeMap::from([(r"\Task".to_string(), 99)]),
        );
        save_to(&path, &cache).unwrap_or_else(|error| panic!("save: {error}"));
        let loaded = load_from(&path).unwrap_or_else(|| panic!("cache did not load"));
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].name, "Demo");
        assert!(!loaded.entries[0].selected);
        assert_eq!(loaded.service_stamps.get("demo"), Some(&42));
        assert_eq!(loaded.task_stamps.get(r"\Task"), Some(&99));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn old_version_and_corrupt_files_are_rejected() {
        let (root, path) = test_path("reject");
        assert!(std::fs::create_dir_all(&root).is_ok());
        let old = r#"{"version":0,"entries":[]}"#;
        assert!(std::fs::write(&path, old).is_ok());
        assert!(load_from(&path).is_none());
        assert!(std::fs::write(&path, "not json").is_ok());
        assert!(load_from(&path).is_none());
        assert!(load_from(&root.join("missing.json")).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
