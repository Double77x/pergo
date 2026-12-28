//! Unrecoverable Delete: overwrite files with zeros, then delete them.

use crate::base::model::UnrecoverableItem;
use crate::base::util;
use std::io::Write;
use std::path::Path;

const CHUNK_BYTES: usize = 1024 * 1024;

/// Build a pending item from a file or folder path.
pub fn item_for(path: &Path) -> Result<UnrecoverableItem, String> {
    if !path.exists() {
        return Err(format!("The path does not exist: {}", path.display()));
    }
    let is_dir = path.is_dir();
    let size = if is_dir {
        util::dir_stats(path).0
    } else {
        std::fs::metadata(path).map_or(0, |m| m.len())
    };
    Ok(UnrecoverableItem {
        path: path.to_string_lossy().into_owned(),
        size,
        is_dir,
    })
}

fn wipe_file(path: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let len = meta.len();
    if len > 0 {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let zeros = vec![0u8; CHUNK_BYTES];
        let mut left = len;
        while left > 0 {
            let want = left.min(CHUNK_BYTES as u64) as usize;
            file.write_all(&zeros[..want])
                .map_err(|e| format!("{}: {e}", path.display()))?;
            left -= want as u64;
        }
        let _ = file.flush();
        let _ = file.sync_all();
        let _ = file.set_len(0);
    }
    std::fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn wipe_path(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return wipe_file(path);
    }
    let entries = std::fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut first_error: Option<String> = None;
    for entry in entries.flatten() {
        if let Err(e) = wipe_path(&entry.path())
            && first_error.is_none()
        {
            first_error = Some(e);
        }
    }
    std::fs::remove_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
    match first_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Overwrite and delete all queued items. Returns `(removed, errors)`.
pub fn delete_forever(items: &[UnrecoverableItem], out: &mut dyn FnMut(String)) -> (usize, usize) {
    let mut ok = 0usize;
    let mut fail = 0usize;
    for item in items {
        if crate::base::cancel::is_cancelled() {
            break;
        }
        out(format!("Permanently deleting {}", item.path));
        match wipe_path(Path::new(&item.path)) {
            Ok(()) => {
                ok += 1;
                out("    ok".to_string());
            }
            Err(e) => {
                fail += 1;
                out(format!("    FAIL {e}"));
            }
        }
    }
    (ok, fail)
}
