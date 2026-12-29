//! Auto-saved session logs stored in the `logs` folder in the Pergo data
//! folder. Retention cleanup mirrors the registry backups.

use super::retention;
use crate::base::config::Config;
use crate::base::util;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Folder that holds saved session logs.
pub fn logs_dir() -> PathBuf {
    Config::dir().join("logs")
}

/// Start a new log file for this session and return its path.
pub fn start_session() -> Result<PathBuf, String> {
    let dir = logs_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("could not create the logs folder: {e}"))?;
    let stamp = util::timestamp_label(util::now_secs())
        .replace(' ', "-")
        .replace(':', "");
    let mut path = dir.join(format!("pergo-{stamp}.log"));
    let mut suffix = 2u32;
    while path.exists() {
        path = dir.join(format!("pergo-{stamp}-{suffix}.log"));
        suffix += 1;
    }
    fs::write(&path, "").map_err(|e| format!("could not create the log file: {e}"))?;
    Ok(path)
}

/// Open a session log for buffered appending. The caller holds the writer
/// and flushes it in batches, instead of an open and close per line.
/// Returns `None` when the file cannot be opened.
pub fn open_append(path: &Path) -> Option<std::io::BufWriter<fs::File>> {
    let file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()?;
    Some(std::io::BufWriter::new(file))
}

/// Delete saved logs older than `days` days. `0` keeps every log.
/// Returns the number of deleted log files.
pub fn prune_older_than_days(days: u32) -> usize {
    prune_older_than(util::now_secs(), &logs_dir(), days)
}

fn prune_older_than(now: u64, dir: &Path, days: u32) -> usize {
    if days == 0 {
        return 0;
    }
    let cutoff = retention::cutoff_secs(now, days);
    retention::prune_old_files(dir, ".log", cutoff, &HashSet::new())
}

#[cfg(test)]
mod tests {
    use super::prune_older_than;
    use std::fs::FileTimes;
    use std::time::{Duration, SystemTime};

    #[test]
    fn prunes_log_files_older_than_retention() {
        let dir = std::env::temp_dir().join(format!("pergo-logs-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let old = dir.join("old.log");
        let new = dir.join("new.log");
        let other = dir.join("keep.txt");
        for path in [&old, &new, &other] {
            assert!(std::fs::write(path, "line\r\n").is_ok());
        }
        let old_time = SystemTime::now() - Duration::from_secs(1_000_000);
        if let Ok(file) = std::fs::File::options().write(true).open(&old) {
            assert!(
                file.set_times(FileTimes::new().set_modified(old_time))
                    .is_ok()
            );
        }
        let now = crate::base::util::now_secs();
        assert_eq!(prune_older_than(now, &dir, 5), 1);
        assert!(!old.exists());
        assert!(new.is_file());
        assert!(other.is_file());
        assert_eq!(prune_older_than(now, &dir, 0), 0);
        assert_eq!(prune_older_than(now, &dir, 5), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
