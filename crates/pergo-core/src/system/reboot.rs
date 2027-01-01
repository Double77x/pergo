//! Retry-after-restart store: failed operations that asked for a Windows
//! restart are saved in `retry-after-restart.json` and offered again after
//! the next boot.

use crate::base::model::Package;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// Current retry store file version.
const RETRY_VERSION: u32 = 1;
/// Maximum number of saved retry entries.
pub const MAX_ENTRIES: usize = 50;
/// Retry attempts after which an entry is no longer offered in the boot prompt.
pub const MAX_ATTEMPTS: u32 = 3;
/// Entries older than this are dropped on load (7 days).
pub const ENTRY_TTL_SECS: u64 = 7 * 24 * 60 * 60;
/// A boot must be at least this much newer than the failure to prompt.
pub const BOOT_PROMPT_DELAY_SECS: u64 = 60;

/// What kind of operation a retry entry retries.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum RetryAction {
    /// Update an installed package.
    Update,
    /// Install a package.
    Install,
    /// Uninstall a package.
    Uninstall,
}

/// One failed operation saved for retry after a restart.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RetryEntry {
    pub id: u64,
    pub created_at: u64,
    pub boot_time: u64,
    pub action: RetryAction,
    pub package: Package,
    pub label: String,
    /// Trimmed last error line that asked for the restart.
    pub reason: String,
    pub attempts: u32,
}

/// All saved retry entries.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RetryStore {
    pub entries: Vec<RetryEntry>,
}

/// On-disk retry store file.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct RetryFile {
    version: u32,
    #[serde(default)]
    entries: Vec<RetryEntry>,
}

static RETRY_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn retry_lock() -> MutexGuard<'static, ()> {
    RETRY_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Retry store path in the data folder.
pub fn path() -> PathBuf {
    crate::base::storage::dir().join("retry-after-restart.json")
}

fn next_id() -> u64 {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        });
    let seq = SEQ.fetch_add(1, Ordering::Relaxed) % 1000;
    millis.saturating_mul(1000).saturating_add(seq)
}

/// Phrases (lowercase) that mean Windows needs a restart.
const RESTART_PHRASES: [&str; 9] = [
    "reboot required",
    "a restart is required",
    "restart is required",
    "restart the computer",
    "restart your computer",
    "must be restarted",
    "requires a restart",
    "reboot to complete",
    "restart to complete",
];

/// Words before a match that turn it into a negation.
const NEGATIONS: [&str; 4] = ["no ", "not ", "without ", "doesn't"];

/// True when a failed operation reported that Windows must restart. Checks
/// the error text and the captured output lines, case-insensitively.
pub fn needs_restart(error: &str, output_lines: &[String]) -> bool {
    for line in error.lines().chain(output_lines.iter().map(String::as_str)) {
        let lower = line.to_lowercase();
        if lower.trim().is_empty() {
            continue;
        }
        for phrase in RESTART_PHRASES {
            let mut from = 0;
            while let Some(pos) = lower[from..].find(phrase) {
                let idx = from + pos;
                let prefix = &lower[..idx];
                if !NEGATIONS.iter().any(|negation| prefix.contains(negation)) {
                    return true;
                }
                from = idx + phrase.len();
            }
        }
        let mentions_code = lower.contains("exit code") || lower.contains("code");
        if mentions_code
            && lower
                .split(|ch: char| !ch.is_ascii_alphanumeric())
                .any(|token| token == "3010" || token == "1641")
        {
            return true;
        }
    }
    false
}

/// Boot time in unix seconds from the current time and the system uptime.
pub fn boot_time_from(now: u64, uptime_secs: u64) -> u64 {
    now.saturating_sub(uptime_secs)
}

/// Current boot time as unix seconds, from `GetTickCount64`.
pub fn boot_time() -> u64 {
    #[allow(unsafe_code)]
    let uptime_ms = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
    boot_time_from(crate::base::util::now_secs(), uptime_ms / 1000)
}

/// The last non-empty error or log line, capped for display.
pub fn retry_reason(error: &str, lines: &[String]) -> String {
    let raw = error
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .or_else(|| {
            lines
                .iter()
                .rev()
                .map(|line| line.trim())
                .find(|line| !line.is_empty())
        })
        .unwrap_or("Windows needs a restart to finish this action.");
    let clean = crate::managers::strip_ansi(raw);
    let trimmed = clean.trim();
    let mut out: String = trimmed.chars().take(200).collect();
    if trimmed.chars().count() > 200 {
        out.push('…');
    }
    out
}

