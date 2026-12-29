//! Zero Write and Trim: clean free space on local drives.
//!
//! Hard disks get a zero write: one temporary file fills free space with zeros
//! for one to three passes. SSDs and supported flash drives get Trim, which
//! sends Trim or UNMAP hints and writes no data. Flash drives without Trim
//! support get no action, and SSDs never get zero-written.

use crate::base::model::{DriveKind, FreeSpaceDrive, FreeSpaceMethod, FreeSpaceTarget};
use crate::base::util;
use std::fs::OpenOptions;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{Duration, Instant};

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const CHUNK_BYTES: usize = 1024 * 1024;
const LOG_EVERY_BYTES: u64 = 256 * 1024 * 1024;
const MEASURE_BYTES: u64 = 256 * 1024 * 1024;
const INTERNAL_HDD_BYTES_PER_SEC: u64 = 80 * 1024 * 1024;
const REMOVABLE_HDD_BYTES_PER_SEC: u64 = 30 * 1024 * 1024;

/// Free space left on a hard disk after a zero write.
pub const KEEP_FREE_BYTES: u64 = 32 * 1024 * 1024;
/// First zero-write pass count.
pub const MIN_PASSES: u8 = 1;
/// Last zero-write pass count.
pub const MAX_PASSES: u8 = 3;
/// Default zero-write pass count.
pub const DEFAULT_PASSES: u8 = 1;

/// True for local drives whose free space this tool can handle: fixed disks
/// and removable drives such as USB sticks and external drives.
fn supports_free_space_drive(drive_type: u32) -> bool {
    matches!(drive_type, DRIVE_FIXED | DRIVE_REMOVABLE)
}

/// Keep a pass count in the range the page allows.
pub fn clamp_passes(passes: u8) -> u8 {
    passes.clamp(MIN_PASSES, MAX_PASSES)
}

/// Human label for a pass count, such as `1 pass` or `3 passes`.
pub fn passes_label(passes: u8) -> String {
    let passes = clamp_passes(passes);
    if passes == 1 {
        "1 pass".to_string()
    } else {
        format!("{passes} passes")
    }
}

/// Free space written by a zero write, after keeping 32 MB free.
pub fn writable_bytes(free_bytes: u64) -> u64 {
    free_bytes.saturating_sub(KEEP_FREE_BYTES)
}

/// Estimated sequential write speed for a hard disk in bytes per second.
fn write_speed_bytes_per_sec(removable: bool) -> u64 {
    if removable {
        REMOVABLE_HDD_BYTES_PER_SEC
    } else {
        INTERNAL_HDD_BYTES_PER_SEC
    }
}

/// Estimated zero-write time in seconds for one drive. Sequential drives add
/// their estimates together.
pub fn estimate_write_seconds(free_bytes: u64, removable: bool, passes: u8) -> u64 {
    let bytes = u128::from(writable_bytes(free_bytes)) * u128::from(clamp_passes(passes));
    let speed = u128::from(write_speed_bytes_per_sec(removable));
    let seconds = bytes.div_ceil(speed);
    u64::try_from(seconds).unwrap_or(u64::MAX)
}

/// Short duration such as `under 1 min`, `12 min`, `1 h 30 min`, or `2 d`.
pub fn format_duration(seconds: u64) -> String {
    if seconds < 60 {
        return "under 1 min".to_string();
    }
    let minutes = seconds.div_ceil(60);
    if minutes < 60 {
        return format!("{minutes} min");
    }
    if minutes < 24 * 60 {
        let hours = minutes / 60;
        let rest = minutes % 60;
        return if rest == 0 {
            format!("{hours} h")
        } else {
            format!("{hours} h {rest} min")
        };
    }
    let days = minutes / (24 * 60);
    let hours = (minutes % (24 * 60)) / 60;
    if hours == 0 {
        format!("{days} d")
    } else {
        format!("{days} d {hours} h")
    }
}

