//! Junk file rules for loose junk files in user data folders.
//!
//! - [`EXTENSION_PATTERNS`] lists the 16 junk file name patterns.
//! - [`EXCLUDE_PATTERNS`] lists paths that are never scanned, plus the fixed
//!   `*./` and `*../` patterns.
//! - Files whose last **access** time is within [`RECENT_WINDOW`] (24 hours)
//!   are skipped.
//! - Reparse points are never followed.
//!
//! Pergo applies the extension, exclude, and 24-hour access rules, but scans
//! only fixed safe roots (`%LOCALAPPDATA%`, `%APPDATA%`,
//! `%LOCALAPPDATA%\..\LocalLow`, and `%PROGRAMDATA%`) and stops at
//! [`MAX_DEPTH`] directory levels so the Caches scan stays fast. Whole-drive
//! scans and drive-root Check Disk fragments are intentionally not used.
//! Already-covered cache and temp roots are skipped so no file is listed by
//! two groups.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Default junk file name patterns.
pub const EXTENSION_PATTERNS: &[&str] = &[
    "*.tmp",
    "*.temp",
    "*.old",
    "*.gid",
    "*.fts",
    "*.$$$",
    "*.---",
    "*.??$",
    "*.___",
    "*.~mp",
    "*._mp",
    "*.$db",
    "*.db$",
    "*.dmp",
    "thumbs.db",
    "*.??~",
];

/// Default exclude patterns.
pub const EXCLUDE_PATTERNS: &[&str] = &[
    "*/sendto/",
    "*/i386/",
    "*/resources/themes/",
    "*/temporary internet files/",
    "*/application data/aim/",
    "*/system32/usmt/",
    "*/system32/dtclog/",
    "*/norton antivirus/quarantine/",
    "*/temp/incredimail/",
    "%CommonProgramFiles%/",
    "%ProgramFiles%/uninstall information/",
    "%windir%/security/",
    "?:/recycle?/",
    "?:/_restore/",
    "?:/system volume information/",
    "*/system32/catroot2/",
    "*/symantec shared/virusdefs/",
    "*/paprport/data/",
    "*/chaos32/",
    "*/microsoft/money/webcache/",
    "*/microsoft/office/data/",
    "*/microsoft publisher/pagewiz/",
    "*/application data/microsoft/",
    "?:/$recycle*/",
    "*.~enc",
    "%windir%/twain_32/",
    "%CommonProgramFiles(x86)%/",
    "%ProgramFiles(x86)%/uninstall information/",
    // Always exclude the current-folder and parent-folder names.
    "*./",
    "*../",
];

/// Window after the last access during which a file is treated as recent.
pub const RECENT_WINDOW: Duration = Duration::from_hours(24);

/// Maximum directory depth below each safe root. Deeper folders are skipped
/// so the Caches tab scan stays fast.
pub const MAX_DEPTH: usize = 3;

/// Junk file matching rules.
#[derive(Clone, Debug)]
pub struct JunkRules {
    /// Lowercased `*.ext` suffixes, dot included, matched on the name tail.
    extension_suffixes: Vec<String>,
    /// Lowercased whole-name patterns without wildcards (e.g. `thumbs.db`).
    extension_names: Vec<String>,
    /// Patterns containing `?` (e.g. `*.??$`), matched with the wildcard
    /// matcher. Their literal characters are caseless, so the file name
    /// needs no lowering for them.
    extension_wildcards: Vec<String>,
    exclude_patterns: Vec<String>,
    /// Skip files changed within [`Self::recent_window`].
    pub ignore_recent: bool,
    /// Age window for [`Self::ignore_recent`].
    pub recent_window: Duration,
}

impl JunkRules {
    /// Build the default rules. Environment variables in exclude patterns are
    /// expanded with `lookup` so tests do not depend on the host environment.
    pub fn defaults(lookup: &dyn Fn(&str) -> Option<PathBuf>) -> Self {
        // Classify each pattern once so the per-file check below never
        // allocates: most patterns are plain `*.ext` suffixes.
        let mut extension_suffixes = Vec::new();
        let mut extension_names = Vec::new();
        let mut extension_wildcards = Vec::new();
        for pattern in EXTENSION_PATTERNS {
            let pattern = pattern.to_ascii_lowercase();
            if let Some(rest) = pattern.strip_prefix("*.")
                && !rest.contains(['*', '?'])
            {
                extension_suffixes.push(format!(".{rest}"));
            } else if !pattern.contains(['*', '?']) {
                extension_names.push(pattern);
            } else {
                extension_wildcards.push(pattern);
            }
        }
        Self {
            extension_suffixes,
            extension_names,
            extension_wildcards,
            exclude_patterns: EXCLUDE_PATTERNS
                .iter()
                .map(|p| expand_pattern(p, lookup))
                .collect(),
            ignore_recent: true,
            recent_window: RECENT_WINDOW,
        }
    }

