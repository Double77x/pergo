//! NTFS change token: a cheap "did anything change since the scan"
//! check for the Disk usage cache.
//!
//! The volume's USN journal advances on every create, write, rename
//! and delete anywhere on the volume. Recording `(journal id, next
//! USN)` before a scan and asking for the current value on the next
//! visit is O(1): the same value means nothing changed, so the cached
//! tree is still exact and no rescan is needed. When the journal has
//! advanced, the records since the stored USN are read (bounded) and
//! Pergo's own writes inside its data folder (config saves, cache
//! files, logs) are ignored, so the app does not invalidate its own
//! snapshots.
//!
//! Requires a volume handle with read access, which on Windows needs
//! elevation; every call returns `None` without it and the caller
//! falls back to the normal background revalidation.

use crate::base::storage;
use std::path::Path;

/// Journal id and next USN at one moment on one volume. Two equal
/// tokens mean the volume had no file system changes between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChangeToken {
    /// NTFS USN journal id; changes when the journal is recreated.
    pub journal_id: u64,
    /// Next USN the journal reported when the token was taken.
    pub next_usn: i64,
}

/// Record allocation of a `USN_RECORD_V2` header (before the name).
#[cfg(windows)]
const RECORD_HEADER: usize = 60;
/// At most this many of Pergo's own journal records are stepped over
/// before giving up and reporting a change.
#[cfg(windows)]
const MAX_NOISE_RECORDS: usize = 4096;

#[cfg(windows)]
const FSCTL_QUERY_USN_JOURNAL: u32 = 0x0009_00F4;
#[cfg(windows)]
const FSCTL_READ_USN_JOURNAL: u32 = 0x0009_00BB;

#[cfg(windows)]
fn open_volume(letter: char) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    // GENERIC_READ, share read/write/delete.
    std::fs::OpenOptions::new()
        .access_mode(0x8000_0000)
        .share_mode(0x0000_0007)
        .open(format!("\\\\.\\{letter}:"))
        .ok()
}

#[cfg(windows)]
fn device_control(
    file: &std::fs::File,
    code: u32,
    input: Option<&[u8]>,
    output: &mut [u8],
) -> Option<u32> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::IO::DeviceIoControl;
    let input_ptr = input.map(|bytes| bytes.as_ptr().cast::<std::ffi::c_void>());
    let input_len = input.map_or(0, |bytes| u32::try_from(bytes.len()).unwrap_or(0));
    let output_len = u32::try_from(output.len()).ok()?;
    let mut returned = 0u32;
    let ok = {
        #[allow(unsafe_code)]
        unsafe {
            DeviceIoControl(
                HANDLE(file.as_raw_handle()),
                code,
                input_ptr,
                input_len,
                Some(output.as_mut_ptr().cast()),
                output_len,
                Some(&raw mut returned),
                None,
            )
            .is_ok()
        }
    };
    ok.then_some(returned)
}

/// `(journal id, first valid USN, next USN)` for an open volume.
#[cfg(windows)]
fn query_journal(file: &std::fs::File) -> Option<(u64, i64, i64)> {
    // USN_JOURNAL_DATA_V0 is 56 bytes: journal id, first, next,
    // lowest valid, max, maximum size, allocation delta.
    let mut out = [0u8; 56];
    device_control(file, FSCTL_QUERY_USN_JOURNAL, None, &mut out)?;
    let journal_id = u64::from_le_bytes(out[0..8].try_into().ok()?);
    let first_usn = i64::from_le_bytes(out[8..16].try_into().ok()?);
    let next_usn = i64::from_le_bytes(out[16..24].try_into().ok()?);
    (journal_id != 0).then_some((journal_id, first_usn, next_usn))
}

/// Current change token for the volume holding `root`, or `None` when
/// the volume cannot be queried (not a drive root path, not NTFS, USN
/// journal disabled, or not elevated).
pub fn volume_token(root: &Path) -> Option<ChangeToken> {
    #[cfg(windows)]
    {
        let letter = super::mft::whole_drive_letter(root)?;
        let file = open_volume(letter)?;
        let (journal_id, _first_usn, next_usn) = query_journal(&file)?;
        return Some(ChangeToken {
            journal_id,
            next_usn,
        });
    }
    #[allow(unreachable_code)]
    {
        let _ = root;
        None
    }
}