/// Estimate time left from bytes written since `elapsed` started. Returns
/// `None` until at least 256 MB is written, so the first sample is meaningful.
fn estimate_remaining_seconds(remaining: u64, written: u64, elapsed: Duration) -> Option<u64> {
    let elapsed_secs = elapsed.as_secs_f64();
    if written < MEASURE_BYTES || elapsed_secs <= 0.0 {
        return None;
    }
    let speed = written as f64 / elapsed_secs;
    if !speed.is_finite() || speed <= 0.0 {
        return None;
    }
    let seconds = (remaining as f64 / speed).ceil();
    if seconds.is_finite() && seconds >= 0.0 {
        u64::try_from(seconds as u128).ok()
    } else {
        None
    }
}

/// Label measured write speed in MB/s.
fn format_speed(written: u64, elapsed: Duration) -> String {
    let secs = elapsed.as_secs_f64();
    if secs <= 0.0 {
        return "unknown speed".to_string();
    }
    let mib = written as f64 / secs / (1024.0 * 1024.0);
    format!("{mib:.0} MB/s")
}

fn classify_drive(seek_penalty: Option<bool>) -> DriveKind {
    match seek_penalty {
        Some(true) => DriveKind::Hdd,
        Some(false) => DriveKind::SolidState,
        None => DriveKind::Unknown,
    }
}

fn file_system_supports_trim(name: &str) -> bool {
    name.eq_ignore_ascii_case("NTFS") || name.eq_ignore_ascii_case("ReFS")
}

fn trim_supported(trim_enabled: bool, file_system: Option<&str>) -> bool {
    trim_enabled && file_system.is_some_and(file_system_supports_trim)
}

/// Method for one drive, or `None` when the drive cannot be selected.
pub fn method_for(drive: &FreeSpaceDrive, passes: u8) -> Option<FreeSpaceMethod> {
    match drive.kind {
        DriveKind::Hdd => Some(FreeSpaceMethod::ZeroWrite {
            passes: clamp_passes(passes),
        }),
        DriveKind::SolidState | DriveKind::Unknown if drive.trim_supported => {
            Some(FreeSpaceMethod::Trim)
        }
        DriveKind::SolidState | DriveKind::Unknown => None,
    }
}

struct VolumeProbe {
    seek_penalty: Option<bool>,
    trim_enabled: bool,
    file_system: Option<String>,
}

fn probe_volume(root: &str) -> VolumeProbe {
    let file_system = volume_file_system(root);
    let Some(handle) = open_volume(root) else {
        return VolumeProbe {
            seek_penalty: None,
            trim_enabled: false,
            file_system,
        };
    };
    let seek =
        query_device_property::<windows::Win32::System::Ioctl::DEVICE_SEEK_PENALTY_DESCRIPTOR>(
            handle,
            windows::Win32::System::Ioctl::StorageDeviceSeekPenaltyProperty,
        )
        .map(|descriptor| descriptor.IncursSeekPenalty);
    let trim_enabled =
        query_device_property::<windows::Win32::System::Ioctl::DEVICE_TRIM_DESCRIPTOR>(
            handle,
            windows::Win32::System::Ioctl::StorageDeviceTrimProperty,
        )
        .is_some_and(|descriptor| descriptor.TrimEnabled);
    #[allow(unsafe_code)]
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(handle);
    }
    VolumeProbe {
        seek_penalty: seek,
        trim_enabled,
        file_system,
    }
}

