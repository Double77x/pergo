//! Small helpers shared by the app: formatting, paths, and shell actions.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// FNV-1a 64-bit hash of `bytes` (used for cache keys and names).
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Human-readable size such as `12.3 MB`.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Format an integer with comma thousands separators: `273279` -> `273,279`.
pub fn format_thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Format a count with comma thousands separators.
pub fn format_count(value: usize) -> String {
    format_thousands(value as u64)
}

/// Format a 0.0..=1.0 fraction as a whole percent, such as `42%`.
pub fn format_percent(fraction: f32) -> String {
    format!("{:.0}%", (fraction * 100.0).clamp(0.0, 100.0))
}

/// Estimated completion fraction (0.0..0.99) for a step or item that has
/// been running for `elapsed_ms`, given its expected duration from history.
/// Without history this falls back to [`indeterminate_fraction`]. The result
/// approaches but never reaches 1.0 — completion is reported by the task
/// finishing, not by the estimate.
pub fn estimated_fraction(elapsed_ms: u64, expected_ms: Option<u64>) -> f32 {
    let Some(expected) = expected_ms.filter(|e| *e > 0) else {
        return indeterminate_fraction(elapsed_ms);
    };
    let t = elapsed_ms as f32 / expected as f32;
    if t < 1.0 {
        (0.9 * t).clamp(0.0, 0.99)
    } else {
        (0.9 + 0.09 * (1.0 - (-(t - 1.0)).exp())).clamp(0.0, 0.99)
    }
}

/// Activity fraction for a task with no duration history: a monotonic creep
/// that starts at 0.08, slows down over time, and stays below 0.30. Honest
/// about being unknown — it shows the task is alive without moving backwards
/// or inventing a percentage.
pub fn indeterminate_fraction(elapsed_ms: u64) -> f32 {
    let elapsed = elapsed_ms as f32;
    0.08 + 0.22 * (1.0 - (-elapsed / 4000.0).exp())
}

/// Byte index of `needle` in `haystack`, ASCII-case-insensitively, without
/// allocating a lowercased copy of either string.
pub fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() {
        return Some(0);
    }
    if n.len() > h.len() {
        return None;
    }
    (0..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

/// Case-insensitive (ASCII) ordering without allocating lowercased copies.
/// Equivalent to comparing `a.to_ascii_lowercase()` with `b`'s.
pub fn cmp_ascii_lowercase(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes()
        .map(|c| c.to_ascii_lowercase())
        .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
}

/// UTC date and time such as `2026-12-26 14:45`.
pub fn timestamp_label(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400) as i64;
    let rem = epoch_secs % 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        rem / 3600,
        (rem % 3600) / 60
    )
}

/// UTC date only, such as `2026-12-26`.
pub fn epoch_date_label(epoch_secs: u64) -> String {
    timestamp_label(epoch_secs)
        .split(' ')
        .next()
        .unwrap_or_default()
        .to_string()
}

/// Normalize a date from ISO (`YYYY-MM-DD...`), compact (`YYYYMMDD` or
/// `YYYYMMDDHHMMSS`), `DD/MM/YYYY`, `MM/DD/YYYY`, `YYYY/MM/DD`, or
/// `YYYY.MM.DD` to `YYYY-MM-DD`.
pub fn normalize_date(raw: &str) -> Option<String> {
    let token = raw
        .trim()
        .split(|c: char| c.is_whitespace() || c == 'T')
        .next()?
        .trim();
    let digits = token.bytes().take_while(u8::is_ascii_digit).count();
    if digits >= 8 {
        let head = token.get(0..8)?;
        let (Ok(year), Ok(month), Ok(day)) = (
            head.get(0..4)?.parse::<i32>(),
            head.get(4..6)?.parse::<u32>(),
            head.get(6..8)?.parse::<u32>(),
        ) else {
            return None;
        };
        return format_date(year, month, day);
    }
    if token.len() >= 10
        && token.as_bytes().get(4) == Some(&b'-')
        && let (Ok(year), Ok(month), Ok(day)) = (
            token.get(0..4)?.parse::<i32>(),
            token.get(5..7)?.parse::<u32>(),
            token.get(8..10)?.parse::<u32>(),
        )
    {
        return format_date(year, month, day);
    }
    let sep = if token.contains('/') {
        '/'
    } else if token.contains('-') {
        '-'
    } else if token.contains('.') {
        '.'
    } else {
        return None;
    };
    let parts: Vec<&str> = token.split(sep).collect();
    if parts.len() != 3 {
        return None;
    }
    let (a, b, c) = (
        parts[0].parse::<u32>().ok()?,
        parts[1].parse::<u32>().ok()?,
        parts[2].parse::<u32>().ok()?,
    );
    if parts[0].len() == 4 {
        return format_date(i32::try_from(a).ok()?, b, c);
    }
    let (day, month) = if a > 12 {
        (a, b)
    } else if b > 12 {
        (b, a)
    } else {
        (a, b)
    };
    format_date(i32::try_from(c).ok()?, month, day)
}

/// Validate a date and format it as `YYYY-MM-DD`.
pub fn format_date(year: i32, month: u32, day: u32) -> Option<String> {
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    }
}

/// Format a stored date as `YYYY-MM-DD`. Returns an empty string when the
/// text is not a known date.
pub fn date_label(raw: &str) -> String {
    normalize_date(raw).unwrap_or_default()
}