/// File index of one path (NTFS file reference number without the
/// sequence bits), or `None` when it cannot be opened.
#[cfg(windows)]
fn file_index(path: &Path) -> Option<u64> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    // FILE_READ_ATTRIBUTES plus FILE_FLAG_BACKUP_SEMANTICS so folders
    // open as well as files.
    let file = std::fs::OpenOptions::new()
        .access_mode(0x0080)
        .custom_flags(0x0200_0000)
        .open(path)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = {
        #[allow(unsafe_code)]
        unsafe {
            GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &raw mut info).is_ok()
        }
    };
    ok.then(|| (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow))
}

/// Collect the file indexes of `dir` and its entries one level down.
#[cfg(windows)]
fn collect_ids(dir: &Path, depth: u32, ids: &mut Vec<u64>) {
    if let Some(id) = file_index(dir) {
        ids.push(id);
    }
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(id) = file_index(&path) {
            ids.push(id);
        }
        if depth > 1 && path.is_dir() {
            collect_ids(&path, depth - 1, ids);
        }
    }
}

/// File indexes belonging to Pergo's own data folder: config saves,
/// cache files, logs and their temp files. Journal records that touch
/// one of these are Pergo's own noise, not changes to the scanned
/// data.
#[cfg(windows)]
fn noise_file_ids() -> Vec<u64> {
    let mut ids = Vec::new();
    collect_ids(&storage::dir(), 2, &mut ids);
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Whether the volume holding `root` is unchanged since `token`.
/// `Some(true)` means no file system change outside Pergo's own data
/// folder happened; `Some(false)` means something changed;
/// `None` means the volume cannot be queried.
pub fn unchanged_since(root: &Path, token: ChangeToken) -> Option<bool> {
    #[cfg(windows)]
    {
        let letter = super::mft::whole_drive_letter(root)?;
        let file = open_volume(letter)?;
        let (journal_id, first_usn, journal_next) = query_journal(&file)?;
        if journal_id != token.journal_id {
            return Some(false);
        }
        if journal_next <= token.next_usn {
            return Some(true);
        }
        // The journal wrapped past the token: some changes are lost, so
        // treat the snapshot as stale.
        if token.next_usn < first_usn {
            return Some(false);
        }
        let noise = noise_file_ids();
        let mut start = token.next_usn;
        let mut checked = 0usize;
        let mut output = vec![0u8; 64 * 1024];
        loop {
            // READ_USN_JOURNAL_DATA_V0: StartUsn, ReasonMask (all),
            // ReturnOnlyOnClose 0, Timeout 0, BytesToWaitFor 0,
            // UsnJournalID.
            let mut input = [0u8; 40];
            input[0..8].copy_from_slice(&start.to_le_bytes());
            input[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
            input[32..40].copy_from_slice(&journal_id.to_le_bytes());
            let returned =
                device_control(&file, FSCTL_READ_USN_JOURNAL, Some(&input), &mut output)? as usize;
            if returned < 8 {
                return Some(true);
            }
            let next = i64::from_le_bytes(output[0..8].try_into().ok()?);
            let mut at = 8usize;
            while at + RECORD_HEADER <= returned {
                let record_len =
                    u32::from_le_bytes(output.get(at..at + 4)?.try_into().ok()?) as usize;
                if record_len < RECORD_HEADER || at + record_len > returned {
                    break;
                }
                // USN_RECORD_V2: record length at 0, file reference at
                // 8, parent reference at 16 (48-bit file index plus a
                // 16-bit sequence number).
                let file_ref = u64::from_le_bytes(output.get(at + 8..at + 16)?.try_into().ok()?);
                let parent_ref = u64::from_le_bytes(output.get(at + 16..at + 24)?.try_into().ok()?);
                let file_id = file_ref & 0x0000_FFFF_FFFF_FFFF;
                let parent_id = parent_ref & 0x0000_FFFF_FFFF_FFFF;
                if !noise.contains(&file_id) && !noise.contains(&parent_id) {
                    return Some(false);
                }
                checked += 1;
                if checked > MAX_NOISE_RECORDS {
                    return Some(false);
                }
                at += record_len;
            }
            if next <= start || next >= journal_next || returned <= 8 {
                return Some(true);
            }
            start = next;
        }
    }
    #[allow(unreachable_code)]
    {
        let _ = (root, token);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_token_sees_a_new_file() {
        let root = Path::new("target")
            .join("test-disk-usn")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(&root);
        let Some(token) = volume_token(&root) else {
            // Not elevated or no USN journal: the check is unavailable
            // and the app falls back to revalidation.
            let _ = std::fs::remove_dir_all(&root);
            return;
        };
        let _ = std::fs::write(root.join("new.bin"), b"changed");
        assert_eq!(unchanged_since(&root, token), Some(false));
        let _ = std::fs::remove_dir_all(&root);
    }
}