    /// True when the file name matches a junk extension pattern. Compares
    /// bytes in place (ASCII case-insensitive, like the previous
    /// lowercased wildcard match) so the scan allocates nothing per file.
    pub fn matches_extension(&self, file_name: &str) -> bool {
        let bytes = file_name.as_bytes();
        self.extension_suffixes.iter().any(|suffix| {
            bytes.len() >= suffix.len()
                && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
        }) || self
            .extension_names
            .iter()
            .any(|name| bytes.eq_ignore_ascii_case(name.as_bytes()))
            || self
                .extension_wildcards
                .iter()
                .any(|pattern| wildcard_match(pattern, file_name))
    }

    /// True when `path` or one of its parent folders matches an exclude
    /// pattern. Set `is_dir` when checking a folder before descending into it.
    pub fn is_excluded(&self, path: &Path, is_dir: bool) -> bool {
        is_excluded_by(&self.exclude_patterns, path, is_dir)
    }

    /// Fast folder check used while walking. Only slash-terminated exclude
    /// patterns can match a folder path here.
    pub fn is_excluded_dir(&self, dir: &Path) -> bool {
        is_excluded_dir_by(&self.exclude_patterns, dir)
    }

    /// True when `last_access` is within the recent window relative to `now`.
    /// The boundary counts as recent. A future or unreadable timestamp is
    /// treated as recent.
    pub fn is_recent(&self, last_access: SystemTime, now: SystemTime) -> bool {
        match now.duration_since(last_access) {
            Ok(age) => age <= self.recent_window,
            Err(_) => true,
        }
    }

    /// True when a file should be included in the junk scan. The 24-hour
    /// threshold is compared with the file's last access time.
    pub fn allows(&self, path: &Path, last_access: Option<SystemTime>, now: SystemTime) -> bool {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        if !self.matches_extension(name) || self.is_excluded(path, false) {
            return false;
        }
        if self.ignore_recent {
            let Some(last_access) = last_access else {
                return false;
            };
            if self.is_recent(last_access, now) {
                return false;
            }
        }
        true
    }
}

/// Files found by [`scan_roots`].
#[derive(Clone, Debug, Default)]
pub struct JunkScan {
    /// Matched files, sorted by normalized path.
    pub paths: Vec<PathBuf>,
    /// Total bytes of the matched files.
    pub size: u64,
    /// Number of matched files.
    pub files: usize,
}

/// Safe fixed roots for the extension scan. Whole drives, `%SystemRoot%`,
/// `%ProgramFiles%`, and `%USERPROFILE%` itself are never included.
pub fn safe_roots(lookup: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(local) = lookup("LOCALAPPDATA") {
        roots.push(local);
    }
    if let Some(roaming) = lookup("APPDATA") {
        roots.push(roaming);
    }
    if let Some(profile) = lookup("USERPROFILE") {
        roots.push(profile.join("AppData").join("LocalLow"));
    }
    if let Some(program_data) = lookup("PROGRAMDATA") {
        roots.push(program_data);
    }
    let mut seen = HashSet::new();
    roots.retain(|root| is_safe_root(root) && seen.insert(normalize_path(root)));
    roots
}

fn is_safe_root(root: &Path) -> bool {
    if !root.is_absolute() || root.parent().is_none() {
        return false;
    }
    let normalized = normalize_path(root);
    let mut parts = normalized.split('/');
    let _drive = parts.next();
    let first = parts.next().unwrap_or_default();
    // Never scan a drive root, the Windows folder, or Program Files.
    if first.is_empty()
        || first == "windows"
        || first == "program files"
        || first == "program files (x86)"
    {
        return false;
    }
    // Only application-data folders and ProgramData are allowed. This keeps
    // a bare user profile (Documents, Desktop, Downloads) out of the scan.
    let tail = normalized.trim_end_matches('/');
    tail.ends_with("/appdata/local")
        || tail.ends_with("/appdata/roaming")
        || tail.ends_with("/appdata/locallow")
        || tail.contains("/appdata/local/")
        || tail.contains("/appdata/roaming/")
        || tail.contains("/appdata/locallow/")
        || tail.ends_with("/programdata")
        || tail.contains("/programdata/")
}