/// Operation label for a retry entry and its history record.
pub fn retry_label(action: RetryAction, pkg: &Package) -> String {
    let verb = match action {
        RetryAction::Update => "Update",
        RetryAction::Install => "Install",
        RetryAction::Uninstall => "Uninstall",
    };
    format!("{verb} {} ({})", pkg.name, pkg.source)
}

fn same_key(entry: &RetryEntry, action: RetryAction, source: &str, id: &str) -> bool {
    entry.action == action && entry.package.source == source && entry.package.id == id
}

/// Drop entries older than 7 days and cap the list at 50 (newest kept).
fn normalize(entries: &mut Vec<RetryEntry>, now: u64) {
    entries.retain(|entry| now.saturating_sub(entry.created_at) <= ENTRY_TTL_SECS);
    if entries.len() > MAX_ENTRIES {
        entries.sort_by_key(|entry| entry.created_at);
        let drop_count = entries.len() - MAX_ENTRIES;
        entries.drain(0..drop_count);
    }
}

fn load_from(file_path: &Path) -> RetryStore {
    let Ok(text) = std::fs::read_to_string(file_path) else {
        return RetryStore::default();
    };
    let Ok(parsed) = serde_json::from_str::<RetryFile>(&text) else {
        return RetryStore::default();
    };
    if parsed.version != RETRY_VERSION {
        return RetryStore::default();
    }
    let mut store = RetryStore {
        entries: parsed.entries,
    };
    normalize(&mut store.entries, crate::base::util::now_secs());
    store
}

fn save_to(file_path: &Path, store: &RetryStore) {
    let file = RetryFile {
        version: RETRY_VERSION,
        entries: store.entries.clone(),
    };
    let _ = crate::base::util::write_json_atomic(file_path, &file);
}

impl RetryStore {
    /// Entries to offer in the boot prompt: failed before the current boot
    /// (with a one-minute margin) and attempted fewer than three times.
    pub fn eligible_for_prompt(&self, current_boot: u64) -> Vec<RetryEntry> {
        self.entries
            .iter()
            .filter(|entry| {
                entry.attempts < MAX_ATTEMPTS
                    && entry.boot_time.saturating_add(BOOT_PROMPT_DELAY_SECS) < current_boot
            })
            .cloned()
            .collect()
    }

    /// Add an entry, replacing an older entry for the same action, source,
    /// and id. Keeps the higher attempt count, capped at [`MAX_ATTEMPTS`].
    pub fn add(&mut self, mut entry: RetryEntry) {
        if let Some(previous) = self.entries.iter().find(|existing| {
            same_key(
                existing,
                entry.action,
                &entry.package.source,
                &entry.package.id,
            )
        }) {
            entry.attempts = entry.attempts.max(previous.attempts);
        }
        entry.attempts = entry.attempts.min(MAX_ATTEMPTS);
        self.entries.retain(|existing| {
            !same_key(
                existing,
                entry.action,
                &entry.package.source,
                &entry.package.id,
            )
        });
        self.entries.push(entry);
        normalize(&mut self.entries, crate::base::util::now_secs());
    }

    /// Mark an entry as retried in this boot: increments `attempts` and
    /// stamps the current boot time so the boot prompt does not fire again
    /// until the next restart.
    pub fn mark_attempted(
        &mut self,
        action: RetryAction,
        source: &str,
        id: &str,
        current_boot: u64,
    ) -> bool {
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| same_key(entry, action, source, id))
        else {
            return false;
        };
        entry.attempts = entry.attempts.saturating_add(1).min(MAX_ATTEMPTS);
        entry.boot_time = current_boot;
        true
    }

    /// Remove one entry. Returns true when an entry was removed.
    pub fn remove(&mut self, action: RetryAction, source: &str, id: &str) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|entry| !same_key(entry, action, source, id));
        self.entries.len() != before
    }

    /// Remove all entries.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Pure worker hook: when `error` and `lines` ask for a restart, add a
