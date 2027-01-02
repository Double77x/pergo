//! One directory listing for the disk scanner.
//!
//! On Windows this uses `GetFileInformationByHandleEx` with
//! `FileIdExtdDirectoryInfo`, which returns each entry's allocated
//! bytes, length, attributes, last-write time and file id in one
//! buffered pass. `std::fs::read_dir` (`FindNextFileW`) carries neither
//! allocation nor id, so measuring through it costs an open per file.
//! File systems that do not implement the extended listing fall back
//! to the standard one, with apparent length standing in for
//! allocation and no hardlink identity.
//!
//! The listing buffer is thread-local and reused across calls (8 KiB:
//! a few hundred entries per fill), so a scan of hundreds of thousands
//! of directories allocates it once per worker instead of once per
//! directory. The caller likewise owns the entries vector and reuses
//! its capacity across directories.

use std::io;
use std::path::Path;

/// What a listed entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RawKind {
    Directory,
    File,
    /// Symlink, junction or mounted folder (reparse point naming
    /// another path).
    Link,
    Other,
}

/// One directory entry with everything the walk measures.
#[derive(Debug)]
pub(super) struct RawEntry {
    pub name: String,
    pub kind: RawKind,
    pub allocated: u64,
    pub apparent: u64,
    /// `(volume serial, 128-bit file id)` for hardlink deduplication;
    /// `None` when the listing could not provide one.
    pub identity: Option<(u64, u128)>,
    pub hidden: bool,
    /// A cloud-only directory (`OneDrive` and the like) whose contents
    /// are not local. Opening it would download them.
    pub cloud_skipped: bool,
    /// Last write, Unix seconds (0 when unknown or before 1970).
    pub mtime: i64,
}

/// Volume serial of the volume holding `dir` (0 when unknown). Asked
/// once per scan; every directory on that volume shares it, so the
/// per-directory listing does not repeat the query.
pub(super) fn volume_serial(dir: &Path) -> u64 {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let Ok(handle) = std::fs::OpenOptions::new()
            .access_mode(0x0080 | 0x10_0000)
            .custom_flags(0x200_0000)
            .open(dir)
        else {
            return 0;
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        let ok = {
            #[allow(unsafe_code)]
            unsafe {
                GetFileInformationByHandle(HANDLE(handle.as_raw_handle()), &raw mut info).is_ok()
            }
        };
        return if ok {
            u64::from(info.dwVolumeSerialNumber)
        } else {
            0
        };
    }
    #[allow(unreachable_code)]
    0
}

/// List `dir` into `entries` (cleared first, capacity kept), returning
/// the volume serial the listing ran on. `volume_hint` is the serial
/// for the whole scan when known (0 asks per directory). The caller
/// owns policy: links and cloud folders come back as entries, and
/// deciding whether to descend is the walker's job.
pub(super) fn list_dir(
    dir: &Path,
    volume_hint: u64,
    entries: &mut Vec<RawEntry>,
) -> io::Result<u64> {
    entries.clear();
    #[cfg(windows)]
    {
        match list_dir_extended(dir, volume_hint, entries) {
            Ok(volume) => return Ok(volume),
            Err(error)
                if error
                    .raw_os_error()
                    .is_some_and(|code| matches!(code, 1 | 2 | 50 | 87)) =>
            {
                // The file system does not implement the extended
                // listing (or rejects this handle class): fall through
                // to the standard listing below.
                entries.clear();
            }
            Err(error) => return Err(error),
        }
    }
    list_dir_std(dir, entries)
}

#[cfg(windows)]
thread_local! {
    /// Reused listing buffer (in `u64`s for the records' alignment),
    /// taken out for one listing and put back after.
    static LISTING: std::cell::Cell<Vec<u64>> = const { std::cell::Cell::new(Vec::new()) };
}

