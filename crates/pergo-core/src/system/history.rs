//! Operation history: finished jobs with outcome, items, and a bounded log.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum number of operation records kept on disk.
pub const HISTORY_MAX_RECORDS: usize = 1000;
/// Maximum log lines kept per operation record.
pub const HISTORY_MAX_LOG_LINES: usize = 500;

/// Current history file format version.
const HISTORY_VERSION: u32 = 1;

/// What kind of operation a history record describes.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    #[default]
    Update,
    Install,
    Uninstall,
    Repair,
    Reinstall,
    Swap,
    Cache,
    Cleaner,
    Leftovers,
    Unrecoverable,
    Autorun,
    BrokenDelete,
    Runtime,
    DiskDelete,
    FreeSpace,
    Tool,
    Maintenance,
    Retry,
    PathFix,
}

impl OperationKind {
    /// Short display name for the history table.
    pub fn label(self) -> &'static str {
        match self {
            Self::Update => "Update",
            Self::Install => "Install",
            Self::Uninstall => "Uninstall",
            Self::Repair => "Repair",
            Self::Reinstall => "Reinstall",
            Self::Swap => "Move",
            Self::Cache => "Cache",
            Self::Cleaner => "Cleaner",
            Self::Leftovers => "Leftovers",
            Self::Unrecoverable => "Unrecoverable delete",
            Self::Autorun => "Autorun",
            Self::BrokenDelete => "Broken entries",
            Self::Runtime => "Runtime",
            Self::DiskDelete => "Disk",
            Self::FreeSpace => "Free space",
            Self::Tool => "Tool",
            Self::Maintenance => "Maintenance",
            Self::PathFix => "PATH Doctor",
            Self::Retry => "Retry",
        }
    }
}

/// Final outcome of one operation.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OperationStatus {
    #[default]
    Ok,
    Failed,
    Stopped,
    Partial,
}

impl OperationStatus {
    /// Short display name for the result column.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "Ok",
            Self::Failed => "Failed",
            Self::Stopped => "Stopped",
            Self::Partial => "Partial",
        }
    }
}

/// One package or item touched by an operation.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OperationItem {
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Version before the operation (`Package.current` / installed
    /// version); `None` for installs and older records. Rollback input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_version: Option<String>,
    /// Version the operation installed; `None` for uninstalls and older
    /// records. Rollback input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_version: Option<String>,
}

/// One finished operation, with its outcome, items, and output lines.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OperationRecord {
    pub id: u64,
    pub kind: OperationKind,
    pub label: String,
    /// Unix timestamp in seconds when the operation started.
    pub started_at: u64,
    /// Unix timestamp in seconds when the operation finished.
    pub finished_at: u64,
    pub status: OperationStatus,
    #[serde(default)]
    pub ok: usize,
    #[serde(default)]
    pub fail: usize,
    #[serde(default)]
    pub items: Vec<OperationItem>,
    #[serde(default)]
    pub log: Vec<String>,
}

/// On-disk history file.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct HistoryFile {
    version: u32,
    #[serde(default)]
    records: Vec<OperationRecord>,
}

static HISTORY_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn history_lock() -> MutexGuard<'static, ()> {
    HISTORY_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// History file path in the data folder.