/// retry entry for `pkg` to `store` and return true.
pub fn maybe_queue_retry(
    action: RetryAction,
    pkg: &Package,
    error: &str,
    lines: &[String],
    store: &mut RetryStore,
) -> bool {
    if !needs_restart(error, lines) {
        return false;
    }
    let entry = RetryEntry {
        id: next_id(),
        created_at: crate::base::util::now_secs(),
        boot_time: boot_time(),
        action,
        package: pkg.clone(),
        label: retry_label(action, pkg),
        reason: retry_reason(error, lines),
        attempts: 0,
    };
    store.add(entry);
    true
}

/// Read the saved retry store.
pub fn load() -> RetryStore {
    load_from(&path())
}

/// Save the retry store under the store lock.
pub fn save(store: &RetryStore) {
    let _guard = retry_lock();
    save_to(&path(), store);
}

/// Record a failed operation when it asked for a restart. Returns true when
/// an entry was saved.
pub fn record_failure(action: RetryAction, pkg: &Package, error: &str, lines: &[String]) -> bool {
    let _guard = retry_lock();
    let file_path = path();
    let mut store = load_from(&file_path);
    if !maybe_queue_retry(action, pkg, error, lines, &mut store) {
        return false;
    }
    save_to(&file_path, &store);
    true
}

/// Mark an entry as attempted in the current boot, saving the store.
pub fn mark_attempted(action: RetryAction, source: &str, id: &str) -> bool {
    let _guard = retry_lock();
    let file_path = path();
    let mut store = load_from(&file_path);
    if !store.mark_attempted(action, source, id, boot_time()) {
        return false;
    }
    save_to(&file_path, &store);
    true
}

/// Remove one entry from the saved store.
pub fn remove_entry(action: RetryAction, source: &str, id: &str) {
    let _guard = retry_lock();
    let file_path = path();
    let mut store = load_from(&file_path);
    if store.remove(action, source, id) {
        save_to(&file_path, &store);
    }
}

/// True when an entry for this package exists and a retry was already
/// attempted (used to label the history record as a retry).
pub fn was_attempted(action: RetryAction, source: &str, id: &str) -> bool {
    load()
        .entries
        .iter()
        .any(|entry| entry.attempts > 0 && same_key(entry, action, source, id))
}

/// Clear the saved store.
pub fn clear() {
    let _guard = retry_lock();
    save_to(&path(), &RetryStore::default());
}

#[cfg(test)]
mod tests {
    use super::{
        ENTRY_TTL_SECS, MAX_ATTEMPTS, MAX_ENTRIES, RetryAction, RetryEntry, RetryStore,
        boot_time_from, load_from, maybe_queue_retry, needs_restart, retry_reason, save_to,
    };
    use crate::base::model::Package;

    fn temp_path(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pergo-retry-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        dir.join("retry-after-restart.json")
    }

    fn pkg(id: &str) -> Package {
        Package {
            name: format!("App {id}"),
            id: id.to_string(),
            current: "1.0.0".to_string(),
            available: "2.0.0".to_string(),
            source: "winget".to_string(),
            selected: false,
        }
    }

    fn entry(id: &str, action: RetryAction, created_at: u64, boot_time: u64) -> RetryEntry {
        RetryEntry {
            id: 1,
            created_at,
            boot_time,
            action,
            package: pkg(id),
            label: format!("Update App {id} (winget)"),
            reason: "reboot required".to_string(),
            attempts: 0,
        }
    }

    #[test]
    fn detects_restart_phrases_and_exit_codes() {
        assert!(needs_restart("Reboot required to finish", &[]));
        assert!(needs_restart("A restart is required.", &[]));
        assert!(needs_restart("ERROR: restart the computer now", &[]));
        assert!(needs_restart(
            "installer failed",
            &["setup: must be restarted".to_string()]
        ));
        assert!(needs_restart("exited with exit code 3010", &[]));
        assert!(needs_restart("error code 1641", &[]));
        assert!(needs_restart("REBOOT TO COMPLETE", &[]));
        assert!(needs_restart("", &["restart to complete".to_string()]));
    }

    #[test]
    fn ignores_negated_and_unrelated_text() {
        assert!(!needs_restart("no restart is required", &[]));
        assert!(!needs_restart(
            "this does not require a restart is required",
            &[]
        ));
        assert!(!needs_restart("exit code 1", &[]));
        assert!(!needs_restart("", &[]));
        assert!(!needs_restart("installed ok", &["done".to_string()]));
    }

    #[test]
    fn boot_time_clamps_to_zero() {
        assert_eq!(boot_time_from(1_000, 200), 800);
        assert_eq!(boot_time_from(100, 500), 0);
    }