/// Walk `(dir, depth)` pairs with the [`scan_roots`] rules, returning each
/// match as `(path, size)`. Used for one fan-out task at a time.
fn scan_stack(
    initial: Vec<(PathBuf, usize)>,
    rules: &JunkRules,
    now: SystemTime,
    covered: &[String],
) -> Vec<(PathBuf, u64)> {
    let mut stack = initial;
    let mut out = Vec::new();
    while let Some((dir, depth)) = stack.pop() {
        if is_covered(&dir, covered) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_reparse_point(&meta) {
                continue;
            }
            if meta.is_dir() {
                if depth < MAX_DEPTH && !rules.is_excluded_dir(&path) {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let last_access = meta.accessed().ok();
            if !rules.allows(&path, last_access, now) {
                continue;
            }
            out.push((path, meta.len()));
        }
    }
    out
}

/// Fan out over the top-level child folders of each safe root. Returns the
/// child-folder tasks plus any matching files directly inside a root. A
/// child folder is a task at depth 1, exactly as the sequential walk pushes
/// it from a root at depth 0.
fn fan_out_roots(
    roots: &[PathBuf],
    rules: &JunkRules,
    now: SystemTime,
    covered: &[String],
) -> (Vec<PathBuf>, Vec<(PathBuf, u64)>) {
    let mut tasks = Vec::new();
    let mut root_files = Vec::new();
    let mut seen_roots = HashSet::new();
    for root in roots {
        if !is_safe_root(root) || !seen_roots.insert(normalize_path(root)) {
            continue;
        }
        if is_covered(root, covered) {
            continue;
        }
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_reparse_point(&meta) {
                continue;
            }
            if meta.is_dir() {
                // The root is depth 0, so this folder would be pushed at
                // depth 1 while 0 < MAX_DEPTH.
                if !rules.is_excluded_dir(&path) {
                    tasks.push(path);
                }
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let last_access = meta.accessed().ok();
            if !rules.allows(&path, last_access, now) {
                continue;
            }
            root_files.push((path, meta.len()));
        }
    }
    (tasks, root_files)
}

/// Scan `roots` for files that match `rules`, skipping `covered` roots that
/// another junk group already owns. Symlinks, junctions, and reparse points
/// are never followed. Directories below [`MAX_DEPTH`] levels under a root are
/// not visited.
pub fn scan_roots(
    roots: &[PathBuf],
    rules: &JunkRules,
    now: SystemTime,
    covered: &[PathBuf],
) -> JunkScan {
    let covered: Vec<String> = covered
        .iter()
        .map(|path| with_trailing_slash(&normalize_path(path)))
        .collect();
    // Parallel path: fan out to top-level child folders when there are at
    // least two tasks. Each task starts at depth 1, as in the walk below.
    let (tasks, mut found_files) = fan_out_roots(roots, rules, now, &covered);
    if tasks.len() >= 2 {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let workers = std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .min(8)
            .min(tasks.len());
        if workers >= 2 {
            let next = AtomicUsize::new(0);
            let parts = std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(workers);
                for _ in 0..workers {
                    handles.push(scope.spawn(|| {
                        let mut found = Vec::new();
                        loop {
                            let index = next.fetch_add(1, Ordering::Relaxed);
                            if index >= tasks.len() {
                                break;
                            }
                            found.extend(scan_stack(
                                vec![(tasks[index].clone(), 1usize)],
                                rules,
                                now,
                                &covered,
                            ));
                        }
                        found
                    }));
                }
                let mut all = Vec::new();
                for handle in handles {
                    if let Ok(part) = handle.join() {
                        all.extend(part);
                    }
                }
                all
            });
            found_files.extend(parts);
            found_files.sort_by_key(|(path, _size)| normalize_path(path));
            found_files.dedup_by(|a, b| normalize_path(&a.0) == normalize_path(&b.0));
            return JunkScan {
                size: found_files.iter().map(|(_path, size)| *size).sum(),
                files: found_files.len(),
                paths: found_files.into_iter().map(|(path, _size)| path).collect(),
            };
        }
    }
    let mut seen_files = HashSet::new();
    let mut seen_roots = HashSet::new();
    let mut stack = Vec::new();
    for root in roots {
        if is_safe_root(root) && seen_roots.insert(normalize_path(root)) {
            stack.push((root.clone(), 0usize));
        }
    }
    let mut out = JunkScan::default();
    while let Some((dir, depth)) = stack.pop() {
        if is_covered(&dir, &covered) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if is_reparse_point(&meta) {
                continue;
            }
            if meta.is_dir() {
                if depth < MAX_DEPTH && !rules.is_excluded_dir(&path) {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let last_access = meta.accessed().ok();
            if !rules.allows(&path, last_access, now) {
                continue;
            }
            if !seen_files.insert(normalize_path(&path)) {
                continue;
            }
            out.size += meta.len();
            out.files += 1;
            out.paths.push(path);
        }
    }
    out.paths.sort_by_key(|path| normalize_path(path));
    out
}

