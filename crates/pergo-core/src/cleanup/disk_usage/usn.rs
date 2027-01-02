//! NTFS change journal: a cheap "did anything change since the scan" check
//! and an incremental change list for the Disk usage cache.
//!
//! The volume's USN journal advances on every create, write, rename
//! and delete anywhere on the volume. Recording `(journal id, next
//! USN)` before a scan and asking for the current value on the next
//! visit is O(1): the same value means nothing changed, so the cached
//! tree is still exact and no rescan is needed. When the journal has
//! advanced, the records since the stored USN are read (bounded) and
//! resolved to paths. Only paths under the scanned root matter; other
//! volume activity and Pergo's own writes inside its data folder are
//! ignored. The resolved paths feed the incremental tree patch, so a
//! changed folder is updated instead of rescanned.
//!
//! Requires a volume handle with read access, which on Windows needs
//! elevation; every call returns `None` without it and the caller
//! falls back to the normal background rescan.

#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

/// Journal id and next USN at one moment on one volume. Two equal
/// tokens mean the volume had no file system changes between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChangeToken {
    /// NTFS USN journal id; changes when the journal is recreated.
    pub journal_id: u64,
    /// Next USN the journal reported when the token was taken.
    pub next_usn: i64,
}

/// One changed path from the journal and whether it needs its
/// subtree listed again (a folder created or renamed into place).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedPath {
    /// Absolute path under the scanned root.
    pub path: PathBuf,
    /// True when this is a folder that was created or moved in, so a
    /// cached folder at the same path cannot be trusted as current.
    pub moved_in: bool,
}

impl ChangedPath {
    /// A plain change of `path` that needs no subtree relisting.
    pub fn at(path: PathBuf) -> Self {
        Self {
            path,
            moved_in: false,
        }
    }
}

/// What the journal says about a saved token.
#[derive(Debug)]
pub enum JournalChanges {
    /// No file system change under the scanned root since the token.
    /// The carried token is the newest one seen (it may have advanced
    /// past unrelated volume activity).
    UpToDate {
        /// Position to store with the snapshot.
        token: ChangeToken,
    },
    /// Paths under the root that changed since the token, plus the
    /// position to store once they have been applied.
    Changed {
        /// Changed paths under the root, deduplicated by folded path.
        paths: Vec<ChangedPath>,
        /// Position after these changes.
        token: ChangeToken,
    },
    /// Too many changes, the journal was recreated or wrapped, or a
    /// path could not be resolved: rescan the root.
    Rescan,
}

/// Fold a path the way Windows compares it: `\\?\` prefix removed,
/// forward slashes become backslashes, trailing separators drop and
/// case folds.
pub(super) fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    let text = if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        text
    };
    text.trim_end_matches('\\').to_lowercase()
}

/// Whether `key` is `root` or sits below it (both from [`path_key`]).
pub(super) fn is_under(key: &str, root: &str) -> bool {
    key == root
        || (key.len() > root.len()
            && key.starts_with(root)
            && key.as_bytes().get(root.len()) == Some(&b'\\'))
}

/// Drive letter of the local volume that holds `root`, or `None` for
/// a UNC or non-drive path.
fn volume_letter(root: &Path) -> Option<char> {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut components = canonical.components();
    let letter = match components.next()? {
        std::path::Component::Prefix(prefix) => match prefix.kind() {
            std::path::Prefix::Disk(letter) | std::path::Prefix::VerbatimDisk(letter) => letter,
            _ => return None,
        },
        _ => return None,
    };
    let letter = char::from(letter);
    letter
        .is_ascii_alphabetic()
        .then(|| letter.to_ascii_uppercase())
}

/// Record allocation of a `USN_RECORD_V2` header (before the name).
#[cfg(windows)]
const V2_HEADER: usize = 60;
/// Record allocation of a `USN_RECORD_V3` header (`ReFS`, before the name).
#[cfg(windows)]
const V3_HEADER: usize = 76;
/// At most this many of Pergo's own journal records are stepped over
/// before giving up and reporting a change.
#[cfg(windows)]
const MAX_NOISE_RECORDS: usize = 4096;
/// At most this many journal records are inspected per check. Beyond
/// it a full scan is cheaper and safer than replaying a long backlog.
#[cfg(windows)]
const MAX_SCANNED_RECORDS: usize = 100_000;
/// Distinct changed paths above which a patch gives way to a rescan.
#[cfg(windows)]
const MAX_CHANGED_PATHS: usize = 4096;

