//! Whole-drive NTFS scan from the Master File Table.
//!
//! Walking folders costs one directory open per folder. Reading the
//! `$MFT` directly costs one sequential pass over the table in large
//! reads: on a multi-million-record volume that is seconds instead of
//! the walk's tens of seconds, and it also sees entries the walk is
//! refused. This is the approach disktree and rust-dirstat use.
//!
//! Scope is deliberately whole-drive only (a folder scan would still
//! cost the whole table), elevated only (reading the volume device
//! needs administrator rights), and NTFS only. Any failure falls back
//! to the folder walk in `scan`: this module returns `Err` and the
//! caller resets progress and walks. Records are parsed streaming;
//! only base records become tree entries, extension records merge
//! their extra names and stream sizes into their base (with sequence
//! checks, so a reused record's stale extension cannot attach).
//! Names that would resolve outside their parent (bad separators) and
//! DOS 8.3 aliases are skipped.

use super::scan::{ScanOptions, ScanProgress};
use super::tree::{DiskTree, FLAG_DEDUPED, FLAG_HIDDEN, NodeKind};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

const ROOT_RECORD: u32 = 5;
const FIRST_USER_RECORD: u32 = 16;
const IN_USE: u16 = 0x1;
const IS_DIRECTORY: u16 = 0x2;
const ATTR_STANDARD_INFORMATION: u32 = 0x10;
const ATTR_ATTRIBUTE_LIST: u32 = 0x20;
const ATTR_FILE_NAME: u32 = 0x30;
const ATTR_DATA: u32 = 0x80;
const ATTR_REPARSE_POINT: u32 = 0xC0;
const ATTR_END: u32 = 0xFFFF_FFFF;
const DOS_NAMESPACE: u8 = 2;
const REFERENCE_MASK: u64 = 0xFFFF_FFFF_FFFF;
const STREAM_CHUNK: usize = 1 << 20;

