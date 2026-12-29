//! Shared retention helper: delete old files in one folder.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

/// Unix-second cutoff for files older than `days` days.
pub(super) fn cutoff_secs(now: u64, days: u32) -> u64 {
    now.saturating_sub(u64::from(days) * 86_400)
}

/// Delete files directly in `dir` whose name ends with `extension`
/// (case-insensitive, for example `.log`), changed before `cutoff`, and not
/// named in `skip`. Returns the number of deleted files.
pub(super) fn prune_old_files(
    dir: &Path,
    extension: &str,
    cutoff: u64,
    skip: &HashSet<String>,
) -> usize {
    let Ok(read) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for item in read.flatten() {
        let path = item.path();
        let name = item.file_name().to_string_lossy().into_owned();
        let matches = path.is_file()
            && name.to_ascii_lowercase().ends_with(extension)
            && !skip.contains(&name);
        if !matches {
            continue;
        }
        let old = item
            .metadata()
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|delta| delta.as_secs() < cutoff);
        if old && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}
