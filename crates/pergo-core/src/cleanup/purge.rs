//! Fast best-effort deletion for junk folders and cleaner locations.
//!
//! The work is spread over a rayon pool so wide folders and deep trees keep
//! every core busy. Entry type and size come from the directory listing
//! itself (`DirEntry::file_type` / `metadata`), which avoids extra stat
//! calls per file on Windows. Links are removed as links, never followed.
//! Every failure is collected instead of stopping the whole tree, so a
//! locked file in a cache does not keep the rest of it on disk.

use crate::base::cancel;
use rayon::prelude::*;
use std::fs::{self, DirEntry};
use std::path::{Path, PathBuf};

/// Below this many entries a folder is purged on one worker; rayon task
/// overhead is higher than the syscall cost for tiny folders.
const PARALLEL_MIN: usize = 16;

/// Counts and failure messages from one best-effort purge.
#[derive(Debug, Default)]
pub(super) struct PurgeOutcome {
    /// Files removed.
    pub(super) files: usize,
    /// Originally empty folders removed. The junk scan counts these as
    /// items too, so junk cleanup reports them in its file total.
    pub(super) empty_dirs: usize,
    /// Bytes of the removed files.
    pub(super) bytes: u64,
    /// One `path: error` message per entry that could not be removed.
    pub(super) failures: Vec<String>,
}

impl PurgeOutcome {
    fn merge(mut self, other: Self) -> Self {
        self.files += other.files;
        self.empty_dirs += other.empty_dirs;
        self.bytes += other.bytes;
        self.failures.extend(other.failures);
        self
    }

    fn failure(path: &Path, error: impl std::fmt::Display) -> Self {
        Self {
            failures: vec![format!("{}: {error}", path.display())],
            ..Self::default()
        }
    }
}

/// Delete every entry behind `paths` in parallel. A directory keeps the
/// directory itself (its contents are removed); a file or link is removed.
pub(super) fn purge_roots(paths: &[PathBuf]) -> PurgeOutcome {
    if paths.len() < 2 {
        return paths
            .first()
            .map_or_else(PurgeOutcome::default, |path| purge_root(path));
    }
    paths
        .par_iter()
        .map(|path| purge_root(path))
        .reduce(PurgeOutcome::default, PurgeOutcome::merge)
}

fn purge_root(root: &Path) -> PurgeOutcome {
    if cancel::is_cancelled() {
        return PurgeOutcome::default();
    }
    let Ok(meta) = fs::symlink_metadata(root) else {
        return PurgeOutcome::default();
    };
    if meta.file_type().is_symlink() {
        remove_link(root)
    } else if meta.is_dir() {
        purge_dir_contents(root)
    } else {
        remove_file(root, meta.len())
    }
}

/// Remove the contents of `root`; the folder itself stays.
fn purge_dir_contents(root: &Path) -> PurgeOutcome {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) => return PurgeOutcome::failure(root, error),
    };
    let entries: Vec<DirEntry> = entries.flatten().collect();
    purge_entries(&entries)
}

fn purge_entries(entries: &[DirEntry]) -> PurgeOutcome {
    if cancel::is_cancelled() {
        return PurgeOutcome::default();
    }
    if entries.len() < PARALLEL_MIN {
        entries
            .iter()
            .fold(PurgeOutcome::default(), |total, entry| {
                total.merge(purge_entry(entry))
            })
    } else {
        entries
            .par_iter()
            .map(purge_entry)
            .reduce(PurgeOutcome::default, PurgeOutcome::merge)
    }
}

fn purge_entry(entry: &DirEntry) -> PurgeOutcome {
    if cancel::is_cancelled() {
        return PurgeOutcome::default();
    }
    let path = entry.path();
    let Ok(file_type) = entry.file_type() else {
        return PurgeOutcome::default();
    };
    if file_type.is_symlink() {
        return remove_link(&path);
    }
    if file_type.is_dir() {
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error) => return PurgeOutcome::failure(&path, error),
        };
        let entries: Vec<DirEntry> = entries.flatten().collect();
        let empty = entries.is_empty();
        let mut outcome = purge_entries(&entries);
        if cancel::is_cancelled() {
            return outcome;
        }
        if fs::remove_dir(&path).is_ok() && empty {
            outcome.empty_dirs += 1;
        }
        outcome
    } else {
        let size = entry.metadata().map_or(0, |meta| meta.len());
        remove_file(&path, size)
    }
}

fn remove_file(path: &Path, size: u64) -> PurgeOutcome {
    match fs::remove_file(path) {
        Ok(()) => PurgeOutcome {
            files: 1,
            bytes: size,
            ..PurgeOutcome::default()
        },
        Err(error) => PurgeOutcome::failure(path, error),
    }
}

fn remove_link(path: &Path) -> PurgeOutcome {
    let _ = fs::remove_file(path).or_else(|_| fs::remove_dir(path));
    PurgeOutcome::default()
}

#[cfg(test)]
mod tests {
    use super::purge_roots;
    use std::fs;

    fn test_root(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("pergo-purge-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        root
    }

    #[test]
    fn purge_counts_files_and_empty_folders_and_keeps_root() {
        let _guard = crate::base::cancel::TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::base::cancel::reset();
        let root = test_root("counts");
        assert!(fs::create_dir_all(root.join("empty")).is_ok());
        assert!(fs::create_dir_all(root.join("nested")).is_ok());
        assert!(fs::write(root.join("nested").join("a.bin"), b"12345").is_ok());
        assert!(fs::write(root.join("b.bin"), b"12").is_ok());

        let outcome = purge_roots(std::slice::from_ref(&root));
        assert_eq!(outcome.files, 2);
        assert_eq!(outcome.empty_dirs, 1);
        assert_eq!(outcome.bytes, 7);
        assert_eq!(outcome.failures, Vec::<String>::new());
        assert!(root.is_dir());
        assert!(
            fs::read_dir(&root).is_ok_and(|mut entries| entries.next().is_none()),
            "root is empty after purge"
        );
        let _ = fs::remove_dir_all(&root);
        crate::base::cancel::reset();
    }

    #[cfg(windows)]
    #[test]
    fn purge_keeps_going_when_one_file_cannot_be_removed() {
        use std::os::windows::fs::OpenOptionsExt;

        let _guard = crate::base::cancel::TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::base::cancel::reset();
        let root = test_root("locked");
        assert!(fs::create_dir_all(&root).is_ok());
        let locked = root.join("locked.bin");
        assert!(fs::write(&locked, b"locked").is_ok());
        assert!(fs::write(root.join("free.bin"), b"free").is_ok());
        // Share read only, so Windows refuses to delete the open file.
        let Ok(handle) = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&locked)
        else {
            panic!("open locked test file");
        };

        let outcome = purge_roots(std::slice::from_ref(&root));
        assert_eq!(outcome.files, 1);
        assert_eq!(outcome.failures.len(), 1);
        assert!(!root.join("free.bin").exists());
        assert!(locked.exists());

        drop(handle);
        let _ = fs::remove_dir_all(&root);
        crate::base::cancel::reset();
    }
}