/// Drive geometry from the NTFS boot sector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub sector: u64,
    pub cluster: u64,
    pub record: usize,
    pub mft_offset: u64,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let slice = bytes.get(at..at + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let slice = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    let slice = bytes.get(at..at + 8)?;
    Some(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn unsigned_varint(bytes: &[u8]) -> u64 {
    let mut value = 0u64;
    for (index, byte) in bytes.iter().enumerate() {
        value |= u64::from(*byte) << (8 * index);
    }
    value
}

fn signed_varint(bytes: &[u8]) -> i64 {
    if bytes.is_empty() {
        return 0;
    }
    let mut value = i64::from_le_bytes({
        let mut padded = [0u8; 8];
        padded[..bytes.len().min(8)].copy_from_slice(&bytes[..bytes.len().min(8)]);
        padded
    });
    let shift = 64 - 8 * (bytes.len().min(8) as u32);
    if shift > 0 {
        value = (value << shift) >> shift;
    }
    value
}

/// Parse and validate drive geometry from a boot sector's first 512
/// bytes (a full sector is read; only the BPB fields are used).
fn geometry_of(boot: &[u8]) -> Option<Geometry> {
    if boot.get(3..11)? != b"NTFS    " {
        return None;
    }
    let sector = u64::from(u16_at(boot, 0x0B)?);
    let per_cluster = *boot.get(0x0D)?;
    // Values above 0x80 encode a negative power of two (cluster size
    // larger than the volume's usual accounting allows).
    let sectors = if per_cluster > 0x80 {
        1_u64.checked_shl(256 - u32::from(per_cluster))?
    } else {
        u64::from(per_cluster)
    };
    let cluster = sector.checked_mul(sectors)?;
    let per_record = boot.get(0x40)?.cast_signed();
    let record = if per_record < 0 {
        1_u64.checked_shl(u32::from(per_record.unsigned_abs()))?
    } else {
        cluster.checked_mul(u64::from(per_record.unsigned_abs()))?
    };
    let mft_offset = u64_at(boot, 0x30)?.checked_mul(cluster)?;
    let valid = sector.is_power_of_two()
        && (512..=4096).contains(&sector)
        && cluster.is_power_of_two()
        && cluster <= 2 << 20
        && record.is_power_of_two()
        && (1024..=4096).contains(&record);
    valid.then_some(Geometry {
        sector,
        cluster,
        record: usize::try_from(record).ok()?,
        mft_offset,
    })
}

/// One `$FILE_NAME` sighting: a name for a record, under a parent
/// record. A record can have several (hardlinks).
#[derive(Debug)]
struct NameEntry {
    owner: u32,
    parent: u32,
    name: String,
    namespace: u8,
    name_flags: u32,
}

/// What one MFT record contributed, before extension merging.
#[derive(Clone, Copy, Debug, Default)]
struct ParsedRec {
    owner: u32,
    base_sequence: u16,
    is_base: bool,
    in_use: bool,
    directory: bool,
    sequence: u16,
    has_attr_list: bool,
    apparent: u64,
    has_apparent: bool,
    allocated: u64,
    modified: i64,
    attrs: u32,
    reparse_tag: u32,
}

/// Per-record merged facts used for assembly.
#[derive(Clone, Copy, Debug, Default)]
struct RecInfo {
    in_use: bool,
    directory: bool,
    sequence: u16,
    apparent: u64,
    allocated: u64,
    modified: i64,
    attrs: u32,
    reparse_tag: u32,
}

/// Undo the update sequence (fixup): the last two bytes of every
/// sector were swapped for a check value when the record was written.
/// The stride is the sector size the table was written with (512 on
/// most volumes, 4096 on advanced-format ones); the declared count
/// says which.
fn fixup(bytes: &mut [u8]) -> bool {
    let Some(at) = u16_at(bytes, 4).map(usize::from) else {
        return false;
    };
    let Some(count) = u16_at(bytes, 6).map(usize::from) else {
        return false;
    };
    let stride =
        if !bytes.is_empty() && bytes.len().is_multiple_of(4096) && count == bytes.len() / 4096 + 1
        {
            4096
        } else {
            512
        };
    if bytes.is_empty()
        || !bytes.len().is_multiple_of(stride)
        || count != bytes.len() / stride + 1
        || at + 2 * count > bytes.len()
    {
        return false;
    }
    let check = [bytes[at], bytes[at + 1]];
    let mut replacements: Vec<[u8; 2]> = Vec::with_capacity(count.saturating_sub(1));
    for sector in 1..count {
        let end = sector * stride;
        if bytes.get(end - 2..end) != Some(check.as_slice()) {
            return false;
        }
        replacements.push([bytes[at + 2 * sector], bytes[at + 2 * sector + 1]]);
    }
    for (sector, replacement) in (1..count).zip(replacements.iter()) {
        let end = sector * stride;
        bytes[end - 2..end].copy_from_slice(replacement);
    }
    true
}

/// `FILETIME` (100ns ticks since 1601) to Unix seconds, clamped at 0.
fn unix_seconds(ticks: u64) -> i64 {
    const EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    const TICKS_PER_SECOND: i64 = 10_000_000;
    let ticks = i64::try_from(ticks).unwrap_or(i64::MAX);
    ((ticks - EPOCH_TICKS) / TICKS_PER_SECOND).max(0)
}

/// Next attribute at `at`: `(kind, name_length, flags, bytes, next_at)`.
fn next_attribute(record: &[u8], at: usize) -> Option<(u32, u8, u16, &[u8], usize)> {
    let kind = u32_at(record, at)?;
    if kind == ATTR_END {
        return None;
    }
    let length = u32_at(record, at + 4)? as usize;
    if length < 0x18 {
        return None;
    }
    let bytes = record.get(at..at.checked_add(length)?)?;
    Some((kind, bytes[9], u16_at(bytes, 0x0C)?, bytes, at + length))
}

/// Resident attribute value, if the attribute is resident.
fn attr_value(bytes: &[u8], non_resident: bool) -> Option<&[u8]> {
    if non_resident {
        return None;
    }
    let length = u32_at(bytes, 0x10)? as usize;
    let at = usize::from(u16_at(bytes, 0x14)?);
    bytes.get(at..at.checked_add(length)?)
}

/// `(length, allocated)` for a `$DATA` attribute, following the first
/// piece only for sizes (later pieces carry their offset ranges).
/// Resident data allocates nothing beyond the record itself.
fn attr_sizes(bytes: &[u8], non_resident: bool, flags: u16) -> (u64, u64, bool) {
    if !non_resident {
        let length = attr_value(bytes, false).map_or(0, |value| value.len() as u64);
        return (length, 0, true);
    }
    let starts = u64_at(bytes, 0x10) == Some(0);
    if !starts {
        return (0, 0, false);
    }
    let length = u64_at(bytes, 0x30).unwrap_or(0);
    let packed = flags & 0x8001 != 0;
    let allocated = u64_at(bytes, if packed { 0x40 } else { 0x28 }).unwrap_or(0);
    (length, allocated, true)
}

fn reference(value: u64) -> (u32, u16) {
    (
        u32::try_from(value & REFERENCE_MASK).unwrap_or(u32::MAX),
        u16::try_from(value >> 48).unwrap_or(0),
    )
}

/// Parse one record in place (fixup first), appending its names and
/// pushing exactly one `ParsedRec` (a default for free/torn records,
/// so indices stay aligned with record numbers).
fn parse_record(
    bytes: &mut [u8],
    number: u32,
    parsed: &mut Vec<ParsedRec>,
    names: &mut Vec<NameEntry>,
) {
    let default_rec = ParsedRec {
        owner: number,
        ..ParsedRec::default()
    };
    if bytes.get(..4) != Some(b"FILE") || !fixup(bytes) {
        parsed.push(default_rec);
        return;
    }
    let Some(flags) = u16_at(bytes, 0x16) else {
        parsed.push(default_rec);
        return;
    };
    if flags & IN_USE == 0 {
        parsed.push(default_rec);
        return;
    }
    let base_ref = u64_at(bytes, 0x20).unwrap_or(0);
    let (owner, base_sequence, is_base) = if base_ref & REFERENCE_MASK == 0 {
        (number, 0, true)
    } else {
        let (owner, sequence) = reference(base_ref);
        (owner, sequence, false)
    };
    let mut rec = ParsedRec {
        owner,
        base_sequence,
        is_base,
        in_use: true,
        directory: flags & IS_DIRECTORY != 0,
        sequence: u16_at(bytes, 0x10).unwrap_or(0),
        ..ParsedRec::default()
    };
    let mut apparent: Option<u64> = None;
    let mut name_tag = 0u32;
    let mut at = usize::from(u16_at(bytes, 0x14).unwrap_or(0));
    while let Some((kind, name_length, attr_flags, attr_bytes, next)) = next_attribute(bytes, at) {
        at = next;
        let non_resident = attr_bytes[8] != 0;
        match kind {
            ATTR_STANDARD_INFORMATION => {
                if let Some(value) = attr_value(attr_bytes, non_resident) {
                    rec.modified = u64_at(value, 0x08).map_or(0, unix_seconds);
                    rec.attrs = u32_at(value, 0x20).unwrap_or(0);
                }
            }
            ATTR_FILE_NAME => {
                if let Some(value) = attr_value(attr_bytes, non_resident) {
                    let name_flags = u32_at(value, 0x38).unwrap_or(0);
                    if name_flags & 0x400 != 0 {
                        name_tag = u32_at(value, 0x3C).unwrap_or(0);
                    }
                    let parent = reference(u64_at(value, 0).unwrap_or(0)).0;
                    let len = usize::from(value.get(0x40).copied().unwrap_or(0));
                    let namespace = value.get(0x41).copied().unwrap_or(0);
                    if let Some(name_raw) = value.get(0x42..0x42 + len * 2) {
                        let mut name = String::with_capacity(len);
                        for unit in char::decode_utf16(
                            name_raw
                                .as_chunks::<2>()
                                .0
                                .iter()
                                .map(|pair| u16::from_le_bytes(*pair)),
                        ) {
                            name.push(unit.unwrap_or(char::REPLACEMENT_CHARACTER));
                        }
                        if !name.is_empty()
                            && name != "."
                            && name != ".."
                            && !name.contains(['\\', '/', '\0'])
                        {
                            names.push(NameEntry {
                                owner,
                                parent,
                                name,
                                namespace,
                                name_flags,
                            });
                        }
                    }
                }
            }
            ATTR_DATA => {
                let (length, spent, starts) = attr_sizes(attr_bytes, non_resident, attr_flags);
                rec.allocated = rec.allocated.saturating_add(spent);
                if name_length == 0 && starts && apparent.is_none() {
                    apparent = Some(length);
                }
            }
            ATTR_REPARSE_POINT => {
                if let Some(value) = attr_value(attr_bytes, non_resident) {
                    rec.reparse_tag = u32_at(value, 0).unwrap_or(0);
                }
            }
            ATTR_ATTRIBUTE_LIST => {
                rec.has_attr_list = true;
            }
            _ => {}
        }
    }
    if rec.reparse_tag == 0 {
        rec.reparse_tag = name_tag;
    }
    rec.apparent = apparent.unwrap_or(0);
    rec.has_apparent = apparent.is_some();
    parsed.push(rec);
}

/// Decode a non-resident runlist into `(byte offset, byte length)`
/// runs. Deltas are relative and can go backwards.
fn decode_runs(attr: &[u8], cluster: u64) -> Option<Vec<(u64, u64)>> {
    let mut at = usize::from(u16_at(attr, 0x20)?);
    let mut lcn: i64 = 0;
    let mut runs = Vec::new();
    loop {
        let header = *attr.get(at)?;
        if header == 0 {
            return Some(runs);
        }
        let length_size = usize::from(header & 0xF);
        let offset_size = usize::from(header >> 4);
        if offset_size == 0 || offset_size > 8 || length_size > 8 || length_size == 0 {
            return None;
        }
        let length_clusters = unsigned_varint(attr.get(at + 1..at + 1 + length_size)?);
        let delta_bytes = attr.get(at + 1 + length_size..at + 1 + length_size + offset_size)?;
        at += 1 + length_size + offset_size;
        lcn = lcn.checked_add(signed_varint(delta_bytes))?;
        let offset = u64::try_from(lcn).ok()?.checked_mul(cluster)?;
        let length = length_clusters.checked_mul(cluster)?;
        offset.checked_add(length)?;
        runs.push((offset, length));
    }
}

/// Whether `root` is a whole drive (its canonical form is just a
/// drive prefix and root separator). Returns the drive letter.
pub(super) fn whole_drive_letter(root: &Path) -> Option<char> {
    let canonical = root.canonicalize().ok()?;
    let mut components = canonical.components();
    let letter = match components.next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            std::path::Prefix::Disk(letter) | std::path::Prefix::VerbatimDisk(letter) => letter,
            _ => return None,
        },
        _ => return None,
    };
    match components.next() {
        Some(Component::RootDir) => {}
        _ => return None,
    }
    if components.next().is_some() {
        return None;
    }
    // Canonical NTFS drive check happens in is_ntfs; letters are
    // normalised to upper case by canonicalisation already.
    Some(char::from(letter))
}