/// Replace characters that are not safe in a file name.
pub fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let trimmed = cleaned.trim_matches(|c| c == '.' || c == '_');
    if trimmed.is_empty() {
        "item".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Read a string field from an executable's version resource, such as
/// `CompanyName` or `FileDescription`.
pub fn file_version_string(path: &str, field: &str) -> Option<String> {
    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
        };
        use windows::core::PCWSTR;
        let path_w = wide(path);
        let size = {
            #[allow(unsafe_code)]
            unsafe {
                GetFileVersionInfoSizeW(PCWSTR(path_w.as_ptr()), None)
            }
        };
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        let loaded = {
            #[allow(unsafe_code)]
            unsafe {
                GetFileVersionInfoW(
                    PCWSTR(path_w.as_ptr()),
                    None,
                    size,
                    data.as_mut_ptr().cast(),
                )
                .is_ok()
            }
        };
        if !loaded {
            return None;
        }
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let query = wide("\\VarFileInfo\\Translation");
        let got = {
            #[allow(unsafe_code)]
            unsafe {
                VerQueryValueW(
                    data.as_ptr().cast(),
                    PCWSTR(query.as_ptr()),
                    &raw mut ptr,
                    &raw mut len,
                )
                .as_bool()
            }
        };
        let (lang, codepage) = if got && len >= 4 && !ptr.is_null() {
            let pair = {
                #[allow(unsafe_code)]
                unsafe {
                    std::slice::from_raw_parts(ptr.cast::<u16>(), 2)
                }
            };
            (pair[0], pair[1])
        } else {
            (0x0409, 0x04b0)
        };
        let query = wide(&format!(
            "\\StringFileInfo\\{lang:04x}{codepage:04x}\\{field}"
        ));
        let got = {
            #[allow(unsafe_code)]
            unsafe {
                VerQueryValueW(
                    data.as_ptr().cast(),
                    PCWSTR(query.as_ptr()),
                    &raw mut ptr,
                    &raw mut len,
                )
                .as_bool()
            }
        };
        if !got || ptr.is_null() || len == 0 {
            return None;
        }
        let units = {
            #[allow(unsafe_code)]
            unsafe {
                std::slice::from_raw_parts(ptr.cast::<u16>(), len as usize)
            }
        };
        let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
        let text = String::from_utf16_lossy(&units[..end]);
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = (path, field);
        None
    }
}

/// Drive letters of the mounted Windows drives, for example `['A', 'C']`.
pub fn drive_letters() -> Vec<char> {
    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::GetLogicalDrives;
        let mask = {
            #[allow(unsafe_code)]
            unsafe {
                GetLogicalDrives()
            }
        };
        (0..26u8)
            .filter(|bit| mask & (1u32 << u32::from(*bit)) != 0)
            .map(|bit| char::from(b'A' + bit))
            .collect()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Return `path` with its Windows drive letter replaced by `drive`, keeping
/// the rest of the path. Returns `None` when `path` has no drive prefix such
/// as `D:\`.
pub fn with_drive(path: &Path, drive: char) -> Option<PathBuf> {
    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
    {
        let mut out = String::with_capacity(text.len());
        out.push(drive.to_ascii_uppercase());
        out.push(':');
        out.push_str(&text[2..]);
        Some(PathBuf::from(out))
    } else {
        None
    }
}

/// Find the first usable copy of `path`: the recorded path first, then the
/// same path with each drive letter in `drives`. Use this when the recorded
/// install path may name a drive whose letter changed after installation.
pub fn find_across_drives(
    path: &Path,
    drives: &[char],
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if exists(path) {
        return Some(path.to_path_buf());
    }
    drives.iter().find_map(|&drive| {
        let candidate = with_drive(path, drive)?;
        exists(&candidate).then_some(candidate)
    })
}

/// Expand `%NAME%` environment variables inside a path.
pub fn expand_env(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push('%');
            out.push_str(after);
            return out;
        };
        let name = &after[..end];
        if !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '(' | ')'))
            && let Ok(value) = std::env::var(name)
        {
            out.push_str(&value);
        } else {
            out.push('%');
            out.push_str(name);
            out.push('%');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Byte and file count of a directory tree, ignoring links and unreadable
/// entries. Top-level child folders are walked in parallel.
pub fn dir_stats(root: &Path) -> (u64, usize) {
    dir_stats_inner(root, false)
}

/// Byte and file count of a directory tree, also counting empty folders.
/// Links and unreadable entries are ignored; the root folder itself is not
/// counted.
pub fn dir_stats_with_empty(root: &Path) -> (u64, usize) {
    dir_stats_inner(root, true)
}

/// Walk one subtree whose root counts as a non-root folder for empty-folder
/// purposes. Returns `(bytes, files)`, where `files` also includes empty
/// folders when `count_empty` is set.
fn walk_subtree(root: &Path, count_empty: bool) -> (u64, usize) {
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut empty_dirs = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut children = 0usize;
        for entry in entries.flatten() {
            children += 1;
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file()
                && let Ok(meta) = entry.metadata()
            {
                bytes += meta.len();
                files += 1;
            }
        }
        if count_empty && children == 0 {
            empty_dirs += 1;
        }
    }
    (bytes, files + empty_dirs)
}