    #[test]
    fn reason_uses_last_line_and_caps_length() {
        let lines = vec!["first".to_string(), "last line".to_string()];
        assert_eq!(retry_reason("outer\ninner error", &lines), "inner error");
        assert_eq!(retry_reason("", &lines), "last line");
        let long = "x".repeat(300);
        let reason = retry_reason(&long, &[]);
        assert_eq!(reason.chars().count(), 201);
        assert!(reason.ends_with('…'));
    }

    #[test]
    fn store_roundtrip_corrupt_and_expiry() {
        let file = temp_path("roundtrip");
        let now = crate::base::util::now_secs();
        let mut store = RetryStore::default();
        store.add(entry("App.One", RetryAction::Update, now, 1));
        store.add(entry("App.Two", RetryAction::Install, 10, 1));
        save_to(&file, &store);
        let loaded = load_from(&file);
        assert_eq!(loaded.entries.len(), 1);
        assert_eq!(loaded.entries[0].package.id, "App.One");
        let _ = std::fs::write(&file, "{ broken");
        assert_eq!(load_from(&file).entries.len(), 0);
        let old = RetryEntry {
            created_at: now.saturating_sub(ENTRY_TTL_SECS + 100),
            ..entry("App.Old", RetryAction::Update, 0, 1)
        };
        let mut stale = RetryStore { entries: vec![old] };
        save_to(&file, &stale);
        assert_eq!(load_from(&file).entries.len(), 0);
        stale.clear();
        assert_eq!(stale.entries.len(), 0);
    }

    #[test]
    fn store_caps_dedupes_and_caps_attempts() {
        let now = crate::base::util::now_secs();
        let mut store = RetryStore::default();
        for index in 0..(MAX_ENTRIES + 5) {
            store.add(entry(
                &format!("App.{index}"),
                RetryAction::Update,
                now.saturating_sub((index as u64) * 10),
                1,
            ));
        }
        assert_eq!(store.entries.len(), MAX_ENTRIES);
        let mut dedupe = RetryStore::default();
        dedupe.add(entry("Same", RetryAction::Update, now, 1));
        let mut newer = entry("Same", RetryAction::Update, now, 1);
        newer.reason = "new reason".to_string();
        dedupe.add(newer);
        assert_eq!(dedupe.entries.len(), 1);
        assert_eq!(dedupe.entries[0].reason, "new reason");
        dedupe.entries[0].attempts = 99;
        let mut again = entry("Same", RetryAction::Update, now, 1);
        again.attempts = 0;
        dedupe.add(again);
        assert_eq!(dedupe.entries[0].attempts, MAX_ATTEMPTS);
        assert!(dedupe.remove(RetryAction::Update, "winget", "Same"));
        assert!(!dedupe.remove(RetryAction::Update, "winget", "Same"));
    }

    #[test]
    fn boot_prompt_offers_only_old_eligible_entries() {
        let now = crate::base::util::now_secs();
        let current_boot = now;
        let mut store = RetryStore::default();
        store.add(entry("Old", RetryAction::Update, now, current_boot - 600));
        store.add(entry("SameBoot", RetryAction::Update, now, current_boot));
        let mut retired = entry("Retired", RetryAction::Update, now, current_boot - 600);
        retired.attempts = MAX_ATTEMPTS;
        store.add(retired);
        let offered = store.eligible_for_prompt(current_boot);
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].package.id, "Old");
        assert!(store.mark_attempted(RetryAction::Update, "winget", "Old", current_boot));
        let offered = store.eligible_for_prompt(current_boot);
        assert_eq!(offered.len(), 0);
    }

    #[test]
    fn worker_hook_saves_only_restart_failures() {
        let mut store = RetryStore::default();
        let package = pkg("Hook.App");
        assert!(!maybe_queue_retry(
            RetryAction::Update,
            &package,
            "exit code 1",
            &[],
            &mut store
        ));
        assert_eq!(store.entries.len(), 0);
        assert!(maybe_queue_retry(
            RetryAction::Update,
            &package,
            "failed: reboot required",
            &["Reboot required".to_string()],
            &mut store
        ));
        assert_eq!(store.entries.len(), 1);
        assert_eq!(store.entries[0].action, RetryAction::Update);
        assert_eq!(store.entries[0].package.id, "Hook.App");
        assert_eq!(store.entries[0].attempts, 0);
    }
}
