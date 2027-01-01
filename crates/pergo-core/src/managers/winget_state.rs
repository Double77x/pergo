//! Persistent `WinGet` upgrade memory.
//!
//! `WinGet` can keep offering an update after the package has already updated
//! itself in place (the ARP entry stays at the old version), or report an
//! installed version as `Unknown`. This store remembers successful upgrades so
//! the update list can restore that version, hide a just-installed target once,
//! and stop showing a target that never advances the installed version.

use crate::base::model::Package;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

const STATE_VERSION: u32 = 1;

/// Successful upgrades to the same target before a non-advancing update is
/// treated as a stuck loop.
pub const STUCK_AFTER_ATTEMPTS: u32 = 3;

/// Most ids kept in each map.
const MAX_ENTRIES: usize = 500;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Attempt {
    version: String,
    count: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct StateData {
    /// Version last installed successfully, by package id. This stays
    /// available to restore an `Unknown` installed version on later scans.
    #[serde(default)]
    last_success: BTreeMap<String, String>,
    /// Target version to hide for exactly one scan after a success.
    #[serde(default)]
    pending_hide: BTreeMap<String, String>,
    /// Successful upgrades per target version, by package id.
    #[serde(default)]
    attempts: BTreeMap<String, Attempt>,
    /// Target version that `WinGet` refused, by package id.
    #[serde(default)]
    refused: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StateFile {
    version: u32,
    #[serde(flatten)]
    data: StateData,
}

static STATE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn state_lock() -> MutexGuard<'static, ()> {
    STATE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// State file path in the data folder.
pub fn path() -> PathBuf {
    crate::base::storage::dir().join("winget-upgrades.json")
}

fn key(id: &str) -> String {
    id.trim().to_ascii_lowercase()
}

fn cap_map<V>(map: &mut BTreeMap<String, V>) {
    while map.len() > MAX_ENTRIES {
        let Some(first) = map.keys().next().cloned() else {
            break;
        };
        map.remove(&first);
    }
}

impl StateData {
    /// Remember a successful upgrade or an already-installed result.
    fn record_success(&mut self, id: &str, version: &str) {
        let id = key(id);
        let version = version.trim();
        if id.is_empty() || version.is_empty() {
            return;
        }
        self.last_success.insert(id.clone(), version.to_string());
        self.pending_hide.insert(id.clone(), version.to_string());
        let attempt = self.attempts.entry(id).or_insert_with(|| Attempt {
            version: version.to_string(),
            count: 0,
        });
        if attempt.version == version {
            attempt.count = attempt.count.saturating_add(1);
        } else {
            attempt.version = version.to_string();
            attempt.count = 1;
        }
        cap_map(&mut self.last_success);
        cap_map(&mut self.pending_hide);
        cap_map(&mut self.attempts);
    }

    fn record_refused(&mut self, id: &str, version: &str) {
        let id = key(id);
        let version = version.trim();
        if id.is_empty() || version.is_empty() {
            return;
        }
        self.refused.insert(id, version.to_string());
        cap_map(&mut self.refused);
    }

    /// Apply saved knowledge to one freshly parsed update list.
    fn apply(&mut self, packages: &mut Vec<Package>) {
        packages.retain_mut(|pkg| {
            let id = key(&pkg.id);
            if id.is_empty() {
                return true;
            }
            let available = pkg.available.trim().to_string();
            let unknown = pkg.current.trim().is_empty()
                || pkg.current.trim().eq_ignore_ascii_case("unknown")
                || pkg.current.trim() == "Unknown";
            if unknown && let Some(saved) = self.last_success.get(&id) {
                pkg.current.clone_from(saved);
            }
            // A new target version clears old refusals and attempt counts.
            if let Some(refused) = self.refused.get(&id) {
                if refused == &available {
                    return false;
                }
                self.refused.remove(&id);
            }
            if let Some(attempt) = self.attempts.get(&id)
                && attempt.version != available
            {
                self.attempts.remove(&id);
            }
            // Hide one scan when WinGet still offers the version we just
            // installed. `last_success` stays for restoring Unknown versions
            // on later scans.
            if self.pending_hide.get(&id) == Some(&available) {
                self.pending_hide.remove(&id);
                return false;
            }
            if self
                .pending_hide
                .get(&id)
                .is_some_and(|version| version != &available)
            {
                self.pending_hide.remove(&id);
            }
            if let Some(attempt) = self.attempts.get(&id)
                && attempt.version == available
                && attempt.count >= STUCK_AFTER_ATTEMPTS
            {
                return false;
            }
            // A normal, comparable version that is not newer is not an update.
            let current = pkg.current.trim();
            let comparable = !current.is_empty()
                && !current.starts_with(['<', '>'])
                && !unknown
                && !available.starts_with(['<', '>']);
            !(comparable
                && crate::sources::versions::compare_versions(current, &available)
                    != std::cmp::Ordering::Less)
        });
    }
}

fn load_from(file_path: &Path) -> StateData {
    let Ok(text) = std::fs::read_to_string(file_path) else {
        return StateData::default();
    };
    let Ok(file) = serde_json::from_str::<StateFile>(&text) else {
        return StateData::default();
    };
    if file.version != STATE_VERSION {
        return StateData::default();
    }
    file.data
}

fn save_to(file_path: &Path, data: &StateData) {
    let file = StateFile {
        version: STATE_VERSION,
        data: data.clone(),
    };
    let _ = crate::base::util::write_json_atomic(file_path, &file);
}

/// Record a successful upgrade. Counts repeated successes to the same target
/// so a stale update loop can be hidden until a newer version appears.
pub fn record_success(id: &str, version: &str) {
    let _guard = state_lock();
    let file_path = path();
    let mut data = load_from(&file_path);
    data.record_success(id, version);
    save_to(&file_path, &data);
}

/// Record that `WinGet` refused to update the package to this version.
pub fn record_refused(id: &str, version: &str) {
    let _guard = state_lock();
    let file_path = path();
    let mut data = load_from(&file_path);
    data.record_refused(id, version);
    save_to(&file_path, &data);
}

/// Clear all saved `WinGet` upgrade memory.
pub fn clear() {
    let _guard = state_lock();
    let _ = std::fs::remove_file(path());
}

/// Apply the saved state to a parsed update list. Reads and writes the file
/// under the shared lock.
pub fn apply_to_upgrades(packages: &mut Vec<Package>) {
    let _guard = state_lock();
    let file_path = path();
    let mut data = load_from(&file_path);
    let before = data.clone();
    data.apply(packages);
    if data != before {
        save_to(&file_path, &data);
    }
}

#[cfg(test)]
mod tests {
    use super::StateData;

    fn pkg(id: &str, current: &str, available: &str) -> crate::base::model::Package {
        crate::base::model::Package {
            name: id.to_string(),
            id: id.to_string(),
            current: current.to_string(),
            available: available.to_string(),
            source: "winget".to_string(),
            selected: false,
        }
    }

    #[test]
    fn hides_a_just_installed_version_once() {
        let mut state = StateData::default();
        state.record_success("Vendor.Tool", "2.0");
        let mut rows = vec![pkg("Vendor.Tool", "1.0", "2.0")];
        state.apply(&mut rows);
        assert!(rows.is_empty(), "first scan after success hides the row");
        let mut rows = vec![pkg("Vendor.Tool", "1.0", "2.0")];
        state.apply(&mut rows);
        assert_eq!(rows.len(), 1, "second scan shows it again for diagnosis");
        let mut rows = vec![pkg("Vendor.Tool", "1.0", "3.0")];
        state.apply(&mut rows);
        assert_eq!(rows.len(), 1, "a newer target is never hidden");
    }

    #[test]
    fn restores_unknown_installed_version_then_hides_once() {
        let mut state = StateData::default();
        state.record_success("Vendor.Tool", "2.0");
        let mut rows = vec![pkg("Vendor.Tool", "Unknown", "2.0")];
        state.apply(&mut rows);
        assert!(rows.is_empty());
        let mut rows = vec![pkg("Vendor.Tool", "Unknown", "2.0")];
        state.apply(&mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].current, "2.0", "Unknown is restored from memory");
    }

    #[test]
    fn hides_a_target_after_repeated_non_advancing_successes() {
        let mut state = StateData::default();
        for _ in 0..3 {
            state.record_success("Vendor.Tool", "2.0");
        }
        let mut rows = vec![pkg("Vendor.Tool", "1.0", "2.0")];
        state.apply(&mut rows);
        assert!(rows.is_empty(), "stuck target is hidden");
        let mut rows = vec![pkg("Vendor.Tool", "1.0", "2.1")];
        state.apply(&mut rows);
        assert_eq!(rows.len(), 1, "a newer target clears the stuck loop");
        // Only two successes do not hide the update.
        let mut state = StateData::default();
        state.record_success("Vendor.Tool", "2.0");
        state.record_success("Vendor.Tool", "2.0");
        let mut rows = vec![pkg("Vendor.Tool", "1.0", "2.0")];
        state.apply(&mut rows);
        assert!(rows.is_empty(), "one-shot stale suppression still applies");
        let mut rows = vec![pkg("Vendor.Tool", "1.0", "2.0")];
        state.apply(&mut rows);
        assert_eq!(rows.len(), 1, "two successes are below the stuck limit");
    }

    #[test]
    fn hides_a_refused_target_until_a_newer_version() {
        let mut state = StateData::default();
        state.record_refused("Vendor.Tool", "2.0");
        let mut rows = vec![pkg("Vendor.Tool", "1.0", "2.0")];
        state.apply(&mut rows);
        assert!(rows.is_empty());
        let mut rows = vec![pkg("Vendor.Tool", "1.0", "2.1")];
        state.apply(&mut rows);
        assert_eq!(rows.len(), 1);
        assert!(!state.refused.contains_key("vendor.tool"));
    }

    #[test]
    fn drops_non_newer_versions_but_keeps_approximate_ranges() {
        let mut state = StateData::default();
        let mut rows = vec![
            pkg("Same.Version", "1.0", "1.0.0"),
            pkg("Downgrade", "2.0.0-rc.1", "1.9.0"),
            pkg("Approximate", "< 3.15.2", "3.15.2"),
        ];
        state.apply(&mut rows);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "Approximate");
    }
}