fn is_ntfs(root: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::GetVolumeInformationW;
        use windows::core::PCWSTR;
        let mut wide: Vec<u16> = root.as_os_str().encode_wide().collect();
        wide.push(0);
        let mut fs_name = vec![0u16; 32];
        let ok = {
            #[allow(unsafe_code)]
            unsafe {
                GetVolumeInformationW(
                    PCWSTR(wide.as_ptr()),
                    None,
                    None,
                    None,
                    None,
                    Some(&mut fs_name),
                )
                .is_ok()
            }
        };
        if !ok {
            return false;
        }
        let used = fs_name
            .iter()
            .position(|u| *u == 0)
            .unwrap_or(fs_name.len());
        let text = String::from_utf16_lossy(&fs_name[..used]);
        return text.eq_ignore_ascii_case("NTFS");
    }
    #[allow(unreachable_code)]
    false
}

#[cfg(windows)]
fn open_volume(letter: char) -> io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    let path = format!(r"\\.\{letter}:");
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0x7)
        // FILE_FLAG_NO_BUFFERING: the table is read once, in large
        // aligned chunks, and must not pollute the file cache.
        .custom_flags(0x200_0000)
        .open(path)
}

#[cfg(windows)]
fn read_at(file: &std::fs::File, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut done = 0usize;
    while done < buffer.len() {
        let read = file.seek_read(&mut buffer[done..], offset + done as u64)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "volume ended early",
            ));
        }
        done += read;
    }
    Ok(())
}