fn dir_stats_inner(root: &Path, count_empty: bool) -> (u64, usize) {
    use rayon::prelude::*;

    // Read the root once: count its files here and collect child folders.
    let Ok(entries) = std::fs::read_dir(root) else {
        return (0, 0);
    };
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut child_dirs: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            child_dirs.push(entry.path());
        } else if ft.is_file()
            && let Ok(meta) = entry.metadata()
        {
            bytes += meta.len();
            files += 1;
        }
    }

    if child_dirs.len() < 2 {
        for dir in &child_dirs {
            let (sub_bytes, sub_files) = walk_subtree(dir, count_empty);
            bytes += sub_bytes;
            files += sub_files;
        }
        return (bytes, files);
    }

    // Fan out over the top-level child folders. Each subtree root counts as
    // a non-root folder, matching the sequential walk. Rayon shares one
    // worker pool across nested callers, such as junk groups scanning at the
    // same time.
    let (sub_bytes, sub_files) = child_dirs
        .par_iter()
        .map(|dir| walk_subtree(dir, count_empty))
        .reduce(|| (0u64, 0usize), |a, b| (a.0 + b.0, a.1 + b.1));
    bytes += sub_bytes;
    files += sub_files;
    (bytes, files)
}

/// Byte and file count of several directory trees in one shared parallel
/// walk, calling `on_root_done(index, stats)` as each tree completes, in
/// completion order. Counting rules match [`dir_stats`]: symlinks and
/// unreadable entries are skipped. Every tree runs as tasks in one shared
/// Rayon scope, so a large tree cannot strand idle workers while small trees
/// wait behind it.
pub fn dir_stats_many<F>(roots: &[PathBuf], on_root_done: F)
where
    F: Fn(usize, (u64, usize)) + Sync + Send,
{
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    if roots.is_empty() {
        return;
    }
    let totals: Vec<(AtomicU64, AtomicUsize)> = roots
        .iter()
        .map(|_| (AtomicU64::new(0), AtomicUsize::new(0)))
        .collect();
    // Folders queued or being walked per root; a root is done at zero.
    let root_pending: Vec<AtomicUsize> = roots.iter().map(|_| AtomicUsize::new(1)).collect();
    rayon::in_place_scope(|scope| {
        for (index, root) in roots.iter().enumerate() {
            let dir = root.clone();
            let totals = &totals;
            let root_pending = &root_pending;
            let on_root_done = &on_root_done;
            scope.spawn(move |scope| {
                count_root_dir(scope, index, &dir, totals, root_pending, on_root_done);
            });
        }
    });
}

/// Count one directory of a [`dir_stats_many`] root and spawn its child
/// folders as rayon tasks. Totals batch per directory, then the root callback
/// runs when its last folder finishes.
fn count_root_dir<'scope, F>(
    scope: &rayon::Scope<'scope>,
    index: usize,
    dir: &Path,
    totals: &'scope [(std::sync::atomic::AtomicU64, std::sync::atomic::AtomicUsize)],
    root_pending: &'scope [std::sync::atomic::AtomicUsize],
    on_root_done: &'scope F,
) where
    F: Fn(usize, (u64, usize)) + Sync + Send,
{
    use std::sync::atomic::Ordering;
    let (mut dir_bytes, mut dir_files) = (0u64, 0usize);
    if let Ok(entries) = std::fs::read_dir(dir) {
        let mut children = Vec::new();
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                children.push(entry.path());
            } else if ft.is_file()
                && let Ok(meta) = entry.metadata()
            {
                dir_bytes += meta.len();
                dir_files += 1;
            }
        }
        for child in children {
            root_pending[index].fetch_add(1, Ordering::AcqRel);
            scope.spawn(move |scope| {
                count_root_dir(scope, index, &child, totals, root_pending, on_root_done);
            });
        }
    }
    totals[index].0.fetch_add(dir_bytes, Ordering::Relaxed);
    totals[index].1.fetch_add(dir_files, Ordering::Relaxed);
    if root_pending[index].fetch_sub(1, Ordering::AcqRel) == 1 {
        on_root_done(
            index,
            (
                totals[index].0.load(Ordering::Acquire),
                totals[index].1.load(Ordering::Acquire),
            ),
        );
    }
}

/// Case-insensitive `*` and `?` wildcard match for file names.
pub fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star = None::<usize>;
    let mut mark = 0usize;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Expand a path that may contain `*` or `?` in one or more components.
pub fn expand_glob(pattern: &Path) -> Vec<PathBuf> {
    let mut current = vec![PathBuf::new()];
    let mut absolute = false;
    for (idx, comp) in pattern.components().enumerate() {
        let text = comp.as_os_str().to_string_lossy();
        if idx == 0 && text == "/" {
            absolute = true;
            current = vec![PathBuf::from("/")];
            continue;
        }
        let has_wildcard = text.contains('*') || text.contains('?');
        if !has_wildcard {
            for base in &mut current {
                base.push(text.as_ref());
            }
            continue;
        }
        let mut next = Vec::new();
        for base in &current {
            let search = if base.as_os_str().is_empty() {
                Path::new(".")
            } else {
                base.as_path()
            };
            let Ok(entries) = std::fs::read_dir(search) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if wildcard_match(&text, &name) {
                    next.push(entry.path());
                }
            }
        }
        current = next;
    }
    let _ = absolute;
    current
}

/// UTF-16 with trailing NUL, for Windows API calls.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Command builder that never shows a console window.
pub fn hidden_command(program: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = Command::new(program);
        c.creation_flags(CREATE_NO_WINDOW);
        c
    }
    #[cfg(not(windows))]
    {
        Command::new(program)
    }
}

/// Run a command hidden and wait for it. Returns an error with stderr text.
pub fn run_hidden(program: &str, args: &[&str]) -> Result<(), String> {
    let output = hidden_command(program)
        .args(args)
        .output()
        .map_err(|e| format!("could not start {program}: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if detail.is_empty() {
            Err(format!(
                "{program} failed with exit code {}",
                output.status.code().unwrap_or(-1)
            ))
        } else {
            Err(detail)
        }
    }
}