#[cfg(windows)]
const FSCTL_QUERY_USN_JOURNAL: u32 = 0x0009_00F4;
#[cfg(windows)]
const FSCTL_READ_USN_JOURNAL: u32 = 0x0009_00BB;

/// Reasons that can change a name, size, timestamp, hidden bit, link
/// count, allocation (compression) or stream layout. Security, EA and
/// close-only records do not affect the disk tree.
#[cfg(windows)]
const INTERESTING_REASONS: u32 = 0x0000_0001 // DATA_OVERWRITE
    | 0x0000_0002 // DATA_EXTEND
    | 0x0000_0004 // DATA_TRUNCATION
    | 0x0000_0010 // NAMED_DATA_OVERWRITE
    | 0x0000_0020 // NAMED_DATA_EXTEND
    | 0x0000_0040 // NAMED_DATA_TRUNCATION
    | 0x0000_0100 // FILE_CREATE
    | 0x0000_0200 // FILE_DELETE
    | 0x0000_1000 // RENAME_OLD_NAME
    | 0x0000_2000 // RENAME_NEW_NAME
    | 0x0000_8000 // BASIC_INFO_CHANGE
    | 0x0001_0000 // HARD_LINK_CHANGE
    | 0x0002_0000 // COMPRESSION_CHANGE
    | 0x0010_0000 // REPARSE_POINT_CHANGE
    | 0x0020_0000; // STREAM_CHANGE

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq, Eq)]
struct Record {
    frn: u128,
    parent: u128,
    usn: i64,
    reason: u32,
    attributes: u32,
    name: std::ffi::OsString,
    v2: bool,
}

#[cfg(windows)]
impl Record {
    /// File index used to compare against [`noise_file_ids`]: V2 file
    /// references carry a sequence number in the top 16 bits.
    fn noise_id(&self) -> Option<u64> {
        self.v2.then_some((self.frn as u64) & 0x0000_FFFF_FFFF_FFFF)
    }

    fn parent_noise_id(&self) -> Option<u64> {
        self.v2
            .then_some((self.parent as u64) & 0x0000_FFFF_FFFF_FFFF)
    }
}

#[cfg(windows)]
fn le_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

