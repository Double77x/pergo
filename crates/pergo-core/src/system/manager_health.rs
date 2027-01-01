//! Per-manager health: last listing outcome, consecutive failures, and
//! maintenance results, saved in `manager-health.json`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

/// Current health file format version.
const HEALTH_VERSION: u32 = 1;

/// Longest error text kept per entry.
const MAX_ERROR_LEN: usize = 500;

/// Which listing a health state belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listing {
    Updates,
    Installed,
}

/// Health of one listing command for one manager.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ListingHealth {
    pub last_success_at: Option<u64>,
    pub last_failure_at: Option<u64>,
    pub last_error: Option<String>,
    pub consecutive_failures: u32,
    pub last_duration_ms: Option<u64>,
    pub last_package_count: Option<usize>,
}

/// Health of one manager across both listings and maintenance.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct HealthEntry {
    pub updates: ListingHealth,
    pub installed: ListingHealth,
    pub unavailable: bool,
    /// Unix seconds of the last failed availability probe.
    pub unavailable_at: Option<u64>,
    pub last_maintenance_at: Option<u64>,
    pub last_maintenance_error: Option<String>,
}

/// All saved manager health entries, keyed by manager name.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManagerHealth {
    #[serde(default)]
    pub managers: BTreeMap<String, HealthEntry>,
}

/// On-disk health file.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct HealthFile {
    version: u32,
    #[serde(default)]
    managers: BTreeMap<String, HealthEntry>,
}

static HEALTH_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn health_lock() -> MutexGuard<'static, ()> {
    HEALTH_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Health file path in the data folder.
pub fn path() -> PathBuf {
    crate::base::storage::dir().join("manager-health.json")
}

fn clean_error(error: &str) -> String {
    let text = crate::managers::strip_ansi(error);
    let text = text.trim();
    let mut out: String = text.chars().take(MAX_ERROR_LEN).collect();
    if text.chars().count() > MAX_ERROR_LEN {
        out.push('…');
    }
    out
}

/// Record one listing result for a manager.
pub fn apply_listing(
    health: &mut ManagerHealth,
    source: &str,
    listing: Listing,
    result: &Result<usize, String>,
    duration_ms: u64,
) {
    let entry = health.managers.entry(source.to_string()).or_default();
    let slot = match listing {
        Listing::Updates => &mut entry.updates,
        Listing::Installed => &mut entry.installed,
    };
    let at = crate::base::util::now_secs();
    slot.last_duration_ms = Some(duration_ms);
    match result {
        Ok(count) => {
            slot.last_success_at = Some(at);
            slot.last_error = None;
            slot.consecutive_failures = 0;
            slot.last_package_count = Some(*count);
        }
        Err(error) => {
            slot.last_failure_at = Some(at);
            slot.last_error = Some(clean_error(error));
            slot.consecutive_failures = slot.consecutive_failures.saturating_add(1);
        }
    }
}

/// Record the result of the `--version` availability probe.
pub fn apply_unavailable(health: &mut ManagerHealth, source: &str, unavailable: bool) {
    let entry = health.managers.entry(source.to_string()).or_default();
    entry.unavailable = unavailable;
    entry.unavailable_at = if unavailable {
        Some(crate::base::util::now_secs())
    } else {
        None
    };
}

/// Record one maintenance action result for a manager.
pub fn apply_maintenance(health: &mut ManagerHealth, source: &str, result: &Result<(), String>) {
    let entry = health.managers.entry(source.to_string()).or_default();
    entry.last_maintenance_at = Some(crate::base::util::now_secs());
    entry.last_maintenance_error = result.as_ref().err().map(|error| clean_error(error));
}

/// True when a manager needs attention: two or more failures in a row on
/// either listing, or an unavailable manager.
pub fn needs_attention(entry: &HealthEntry) -> bool {
    entry.updates.consecutive_failures >= 2
        || entry.installed.consecutive_failures >= 2
        || entry.unavailable
}

fn load_from(file_path: &Path) -> ManagerHealth {
    let Ok(text) = std::fs::read_to_string(file_path) else {
        return ManagerHealth::default();
    };
    let Ok(parsed) = serde_json::from_str::<HealthFile>(&text) else {
        return ManagerHealth::default();
    };
    if parsed.version != HEALTH_VERSION {
        return ManagerHealth::default();
    }
    ManagerHealth {
        managers: parsed.managers,
    }
}

fn save_to(file_path: &Path, health: &ManagerHealth) {
    let file = HealthFile {
        version: HEALTH_VERSION,
        managers: health.managers.clone(),
    };
    let _ = crate::base::util::write_json_atomic(file_path, &file);
}

/// Read saved health. A missing, unreadable, or differently versioned file
/// loads as empty.
pub fn load() -> ManagerHealth {
    load_from(&path())
}

/// Save health under the store lock.
pub fn save(health: &ManagerHealth) {
    let _guard = health_lock();
    save_to(&path(), health);
}

/// Load, apply one listing result, and save.
pub fn record_listing(
    source: &str,
    listing: Listing,
    result: &Result<usize, String>,
    duration_ms: u64,
) {
    let _guard = health_lock();
    let file_path = path();
    let mut health = load_from(&file_path);
    apply_listing(&mut health, source, listing, result, duration_ms);
    save_to(&file_path, &health);
}