/// Parse a Windows command line into the executable and its arguments.
pub fn parse_command_line(cmd: &str) -> (String, Vec<String>) {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"')
        && let Some(end) = rest.find('"')
    {
        return (
            rest[..end].to_string(),
            split_command_args(&rest[end + 1..]),
        );
    }
    let lower = cmd.to_ascii_lowercase();
    if let Some(pos) = lower.find(".exe") {
        let end = pos + 4;
        return (
            cmd[..end].trim().to_string(),
            split_command_args(&cmd[end..]),
        );
    }
    let mut parts = split_command_args(cmd);
    if parts.is_empty() {
        return (cmd.to_string(), Vec::new());
    }
    let exe = parts.remove(0);
    (exe, parts)
}

fn split_command_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for ch in text.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Start a command line detached, without waiting for it to finish.
pub fn spawn_command_line(cmd: &str) -> Result<(), String> {
    let (exe, args) = parse_command_line(cmd);
    if exe.is_empty() {
        return Err("the command is empty".to_string());
    }
    match hidden_command(&exe).args(&args).spawn() {
        Ok(_) => Ok(()),
        Err(_) => hidden_command("cmd.exe")
            .args(["/C", cmd])
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("could not start {cmd}: {e}")),
    }
}

/// Open a folder in File Explorer.
pub fn open_folder(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("The folder does not exist: {}", path.display()));
    }
    hidden_command("explorer.exe")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open the folder: {e}"))
}

/// Explorer switch that selects `path` in its containing folder.
fn reveal_switch(path: &Path) -> String {
    format!("/select,{}", path.display())
}

/// Open a folder in Explorer with the file selected.
///
/// Explorer parses everything after `/select,` as the raw path and splits
/// on spaces, so the argv quoting `Command` adds around a spaced path
/// (`"/select,C:\a b\f.txt"`) makes it fall back to the Documents folder.
/// `raw_arg` puts the switch on the command line verbatim instead, exactly
/// like a hand-typed `explorer /select,path`.
pub fn reveal_file(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("The file does not exist: {}", path.display()));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        hidden_command("explorer.exe")
            .raw_arg(reveal_switch(path))
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("could not open Explorer: {e}"))
    }
    #[cfg(not(windows))]
    {
        hidden_command("explorer.exe")
            .arg(reveal_switch(path))
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("could not open Explorer: {e}"))
    }
}

/// Open a file or URI with the default Windows handler.
///
/// Call this only from a background thread. `ShellExecuteW` can pump Windows
/// messages and re-enter the window handler, which aborts GPUI in debug
/// builds.
pub fn shell_open(target: &str, params: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::PCWSTR;
        let op = wide("open");
        let file = wide(target);
        let p = wide(params);
        let res = {
            #[allow(unsafe_code)]
            unsafe {
                ShellExecuteW(
                    None,
                    PCWSTR(op.as_ptr()),
                    PCWSTR(file.as_ptr()),
                    PCWSTR(p.as_ptr()),
                    PCWSTR(std::ptr::null()),
                    SW_SHOWNORMAL,
                )
            }
        };
        if res.0 as isize > 32 {
            Ok(())
        } else {
            Err(format!("Windows could not open {target}"))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (target, params);
        Err("Shell open is only supported on Windows".to_string())
    }
}

/// Open a file or URI with the default Windows handler on a background thread
/// so the UI thread never runs the shell call.
pub fn shell_open_async(target: &str, params: &str) {
    let target = target.to_string();
    let params = params.to_string();
    std::thread::spawn(move || {
        let _ = shell_open(&target, &params);
    });
}

/// Move a file or folder to the Recycle Bin. Falls back to permanent delete
/// when the shell cannot handle the path.
pub fn recycle_path(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::{
            FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
            SHFILEOPSTRUCTW, SHFileOperationW,
        };
        use windows::core::PCWSTR;
        let mut wide_path: Vec<u16> = path.as_os_str().encode_wide().collect();
        wide_path.push(0);
        wide_path.push(0);
        let flags =
            (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0) as u16;
        let mut op = SHFILEOPSTRUCTW {
            hwnd: HWND::default(),
            wFunc: FO_DELETE,
            pFrom: PCWSTR(wide_path.as_ptr()),
            fFlags: flags,
            ..Default::default()
        };
        let res = {
            #[allow(unsafe_code)]
            unsafe {
                SHFileOperationW(&raw mut op)
            }
        };
        if res == 0 && !op.fAnyOperationsAborted.as_bool() {
            return Ok(());
        }
    }
    delete_path_permanent(path)
}

/// Move a file or folder to the Recycle Bin, returning an error when the
/// shell operation fails. Unlike [`recycle_path`], this never falls back
/// to permanent delete, so callers that recycle user-marked items can
/// promise that nothing is destroyed when recycling fails.
/// Path spelling for shell file operations: the shell namespace
/// rejects `\\?\` verbatim prefixes (error 124), which canonicalized
/// paths carry, so strip them (with `\\?\UNC\` becoming `\\`).
#[cfg(windows)]
fn shell_path(path: &Path) -> std::path::PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return std::path::PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return std::path::PathBuf::from(rest);
    }
    path.to_path_buf()
}