#[cfg(windows)]
fn list_dir_extended(dir: &Path, volume_hint: u64, entries: &mut Vec<RawEntry>) -> io::Result<u64> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;

    // LIST_DIRECTORY | READ_ATTRIBUTES | SYNCHRONIZE, plus
    // BACKUP_SEMANTICS so a directory handle opens at all.
    let handle = std::fs::OpenOptions::new()
        .access_mode(0x0001 | 0x0080 | 0x10_0000)
        .custom_flags(0x200_0000)
        .open(dir)?;
    let raw = handle.as_raw_handle();
    let volume = if volume_hint != 0 {
        volume_hint
    } else {
        volume_serial_of(raw)
    };
    let mut buffer = LISTING.take();
    buffer.resize(1024, 0);
    let result = fill_records(raw, volume, &mut buffer, entries);
    LISTING.set(buffer);
    result.map(|()| volume)
}

#[cfg(windows)]
fn volume_serial_of(raw: *mut std::ffi::c_void) -> u64 {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let ok = {
        #[allow(unsafe_code)]
        unsafe {
            GetFileInformationByHandle(HANDLE(raw), &raw mut info).is_ok()
        }
    };
    if ok {
        u64::from(info.dwVolumeSerialNumber)
    } else {
        0
    }
}

#[cfg(windows)]
fn fill_records(
    raw: *mut std::ffi::c_void,
    volume: u64,
    buffer: &mut [u64],
    entries: &mut Vec<RawEntry>,
) -> io::Result<()> {
    use std::mem::offset_of;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FILE_ID_EXTD_DIR_INFO, FileIdExtdDirectoryInfo, GetFileInformationByHandleEx,
    };

    const NAME_AT: usize = offset_of!(FILE_ID_EXTD_DIR_INFO, FileName);
    /// `FILE_ATTRIBUTE_DIRECTORY`.
    const ATTR_DIRECTORY: u32 = 0x10;
    /// `FILE_ATTRIBUTE_HIDDEN`.
    const ATTR_HIDDEN: u32 = 0x2;
    /// `FILE_ATTRIBUTE_REPARSE_POINT`.
    const ATTR_REPARSE: u32 = 0x400;
    /// `FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`.
    const ATTR_CLOUD: u32 = 0x4_0000 | 0x40_0000;
    /// Reparse tags with this bit name another path (symlinks,
    /// junctions, mounted folders).
    const TAG_NAME_SURROGATE: u32 = 0x2000_0000;

    loop {
        let ok = {
            #[allow(unsafe_code)]
            unsafe {
                GetFileInformationByHandleEx(
                    HANDLE(raw),
                    FileIdExtdDirectoryInfo,
                    buffer.as_mut_ptr().cast(),
                    (buffer.len() * 8) as u32,
                )
                .is_ok()
            }
        };
        if !ok {
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                // ERROR_NO_MORE_FILES: the listing is complete.
                Some(18) => break,
                _ => return Err(error),
            }
        }
        // SAFETY: `buffer` is a `u64` slice; reading its bytes is sound
        // for the same allocation, and the fill wrote whole records.
        let bytes: &[u8] = {
            #[allow(unsafe_code)]
            unsafe {
                std::slice::from_raw_parts(
                    buffer.as_ptr().cast::<u8>(),
                    std::mem::size_of_val(buffer),
                )
            }
        };
        let mut offset = 0usize;
        while offset + NAME_AT <= bytes.len() {
            let Some(header) = bytes.get(offset..offset + NAME_AT) else {
                break;
            };
            let field = |at: usize| -> u32 {
                u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
            };
            let signed = |at: usize| -> i64 {
                i64::from_le_bytes([
                    header[at],
                    header[at + 1],
                    header[at + 2],
                    header[at + 3],
                    header[at + 4],
                    header[at + 5],
                    header[at + 6],
                    header[at + 7],
                ])
            };
            let name_len = field(offset_of!(FILE_ID_EXTD_DIR_INFO, FileNameLength)) as usize;
            let Some(name_bytes) = bytes
                .get(offset + NAME_AT..offset + NAME_AT + name_len)
                .filter(|name| name.len() % 2 == 0)
            else {
                break;
            };
            let next = match field(offset_of!(FILE_ID_EXTD_DIR_INFO, NextEntryOffset)) {
                0 => None,
                step if step as usize >= NAME_AT + name_len => Some(offset + step as usize),
                _ => None,
            };
            // Decode straight into the one String the tree keeps: no
            // intermediate UTF-16 vector per entry.
            let mut name = String::with_capacity(name_len / 2);
            for unit in char::decode_utf16(
                name_bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_le_bytes(*pair)),
            ) {
                name.push(unit.unwrap_or(char::REPLACEMENT_CHARACTER));
            }
            if name != "." && name != ".." {
                let attributes = field(offset_of!(FILE_ID_EXTD_DIR_INFO, FileAttributes));
                let tag = field(offset_of!(FILE_ID_EXTD_DIR_INFO, ReparsePointTag));
                let kind = if attributes & ATTR_REPARSE != 0 && tag & TAG_NAME_SURROGATE != 0 {
                    RawKind::Link
                } else if attributes & ATTR_DIRECTORY != 0 {
                    RawKind::Directory
                } else {
                    RawKind::File
                };
                let id_at = offset_of!(FILE_ID_EXTD_DIR_INFO, FileId);
                let mut id_bytes = [0u8; 16];
                id_bytes.copy_from_slice(&header[id_at..id_at + 16]);
                let file_id = u128::from_le_bytes(id_bytes);
                let identity = (file_id != 0 && volume != 0).then_some((volume, file_id));
                entries.push(RawEntry {
                    hidden: attributes & ATTR_HIDDEN != 0 || name.starts_with('.'),
                    cloud_skipped: kind == RawKind::Directory && attributes & ATTR_CLOUD != 0,
                    name,
                    kind,
                    allocated: nonnegative(signed(offset_of!(
                        FILE_ID_EXTD_DIR_INFO,
                        AllocationSize
                    ))),
                    apparent: nonnegative(signed(offset_of!(FILE_ID_EXTD_DIR_INFO, EndOfFile))),
                    identity,
                    mtime: unix_seconds(signed(offset_of!(FILE_ID_EXTD_DIR_INFO, LastWriteTime))),
                });
            }
            match next {
                Some(step) => offset = step,
                None => break,
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
pub(super) fn unix_seconds(ticks: i64) -> i64 {
    const EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    const TICKS_PER_SECOND: i64 = 10_000_000;
    ((ticks - EPOCH_TICKS) / TICKS_PER_SECOND).max(0)
}

#[cfg(windows)]
fn nonnegative(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn list_dir_std(dir: &Path, entries: &mut Vec<RawEntry>) -> io::Result<u64> {
    entries.clear();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let (meta, kind) = if file_type.is_symlink() {
            match std::fs::symlink_metadata(&path) {
                Ok(meta) => (meta, RawKind::Link),
                Err(_) => continue,
            }
        } else {
            let kind = if file_type.is_dir() {
                RawKind::Directory
            } else if file_type.is_file() {
                RawKind::File
            } else {
                RawKind::Other
            };
            match entry.metadata() {
                Ok(meta) => (meta, kind),
                Err(_) => continue,
            }
        };
        let mtime = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |duration| i64::try_from(duration.as_secs()).unwrap_or(0));
        #[cfg(windows)]
        let hidden_attr = {
            use std::os::windows::fs::MetadataExt;
            meta.file_attributes() & 0x2 != 0
        };
        #[cfg(not(windows))]
        let hidden_attr = false;
        entries.push(RawEntry {
            hidden: hidden_attr || name.starts_with('.'),
            cloud_skipped: false,
            name,
            kind,
            allocated: meta.len(),
            apparent: meta.len(),
            identity: None,
            mtime,
        });
    }
    Ok(0)
}