/// Try a whole-drive MFT scan of `root`. `Ok(None)` when the root is
/// not an eligible whole NTFS drive or the process is not elevated
/// (the caller then walks). `Err` on any read/parse failure (the
/// caller also falls back, after checking for cancellation).
pub(super) fn try_scan_drive(
    root: &Path,
    options: &ScanOptions,
    progress: &Arc<ScanProgress>,
) -> io::Result<Option<DiskTree>> {
    #[cfg(windows)]
    {
        let Some(letter) = whole_drive_letter(root) else {
            return Ok(None);
        };
        if !super::super::super::base::elevate::is_elevated() || !is_ntfs(root) {
            return Ok(None);
        }
        let tree = scan_volume(letter, root, options, progress)?;
        return Ok(Some(tree));
    }
    #[allow(unreachable_code)]
    Ok(None)
}

fn scan_volume(
    letter: char,
    root: &Path,
    options: &ScanOptions,
    progress: &Arc<ScanProgress>,
) -> io::Result<DiskTree> {
    #[cfg(windows)]
    {
        let file = open_volume(letter)?;
        let mut boot = vec![0u8; 4096];
        read_at(&file, 0, &mut boot)?;
        let geometry = geometry_of(&boot)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not an NTFS volume"))?;
        // Record 0 ($MFT itself) says where the table lies.
        let mut first = vec![0u8; geometry.record];
        read_at(&file, geometry.mft_offset, &mut first)?;
        let (runs, table_bytes) = mft_layout(&first, &geometry)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unsupported $MFT layout"))?;
        let total_records = (table_bytes / geometry.record as u64) as usize;
        let (parsed, names) = stream_records(&file, &runs, &geometry, total_records, progress)?;
        let root_rec = parsed.get(ROOT_RECORD as usize);
        match root_rec {
            Some(rec) if rec.in_use && rec.directory => {}
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "volume root record is not an in-use directory",
                ));
            }
        }
        let volume = super::winlist::volume_serial(root);
        let mut tree = assemble(root.to_path_buf(), &parsed, names, volume);
        tree.reproject(options.metric, options.apparent, options.include_hidden);
        super::classify::classify(&mut tree);
        Ok(tree)
    }
    #[cfg(not(windows))]
    {
        let _ = (letter, root, options, progress);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "MFT scan is Windows only",
        ))
    }
}

/// Runs and total byte length of `$MFT`, from its first record.
/// Attribute-list tables (heavily fragmented `$MFT`) are refused and
/// fall back to the walk.
fn mft_layout(first_record: &[u8], geometry: &Geometry) -> Option<(Vec<(u64, u64)>, u64)> {
    let mut at = usize::from(u16_at(first_record, 0x14)?);
    while let Some((kind, name_length, _flags, bytes, next)) = next_attribute(first_record, at) {
        at = next;
        if kind == ATTR_ATTRIBUTE_LIST {
            return None;
        }
        if kind == ATTR_DATA && name_length == 0 && bytes[8] != 0 {
            let runs = decode_runs(bytes, geometry.cluster)?;
            let total: u64 = runs.iter().map(|(_, len)| *len).sum();
            let data_size = u64_at(bytes, 0x30)?;
            if total < data_size {
                return None;
            }
            return Some((runs, data_size));
        }
    }
    None
}

/// Stream every record of `$MFT` in run order, parsing as we go.
fn stream_records(
    file: &std::fs::File,
    runs: &[(u64, u64)],
    geometry: &Geometry,
    total_records: usize,
    progress: &Arc<ScanProgress>,
) -> io::Result<(Vec<ParsedRec>, Vec<NameEntry>)> {
    let mut parsed: Vec<ParsedRec> = Vec::with_capacity(total_records);
    let mut names: Vec<NameEntry> = Vec::new();
    let mut chunk = vec![0u8; STREAM_CHUNK];
    let mut carry: Vec<u8> = Vec::new();
    let mut record_no: u32 = 0;
    let parse_buf = |buf: &mut [u8],
                     record_no: &mut u32,
                     parsed: &mut Vec<ParsedRec>,
                     names: &mut Vec<NameEntry>|
     -> usize {
        let mut consumed = 0usize;
        while buf.len() - consumed >= geometry.record && (*record_no as usize) < total_records {
            let (head, _tail) = buf[consumed..].split_at_mut(geometry.record);
            parse_record(head, *record_no, parsed, names);
            *record_no += 1;
            consumed += geometry.record;
        }
        consumed
    };

    'outer: for &(run_offset, run_len) in runs {
        let mut done: u64 = 0;
        while done < run_len {
            if progress.is_cancelled() {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "stopped"));
            }
            if record_no as usize >= total_records {
                break 'outer;
            }
            let want = ((run_len - done) as usize).min(chunk.len());
            // Reads bypass the cache and must stay sector aligned:
            // chunk sizes and run offsets are cluster multiples, and
            // the tail is trimmed to whole records by the loop below.
            let read_len = want - (want % geometry.record);
            if read_len == 0 {
                break;
            }
            #[cfg(windows)]
            {
                read_at(file, run_offset + done, &mut chunk[..read_len])?;
            }
            #[cfg(not(windows))]
            {
                return Err(io::Error::new(io::ErrorKind::Unsupported, "windows only"));
            }
            done += read_len as u64;
            if carry.is_empty() {
                let consumed = parse_buf(
                    &mut chunk[..read_len],
                    &mut record_no,
                    &mut parsed,
                    &mut names,
                );
                if consumed < read_len {
                    carry.extend_from_slice(&chunk[consumed..read_len]);
                }
            } else {
                carry.extend_from_slice(&chunk[..read_len]);
                let consumed = parse_buf(&mut carry, &mut record_no, &mut parsed, &mut names);
                carry.drain(..consumed);
            }
        }
    }
    // Count parsed in-use files/directories for progress in one batch.
    let (mut files, mut dirs) = (0u64, 0u64);
    for rec in &parsed {
        if rec.is_base && rec.in_use {
            if rec.directory {
                dirs += 1;
            } else {
                files += 1;
            }
        }
    }
    progress.add_counts(files, dirs, 0, 0);
    Ok((parsed, names))
}