pub fn recycle_only(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::{
            FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT,
            SHFILEOPSTRUCTW, SHFileOperationW,
        };
        use windows::core::PCWSTR;
        let target = shell_path(path);
        let mut wide_path: Vec<u16> = target.as_os_str().encode_wide().collect();
        wide_path.push(0);
        wide_path.push(0);
        let flags =
            (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0) as u16;
        let mut op = SHFILEOPSTRUCTW {
            hwnd: HWND::default(),
            wFunc: FO_DELETE,
            pFrom: PCWSTR(wide_path.as_ptr()),
            fFlags: flags,
            ..Default::default()
        };
        let res = {
            #[allow(unsafe_code)]
            unsafe {
                SHFileOperationW(&raw mut op)
            }
        };
        if res == 0 && !op.fAnyOperationsAborted.as_bool() {
            return Ok(());
        }
        let detail = if res != 0 {
            std::io::Error::from_raw_os_error(res).to_string()
        } else {
            "the shell operation was cancelled".to_string()
        };
        return Err(format!("could not recycle {} ({detail})", path.display()));
    }
    #[allow(unreachable_code)]
    Err(format!(
        "recycling is not available on this platform: {}",
        path.display()
    ))
}

#[allow(clippy::permissions_set_readonly_false)]
fn clear_readonly(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    let mut perms = meta.permissions();
    if perms.readonly() {
        perms.set_readonly(false);
        std::fs::set_permissions(path, perms)?;
    }
    if meta.is_dir() && !meta.file_type().is_symlink() {
        for entry in std::fs::read_dir(path)? {
            clear_readonly(&entry?.path())?;
        }
    }
    Ok(())
}

/// Delete one entry (file, symlink, or folder tree) sequentially,
/// clearing read-only attributes and retrying once on failure. This
/// is the per-worker unit of [`delete_path_permanent`].
fn delete_entry_sequential(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("could not delete {}: {e}", path.display()))?;
    let remove = || {
        if meta.file_type().is_symlink() {
            // A directory symlink/junction removes as a link, never
            // by descending into its target.
            std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))
        } else if meta.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        }
    };
    match remove() {
        Ok(()) => Ok(()),
        Err(first) => {
            if clear_readonly(path).is_ok() && remove().is_ok() {
                return Ok(());
            }
            Err(format!("could not delete {}: {first}", path.display()))
        }
    }
}

/// Delete a file or folder without using the Recycle Bin.
///
/// Folder contents are deleted in parallel: the tree is expanded to
/// a frontier of at least a few tasks per worker (descending
/// single-child chains so one huge subfolder still splits), then
/// workers pull tasks and delete each subtree sequentially.
/// `remove_dir_all` on a huge cache (the npx exec cache can hold a
/// hundred thousand files) is syscall-bound, so this is several
/// times faster on multicore machines. Symlinks are removed as
/// links, never followed. Deletion stops between tasks when the
/// cooperative cancel flag is set, returning `Err("stopped")`.
pub fn delete_path_permanent(path: &Path) -> Result<(), String> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) => return Err(format!("could not delete {}: {e}", path.display())),
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return delete_entry_sequential(path);
    }
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(16);
    let Ok(entries) = std::fs::read_dir(path) else {
        return delete_entry_sequential(path);
    };
    let mut tasks: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    if workers <= 1 || tasks.len() < 2 {
        for task in &tasks {
            if crate::base::cancel::is_cancelled() {
                return Err("stopped".to_string());
            }
            delete_entry_sequential(task)?;
        }
        return std::fs::remove_dir(path)
            .map_err(|e| format!("could not delete {}: {e}", path.display()));
    }
    // Expand the frontier: replace a real directory task with its
    // children until there are enough tasks to keep every worker
    // busy, or expansion stops making progress. Bounded so the
    // expansion itself never walks a huge tree.
    let target = workers.saturating_mul(8);
    // Directories replaced by their children during expansion: they
    // are empty once the workers finish and are removed below,
    // deepest first (expansion order is parent-before-child).
    let mut expanded_dirs: Vec<PathBuf> = Vec::new();
    let mut expansions = 0usize;
    while tasks.len() < target && expansions < 256 {
        let Some(position) = tasks.iter().position(|task| {
            !crate::base::cancel::is_cancelled()
                && std::fs::symlink_metadata(task)
                    .is_ok_and(|meta| meta.is_dir() && !meta.file_type().is_symlink())
        }) else {
            break;
        };
        let dir = tasks.remove(position);
        if let Ok(children) = std::fs::read_dir(&dir) {
            let children: Vec<PathBuf> = children.flatten().map(|entry| entry.path()).collect();
            if children.is_empty() {
                tasks.push(dir);
                break;
            }
            expansions += 1;
            expanded_dirs.push(dir);
            tasks.extend(children);
        } else {
            tasks.push(dir);
            break;
        }
    }
    let next = AtomicUsize::new(0);
    let failures: Mutex<Vec<String>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..workers.min(tasks.len().max(1)) {
            scope.spawn(|| {
                loop {
                    if crate::base::cancel::is_cancelled() {
                        if let Ok(mut failed) = failures.lock() {
                            failed.push("stopped".to_string());
                        }
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(task) = tasks.get(index) else {
                        break;
                    };
                    if let Err(error) = delete_entry_sequential(task)
                        && let Ok(mut failed) = failures.lock()
                    {
                        failed.push(error);
                    }
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap_or_default();
    if failures.iter().any(|failure| failure == "stopped") {
        return Err("stopped".to_string());
    }
    if let Some(first) = failures.into_iter().next() {
        return Err(first);
    }
    for dir in expanded_dirs.iter().rev() {
        std::fs::remove_dir(dir).map_err(|e| format!("could not delete {}: {e}", dir.display()))?;
    }
    std::fs::remove_dir(path).map_err(|e| format!("could not delete {}: {e}", path.display()))
}

/// Total size in bytes and item count in the Windows Recycle Bin.
pub fn recycle_bin_stats() -> (u64, usize) {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
        use windows::core::PCWSTR;
        let mut info = SHQUERYRBINFO {
            cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        let res = {
            #[allow(unsafe_code)]
            unsafe {
                SHQueryRecycleBinW(PCWSTR(std::ptr::null()), &raw mut info)
            }
        };
        if res.is_ok() {
            let size = u64::try_from(info.i64Size).unwrap_or(0);
            let count = usize::try_from(info.i64NumItems).unwrap_or(0);
            (size, count)
        } else {
            (0, 0)
        }
    }
    #[cfg(not(windows))]
    {
        (0, 0)
    }
}

/// Empty the Windows Recycle Bin without dialogs or sound.
pub fn empty_recycle_bin() -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::SHEmptyRecycleBinW;
        use windows::core::PCWSTR;
        let res = {
            #[allow(unsafe_code)]
            unsafe {
                SHEmptyRecycleBinW(None, PCWSTR(std::ptr::null()), 0x7)
            }
        };
        res.map_err(|e| e.message())
    }
    #[cfg(not(windows))]
    {
        Err("The Recycle Bin is only available on Windows".to_string())
    }
}

/// Read an environment variable as a path, or `None` when empty.
pub fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Create a temporary file next to `dest` for an atomic write.
///
/// Write to the returned file, then call [`commit_atomic_file`] to replace
/// `dest`. The temporary file sits in the same folder so the final rename
/// stays on one drive.
pub fn atomic_temp_file(dest: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    let mut temp_name = match dest.file_name() {
        Some(name) => name.to_owned(),
        None => std::ffi::OsString::from("file"),
    };
    temp_name.push(format!(".tmp-{}", std::process::id()));
    let temp = dest.with_file_name(temp_name);
    let file = std::fs::File::create(&temp)?;
    Ok((temp, file))
}

/// Replace `dest` with the temporary file from [`atomic_temp_file`].
///
/// The temporary file is removed (best effort) when the rename fails, so a
/// failed write leaves the old file in place and no stray temporary file.
pub fn commit_atomic_file(temp: &Path, dest: &Path) -> std::io::Result<()> {
    match std::fs::rename(temp, dest) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(temp);
            Err(error)
        }
    }
}