pub fn path() -> PathBuf {
    crate::base::storage::dir().join("history.json")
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

/// Cap the log and record counts, keeping newest-first order.
fn normalize(records: &mut Vec<OperationRecord>) {
    for record in records.iter_mut() {
        record.log.truncate(HISTORY_MAX_LOG_LINES);
    }
    records.truncate(HISTORY_MAX_RECORDS);
}

fn load_from(file_path: &Path) -> Vec<OperationRecord> {
    let Ok(text) = std::fs::read_to_string(file_path) else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<HistoryFile>(&text) else {
        return Vec::new();
    };
    if parsed.version != HISTORY_VERSION {
        return Vec::new();
    }
    let mut records = parsed.records;
    normalize(&mut records);
    records
}

fn save_to(file_path: &Path, records: &[OperationRecord]) {
    let file = HistoryFile {
        version: HISTORY_VERSION,
        records: records.to_vec(),
    };
    let _ = crate::base::util::write_json_atomic(file_path, &file);
}

/// Read saved operation records, newest first. A missing, unreadable, or
/// differently versioned file loads as empty.
pub fn load() -> Vec<OperationRecord> {
    load_from(&path())
}

fn record_at(file_path: &Path, record: OperationRecord) -> Vec<OperationRecord> {
    let mut records = load_from(file_path);
    records.insert(0, record);
    normalize(&mut records);
    save_to(file_path, &records);
    records
}

/// Add one finished operation, newest first. Returns the saved list.
pub fn record(record: OperationRecord) -> Vec<OperationRecord> {
    let _guard = history_lock();
    record_at(&path(), record)
}

/// Remove every saved record.
pub fn clear() {
    let _guard = history_lock();
    let _ = std::fs::remove_file(path());
}

/// Keep only records for which `keep` returns true. Returns the saved list.
pub fn retain_where(keep: impl Fn(&OperationRecord) -> bool) -> Vec<OperationRecord> {
    let _guard = history_lock();
    let file_path = path();
    let mut records = load_from(&file_path);
    let before = records.len();
    records.retain(|record| keep(record));
    if records.len() != before {
        save_to(&file_path, &records);
    }
    records
}

/// Collects the log lines of a running job and builds its record at finish.
pub struct Capture {
    lines: Vec<String>,
    started_at: u64,
}

impl Default for Capture {
    fn default() -> Self {
        Self::new()
    }
}

impl Capture {
    /// Start a capture stamped with the current time.
    pub fn new() -> Self {
        Self {
            lines: Vec::new(),
            started_at: crate::base::util::now_secs(),
        }
    }

    /// Add one output line. ANSI escapes are removed, blank lines are
    /// dropped, and storage stops at [`HISTORY_MAX_LOG_LINES`].
    pub fn line(&mut self, line: &str) {
        if self.lines.len() >= HISTORY_MAX_LOG_LINES {
            return;
        }
        let clean = crate::managers::strip_ansi(line);
        let trimmed = clean.trim_end();
        if trimmed.trim().is_empty() {
            return;
        }
        self.lines.push(trimmed.to_string());
    }

    /// The captured output lines so far.
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// Build the record for a finished job. `stopped` wins over the counts,
    /// and a job with both successes and failures is `Partial`.
    pub fn finish(
        self,
        kind: OperationKind,
        label: impl Into<String>,
        ok: usize,
        fail: usize,
        stopped: bool,
        items: Vec<OperationItem>,
    ) -> OperationRecord {
        let status = if stopped {
            OperationStatus::Stopped
        } else if fail == 0 {
            OperationStatus::Ok
        } else if ok == 0 {
            OperationStatus::Failed
        } else {
            OperationStatus::Partial
        };
        let finished_at = crate::base::util::now_secs().max(self.started_at);
        OperationRecord {
            id: next_id(),
            kind,
            label: label.into(),
            started_at: self.started_at,
            finished_at,
            status,
            ok,
            fail,
            items,
            log: self.lines,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Capture, HISTORY_MAX_LOG_LINES, HISTORY_MAX_RECORDS, OperationItem, OperationKind,
        OperationStatus, load_from, record_at, save_to,
    };

    fn temp_path(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pergo-history-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        dir.join("history.json")
    }

    fn sample(id: u64) -> super::OperationRecord {
        super::OperationRecord {
            id,
            kind: OperationKind::Update,
            label: format!("Update app {id}"),
            started_at: 1_700_000_000 + id,
            finished_at: 1_700_000_005 + id,
            status: OperationStatus::Ok,
            ok: 1,
            fail: 0,
            items: vec![OperationItem {
                source: "winget".to_string(),
                id: "App.Id".to_string(),
                name: "App".to_string(),
                ok: true,
                error: None,
                from_version: Some("1.0.0".to_string()),
                to_version: Some("2.0.0".to_string()),
            }],
            log: vec!["done".to_string()],
        }
    }

    #[test]
    fn record_list_roundtrips_newest_first() {
        let path = temp_path("roundtrip");
        record_at(&path, sample(1));
        record_at(&path, sample(2));
        let loaded = load_from(&path);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].id, 2);
        assert_eq!(loaded[1].id, 1);
        assert_eq!(loaded[0].items[0].name, "App");
        let _ = std::fs::remove_dir_all(path.parent().unwrap_or(&path));
    }

    #[test]
    fn bad_or_other_version_files_load_empty() {
        let path = temp_path("bad");
        std::fs::write(&path, "{ not json").unwrap_or_default();
        assert_eq!(load_from(&path), Vec::new());
        std::fs::write(&path, r#"{"version":99,"records":[]}"#).unwrap_or_default();
        assert_eq!(load_from(&path), Vec::new());
        let _ = std::fs::remove_dir_all(path.parent().unwrap_or(&path));
    }

    #[test]
    fn cap_trims_oldest_records_and_log_lines() {
        let path = temp_path("cap");
        let records: Vec<_> = (0..HISTORY_MAX_RECORDS + 5)
            .map(|i| sample(i as u64))
            .collect();
        save_to(&path, &records);
        let loaded = load_from(&path);
        assert_eq!(loaded.len(), HISTORY_MAX_RECORDS);
        assert_eq!(loaded[0].id, 0);
        // A record with too many lines is trimmed on load.
        let mut big = sample(1);
        big.log = vec!["line".to_string(); HISTORY_MAX_LOG_LINES + 20];
        std::fs::write(
            &path,
            serde_json::to_string(&super::HistoryFile {
                version: super::HISTORY_VERSION,
                records: vec![big],
            })
            .unwrap_or_default(),
        )
        .unwrap_or_default();
        let loaded = load_from(&path);
        assert_eq!(loaded[0].log.len(), HISTORY_MAX_LOG_LINES);
        let _ = std::fs::remove_dir_all(path.parent().unwrap_or(&path));
    }

    #[test]
    fn capture_picks_status_and_cleans_lines() {
        let mut capture = Capture::new();
        capture.line("\x1b[32mUpdated\x1b[0m App");
        capture.line("   ");
        capture.line("second   ");
        let record = capture.finish(OperationKind::Update, "Update App", 1, 0, false, Vec::new());
        assert_eq!(record.status, OperationStatus::Ok);
        assert_eq!(record.log, vec!["Updated App", "second"]);
        assert_eq!(record.kind, OperationKind::Update);

        let partial =
            Capture::new().finish(OperationKind::Update, "Update", 1, 1, false, Vec::new());
        assert_eq!(partial.status, OperationStatus::Partial);
        let failed =
            Capture::new().finish(OperationKind::Update, "Update", 0, 2, false, Vec::new());
        assert_eq!(failed.status, OperationStatus::Failed);
        let stopped =
            Capture::new().finish(OperationKind::Update, "Update", 1, 0, true, Vec::new());
        assert_eq!(stopped.status, OperationStatus::Stopped);
    }

    #[test]
    fn capture_stops_at_the_log_cap() {
        let mut capture = Capture::new();
        for i in 0..HISTORY_MAX_LOG_LINES + 50 {
            capture.line(&format!("line {i}"));
        }
        let record = capture.finish(OperationKind::Tool, "Tool", 1, 0, false, Vec::new());
        assert_eq!(record.log.len(), HISTORY_MAX_LOG_LINES);
        assert_eq!(record.log[0], "line 0");
    }

    #[test]
    fn labels_cover_every_kind_and_status() {
        assert_eq!(OperationKind::Update.label(), "Update");
        assert_eq!(OperationKind::Retry.label(), "Retry");
        assert_eq!(OperationKind::Maintenance.label(), "Maintenance");
        assert_eq!(OperationStatus::Ok.label(), "Ok");
        assert_eq!(OperationStatus::Failed.label(), "Failed");
        assert_eq!(OperationStatus::Stopped.label(), "Stopped");
        assert_eq!(OperationStatus::Partial.label(), "Partial");
    }
}