/// Load, apply one availability probe, and save.
pub fn record_unavailable(source: &str, unavailable: bool) {
    let _guard = health_lock();
    let file_path = path();
    let mut health = load_from(&file_path);
    apply_unavailable(&mut health, source, unavailable);
    save_to(&file_path, &health);
}

/// Load, apply one maintenance result, and save.
pub fn record_maintenance(source: &str, result: &Result<(), String>) {
    let _guard = health_lock();
    let file_path = path();
    let mut health = load_from(&file_path);
    apply_maintenance(&mut health, source, result);
    save_to(&file_path, &health);
}

#[cfg(test)]
mod tests {
    use super::{
        HealthEntry, Listing, ManagerHealth, apply_listing, apply_maintenance, apply_unavailable,
        load_from, needs_attention, save_to,
    };

    fn temp_path(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pergo-health-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        dir.join("manager-health.json")
    }

    #[test]
    fn roundtrip_and_bad_files() {
        let path = temp_path("roundtrip");
        let mut health = ManagerHealth::default();
        apply_listing(&mut health, "winget", Listing::Updates, &Ok(3), 1200);
        apply_listing(
            &mut health,
            "scoop",
            Listing::Installed,
            &Err("boom".to_string()),
            90,
        );
        save_to(&path, &health);
        let loaded = load_from(&path);
        assert_eq!(
            loaded.managers["winget"].updates.last_package_count,
            Some(3)
        );
        assert_eq!(
            loaded.managers["winget"].updates.last_duration_ms,
            Some(1200)
        );
        assert_eq!(loaded.managers["scoop"].installed.consecutive_failures, 1);
        assert_eq!(
            loaded.managers["scoop"].installed.last_error.as_deref(),
            Some("boom")
        );
        std::fs::write(&path, "{ not json").unwrap_or_default();
        assert_eq!(load_from(&path), ManagerHealth::default());
        std::fs::write(&path, r#"{"version":99,"managers":{}}"#).unwrap_or_default();
        assert_eq!(load_from(&path), ManagerHealth::default());
        let _ = std::fs::remove_dir_all(path.parent().unwrap_or(&path));
    }

    #[test]
    fn success_resets_failures_and_failure_counts_up() {
        let mut health = ManagerHealth::default();
        let fail: Result<usize, String> = Err("no network".to_string());
        apply_listing(&mut health, "winget", Listing::Updates, &fail, 10);
        apply_listing(&mut health, "winget", Listing::Updates, &fail, 11);
        let updates = &health.managers["winget"].updates;
        assert_eq!(updates.consecutive_failures, 2);
        assert!(needs_attention(&health.managers["winget"]));
        apply_listing(&mut health, "winget", Listing::Updates, &Ok(5), 12);
        let updates = &health.managers["winget"].updates;
        assert_eq!(updates.consecutive_failures, 0);
        assert_eq!(updates.last_error, None);
        assert_eq!(updates.last_package_count, Some(5));
        assert!(updates.last_failure_at.is_some());
        assert!(!needs_attention(&health.managers["winget"]));
    }

    #[test]
    fn attention_rule_covers_both_listings_and_unavailable() {
        let mut entry = HealthEntry::default();
        assert!(!needs_attention(&entry));
        entry.updates.consecutive_failures = 1;
        assert!(!needs_attention(&entry));
        entry.updates.consecutive_failures = 2;
        assert!(needs_attention(&entry));
        let mut entry = HealthEntry::default();
        entry.installed.consecutive_failures = 2;
        assert!(needs_attention(&entry));
        let entry = HealthEntry {
            unavailable: true,
            ..HealthEntry::default()
        };
        assert!(needs_attention(&entry));
    }

    #[test]
    fn unavailable_and_maintenance_are_recorded() {
        let mut health = ManagerHealth::default();
        apply_unavailable(&mut health, "scoop", true);
        assert!(health.managers["scoop"].unavailable);
        assert!(health.managers["scoop"].unavailable_at.is_some());
        assert!(needs_attention(&health.managers["scoop"]));
        apply_unavailable(&mut health, "scoop", false);
        assert!(!health.managers["scoop"].unavailable);
        assert!(health.managers["scoop"].unavailable_at.is_none());
        apply_maintenance(
            &mut health,
            "winget",
            &Err("\x1b[31msource failed\x1b[0m".to_string()),
        );
        assert_eq!(
            health.managers["winget"].last_maintenance_error.as_deref(),
            Some("source failed")
        );
        apply_maintenance(&mut health, "winget", &Ok(()));
        assert_eq!(health.managers["winget"].last_maintenance_error, None);
        assert!(health.managers["winget"].last_maintenance_at.is_some());
    }

    #[test]
    fn long_errors_are_capped() {
        let mut health = ManagerHealth::default();
        let long = "x".repeat(2000);
        apply_listing(&mut health, "winget", Listing::Updates, &Err(long), 1);
        let stored = health.managers["winget"]
            .updates
            .last_error
            .as_deref()
            .unwrap_or_default();
        assert!(stored.chars().count() <= 501);
        assert!(stored.ends_with('…'));
    }
}