fn is_covered(dir: &Path, covered: &[String]) -> bool {
    let normalized = with_trailing_slash(&normalize_path(dir));
    covered
        .iter()
        .any(|root| normalized == *root || normalized.starts_with(root))
}

fn is_reparse_point(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn expand_pattern(pattern: &str, lookup: &dyn Fn(&str) -> Option<PathBuf>) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return normalize_text(&out);
        };
        let name = &after[..end];
        if !name.is_empty()
            && let Some(value) = lookup(name)
        {
            out.push_str(
                value
                    .to_string_lossy()
                    .replace('\\', "/")
                    .trim_end_matches('/'),
            );
        } else {
            out.push('%');
            out.push_str(name);
            out.push('%');
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    normalize_text(&out)
}

fn is_excluded_by(patterns: &[String], path: &Path, is_dir: bool) -> bool {
    if is_dir {
        return is_excluded_dir_by(patterns, path);
    }
    let full = normalize_path(path);
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(normalize_text);
    // Build the normalized folder chain once so each slash-terminated pattern
    // does not re-walk and re-normalize the same parents.
    let mut dirs = Vec::new();
    let mut current = path.parent();
    while let Some(dir) = current {
        let text = normalize_path(dir);
        if !text.is_empty() {
            dirs.push(with_trailing_slash(&text));
        }
        current = dir.parent();
    }
    for pattern in patterns {
        if pattern.ends_with('/') {
            if dirs.iter().any(|dir| wildcard_match(pattern, dir)) {
                return true;
            }
        } else if wildcard_match(pattern, &full)
            || name
                .as_deref()
                .is_some_and(|name| wildcard_match(pattern, name))
        {
            return true;
        }
    }
    false
}

fn is_excluded_dir_by(patterns: &[String], dir: &Path) -> bool {
    let full = with_trailing_slash(&normalize_path(dir));
    patterns
        .iter()
        .any(|pattern| pattern.ends_with('/') && wildcard_match(pattern, &full))
}

fn with_trailing_slash(text: &str) -> String {
    if text.ends_with('/') {
        text.to_string()
    } else {
        format!("{text}/")
    }
}

fn normalize_text(text: &str) -> String {
    let lower = text.replace('\\', "/").to_ascii_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut prev_slash = false;
    for ch in lower.chars() {
        if ch == '/' {
            if prev_slash {
                continue;
            }
            prev_slash = true;
        } else {
            prev_slash = false;
        }
        out.push(ch);
    }
    out
}

fn normalize_path(path: &Path) -> String {
    let mut text = normalize_text(&path.to_string_lossy());
    while text.len() > 3 && text.ends_with('/') {
        text.pop();
    }
    text
}

