//! Evidence Remover: overwrite free space on fixed drives.

use crate::base::model::EvidenceDrive;
use crate::base::util;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

const DRIVE_FIXED: u32 = 3;
const KEEP_FREE_BYTES: u64 = 32 * 1024 * 1024;
const CHUNK_BYTES: usize = 1024 * 1024;

/// List fixed local drives with free and total space.
pub fn drives() -> Vec<EvidenceDrive> {
    let mut out = Vec::new();
    for letter in b'C'..=b'Z' {
        let root = format!("{}:\\", letter as char);
        let wide = util::wide(&root);
        let drive_type = {
            #[allow(unsafe_code)]
            unsafe {
                windows::Win32::Storage::FileSystem::GetDriveTypeW(windows::core::PCWSTR(
                    wide.as_ptr(),
                ))
            }
        };
        if drive_type != DRIVE_FIXED {
            continue;
        }
        let mut free_available = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        let ok = {
            #[allow(unsafe_code)]
            unsafe {
                windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                    windows::core::PCWSTR(wide.as_ptr()),
                    Some(&raw mut free_available),
                    Some(&raw mut total),
                    Some(&raw mut total_free),
                )
                .is_ok()
            }
        };
        if !ok {
            continue;
        }
        out.push(EvidenceDrive {
            root,
            free_bytes: if total_free > 0 {
                total_free
            } else {
                free_available
            },
            total_bytes: total,
            selected: false,
        });
    }
    out
}

/// Write zero data to free space on the given drive roots. Stops before the
/// drive becomes completely full so Windows keeps working.
pub fn erase_free_space(roots: &[String], out: &mut dyn FnMut(String)) -> (u64, usize) {
    let mut erased = 0u64;
    let mut errors = 0usize;
    let zeros = vec![0u8; CHUNK_BYTES];
    for root in roots {
        if crate::base::cancel::is_cancelled() {
            break;
        }
        let wide = util::wide(root);
        let mut free_available = 0u64;
        let mut total = 0u64;
        let mut total_free = 0u64;
        let ok = {
            #[allow(unsafe_code)]
            unsafe {
                windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                    windows::core::PCWSTR(wide.as_ptr()),
                    Some(&raw mut free_available),
                    Some(&raw mut total),
                    Some(&raw mut total_free),
                )
                .is_ok()
            }
        };
        if !ok {
            errors += 1;
            out(format!("    FAIL could not read free space on {root}"));
            continue;
        }
        let free = if total_free > 0 {
            total_free
        } else {
            free_available
        };
        let limit = free.saturating_sub(KEEP_FREE_BYTES);
        if limit == 0 {
            out(format!("{root} has too little free space to erase."));
            continue;
        }
        let temp = Path::new(root).join(format!("pergo_wipe_{}.tmp", std::process::id()));
        out(format!(
            "Erasing {} of free space on {root}...",
            util::format_bytes(limit)
        ));
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&temp);
        let mut file = match file {
            Ok(f) => f,
            Err(e) => {
                errors += 1;
                out(format!("    FAIL {}: {e}", temp.display()));
                continue;
            }
        };
        let mut written = 0u64;
        let mut next_log = 256u64 * 1024 * 1024;
        while written < limit {
            if crate::base::cancel::is_cancelled() {
                break;
            }
            let want = (limit - written).min(CHUNK_BYTES as u64) as usize;
            match file.write_all(&zeros[..want]) {
                Ok(()) => {
                    written += want as u64;
                    if written >= next_log {
                        out(format!(
                            "    {} erased on {root}",
                            util::format_bytes(written)
                        ));
                        next_log += 256u64 * 1024 * 1024;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = file.flush();
        let _ = file.sync_all();
        drop(file);
        let _ = std::fs::remove_file(&temp);
        if written == 0 {
            errors += 1;
            out(format!("    FAIL no data could be written on {root}"));
        } else {
            erased += written;
            out(format!("Erased {} on {root}.", util::format_bytes(written)));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    (erased, errors)
}