fn open_volume(root: &str) -> Option<windows::Win32::Foundation::HANDLE> {
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    let device = format!("\\\\.\\{}", root.trim_end_matches('\\'));
    let wide = util::wide(&device);
    #[allow(unsafe_code)]
    unsafe {
        CreateFileW(
            windows::core::PCWSTR(wide.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()
    }
}

fn volume_file_system(root: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::GetVolumeInformationW;
    let wide = util::wide(root);
    let mut name = [0u16; 32];
    let ok = {
        #[allow(unsafe_code)]
        unsafe {
            GetVolumeInformationW(
                windows::core::PCWSTR(wide.as_ptr()),
                None,
                None,
                None,
                None,
                Some(&mut name),
            )
            .is_ok()
        }
    };
    if !ok {
        return None;
    }
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    Some(String::from_utf16_lossy(&name[..end]))
}

fn query_device_property<T: Default>(
    handle: windows::Win32::Foundation::HANDLE,
    property: windows::Win32::System::Ioctl::STORAGE_PROPERTY_ID,
) -> Option<T> {
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::Win32::System::Ioctl::{
        IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_PROPERTY_QUERY,
    };
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: property,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut value = T::default();
    let mut returned = 0u32;
    let ok = {
        #[allow(unsafe_code)]
        unsafe {
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some(std::ptr::from_ref(&query).cast()),
                std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                Some(std::ptr::from_mut(&mut value).cast()),
                std::mem::size_of::<T>() as u32,
                Some(&raw mut returned),
                None,
            )
            .is_ok()
        }
    };
    ok.then_some(value)
}

/// Free space in bytes for `root`, as reported by Windows.
fn free_bytes(root: &str) -> Option<u64> {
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
        return None;
    }
    Some(if total_free > 0 {
        total_free
    } else {
        free_available
    })
}