#[cfg(windows)]
fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(windows)]
fn le_u64(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

#[cfg(windows)]
fn le_i64(bytes: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

#[cfg(windows)]
fn le_u128(bytes: &[u8], at: usize) -> Option<u128> {
    Some(u128::from_le_bytes(
        bytes.get(at..at + 16)?.try_into().ok()?,
    ))
}

/// Parse the output of `FSCTL_READ_USN_JOURNAL`: eight bytes with the
/// next USN, then V2 (NTFS) and V3 (`ReFS`) records. Malformed tails
/// stop the parse; the caller treats what it got as the whole batch.
#[cfg(windows)]
fn parse_records(buf: &[u8]) -> Option<(i64, Vec<Record>)> {
    let next = le_i64(buf, 0)?;
    let mut rest = buf.get(8..)?;
    let mut records = Vec::new();
    while rest.len() >= 8 {
        let len = le_u32(rest, 0)? as usize;
        if len < 8 || len > rest.len() || !len.is_multiple_of(8) {
            break;
        }
        let rec = &rest[..len];
        rest = &rest[len..];
        let major = le_u16(rec, 4).unwrap_or(0);
        let (frn, parent, usn, reason, attributes, name_len, name_off, v2) = match major {
            2 if len >= V2_HEADER => (
                u128::from(le_u64(rec, 8)?),
                u128::from(le_u64(rec, 16)?),
                le_i64(rec, 24)?,
                le_u32(rec, 40)?,
                le_u32(rec, 52)?,
                le_u16(rec, 56)? as usize,
                le_u16(rec, 58)? as usize,
                true,
            ),
            3 if len >= V3_HEADER => (
                le_u128(rec, 8)?,
                le_u128(rec, 24)?,
                le_i64(rec, 40)?,
                le_u32(rec, 56)?,
                le_u32(rec, 68)?,
                le_u16(rec, 72)? as usize,
                le_u16(rec, 74)? as usize,
                false,
            ),
            _ => continue,
        };
        if !name_len.is_multiple_of(2) {
            continue;
        }
        let Some(name_bytes) = rec.get(name_off..name_off.checked_add(name_len)?) else {
            continue;
        };
        let wide: Vec<u16> = name_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        records.push(Record {
            frn,
            parent,
            usn,
            reason,
            attributes,
            name: std::ffi::OsString::from_wide(&wide),
            v2,
        });
    }
    Some((next, records))
}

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

/// One journal read from `start`. The returned USN is the position to
/// continue from; the records include the batch's first eight bytes
/// parsed away.
#[cfg(windows)]
fn read_journal(
    file: &std::fs::File,
    journal_id: u64,
    start: i64,
    buffer: &mut [u8],
) -> Option<(i64, Vec<Record>)> {
    use windows::Win32::System::Ioctl::READ_USN_JOURNAL_DATA_V1;
    let input = READ_USN_JOURNAL_DATA_V1 {
        StartUsn: start,
        ReasonMask: u32::MAX,
        ReturnOnlyOnClose: 0,
        Timeout: 0,
        BytesToWaitFor: 0,
        UsnJournalID: journal_id,
        MinMajorVersion: 2,
        MaxMajorVersion: 3,
    };
    let mut returned = 0u32;
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::IO::DeviceIoControl;
        let ok = {
            #[allow(unsafe_code)]
            unsafe {
                DeviceIoControl(
                    HANDLE(file.as_raw_handle()),
                    FSCTL_READ_USN_JOURNAL,
                    Some((&raw const input).cast()),
                    u32::try_from(std::mem::size_of::<READ_USN_JOURNAL_DATA_V1>()).ok()?,
                    Some(buffer.as_mut_ptr().cast()),
                    u32::try_from(buffer.len()).ok()?,
                    Some(&raw mut returned),
                    None,
                )
                .is_ok()
            }
        };
        if !ok {
            return None;
        }
    }
    let data = buffer.get(..returned as usize)?;
    parse_records(data)
}

#[cfg(windows)]
struct OwnedHandle(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// `\\?\C:\a\b` to `C:\a\b`. Other spellings are returned as they are.
#[cfg(windows)]
fn strip_verbatim_path(path: &Path) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let backslash = u16::from(b'\\');
    let question = u16::from(b'?');
    let is_verbatim = wide.len() >= 4
        && wide[0] == backslash
        && wide[1] == backslash
        && wide[2] == question
        && wide[3] == backslash;
    if !is_verbatim {
        return Some(path.to_path_buf());
    }
    let colon = u16::from(b':');
    if wide.len() >= 6
        && wide[4] < 128
        && (wide[4] as u8).is_ascii_alphabetic()
        && wide[5] == colon
        && (wide.len() == 6 || wide.get(6) == Some(&backslash))
    {
        return Some(PathBuf::from(OsString::from_wide(&wide[4..])));
    }
    None
}

/// Current full path of a folder from its file ID (attributes only, so
/// cloud placeholders are not downloaded).
#[cfg(windows)]
fn path_of(file: &std::fs::File, frn: u128) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        ExtendedFileIdType, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_128, FILE_ID_DESCRIPTOR,
        FILE_ID_DESCRIPTOR_0, FILE_NAME_NORMALIZED, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
        FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdType, GETFINALPATHNAMEBYHANDLE_FLAGS,
        GetFinalPathNameByHandleW, OpenFileById, VOLUME_NAME_DOS,
    };
    let id = match u64::try_from(frn) {
        Ok(short) => FILE_ID_DESCRIPTOR {
            dwSize: u32::try_from(std::mem::size_of::<FILE_ID_DESCRIPTOR>()).ok()?,
            Type: FileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 {
                FileId: short.cast_signed(),
            },
        },
        Err(_) => FILE_ID_DESCRIPTOR {
            dwSize: u32::try_from(std::mem::size_of::<FILE_ID_DESCRIPTOR>()).ok()?,
            Type: ExtendedFileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 {
                ExtendedFileId: FILE_ID_128 {
                    Identifier: frn.to_le_bytes(),
                },
            },
        },
    };
    let handle = {
        #[allow(unsafe_code)]
        unsafe {
            OpenFileById(
                HANDLE(file.as_raw_handle()),
                &raw const id,
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                FILE_FLAG_BACKUP_SEMANTICS,
            )
            .ok()?
        }
    };
    let handle = OwnedHandle(handle);
    let mut buf = vec![0u16; 1024];
    let path = loop {
        let len = {
            #[allow(unsafe_code)]
            unsafe {
                GetFinalPathNameByHandleW(
                    handle.0,
                    &mut buf,
                    GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0),
                )
            }
        } as usize;
        if len == 0 {
            break None;
        }
        if len < buf.len() {
            break Some(std::ffi::OsString::from_wide(&buf[..len]));
        }
        if len > 32 * 1024 {
            break None;
        }
        buf.resize(len + 1, 0);
    };
    drop(handle);
    strip_verbatim_path(&PathBuf::from(path?))
}