/// Merge parsed records into per-record facts and assemble the tree.
/// `names` are consumed into tree nodes. Records are numbered
/// 0..`parsed.len()` (record 5 is the root).
fn assemble(
    root_path: PathBuf,
    parsed: &[ParsedRec],
    names: Vec<NameEntry>,
    volume: u64,
) -> DiskTree {
    let record_count = parsed.len();
    let mut infos: Vec<RecInfo> = vec![RecInfo::default(); record_count];
    for rec in parsed {
        if rec.is_base
            && rec.in_use
            && let Some(slot) = infos.get_mut(rec.owner as usize)
        {
            *slot = RecInfo {
                in_use: true,
                directory: rec.directory,
                sequence: rec.sequence,
                apparent: rec.apparent,
                allocated: rec.allocated,
                modified: rec.modified,
                attrs: rec.attrs,
                reparse_tag: rec.reparse_tag,
            };
        }
    }
    for rec in parsed {
        if rec.is_base || !rec.in_use {
            continue;
        }
        let Some(info) = infos.get_mut(rec.owner as usize) else {
            continue;
        };
        if !info.in_use
            || (info.sequence != 0 && rec.base_sequence != 0 && info.sequence != rec.base_sequence)
        {
            continue;
        }
        info.allocated = info.allocated.saturating_add(rec.allocated);
        if !info_has_apparent(info, rec) {
            info.apparent = rec.apparent;
        }
        if info.reparse_tag == 0 {
            info.reparse_tag = rec.reparse_tag;
        }
    }

    // Primary parent per record (first non-DOS name), for orphan
    // classification after assembly.
    let mut primary_parent: HashMap<u32, u32> = HashMap::new();
    let mut owner_has_win32: HashSet<u32> = HashSet::new();
    for entry in &names {
        if entry.namespace != DOS_NAMESPACE {
            owner_has_win32.insert(entry.owner);
        }
    }
    for entry in &names {
        if entry.namespace != DOS_NAMESPACE {
            primary_parent.entry(entry.owner).or_insert(entry.parent);
        }
    }
    for entry in &names {
        primary_parent.entry(entry.owner).or_insert(entry.parent);
    }

    // Children grouped by parent record, DOS aliases dropped when a
    // Win32/POSIX name exists, metadata records (<16) excluded as
    // entries (their descendants group under <NTFS metadata> below).
    let mut children: HashMap<u32, Vec<NameEntry>> = HashMap::new();
    for entry in names {
        if entry.owner < FIRST_USER_RECORD {
            continue;
        }
        if entry.namespace == DOS_NAMESPACE && owner_has_win32.contains(&entry.owner) {
            continue;
        }
        if !infos
            .get(entry.owner as usize)
            .is_some_and(|info| info.in_use)
        {
            continue;
        }
        children.entry(entry.parent).or_default().push(entry);
    }

    let mut tree = DiskTree::new(root_path);
    // Synthetic groups first, so the root range stays contiguous.
    let metadata_node = {
        let id = tree.push_named("<NTFS metadata>", NodeKind::Directory, 0);
        tree.push_order(id);
        id
    };
    let orphan_node = {
        let id = tree.push_named("<Orphaned>", NodeKind::Directory, 0);
        tree.push_order(id);
        id
    };

    let mut record_node: Vec<u32> = vec![u32::MAX; record_count];
    if record_count > ROOT_RECORD as usize {
        record_node[ROOT_RECORD as usize] = 0;
    }
    let mut sized: Vec<bool> = vec![false; record_count];
    let mut enqueued: Vec<bool> = vec![false; record_count];
    let mut identities: Vec<(u64, u128, u32)> = Vec::new();
    let mut queue: VecDeque<u32> = VecDeque::new();
    if record_count > ROOT_RECORD as usize {
        queue.push_back(ROOT_RECORD);
        enqueued[ROOT_RECORD as usize] = true;
    }

    while let Some(record) = queue.pop_front() {
        let Some(mut entries) = children.remove(&record) else {
            continue;
        };
        let parent_node = record_node.get(record as usize).copied().unwrap_or(0);
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let first_child = tree.order_len() as u32;
        let mut count = 0u32;
        for entry in entries {
            let info = infos[entry.owner as usize];
            let kind = entry_kind(&info, &entry);
            let hidden =
                info.attrs & 0x2 != 0 || entry.name_flags & 0x2 != 0 || entry.name.starts_with('.');
            let owner = entry.owner;
            let node_id = tree.push_named(&entry.name, kind, parent_node);
            if let Some(node) = tree.node_mut(node_id) {
                if !sized[owner as usize] {
                    node.own_allocated = info.allocated;
                    node.own_apparent = info.apparent;
                    sized[owner as usize] = true;
                }
                node.mtime = info.modified;
                if hidden {
                    node.flags |= FLAG_HIDDEN;
                }
                if kind == NodeKind::Link {
                    node.own_allocated = 0;
                    node.own_apparent = 0;
                }
            }
            tree.push_order(node_id);
            count += 1;
            if record_node[owner as usize] == u32::MAX {
                record_node[owner as usize] = node_id;
            }
            if kind == NodeKind::File {
                identities.push((volume, u128::from(owner), node_id));
            }
            if kind == NodeKind::Directory && !enqueued[owner as usize] {
                enqueued[owner as usize] = true;
                queue.push_back(owner);
            }
        }
        if let Some(parent) = tree.node_mut(parent_node) {
            parent.first_child = first_child;
            parent.child_count = count;
        }
        if record == ROOT_RECORD {
            // Root range covers synthetics plus its real children,
            // all appended so far.
            let total = tree.order_len() as u32;
            if let Some(root_node) = tree.node_mut(0) {
                root_node.first_child = 0;
                root_node.child_count = total;
            }
        }
    }

    // Whatever never got expanded hangs off a synthetic group, flat:
    // totals stay right even when the folder chain above them is gone.
    if !children.is_empty() {
        let mut metadata: Vec<NameEntry> = Vec::new();
        let mut orphans: Vec<NameEntry> = Vec::new();
        for (_parent, mut entries) in children {
            for entry in entries.drain(..) {
                if is_metadata_descendant(entry.owner, &primary_parent) {
                    metadata.push(entry);
                } else {
                    orphans.push(entry);
                }
            }
        }
        attach_flat(
            &mut tree,
            metadata_node,
            metadata,
            &infos,
            &mut sized,
            &mut identities,
            volume,
        );
        attach_flat(
            &mut tree,
            orphan_node,
            orphans,
            &infos,
            &mut sized,
            &mut identities,
            volume,
        );
    }

    identities.sort_unstable();
    let mut previous: Option<(u64, u128)> = None;
    for (volume_serial, file_id, node_id) in identities {
        let key = (volume_serial, file_id);
        if previous == Some(key)
            && let Some(node) = tree.node_mut(node_id)
        {
            node.flags |= FLAG_DEDUPED;
        } else {
            previous = Some(key);
        }
    }
    tree
}