/// Write `value` as JSON to `dest` through a temporary file, creating the
/// parent folder. Returns `false` and keeps the old file when the write fails.
pub fn write_json_atomic<T: serde::Serialize>(dest: &Path, value: &T) -> bool {
    write_json_file(dest, |writer| serde_json::to_writer(writer, value).is_ok())
}

/// Write `value` as pretty JSON to `dest` through a temporary file. See
/// [`write_json_atomic`].
pub fn write_json_atomic_pretty<T: serde::Serialize>(dest: &Path, value: &T) -> bool {
    write_json_file(dest, |writer| {
        serde_json::to_writer_pretty(writer, value).is_ok()
    })
}

fn write_json_file(dest: &Path, write: impl FnOnce(std::fs::File) -> bool) -> bool {
    if let Some(dir) = dest.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok((temp, writer)) = atomic_temp_file(dest) else {
        return false;
    };
    if !write(writer) {
        let _ = std::fs::remove_file(&temp);
        return false;
    }
    commit_atomic_file(&temp, dest).is_ok()
}

/// Split an argument text into tokens with Windows-style double quotes.
/// Whitespace separates tokens; `"..."` keeps spaces; `\"` is a literal
/// quote. Control characters and unbalanced quotes are errors.
pub fn split_args(text: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut has_token = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_control() {
            return Err("Arguments cannot contain control characters.".to_string());
        }
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            '\\' if chars.peek() == Some(&'"') => {
                chars.next();
                current.push('"');
                has_token = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    args.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            c => {
                current.push(c);
                has_token = true;
            }
        }
    }
    if in_quotes {
        return Err("Arguments have an unbalanced quote.".to_string());
    }
    if has_token {
        args.push(current);
    }
    Ok(args)
}