/// List local drives, including removable and external drives, with free
/// space, drive type, method, and Trim support.
pub fn drives() -> Vec<FreeSpaceDrive> {
    let mut out = Vec::new();
    for letter in util::drive_letters() {
        let root = format!("{letter}:\\");
        let wide = util::wide(&root);
        let drive_type = {
            #[allow(unsafe_code)]
            unsafe {
                windows::Win32::Storage::FileSystem::GetDriveTypeW(windows::core::PCWSTR(
                    wide.as_ptr(),
                ))
            }
        };
        if !supports_free_space_drive(drive_type) {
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
        let removable = drive_type == DRIVE_REMOVABLE;
        let probe = probe_volume(&root);
        let kind = classify_drive(probe.seek_penalty);
        let trim_supported = trim_supported(probe.trim_enabled, probe.file_system.as_deref());
        out.push(FreeSpaceDrive {
            root,
            free_bytes: if total_free > 0 {
                total_free
            } else {
                free_available
            },
            total_bytes: total,
            removable,
            kind,
            trim_supported,
            selected: false,
        });
    }
    out
}

/// Run the selected actions in order. Returns the free-space bytes processed
/// by zero writes and the number of failed actions.
pub fn run_targets(targets: &[FreeSpaceTarget], out: &mut dyn FnMut(String)) -> (u64, usize) {
    let mut processed = 0u64;
    let mut errors = 0usize;
    let zeros = vec![0u8; CHUNK_BYTES];
    for target in targets {
        if crate::base::cancel::is_cancelled() {
            break;
        }
        match target.method {
            FreeSpaceMethod::ZeroWrite { passes } => {
                let (bytes, failed) =
                    zero_write(&target.root, target.removable, passes, &zeros, out);
                processed += bytes;
                errors += usize::from(failed);
            }
            FreeSpaceMethod::Trim => {
                errors += usize::from(!trim_volume(&target.root, out));
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    (processed, errors)
}

fn zero_write(
    root: &str,
    removable: bool,
    passes: u8,
    zeros: &[u8],
    out: &mut dyn FnMut(String),
) -> (u64, bool) {
    let passes = clamp_passes(passes);
    let Some(free) = free_bytes(root) else {
        out(format!("    FAIL could not read free space on {root}"));
        return (0, true);
    };
    let limit = writable_bytes(free);
    if limit == 0 {
        out(format!(
            "    FAIL {root} has less than {} free. Nothing to zero write.",
            util::format_bytes(KEEP_FREE_BYTES)
        ));
        return (0, true);
    }
    let estimate = estimate_write_seconds(free, removable, passes);
    out(format!(
        "Zero writing {} on {root} · {} · estimated {}...",
        util::format_bytes(limit),
        passes_label(passes),
        format_duration(estimate)
    ));
    let temp = Path::new(root).join(format!("pergo_zero_write_{}.tmp", std::process::id()));
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&temp);
    let mut file = match file {
        Ok(file) => file,
        Err(e) => {
            out(format!("    FAIL {}: {e}", temp.display()));
            return (0, true);
        }
    };
    let started = Instant::now();
    let mut measured = false;
    let mut free_done = 0u64;
    let mut failed = false;
    let mut cancelled = false;
    for pass in 0..usize::from(passes) {
        if pass > 0
            && let Err(e) = file.seek(SeekFrom::Start(0))
        {
            out(format!(
                "    FAIL could not rewind {} for pass {}: {e}",
                temp.display(),
                pass + 1
            ));
            failed = true;
            break;
        }
        let mut written = 0u64;
        let mut next_log = LOG_EVERY_BYTES;
        while written < limit {
            if crate::base::cancel::is_cancelled() {
                cancelled = true;
                break;
            }
            let want = (limit - written).min(CHUNK_BYTES as u64) as usize;
            match file.write_all(&zeros[..want]) {
                Ok(()) => {
                    written += want as u64;
                    if pass == 0 {
                        free_done = written;
                    }
                    if written >= next_log {
                        out(format!(
                            "    {} zero written on {root} (pass {}/{passes})",
                            util::format_bytes(written),
                            pass + 1
                        ));
                        next_log += LOG_EVERY_BYTES;
                    }
                    if !measured && written >= MEASURE_BYTES {
                        measured = true;
                        let later_passes = limit.saturating_mul(u64::from(
                            passes.saturating_sub(1).saturating_sub(pass as u8),
                        ));
                        let remaining = limit.saturating_sub(written).saturating_add(later_passes);
                        if let Some(seconds) =
                            estimate_remaining_seconds(remaining, written, started.elapsed())
                        {
                            out(format!(
                                "    Measured {} · estimated {} left on {root}",
                                format_speed(written, started.elapsed()),
                                format_duration(seconds)
                            ));
                        }
                    }
                }
                Err(e) => {
                    out(format!("    FAIL write failed on {root}: {e}"));
                    failed = true;
                    break;
                }
            }
        }
        if cancelled || failed {
            break;
        }
        if pass == 0 {
            free_done = limit;
        }
        if let Err(e) = file.flush().and_then(|()| file.sync_all()) {
            out(format!(
                "    FAIL could not flush pass {} on {root}: {e}",
                pass + 1
            ));
            failed = true;
            break;
        }
        if pass + 1 < usize::from(passes) {
            out(format!("    Pass {}/{passes} done on {root}.", pass + 1));
        }
    }
    let _ = file.flush();
    let _ = file.sync_all();
    drop(file);
    let mut cleanup_failed = false;
    if let Err(e) = std::fs::remove_file(&temp) {
        out(format!("    FAIL could not delete {}: {e}", temp.display()));
        cleanup_failed = true;
    }
    let had_error = failed || cleanup_failed;
    if cancelled {
        out(format!(
            "Stopped zero write on {root} after {}.",
            util::format_bytes(free_done)
        ));
    } else if had_error {
        if free_done > 0 {
            out(format!("Zero write did not finish on {root}."));
        }
    } else {
        out(format!(
            "Zero wrote {} of free space on {root} ({}).",
            util::format_bytes(limit),
            passes_label(passes)
        ));
    }
    (free_done, had_error)
}

fn trim_volume(root: &str, out: &mut dyn FnMut(String)) -> bool {
    if !crate::base::elevate::is_elevated() {
        out(format!(
            "    FAIL Trim on {root} needs administrator rights. Restart Pergo as administrator."
        ));
        return false;
    }
    let Some(letter) = root.chars().next().filter(char::is_ascii_alphabetic) else {
        out(format!(
            "    FAIL could not read the drive letter for {root}."
        ));
        return false;
    };
    out(format!("Trimming free space on {root}..."));
    let command = format!("Optimize-Volume -DriveLetter {letter} -ReTrim -ErrorAction Stop");
    let output = util::hidden_command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &command])
        .output();
    let output = match output {
        Ok(output) => output,
        Err(e) => {
            out(format!(
                "    FAIL could not start PowerShell for Trim on {root}: {e}"
            ));
            return false;
        }
    };
    for line in output_lines(&output.stdout)
        .into_iter()
        .chain(output_lines(&output.stderr))
    {
        out(format!("    {line}"));
    }
    if output.status.success() {
        out(format!("Trim finished on {root}."));
        true
    } else {
        out(format!("    FAIL Trim failed on {root}."));
        false
    }
}

fn output_lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .replace('\0', "")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        KEEP_FREE_BYTES, MAX_PASSES, MIN_PASSES, clamp_passes, classify_drive,
        estimate_remaining_seconds, estimate_write_seconds, file_system_supports_trim,
        format_duration, passes_label, supports_free_space_drive, trim_supported, writable_bytes,
    };
    use crate::base::model::DriveKind;
    use std::time::Duration;

    #[test]
    fn lists_fixed_and_removable_drives_only() {
        const DRIVE_REMOTE: u32 = 4;
        const DRIVE_CDROM: u32 = 5;
        const DRIVE_UNKNOWN: u32 = 0;
        assert!(supports_free_space_drive(2));
        assert!(supports_free_space_drive(3));
        assert!(!supports_free_space_drive(DRIVE_REMOTE));
        assert!(!supports_free_space_drive(DRIVE_CDROM));
        assert!(!supports_free_space_drive(DRIVE_UNKNOWN));
    }

    #[test]
    fn classifies_drives_by_seek_penalty() {
        assert_eq!(classify_drive(Some(true)), DriveKind::Hdd);
        assert_eq!(classify_drive(Some(false)), DriveKind::SolidState);
        assert_eq!(classify_drive(None), DriveKind::Unknown);
    }

    #[test]
    fn trim_needs_ntfs_or_refs() {
        assert!(file_system_supports_trim("NTFS"));
        assert!(file_system_supports_trim("ntfs"));
        assert!(file_system_supports_trim("ReFS"));
        assert!(!file_system_supports_trim("FAT32"));
        assert!(!file_system_supports_trim("exFAT"));
        assert!(trim_supported(true, Some("NTFS")));
        assert!(trim_supported(true, Some("ReFS")));
        assert!(!trim_supported(false, Some("NTFS")));
        assert!(!trim_supported(true, Some("exFAT")));
        assert!(!trim_supported(true, None));
    }

    #[test]
    fn pass_count_stays_in_range() {
        assert_eq!(MIN_PASSES, 1);
        assert_eq!(MAX_PASSES, 3);
        assert_eq!(clamp_passes(0), 1);
        assert_eq!(clamp_passes(1), 1);
        assert_eq!(clamp_passes(2), 2);
        assert_eq!(clamp_passes(3), 3);
        assert_eq!(clamp_passes(9), 3);
        assert_eq!(passes_label(1), "1 pass");
        assert_eq!(passes_label(3), "3 passes");
    }

    #[test]
    fn estimate_keeps_32_mb_free_and_counts_passes() {
        assert_eq!(writable_bytes(KEEP_FREE_BYTES), 0);
        let bytes = KEEP_FREE_BYTES + 900 * 1024 * 1024;
        assert_eq!(estimate_write_seconds(bytes, false, 1), 12);
        assert_eq!(estimate_write_seconds(bytes, false, 3), 34);
        assert_eq!(estimate_write_seconds(bytes, true, 1), 30);
        assert_eq!(estimate_write_seconds(bytes, true, 3), 90);
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(0), "under 1 min");
        assert_eq!(format_duration(59), "under 1 min");
        assert_eq!(format_duration(60), "1 min");
        assert_eq!(format_duration(3600), "1 h");
        assert_eq!(format_duration(5400), "1 h 30 min");
        assert_eq!(format_duration(90_000), "1 d 1 h");
    }

    #[test]
    fn refreshes_estimate_after_first_sample() {
        let remaining = 900 * 1024 * 1024;
        assert_eq!(
            estimate_remaining_seconds(remaining, 128 * 1024 * 1024, Duration::from_secs(2)),
            None
        );
        assert_eq!(
            estimate_remaining_seconds(remaining, 256 * 1024 * 1024, Duration::from_secs(4)),
            Some(15)
        );
        assert_eq!(
            estimate_remaining_seconds(remaining, 256 * 1024 * 1024, Duration::ZERO),
            None
        );
    }
}