fn info_has_apparent(info: &RecInfo, rec: &ParsedRec) -> bool {
    // RecInfo has no has_apparent bit; a zero apparent with a sized
    // base record is indistinguishable from unset zero-length data,
    // and either way zero contributes nothing.
    let _ = rec;
    info.apparent != 0
}

fn entry_kind(info: &RecInfo, entry: &NameEntry) -> NodeKind {
    if info.reparse_tag != 0 || entry.name_flags & 0x400 != 0 {
        NodeKind::Link
    } else if info.directory {
        NodeKind::Directory
    } else {
        NodeKind::File
    }
}

fn is_metadata_descendant(owner: u32, primary_parent: &HashMap<u32, u32>) -> bool {
    let mut current = owner;
    for _ in 0..64 {
        match primary_parent.get(&current) {
            Some(&parent) if parent == ROOT_RECORD => return false,
            Some(&parent) if parent < FIRST_USER_RECORD => return true,
            Some(&parent) => current = parent,
            None => return false,
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn attach_flat(
    tree: &mut DiskTree,
    synth_node: u32,
    mut entries: Vec<NameEntry>,
    infos: &[RecInfo],
    sized: &mut [bool],
    identities: &mut Vec<(u64, u128, u32)>,
    volume: u64,
) {
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let first_child = tree.order_len() as u32;
    let mut count = 0u32;
    for entry in entries {
        let Some(info) = infos.get(entry.owner as usize).copied() else {
            continue;
        };
        let kind = entry_kind(&info, &entry);
        let hidden = info.attrs & 0x2 != 0 || entry.name_flags & 0x2 != 0;
        let owner = entry.owner;
        let node_id = tree.push_named(&entry.name, kind, synth_node);
        if let Some(node) = tree.node_mut(node_id) {
            if !sized[owner as usize] {
                node.own_allocated = info.allocated;
                node.own_apparent = info.apparent;
                sized[owner as usize] = true;
            }
            node.mtime = info.modified;
            if hidden {
                node.flags |= FLAG_HIDDEN;
            }
            if kind == NodeKind::Link {
                node.own_allocated = 0;
                node.own_apparent = 0;
            }
        }
        tree.push_order(node_id);
        count += 1;
        if kind == NodeKind::File {
            identities.push((volume, u128::from(owner), node_id));
        }
    }
    if let Some(parent) = tree.node_mut(synth_node) {
        parent.first_child = first_child;
        parent.child_count = count;
    }
}

#[cfg(test)]
mod tests {
    use super::super::tree::Metric;
    use super::*;

    fn boot_sector() -> Vec<u8> {
        let mut boot = vec![0u8; 512];
        boot[3..11].copy_from_slice(b"NTFS    ");
        boot[0x0B..0x0D].copy_from_slice(&512u16.to_le_bytes());
        boot[0x0D] = 8;
        boot[0x28..0x30].copy_from_slice(&2_000_000u64.to_le_bytes());
        boot[0x30..0x38].copy_from_slice(&786_432u64.to_le_bytes());
        boot[0x40] = (-10i8) as u8;
        boot
    }

    #[test]
    fn geometry_parses_and_rejects_non_ntfs() {
        let geometry = geometry_of(&boot_sector()).unwrap_or_else(|| panic!("geometry"));
        assert_eq!(geometry.sector, 512);
        assert_eq!(geometry.cluster, 4096);
        assert_eq!(geometry.record, 1024);
        assert_eq!(geometry.mft_offset, 786_432 * 4096);
        let mut bad = boot_sector();
        bad[3] = b'X';
        assert!(geometry_of(&bad).is_none());
    }

    #[test]
    fn runs_decode_relative_deltas() {
        // One run list: len 0x10 clusters at LCN 0x100, then a run
        // going backwards by 0x40 clusters.
        let mut attr = vec![0u8; 0x40 + 16];
        attr[0x20] = 0x40;
        // Run 2's delta is -0x40 as a signed 16-bit value (0xFFC0).
        let runs_bytes = [0x21u8, 0x10, 0x00, 0x01, 0x21, 0x08, 0xC0, 0xFF, 0x00];
        attr[0x40..0x40 + runs_bytes.len()].copy_from_slice(&runs_bytes);
        let runs = decode_runs(&attr, 4096).unwrap_or_else(|| panic!("runs"));
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0], (0x100 * 4096, 0x10 * 4096));
        assert_eq!(runs[1], ((0x100 - 0x40) * 4096, 8 * 4096));
    }

    fn align8(mut len: usize) -> usize {
        len = (len + 0x18 + 7) & !7;
        len
    }

    fn resident(kind: u32, value: &[u8]) -> Vec<u8> {
        let total = align8(value.len());
        let mut attr = vec![0u8; total];
        attr[0..4].copy_from_slice(&kind.to_le_bytes());
        attr[4..8].copy_from_slice(&(total as u32).to_le_bytes());
        attr[0x10..0x14].copy_from_slice(&(value.len() as u32).to_le_bytes());
        attr[0x14..0x16].copy_from_slice(&0x18u16.to_le_bytes());
        attr[0x18..0x18 + value.len()].copy_from_slice(value);
        attr
    }

    fn non_resident_data(allocated: u64, length: u64) -> Vec<u8> {
        let mut attr = vec![0u8; 0x48];
        attr[0..4].copy_from_slice(&ATTR_DATA.to_le_bytes());
        let attr_len = attr.len() as u32;
        attr[4..8].copy_from_slice(&attr_len.to_le_bytes());
        attr[8] = 1;
        attr[0x20..0x22].copy_from_slice(&0x40u16.to_le_bytes());
        attr[0x28..0x30].copy_from_slice(&allocated.to_le_bytes());
        attr[0x30..0x38].copy_from_slice(&length.to_le_bytes());
        attr[0x40] = 0;
        attr
    }

    fn std_info_value(modified_ticks: u64, attrs: u32) -> Vec<u8> {
        let mut value = vec![0u8; 0x30];
        value[0x08..0x10].copy_from_slice(&modified_ticks.to_le_bytes());
        value[0x20..0x24].copy_from_slice(&attrs.to_le_bytes());
        value
    }

    fn file_name_value(parent: u32, flags: u32, namespace: u8, name: &str) -> Vec<u8> {
        let units: Vec<u16> = name.encode_utf16().collect();
        let mut value = vec![0u8; 0x42 + units.len() * 2];
        value[0..8].copy_from_slice(&(u64::from(parent)).to_le_bytes());
        value[0x38..0x3C].copy_from_slice(&flags.to_le_bytes());
        value[0x40] = units.len() as u8;
        value[0x41] = namespace;
        for (index, unit) in units.iter().enumerate() {
            value[0x42 + index * 2..0x42 + index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        value
    }

    fn build_record(flags: u16, base_ref: u64, attrs: &[Vec<u8>]) -> Vec<u8> {
        let mut record = vec![0u8; 1024];
        record[0..4].copy_from_slice(b"FILE");
        let usa_at = 0x30usize;
        record[4..6].copy_from_slice(&(usa_at as u16).to_le_bytes());
        record[6..8].copy_from_slice(&3u16.to_le_bytes());
        record[0x10..0x12].copy_from_slice(&1u16.to_le_bytes());
        let attrs_at = 0x38usize;
        record[0x14..0x16].copy_from_slice(&(attrs_at as u16).to_le_bytes());
        record[0x16..0x18].copy_from_slice(&flags.to_le_bytes());
        record[0x20..0x28].copy_from_slice(&base_ref.to_le_bytes());
        let mut at = attrs_at;
        for attr in attrs {
            record[at..at + attr.len()].copy_from_slice(attr);
            at += attr.len();
        }
        record[at..at + 4].copy_from_slice(&ATTR_END.to_le_bytes());
        record[0x18..0x1C].copy_from_slice(&(at as u32).to_le_bytes());
        // Apply fixup in reverse: stash sector tails, write the check.
        let check = [0xAB, 0xCD];
        record[usa_at..usa_at + 2].copy_from_slice(&check);
        for sector in 1..3usize {
            let end = sector * 512;
            let tail = [record[end - 2], record[end - 1]];
            record[usa_at + 2 * sector..usa_at + 2 * sector + 2].copy_from_slice(&tail);
            record[end - 2..end].copy_from_slice(&check);
        }
        record
    }

    #[test]
    fn parse_record_reads_name_sizes_and_attrs() {
        // 2024-01-01T00:00:00Z in FILETIME ticks.
        let ticks = 133_485_408_000_000_000u64;
        let mut record = build_record(
            IN_USE,
            0,
            &[
                resident(ATTR_STANDARD_INFORMATION, &std_info_value(ticks, 0x20)),
                resident(ATTR_FILE_NAME, &file_name_value(5, 0x20, 1, "Foo.txt")),
                non_resident_data(8192, 7000),
            ],
        );
        let mut parsed = Vec::new();
        let mut names = Vec::new();
        parse_record(&mut record, 16, &mut parsed, &mut names);
        assert_eq!(parsed.len(), 1);
        let rec = parsed[0];
        assert!(rec.in_use && rec.is_base && !rec.directory);
        assert_eq!(rec.apparent, 7000);
        assert_eq!(rec.allocated, 8192);
        assert_eq!(rec.attrs, 0x20);
        assert!(rec.modified > 0);
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].name, "Foo.txt");
        assert_eq!(names[0].parent, 5);
        assert_eq!(names[0].owner, 16);
    }

    #[test]
    fn parse_record_rejects_bad_fixup_and_free_records() {
        let mut record = build_record(
            IN_USE,
            0,
            &[resident(ATTR_FILE_NAME, &file_name_value(5, 0, 1, "x.bin"))],
        );
        record[510] ^= 0xFF;
        let mut parsed = Vec::new();
        let mut names = Vec::new();
        parse_record(&mut record, 16, &mut parsed, &mut names);
        assert!(!parsed[0].in_use);
        assert!(names.is_empty());

        let mut free = build_record(
            0,
            0,
            &[resident(ATTR_FILE_NAME, &file_name_value(5, 0, 1, "y.bin"))],
        );
        parse_record(&mut free, 17, &mut parsed, &mut names);
        assert!(!parsed[1].in_use);
        assert!(names.is_empty());
    }

    #[test]
    fn assemble_builds_tree_from_records() {
        let rec = |owner: u32,
                   is_base: bool,
                   directory: bool,
                   apparent: u64,
                   allocated: u64|
         -> ParsedRec {
            ParsedRec {
                owner,
                is_base,
                in_use: true,
                directory,
                sequence: 1,
                apparent,
                has_apparent: apparent > 0,
                allocated,
                modified: 1_700_000_000,
                ..ParsedRec::default()
            }
        };
        let parsed = vec![
            ParsedRec {
                owner: 0,
                ..ParsedRec::default()
            },
            ParsedRec::default(),
            ParsedRec::default(),
            ParsedRec::default(),
            ParsedRec::default(),
            rec(5, true, true, 0, 0),
            ParsedRec::default(),
            ParsedRec::default(),
            ParsedRec::default(),
            ParsedRec::default(),
            ParsedRec::default(),
            ParsedRec::default(),
            ParsedRec::default(),
            ParsedRec::default(),
            ParsedRec::default(),
            ParsedRec::default(),
            rec(16, true, false, 7000, 8192),
            rec(17, true, true, 0, 0),
            rec(18, true, false, 1000, 4096),
        ];
        let names = vec![
            NameEntry {
                owner: 16,
                parent: 5,
                name: "top.bin".to_string(),
                namespace: 1,
                name_flags: 0,
            },
            NameEntry {
                owner: 17,
                parent: 5,
                name: "folder".to_string(),
                namespace: 1,
                name_flags: 0,
            },
            NameEntry {
                owner: 18,
                parent: 17,
                name: "deep.bin".to_string(),
                namespace: 1,
                name_flags: 0,
            },
            // DOS alias for 16: must be dropped in favour of top.bin.
            NameEntry {
                owner: 16,
                parent: 5,
                name: "TOP~1.BIN".to_string(),
                namespace: 2,
                name_flags: 0,
            },
        ];
        let mut tree = assemble(PathBuf::from(r"C:\"), &parsed, names, 42);
        tree.reproject(Metric::Bytes, false, true);
        assert_eq!(tree.allocated(0), 8192 + 4096);
        let child_names: Vec<&str> = tree.children(0).map(|id| tree.name(id)).collect();
        assert!(child_names.contains(&"top.bin"), "{child_names:?}");
        assert!(child_names.contains(&"folder"), "{child_names:?}");
        assert!(!child_names.contains(&"TOP~1.BIN"), "{child_names:?}");
        let folder_id = tree
            .children(0)
            .find(|&id| tree.name(id) == "folder")
            .unwrap_or_else(|| panic!("folder node"));
        assert_eq!(tree.allocated(folder_id), 4096);
        let deep = tree
            .children(folder_id)
            .next()
            .unwrap_or_else(|| panic!("deep node"));
        assert_eq!(tree.name(deep), "deep.bin");
    }

    /// Whole-drive MFT scan: needs elevation and a real NTFS volume.
    /// Ignored by default; run elevated with --ignored to exercise it.
    #[test]
    #[ignore = "needs elevation and a real NTFS drive"]
    fn whole_drive_scan_when_elevated() {
        let root = Path::new(r"C:\");
        let progress = Arc::new(ScanProgress::new());
        let options = ScanOptions::default();
        match try_scan_drive(root, &options, &progress) {
            Ok(Some(tree)) => {
                assert!(tree.len() > 100, "nodes: {}", tree.len());
                assert!(tree.allocated(0) > 0);
            }
            Ok(None) => eprintln!("not eligible (not elevated or not NTFS); skipped"),
            Err(error) => panic!("MFT scan failed: {error}"),
        }
    }
}