/// Current change token for the volume holding `root`, or `None` when
/// the volume cannot be queried (not a drive path, no USN journal, or
/// not elevated).
pub fn volume_token(root: &Path) -> Option<ChangeToken> {
    #[cfg(windows)]
    {
        let letter = volume_letter(root)?;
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

#[cfg(windows)]
use crate::base::storage;

/// Read the journal since `token` and classify it against the root.
/// With `collect` false, stop at the first relevant change (the
/// unchanged check); with it true, return the changed paths for the
/// incremental patch.
#[cfg(windows)]
fn scan_journal(root: &Path, token: ChangeToken, collect: bool) -> Option<JournalChanges> {
    use std::collections::HashMap;
    let letter = volume_letter(root)?;
    let file = open_volume(letter)?;
    let (journal_id, first_usn, journal_next) = query_journal(&file)?;
    if journal_id != token.journal_id {
        return Some(JournalChanges::Rescan);
    }
    let latest = ChangeToken {
        journal_id,
        next_usn: journal_next,
    };
    if journal_next <= token.next_usn {
        return Some(JournalChanges::UpToDate { token: latest });
    }
    // The journal wrapped past the token: some changes are lost.
    if token.next_usn < first_usn {
        return Some(JournalChanges::Rescan);
    }
    let noise = noise_file_ids();
    let root_key = path_key(root);
    let data_key = path_key(&storage::dir());

    // Read the whole window first: records for deleted folders name
    // the folder that held them, and those folders are gone now, so
    // their paths are recovered from the folders' own records below.
    let mut records: Vec<Record> = Vec::new();
    let mut start = token.next_usn;
    let mut scanned = 0usize;
    let mut output = vec![0u8; 64 * 1024];
    loop {
        let (next, batch) = read_journal(&file, journal_id, start, &mut output)?;
        for record in batch {
            if record.usn >= journal_next {
                // Written after the position this token will record;
                // the next check reads it again from there.
                continue;
            }
            scanned += 1;
            if scanned > MAX_SCANNED_RECORDS {
                return Some(JournalChanges::Rescan);
            }
            records.push(record);
        }
        if next <= start || next >= journal_next {
            break;
        }
        start = next;
    }

    // Folder records: file id -> (parent file id, name), for folders
    // whose handles no longer open (deleted with their contents).
    let mut folder_names: HashMap<u128, (u128, std::ffi::OsString)> = HashMap::new();
    for record in &records {
        let is_dir = record.attributes & 0x10 != 0;
        let names_it = record.reason & (0x0000_0100 | 0x0000_0200 | 0x0000_2000) != 0;
        if is_dir && names_it && !record.name.is_empty() {
            folder_names.insert(record.frn, (record.parent, record.name.clone()));
        }
    }

    let mut parent_cache: HashMap<u128, Option<PathBuf>> = HashMap::new();
    let resolve_parent =
        |parent_cache: &mut HashMap<u128, Option<PathBuf>>, parent: u128| -> Option<PathBuf> {
            if let Some(cached) = parent_cache.get(&parent) {
                return cached.clone();
            }
            let mut names: Vec<std::ffi::OsString> = Vec::new();
            let mut current = parent;
            let resolved = loop {
                if let Some(cached) = parent_cache.get(&current) {
                    break cached.clone();
                }
                if let Some(path) = path_of(&file, current) {
                    break Some(path);
                }
                let (next_parent, name) = folder_names.get(&current)?;
                names.push(name.clone());
                current = *next_parent;
                if names.len() > 64 {
                    return None;
                }
            };
            let resolved = resolved.map(|base| {
                let mut path = base;
                for name in names.iter().rev() {
                    path.push(name);
                }
                path
            });
            parent_cache.insert(parent, resolved.clone());
            resolved
        };

    let mut paths: Vec<ChangedPath> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut noise_recorded = 0usize;
    for record in &records {
        if record.reason & INTERESTING_REASONS == 0 {
            continue;
        }
        let own_noise = record
            .noise_id()
            .is_some_and(|id| noise.binary_search(&id).is_ok());
        let parent_noise = record
            .parent_noise_id()
            .is_some_and(|id| noise.binary_search(&id).is_ok());
        if own_noise || parent_noise {
            noise_recorded += 1;
            if noise_recorded > MAX_NOISE_RECORDS {
                return Some(JournalChanges::Rescan);
            }
            continue;
        }
        let Some(parent) = resolve_parent(&mut parent_cache, record.parent) else {
            // The parent cannot be located (deleted before this window,
            // access denied, volume surprise): do not guess the scope.
            return Some(JournalChanges::Rescan);
        };
        let path = parent.join(&record.name);
        let key = path_key(&path);
        if is_under(&key, &data_key) || !is_under(&key, &root_key) {
            continue;
        }
        if !collect {
            return Some(JournalChanges::Changed {
                paths: Vec::new(),
                token: latest,
            });
        }
        let moved_in =
            record.attributes & 0x10 != 0 && record.reason & (0x0000_0100 | 0x0000_2000) != 0;
        if let Some(&slot) = seen.get(&key) {
            if moved_in && let Some(entry) = paths.get_mut(slot) {
                entry.moved_in = true;
            }
            continue;
        }
        if paths.len() >= MAX_CHANGED_PATHS {
            return Some(JournalChanges::Rescan);
        }
        seen.insert(key, paths.len());
        paths.push(ChangedPath { path, moved_in });
    }
    if paths.is_empty() {
        Some(JournalChanges::UpToDate { token: latest })
    } else {
        Some(JournalChanges::Changed {
            paths,
            token: latest,
        })
    }
}

/// Changed paths under `root` since `token`, for the incremental
/// patch. `None` when the journal cannot be queried (not elevated,
/// not NTFS, journal disabled).
pub fn pending_changes(root: &Path, token: ChangeToken) -> Option<JournalChanges> {
    #[cfg(windows)]
    {
        return scan_journal(root, token, true);
    }
    #[allow(unreachable_code)]
    {
        let _ = (root, token);
        None
    }
}

/// Whether the volume holding `root` is unchanged since `token`.
/// `Some(true)` means no file system change under `root` happened;
/// `Some(false)` means something under it changed; `None` means the
/// volume cannot be queried.
pub fn unchanged_since(root: &Path, token: ChangeToken) -> Option<bool> {
    #[cfg(windows)]
    {
        return scan_journal(root, token, false)
            .map(|changes| matches!(changes, JournalChanges::UpToDate { .. }));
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
    fn changed_path_helper_defaults_to_no_relist() {
        let changed = ChangedPath::at(PathBuf::from(r"C:\root\file.bin"));
        assert!(!changed.moved_in);
        assert!(changed.path.ends_with("file.bin"));
    }

    #[test]
    fn path_keys_fold_windows_spelling() {
        assert_eq!(path_key(Path::new(r"\\?\C:\Users\Dan\")), "c:\\users\\dan");
        assert_eq!(path_key(Path::new("c:/users/dan")), "c:\\users\\dan");
        assert!(is_under("c:\\users\\dan\\file.txt", "c:\\users\\dan"));
        assert!(is_under("c:\\users\\dan", "c:\\users\\dan"));
        assert!(is_under("c:\\users\\dan\\a\\b", "c:\\users\\dan"));
        assert!(!is_under("c:\\users\\daniel", "c:\\users\\dan"));
        assert!(!is_under("d:\\users\\dan", "c:\\users\\dan"));
        // A drive root key ends in ':' and still scopes its children.
        assert!(is_under("c:\\windows", "c:"));
        assert!(!is_under("c:", "c:\\windows"));
    }

    #[cfg(windows)]
    fn v2_record(frn: u64, parent: u64, usn: i64, reason: u32, name: &str) -> Vec<u8> {
        let wide: Vec<u16> = name.encode_utf16().collect();
        let name_bytes = wide.len() * 2;
        let len = (V2_HEADER + name_bytes).div_ceil(8) * 8;
        let mut rec = vec![0u8; len];
        rec[0..4].copy_from_slice(&(len as u32).to_le_bytes());
        rec[4..6].copy_from_slice(&2u16.to_le_bytes());
        rec[8..16].copy_from_slice(&frn.to_le_bytes());
        rec[16..24].copy_from_slice(&parent.to_le_bytes());
        rec[24..32].copy_from_slice(&usn.to_le_bytes());
        rec[40..44].copy_from_slice(&reason.to_le_bytes());
        rec[56..58].copy_from_slice(&(name_bytes as u16).to_le_bytes());
        rec[58..60].copy_from_slice(&(V2_HEADER as u16).to_le_bytes());
        for (index, unit) in wide.iter().enumerate() {
            let at = V2_HEADER + index * 2;
            rec[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        }
        rec
    }

    #[cfg(windows)]
    #[test]
    fn parses_v2_records_and_next_usn() {
        let first = v2_record(42, 5, 100, 0x100, "alpha.txt");
        let mut buf = 700i64.to_le_bytes().to_vec();
        buf.extend_from_slice(&first);
        let (next, records) = parse_records(&buf).unwrap_or_else(|| panic!("parse failed"));
        assert_eq!(next, 700);
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!(record.frn, 42);
        assert_eq!(record.parent, 5);
        assert_eq!(record.usn, 100);
        assert_eq!(record.reason, 0x100);
        assert_eq!(record.name.to_string_lossy(), "alpha.txt");
        assert_eq!(record.noise_id(), Some(42));
    }

    #[cfg(windows)]
    #[test]
    fn parses_v3_records() {
        let wide: Vec<u16> = "beta.bin".encode_utf16().collect();
        let name_bytes = wide.len() * 2;
        let len = (V3_HEADER + name_bytes).div_ceil(8) * 8;
        let mut rec = vec![0u8; len];
        rec[0..4].copy_from_slice(&(len as u32).to_le_bytes());
        rec[4..6].copy_from_slice(&3u16.to_le_bytes());
        let frn: u128 = 1 << 70;
        let parent: u128 = 5;
        rec[8..24].copy_from_slice(&frn.to_le_bytes());
        rec[24..40].copy_from_slice(&parent.to_le_bytes());
        rec[40..48].copy_from_slice(&55i64.to_le_bytes());
        rec[56..60].copy_from_slice(&0x200u32.to_le_bytes());
        rec[72..74].copy_from_slice(&(name_bytes as u16).to_le_bytes());
        rec[74..76].copy_from_slice(&(V3_HEADER as u16).to_le_bytes());
        for (index, unit) in wide.iter().enumerate() {
            let at = V3_HEADER + index * 2;
            rec[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        }
        let mut buf = 99i64.to_le_bytes().to_vec();
        buf.extend_from_slice(&rec);
        let (next, records) = parse_records(&buf).unwrap_or_else(|| panic!("parse failed"));
        assert_eq!(next, 99);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].frn, frn);
        assert_eq!(records[0].parent, parent);
        assert_eq!(records[0].name.to_string_lossy(), "beta.bin");
        assert_eq!(records[0].noise_id(), None);
    }

    #[cfg(windows)]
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
        let changes = pending_changes(&root, token)
            .unwrap_or_else(|| panic!("journal unavailable after token"));
        match changes {
            JournalChanges::Changed { paths, .. } => {
                assert!(
                    paths
                        .iter()
                        .any(|changed| changed.path.ends_with("new.bin")),
                    "new.bin in {paths:?}"
                );
            }
            other => panic!("expected changed paths, got {other:?}"),
        }
        // A write outside the scanned root must not invalidate it.
        let sibling = Path::new("target")
            .join("test-disk-usn-sibling")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&sibling);
        let _ = std::fs::create_dir_all(&sibling);
        let sibling_token = volume_token(&sibling).unwrap_or(token);
        let _ = std::fs::write(root.join("outside-root.bin"), b"x");
        assert_eq!(
            unchanged_since(&sibling, sibling_token),
            Some(true),
            "activity outside the sibling root does not count"
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&sibling);
    }
}