/// Case-insensitive wildcard match for already-normalized lowercase text.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.as_bytes();
    let text = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star = None;
    let mut mark = 0usize;
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == b'?' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == b'*' {
            star = Some(pi);
            pi += 1;
            mark = ti;
        } else if let Some(star_pos) = star {
            pi = star_pos + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == b'*' {
        pi += 1;
    }
    pi == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::io::Write;
    use std::time::UNIX_EPOCH;

    fn fake_env(name: &str) -> Option<PathBuf> {
        match name.to_ascii_lowercase().as_str() {
            "localappdata" => Some(PathBuf::from("C:\\Users\\Me\\AppData\\Local")),
            "appdata" => Some(PathBuf::from("C:\\Users\\Me\\AppData\\Roaming")),
            "userprofile" => Some(PathBuf::from("C:\\Users\\Me")),
            "programdata" => Some(PathBuf::from("C:\\ProgramData")),
            "windir" => Some(PathBuf::from("C:\\Windows")),
            "programfiles" => Some(PathBuf::from("C:\\Program Files")),
            "programfiles(x86)" => Some(PathBuf::from("C:\\Program Files (x86)")),
            "commonprogramfiles" => Some(PathBuf::from("C:\\Program Files\\Common Files")),
            "commonprogramfiles(x86)" => {
                Some(PathBuf::from("C:\\Program Files (x86)\\Common Files"))
            }
            _ => None,
        }
    }

    fn temp_root(label: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("pergo-junk-rules-{}-{label}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert!(fs::create_dir_all(&root).is_ok());
        root
    }

    fn write_file(path: &Path, age: Duration) {
        if let Some(parent) = path.parent() {
            assert!(fs::create_dir_all(parent).is_ok());
        }
        let Ok(mut file) = File::create(path) else {
            panic!("create fixture {}", path.display());
        };
        assert!(file.write_all(b"junk").is_ok());
        let now = SystemTime::now();
        let stamp = now.checked_sub(age).unwrap_or(UNIX_EPOCH);
        let times = fs::FileTimes::new().set_accessed(stamp).set_modified(stamp);
        assert!(file.set_times(times).is_ok());
    }

    #[test]
    fn matches_all_extension_patterns() {
        let rules = JunkRules::defaults(&fake_env);
        for name in [
            "a.tmp",
            "a.TEMP",
            "a.old",
            "a.gid",
            "a.fts",
            "a.$$$",
            "a.---",
            "a.xy$",
            "a.___",
            "a.~mp",
            "a._mp",
            "a.$db",
            "a.db$",
            "a.dmp",
            "Thumbs.DB",
            "a.xy~",
        ] {
            assert!(rules.matches_extension(name), "did not match {name}");
        }
        for name in [
            "a.tmp.txt",
            "a.chk",
            "thumbs.db.bak",
            "file.tmp.old.bak",
            "a.x$",
        ] {
            assert!(!rules.matches_extension(name), "unexpected match {name}");
        }
        // Edge cases: the `*` in `*.ext` may match empty, `?` patterns are
        // case-insensitive through their caseless literals, and a name with
        // no dot never matches a suffix pattern.
        for name in [".tmp", "a.XY$", "a.XY~", "x.TMP"] {
            assert!(rules.matches_extension(name), "did not match {name}");
        }
        for name in ["tmp", "a.x~", "thumbsXdb"] {
            assert!(!rules.matches_extension(name), "unexpected match {name}");
        }
    }

    #[test]
    fn excludes_default_paths_and_env_patterns() {
        let rules = JunkRules::defaults(&fake_env);
        for path in [
            "C:\\Users\\Me\\AppData\\Roaming\\Microsoft\\Windows\\SendTo\\a.tmp",
            "C:\\$Recycle.Bin\\a.tmp",
            "C:\\System Volume Information\\a.tmp",
            "C:\\Windows\\security\\a.tmp",
            "C:\\Program Files\\Uninstall Information\\a.tmp",
            "C:\\Program Files (x86)\\Common Files\\a.tmp",
            "C:\\Windows\\twain_32\\a.tmp",
            "C:\\Users\\Me\\AppData\\Local\\a.~enc",
            "C:\\Users\\Me\\AppData\\Local\\Bad.\\a.tmp",
            "C:\\Users\\Me\\AppData\\Local\\Bad..\\a.tmp",
        ] {
            assert!(
                rules.is_excluded(Path::new(path), false),
                "not excluded: {path}"
            );
        }
        assert!(!rules.is_excluded(
            Path::new("C:\\Users\\Me\\AppData\\Local\\App\\cache.tmp"),
            false
        ));
    }

    #[test]
    fn skips_excluded_directories_before_descending() {
        let rules = JunkRules::defaults(&fake_env);
        assert!(rules.is_excluded(
            Path::new("C:\\Users\\Me\\AppData\\Roaming\\Microsoft\\Windows\\SendTo"),
            true
        ));
        assert!(rules.is_excluded_dir(Path::new(
            "C:\\Users\\Me\\AppData\\Roaming\\Microsoft\\Windows\\SendTo"
        )));
        assert!(!rules.is_excluded(Path::new("C:\\Users\\Me\\AppData\\Local\\App"), true));
        assert!(!rules.is_excluded_dir(Path::new("C:\\Users\\Me\\AppData\\Local\\App")));
    }

    #[test]
    fn safe_roots_cover_user_data_and_never_a_drive_root() {
        let roots = safe_roots(&fake_env);
        assert_eq!(roots.len(), 4);
        for root in &roots {
            assert!(root.is_absolute());
            assert!(root.parent().is_some(), "root must not be a drive root");
        }
        assert!(roots.iter().any(|root| root.ends_with("AppData\\LocalLow")));
    }

    #[test]
    fn scan_respects_extension_exclude_age_and_covered_roots() {
        let root = temp_root("scan");
        let covered = root.join("Covered Cache");
        let older = Duration::from_hours(48);
        let recent = Duration::from_hours(1);
        let old_junk = root.join("keep").join("old.tmp");
        let old_doc = root.join("keep").join("important.txt");
        let new_junk = root.join("keep").join("new.tmp");
        let excluded_junk = root.join("SendTo").join("ignored.tmp");
        let covered_junk = covered.join("covered.tmp");
        let excluded_name = root.join("keep").join("file.~enc");
        let deep_junk = root
            .join("one")
            .join("two")
            .join("three")
            .join("four")
            .join("five")
            .join("six")
            .join("deep.tmp");
        write_file(&old_junk, older);
        write_file(&old_doc, older);
        write_file(&new_junk, recent);
        write_file(&excluded_junk, older);
        write_file(&covered_junk, older);
        write_file(&excluded_name, older);
        write_file(&deep_junk, older);

        let rules = JunkRules::defaults(&fake_env);
        let now = SystemTime::now();
        let found = scan_roots(
            std::slice::from_ref(&root),
            &rules,
            now,
            std::slice::from_ref(&covered),
        );
        assert_eq!(found.files, 1);
        assert_eq!(found.paths, vec![old_junk.clone()]);
        assert_eq!(found.size, 4);

        let mut include_recent = rules.clone();
        include_recent.ignore_recent = false;
        let found = scan_roots(
            std::slice::from_ref(&root),
            &include_recent,
            now,
            std::slice::from_ref(&covered),
        );
        assert_eq!(found.files, 2);
        assert!(found.paths.contains(&new_junk));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_rejects_unsafe_roots() {
        let rules = JunkRules::defaults(&fake_env);
        let found = scan_roots(
            &[
                PathBuf::from("C:\\"),
                PathBuf::from("C:\\Windows"),
                PathBuf::from("C:\\Program Files"),
                PathBuf::from("C:\\Users"),
            ],
            &rules,
            SystemTime::now(),
            &[],
        );
        assert_eq!(found.files, 0);
    }

    #[test]
    fn wildcard_matches_star_and_question_marks() {
        assert!(wildcard_match("*.??$", "file.xy$"));
        assert!(!wildcard_match("*.??$", "file.x$"));
        assert!(!wildcard_match("*.??$", "file.xyz$"));
        assert!(wildcard_match("?:/$recycle*/", "c:/$recycle.bin/"));
        assert!(wildcard_match("*/sendto/", "c:/users/me/sendto/"));
        assert!(wildcard_match("*./", "c:/users/me/appdata/local/bad./"));
        assert!(wildcard_match("*../", "c:/users/me/appdata/local/bad../"));
    }

    #[test]
    fn recent_window_matches_last_access_rule() {
        let rules = JunkRules::defaults(&fake_env);
        let now = SystemTime::now();
        let path = Path::new("C:\\Users\\Me\\AppData\\Local\\App\\cache.tmp");
        assert!(!rules.allows(path, Some(now), now));
        assert!(!rules.allows(path, None, now));
        let boundary = now.checked_sub(RECENT_WINDOW);
        assert!(boundary.is_some());
        if let Some(boundary) = boundary {
            assert!(!rules.allows(path, Some(boundary), now));
        }
        let older = now.checked_sub(RECENT_WINDOW + Duration::from_secs(1));
        assert!(older.is_some());
        if let Some(older) = older {
            assert!(rules.allows(path, Some(older), now));
        }
        let future = now.checked_add(Duration::from_secs(60));
        if let Some(future) = future {
            assert!(!rules.allows(path, Some(future), now));
        }
        let mut no_age_rule = rules;
        no_age_rule.ignore_recent = false;
        assert!(no_age_rule.allows(path, Some(now), now));
    }
}