/// Join argument tokens back into the text form [`split_args`] accepts.
pub fn join_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty() || arg.chars().any(|c| c.is_whitespace() || c == '"') {
                format!("\"{}\"", arg.replace('"', "\\\""))
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn shell_path_strips_verbatim_prefixes() {
        assert_eq!(
            shell_path(Path::new(r"\\?\C:\Users\Dan\file.txt")),
            PathBuf::from(r"C:\Users\Dan\file.txt")
        );
        assert_eq!(
            shell_path(Path::new(r"\\?\UNC\server\share\file.txt")),
            PathBuf::from(r"\\server\share\file.txt")
        );
        assert_eq!(
            shell_path(Path::new(r"C:\plain\file.txt")),
            PathBuf::from(r"C:\plain\file.txt")
        );
    }

    #[test]
    fn delete_path_permanent_removes_a_wide_tree() {
        let _guard = crate::base::cancel::TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::base::cancel::reset();
        let base = std::env::temp_dir().join(format!("pergo-delete-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        // Wide tree like the npx exec cache: many top-level folders,
        // each with nested files, plus one loose file at the top.
        for index in 0..24 {
            let dir = base.join(format!("entry-{index}")).join("nested");
            assert!(std::fs::create_dir_all(&dir).is_ok());
            assert!(std::fs::write(dir.join("payload.bin"), b"payload").is_ok());
            assert!(std::fs::write(base.join(format!("entry-{index}/top.txt")), b"top").is_ok());
        }
        assert!(std::fs::write(base.join("loose.bin"), b"loose").is_ok());
        let result = delete_path_permanent(&base);
        assert!(matches!(result, Ok(())), "{result:?}");
        assert!(!base.exists());
        let _ = std::fs::remove_dir_all(&base);
        crate::base::cancel::reset();
    }

    #[cfg(windows)]
    #[test]
    fn recycle_only_errors_without_deleting_for_missing_paths() {
        let missing = Path::new(r"C:\pergo-test-definitely-absent-7f3a9\file.bin");
        assert!(recycle_only(missing).is_err());
    }

    #[test]
    fn estimates_progress_from_expected_duration() {
        assert_eq!(estimated_fraction(0, Some(100_000)), 0.0);
        assert!((estimated_fraction(50_000, Some(100_000)) - 0.45).abs() < 0.001);
        assert!((estimated_fraction(100_000, Some(100_000)) - 0.9).abs() < 0.001);
        let over = estimated_fraction(400_000, Some(100_000));
        assert!(over > 0.9 && over <= 0.99);
        assert_eq!(
            estimated_fraction(10_000, Some(0)),
            indeterminate_fraction(10_000)
        );
    }

    #[test]
    fn indeterminate_fraction_creeps_forward() {
        assert!((indeterminate_fraction(0) - 0.08).abs() < 0.001);
        let mut last = indeterminate_fraction(0);
        for ms in (500..=60_000).step_by(500) {
            let now = indeterminate_fraction(ms);
            if ms <= 30_000 {
                assert!(now > last, "fraction did not advance at {ms} ms");
            } else {
                assert!(now >= last, "fraction went backwards at {ms} ms");
            }
            assert!(now < 0.30);
            last = now;
        }
        assert!(indeterminate_fraction(60_000) < 0.30);
        assert!((estimated_fraction(1500, None) - indeterminate_fraction(1500)).abs() < 0.001);
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn formats_counts_with_commas() {
        assert_eq!(format_thousands(0), "0");
        assert_eq!(format_thousands(999), "999");
        assert_eq!(format_thousands(1000), "1,000");
        assert_eq!(format_thousands(273_279), "273,279");
        assert_eq!(format_thousands(1_234_567), "1,234,567");
        assert_eq!(format_count(12_345), "12,345");
    }

    #[test]
    fn parses_quoted_commands() {
        let (exe, args) = parse_command_line("\"C:\\Program Files\\App\\uninst.exe\" /S /quiet");
        assert_eq!(exe, "C:\\Program Files\\App\\uninst.exe");
        assert_eq!(args, vec!["/S", "/quiet"]);
    }

    #[test]
    fn parses_plain_commands() {
        let (exe, args) = parse_command_line("C:\\App\\uninst.exe /remove");
        assert_eq!(exe, "C:\\App\\uninst.exe");
        assert_eq!(args, vec!["/remove"]);
    }

    #[test]
    fn matches_wildcards() {
        assert!(wildcard_match("thumbcache_*.db", "thumbcache_256.db"));
        assert!(!wildcard_match("thumbcache_*.db", "iconcache_256.db"));
        assert!(wildcard_match("a?c", "abc"));
    }

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize_file_name("Google Chrome"), "Google_Chrome");
        assert_eq!(sanitize_file_name("???"), "item");
    }

    #[test]
    fn labels_timestamps() {
        assert_eq!(timestamp_label(0), "1970-01-01 00:00");
        assert_eq!(timestamp_label(1_793_000_000), "2026-10-26 07:33");
        assert_eq!(epoch_date_label(1_793_000_000), "2026-10-26");
    }

    #[test]
    fn dir_stats_counts_files_and_empty_folders() {
        let base =
            std::env::temp_dir().join(format!("pergo-util-dir-stats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        assert!(std::fs::create_dir_all(base.join("a")).is_ok());
        assert!(std::fs::create_dir_all(base.join("b").join("sub")).is_ok());
        assert!(std::fs::create_dir_all(base.join("empty")).is_ok());
        assert!(std::fs::write(base.join("root.txt"), b"abc").is_ok());
        assert!(std::fs::write(base.join("a").join("one.txt"), b"1234").is_ok());
        assert!(std::fs::write(base.join("b").join("two.txt"), b"12345").is_ok());
        assert!(std::fs::write(base.join("b").join("sub").join("three.txt"), b"123456").is_ok());
        // A symlink, when it can be created, must not change the totals.
        #[cfg(windows)]
        {
            let _ = std::os::windows::fs::symlink_file(
                base.join("root.txt"),
                base.join("a").join("link.txt"),
            );
        }

        let stats = dir_stats(&base);
        let with_empty = dir_stats_with_empty(&base);
        let _ = std::fs::remove_dir_all(&base);

        // 3 + 4 + 5 + 6 bytes in four files, plus one empty folder.
        assert_eq!(stats, (18, 4));
        assert_eq!(with_empty, (18, 5));
    }

    #[test]
    fn dir_stats_many_reports_each_root() {
        let base =
            std::env::temp_dir().join(format!("pergo-util-dir-stats-many-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let first = base.join("first");
        let second = base.join("second");
        assert!(std::fs::create_dir_all(first.join("sub")).is_ok());
        assert!(std::fs::create_dir_all(&second).is_ok());
        assert!(std::fs::write(first.join("one.txt"), b"1234").is_ok());
        assert!(std::fs::write(first.join("sub").join("two.txt"), b"12345").is_ok());
        assert!(std::fs::write(second.join("three.txt"), b"12").is_ok());
        // A missing root reports zero, like `dir_stats`.
        let roots = vec![first, second, base.join("missing")];
        let done = std::sync::Mutex::new(Vec::new());
        dir_stats_many(&roots, |index, stats| {
            done.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((index, stats));
        });
        let mut reported = done
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        reported.sort_by_key(|(index, _)| *index);
        let expected: Vec<(usize, (u64, usize))> = roots
            .iter()
            .enumerate()
            .map(|(index, root)| (index, dir_stats(root)))
            .collect();
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(reported, expected);
        assert_eq!(expected[2].1, (0, 0));
    }

    #[test]
    fn drive_letters_include_the_temp_drive() {
        let temp = std::env::temp_dir();
        let text = temp.to_string_lossy();
        let letter = text.chars().next().unwrap_or('C').to_ascii_uppercase();
        assert!(drive_letters().contains(&letter));
    }

    #[test]
    fn with_drive_replaces_only_a_drive_prefix() {
        assert_eq!(
            with_drive(Path::new(r"D:\Games\App"), 'A'),
            Some(PathBuf::from(r"A:\Games\App"))
        );
        assert_eq!(
            with_drive(Path::new("d:/Games/App"), 'A'),
            Some(PathBuf::from("A:/Games/App"))
        );
        assert_eq!(with_drive(Path::new(r"Games\App"), 'A'), None);
        assert_eq!(with_drive(Path::new(r"\\server\share\App"), 'A'), None);
        assert_eq!(with_drive(Path::new("D:relative"), 'A'), None);
    }

    #[test]
    fn find_across_drives_falls_back_to_another_drive() {
        let base =
            std::env::temp_dir().join(format!("pergo-drive-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("Games [OFFLINE]").join("Cyberpunk 2077");
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let file = dir.join("goggame-1423049311.ico");
        assert!(std::fs::write(&file, b"ico").is_ok());
        let actual = file.to_string_lossy().into_owned();
        let real_drive = actual.chars().next().unwrap_or('C');
        let fake_drive = if real_drive.eq_ignore_ascii_case(&'Z') {
            'Y'
        } else {
            'Z'
        };
        let missing = format!("{fake_drive}{}", &actual[1..]);
        let drives = [real_drive, fake_drive];

        assert_eq!(
            find_across_drives(Path::new(&missing), &drives, Path::is_file),
            Some(PathBuf::from(&actual))
        );
        assert_eq!(
            find_across_drives(Path::new(&actual), &drives, Path::is_file),
            Some(PathBuf::from(&actual))
        );
        let missing_dir = format!("{fake_drive}{}", &dir.to_string_lossy()[1..]);
        assert_eq!(
            find_across_drives(Path::new(&missing_dir), &drives, Path::is_dir),
            Some(dir.clone())
        );
        assert_eq!(
            find_across_drives(Path::new(r"Z:\missing\file.txt"), &drives, Path::is_file),
            None
        );
        assert_eq!(
            find_across_drives(Path::new(r"relative\path"), &drives, Path::is_file),
            None
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn normalizes_dates() {
        assert_eq!(normalize_date("20261224"), Some("2026-12-24".to_string()));
        assert_eq!(
            normalize_date("20261224120000"),
            Some("2026-12-24".to_string())
        );
        assert_eq!(
            normalize_date("2026-12-24T10:11:12Z"),
            Some("2026-12-24".to_string())
        );
        assert_eq!(normalize_date("2026.12.24"), Some("2026-12-24".to_string()));
        assert_eq!(normalize_date("31/02/2026"), None);
        assert_eq!(date_label(" 20261224 "), "2026-12-24");
        assert_eq!(date_label("unknown"), "");
        assert_eq!(date_label("20245126"), "");
        assert_eq!(date_label(""), "");
    }
}

#[cfg(test)]
mod arg_tests {
    use super::{join_args, reveal_switch, split_args};
    use std::path::Path;

    /// Live probe: opens a real Explorer window on a spaced path and
    /// selects the file. Run manually with `--ignored`, then check the
    /// window title is the containing folder (not Documents).
    #[test]
    #[ignore = "opens a real Explorer window"]
    fn reveal_file_live_probe() {
        let dir = std::env::temp_dir().join("pergo reveal probe");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let file = dir.join("hello.txt");
        assert!(std::fs::write(&file, "x").is_ok());
        assert!(super::reveal_file(&file).is_ok());
        // Deliberately no cleanup here: Explorer processes the request
        // asynchronously, and deleting first makes it fall back to a
        // default folder. The caller removes the probe folder afterwards.
    }

    #[test]
    fn reveal_switch_is_verbatim_without_added_quotes() {
        // Explorer splits the raw command line on spaces after `/select,`;
        // any quoting added here reintroduces the Documents fallback.
        assert_eq!(
            reveal_switch(Path::new(r"C:\Users\Dan\13 - Projects\file.txt")),
            r"/select,C:\Users\Dan\13 - Projects\file.txt"
        );
    }

    #[test]
    fn splits_quotes_and_escapes() {
        assert_eq!(
            split_args("--one  --two=\"a b\""),
            Ok(vec!["--one".to_string(), "--two=a b".to_string()])
        );
        assert_eq!(
            split_args(r#"--msg="say \"hi\"""#),
            Ok(vec![r#"--msg=say "hi""#.to_string()])
        );
        assert_eq!(split_args("   "), Ok(Vec::new()));
        assert_eq!(
            split_args("\"\" --x"),
            Ok(vec![String::new(), "--x".to_string()])
        );
        assert!(split_args("--bad \"open").is_err());
        assert!(split_args("--bad\narg").is_err());
    }

    #[test]
    fn joins_arguments_round_trip() {
        let args = vec![
            "--one".to_string(),
            "two words".to_string(),
            "say \"hi\"".to_string(),
        ];
        let text = join_args(&args);
        assert_eq!(split_args(&text), Ok(args));
    }
}
