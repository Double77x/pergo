//! PATH Doctor: audit the effective `PATH` (system hive first, then the
//! user hive, as Windows merges them) for dead, duplicate, empty, and
//! file-not-directory entries, plus executables shadowed by an earlier
//! directory. Fixes remove entries by scan-time index *and* text, back
//! the Environment key up first, preserve the value's registry type
//! (`REG_EXPAND_SZ`), and broadcast the environment change.

use crate::base::util;
use crate::system::backup;
use crate::system::registry::{self, Root, View};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Which Environment hive a finding belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PathHive {
    /// `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment`
    System,
    /// `HKCU\Environment`
    User,
}

impl PathHive {
    /// Display label for the finding row group.
    pub fn label(self) -> &'static str {
        match self {
            PathHive::System => "System PATH",
            PathHive::User => "User PATH",
        }
    }

    fn root(self) -> Root {
        match self {
            PathHive::System => Root::Hklm,
            PathHive::User => Root::Hkcu,
        }
    }

    fn key_path(self) -> &'static str {
        match self {
            PathHive::System => "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment",
            PathHive::User => "Environment",
        }
    }
}

/// What is wrong with one PATH entry.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FindingKind {
    /// Entry is empty (a stray `;;` or a trailing separator).
    Empty,
    /// Expanded folder does not exist.
    Missing,
    /// Expanded folder is a file, not a directory.
    NotDirectory,
    /// Same expanded folder already appears earlier in the effective PATH.
    Duplicate { first_index: usize },
    /// This entry's copy of `program` is shadowed by `winner` (earlier).
    Shadowed { program: String, winner: String },
}

/// One PATH problem at one entry index in one hive. Indexes count `;`
/// segments in the raw value, so they line up with `remove_entries`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Finding {
    /// Hive the entry lives in.
    pub hive: PathHive,
    /// Zero-based `;` segment index in that hive's raw PATH value.
    pub index: usize,
    /// The raw entry text (unexpanded, as stored).
    pub entry: String,
    /// What is wrong with it.
    pub kind: FindingKind,
}

impl Finding {
    /// Short badge label for the GUI row.
    pub fn label(&self) -> &'static str {
        match &self.kind {
            FindingKind::Empty => "Empty",
            FindingKind::Missing => "Missing",
            FindingKind::NotDirectory => "Not a folder",
            FindingKind::Duplicate { .. } => "Duplicate",
            FindingKind::Shadowed { .. } => "Shadowed",
        }
    }

    /// One-line explanation next to the entry.
    pub fn detail(&self) -> String {
        match &self.kind {
            FindingKind::Empty => "Empty segment (stray separator).".to_string(),
            FindingKind::Missing => "This folder does not exist.".to_string(),
            FindingKind::NotDirectory => "This path is a file, not a folder.".to_string(),
            FindingKind::Duplicate { first_index } => {
                if *first_index == usize::MAX {
                    "Also present in the system PATH, which comes first.".to_string()
                } else {
                    format!("Already present earlier (entry {}).", first_index + 1)
                }
            }
            FindingKind::Shadowed { program, winner } => {
                format!("{program} resolves to {winner} first")
            }
        }
    }

    /// True when removing the entry cannot hide a working tool resolves
    /// through it: everything except shadowed entries (removing the
    /// shadowed copy is safe too, but the earlier copy keeps resolving —
    /// still offer it; the winner is named in the detail).
    pub fn is_removable(&self) -> bool {
        true
    }
}

/// Programs whose shadowing matters: the binaries Pergo's managers drive
/// plus the usual developer tools, in probe order.
const WATCH_PROGRAMS: &[&str] = &[
    "winget",
    "scoop",
    "choco",
    "node",
    "npm",
    "npx",
    "pnpm",
    "yarn",
    "bun",
    "deno",
    "python",
    "python3",
    "pip",
    "pipx",
    "uv",
    "cargo",
    "rustc",
    "rustup",
    "go",
    "dotnet",
    "java",
    "git",
    "rg",
    "code",
    "cursor",
    "pwsh",
    "powershell",
];

/// Executable extensions probed per watched program, in `PATHEXT` spirit.
const PROBE_EXTENSIONS: &[&str] = &[".exe", ".cmd", ".bat", ".com"];

/// Normalized form for duplicate comparison: expanded, slash-unified,
/// lowercased, no trailing separator (the inventory convention).
fn normalize_entry(expanded: &str) -> String {
    expanded
        .replace('/', "\\")
        .trim()
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// Analyze one hive's raw entries against filesystem predicates.
/// `expand` and the predicates are injected so tests run without the
/// real registry or disk. Findings come back in index order; shadow
/// findings for an entry follow its other findings.
fn analyze<F>(
    hive: PathHive,
    raw_entries: &[String],
    mut expand: F,
    exists: &dyn Fn(&Path) -> bool,
    is_dir: &dyn Fn(&Path) -> bool,
    has_program: &dyn Fn(&Path, &str) -> bool,
) -> Vec<Finding>
where
    F: FnMut(&str) -> String,
{
    let mut findings = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut expanded_entries: Vec<String> = Vec::with_capacity(raw_entries.len());
    for (index, raw) in raw_entries.iter().enumerate() {
        let expanded = expand(raw);
        expanded_entries.push(expanded.clone());
        let make = |kind: FindingKind| Finding {
            hive,
            index,
            entry: raw.clone(),
            kind,
        };
        if raw.trim().is_empty() {
            findings.push(make(FindingKind::Empty));
            continue;
        }
        let path = Path::new(&expanded);
        if !exists(path) {
            findings.push(make(FindingKind::Missing));
            continue;
        }
        if !is_dir(path) {
            findings.push(make(FindingKind::NotDirectory));
            continue;
        }
        let key = normalize_entry(&expanded);
        if !seen.insert(key) {
            // Record the first index with this normalized form.
            let first = expanded_entries[..index]
                .iter()
                .position(|e| normalize_entry(e) == normalize_entry(&expanded_entries[index]))
                .unwrap_or(index);
            findings.push(make(FindingKind::Duplicate { first_index: first }));
        }
    }
    // Shadow detection runs on the expanded, existing directories only.
    let dirs: Vec<(usize, PathBuf)> = expanded_entries
        .iter()
        .enumerate()
        .filter_map(|(index, expanded)| {
            let path = PathBuf::from(expanded);
            (exists(&path) && is_dir(&path)).then_some((index, path))
        })
        .collect();
    for program in WATCH_PROGRAMS {
        let mut winner: Option<&PathBuf> = None;
        for (index, dir) in &dirs {
            if !has_program(dir, program) {
                continue;
            }
            match winner {
                None => winner = Some(dir),
                Some(winner_dir) => findings.push(Finding {
                    hive,
                    index: *index,
                    entry: raw_entries[*index].clone(),
                    kind: FindingKind::Shadowed {
                        program: (*program).to_string(),
                        winner: winner_dir.display().to_string(),
                    },
                }),
            }
        }
    }
    findings
}

/// Split a raw PATH value into segments (empties preserved).
fn split_entries(value: &str) -> Vec<String> {
    value.split(';').map(str::to_string).collect()
}

/// Remove the entries at `indexes` from a raw PATH value, preserving
/// the text and order of everything else (including `%VAR%` segments).
pub fn remove_entries(value: &str, indexes: &[usize]) -> String {
    let drop: HashSet<usize> = indexes.iter().copied().collect();
    split_entries(value)
        .into_iter()
        .enumerate()
        .filter(|(index, _)| !drop.contains(index))
        .map(|(_, entry)| entry)
        .collect::<Vec<_>>()
        .join(";")
}

/// Remove entries identified by `(index, raw text)` pairs. Entries whose
/// text no longer matches the current value at that index are left alone
/// (the PATH changed since the scan). Returns the new value and, per
/// input removal (same order), whether it was applied.
fn remove_matching(value: &str, removals: &[(usize, String)]) -> (String, Vec<bool>) {
    let mut entries = split_entries(value);
    let mut applied = vec![false; removals.len()];
    // Highest index first so removals do not shift later indexes.
    let mut order: Vec<usize> = (0..removals.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(removals[i].0));
    for i in order {
        let (index, text) = &removals[i];
        if entries.get(*index).is_some_and(|current| current == text) {
            entries.remove(*index);
            applied[i] = true;
        }
    }
    (entries.join(";"), applied)
}

/// Read one hive's raw PATH value and its registry type.
fn read_hive(hive: PathHive) -> Option<(String, u32)> {
    let key = registry::open(hive.root(), hive.key_path(), View::Bit64)?;
    registry::get_string_typed(&key, "Path")
}

/// Scan both hives (system first, then user — the Windows merge order)
/// and return every finding. Read-only.
pub fn scan() -> Vec<Finding> {
    let mut findings = Vec::new();
    // Effective-order duplicate tracking spans both hives: run the
    // combined analysis by analyzing system, then user with the system
    // entries as already-seen context.
    let system = read_hive(PathHive::System);
    let user = read_hive(PathHive::User);
    let real_expand = |raw: &str| util::expand_env(raw);
    let exists = &|path: &Path| path.exists();
    let is_dir = &|path: &Path| path.is_dir();
    let has_program = &|dir: &Path, program: &str| {
        PROBE_EXTENSIONS
            .iter()
            .any(|ext| dir.join(format!("{program}{ext}")).is_file())
    };
    let mut system_entries: Vec<String> = Vec::new();
    let mut user_entries: Vec<String> = Vec::new();
    if let Some((value, _)) = &system {
        system_entries = split_entries(value);
        findings.extend(analyze(
            PathHive::System,
            &system_entries,
            real_expand,
            exists,
            is_dir,
            has_program,
        ));
    }
    if let Some((value, _)) = &user {
        user_entries = split_entries(value);
        let mut user_findings = analyze(
            PathHive::User,
            &user_entries,
            real_expand,
            exists,
            is_dir,
            has_program,
        );
        // Mark user duplicates of system entries (effective PATH puts
        // system first, so the user copy is the redundant one).
        let system_norm: HashSet<String> = system_entries
            .iter()
            .map(|e| normalize_entry(&util::expand_env(e)))
            .collect();
        let user_expanded: Vec<String> = user_entries.iter().map(|e| util::expand_env(e)).collect();
        let mut marked: HashSet<usize> = HashSet::new();
        for finding in &mut user_findings {
            if matches!(
                finding.kind,
                FindingKind::Missing | FindingKind::Empty | FindingKind::Shadowed { .. }
            ) || !marked.insert(finding.index)
            {
                continue;
            }
            let key = normalize_entry(&user_expanded[finding.index]);
            if system_norm.contains(&key) {
                finding.kind = FindingKind::Duplicate {
                    first_index: usize::MAX,
                };
            }
        }
        findings.extend(user_findings);
    }
    // Cross-hive shadowing: the effective PATH is system entries followed
    // by user entries, so a user copy can be shadowed by a system winner
    // (the classic system Node vs fnm case per-hive analysis misses).
    {
        use std::collections::HashMap;
        let mut effective: Vec<(PathHive, usize, String, PathBuf)> = Vec::new();
        for hive_entries in [
            (PathHive::System, &system_entries),
            (PathHive::User, &user_entries),
        ] {
            for (index, raw) in hive_entries.1.iter().enumerate() {
                let expanded = util::expand_env(raw);
                let path = PathBuf::from(&expanded);
                if path.exists() && path.is_dir() {
                    effective.push((hive_entries.0, index, raw.clone(), path));
                }
            }
        }
        let mut winners: HashMap<&str, PathBuf> = HashMap::new();
        for (hive, index, raw, dir) in &effective {
            for program in WATCH_PROGRAMS {
                if !has_program(dir, program) {
                    continue;
                }
                match winners.get(program) {
                    None => {
                        winners.insert(program, dir.clone());
                    }
                    Some(winner) => {
                        let already = findings.iter().any(|f| {
                            f.hive == *hive
                                && f.index == *index
                                && matches!(&f.kind, FindingKind::Shadowed { program: p, .. } if p == program)
                        });
                        if !already {
                            findings.push(Finding {
                                hive: *hive,
                                index: *index,
                                entry: raw.clone(),
                                kind: FindingKind::Shadowed {
                                    program: (*program).to_string(),
                                    winner: winner.display().to_string(),
                                },
                            });
                        }
                    }
                }
            }
        }
    }
    findings
}

/// Outcome of removing one finding's entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathFixOutcome {
    /// The finding that was (or was not) applied.
    pub finding: Finding,
    /// True when its entry was removed; false when the entry changed
    /// since the scan and was left alone.
    pub removed: bool,
}

/// Remove the given findings' entries from their hives. Backs up each
/// touched Environment key first when `backup_enabled`, preserving the
/// stored value type (normally `REG_EXPAND_SZ`), then broadcasts the
/// environment change so running apps pick the new PATH up. Returns one
/// outcome per input finding, in input order.
pub fn remove_findings(
    findings: &[Finding],
    backup_enabled: bool,
    out: &mut dyn FnMut(String),
) -> Result<Vec<PathFixOutcome>, String> {
    let mut outcomes: Vec<Option<PathFixOutcome>> = findings
        .iter()
        .map(|finding| {
            Some(PathFixOutcome {
                finding: finding.clone(),
                removed: false,
            })
        })
        .collect();
    let mut total_removed = 0usize;
    for hive in [PathHive::System, PathHive::User] {
        let positions: Vec<usize> = findings
            .iter()
            .enumerate()
            .filter(|(_, f)| f.hive == hive)
            .map(|(pos, _)| pos)
            .collect();
        if positions.is_empty() {
            continue;
        }
        let removals: Vec<(usize, String)> = positions
            .iter()
            .map(|&pos| (findings[pos].index, findings[pos].entry.clone()))
            .collect();
        let Some((value, value_type)) = read_hive(hive) else {
            return Err(format!("Could not read the {} PATH.", hive.label()));
        };
        if backup_enabled {
            let label = match hive {
                PathHive::System => "System PATH",
                PathHive::User => "User PATH",
            };
            let backup = backup::create_registry_backup(
                &format!(
                    "{}\\{}",
                    if hive.root() == Root::Hklm {
                        "HKLM"
                    } else {
                        "HKCU"
                    },
                    hive.key_path()
                ),
                label,
            )?;
            out(format!("Backup: {}", backup.file));
        }
        let (next, applied) = remove_matching(&value, &removals);
        let removed = applied.iter().filter(|done| **done).count();
        if removed == 0 {
            continue;
        }
        registry::set_string_typed(
            hive.root(),
            hive.key_path(),
            "Path",
            &next,
            View::Bit64,
            value_type,
        )?;
        out(format!(
            "Removed {removed} {} from the {}.",
            if removed == 1 { "entry" } else { "entries" },
            hive.label()
        ));
        total_removed += removed;
        for (pos, done) in positions.iter().zip(applied) {
            if done {
                outcomes[*pos] = Some(PathFixOutcome {
                    finding: findings[*pos].clone(),
                    removed: true,
                });
            }
        }
    }
    if total_removed > 0 {
        registry::broadcast_environment_change();
        crate::managers::refresh_all_availability();
    }
    Ok(outcomes.into_iter().flatten().collect())
}

#[cfg(test)]
mod tests {
    use super::{
        Finding, FindingKind, PathHive, analyze, normalize_entry, remove_entries, remove_matching,
    };
    use std::collections::HashSet;
    use std::path::Path;

    fn identity(raw: &str) -> String {
        raw.to_string()
    }

    fn analyze_fixture(entries: &[&str], existing: &[&str], dirs: &[&str]) -> Vec<Finding> {
        let existing: HashSet<String> = existing
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        let dirs: HashSet<String> = dirs.iter().map(std::string::ToString::to_string).collect();
        analyze(
            PathHive::User,
            &entries
                .iter()
                .map(std::string::ToString::to_string)
                .collect::<Vec<_>>(),
            identity,
            &|path: &Path| existing.contains(&path.to_string_lossy().to_string()),
            &|path: &Path| dirs.contains(&path.to_string_lossy().to_string()),
            &|dir: &Path, program: &str| {
                // Fixture: node.exe in the two node dirs, git.exe in one.
                let text = dir.to_string_lossy().to_string();
                (program == "node" && text.contains("node"))
                    || (program == "git" && text.ends_with("gitbin"))
            },
        )
    }

    #[test]
    fn analyzes_missing_empty_file_and_duplicate_entries() {
        let entries = [
            r"C:\keep",
            "",
            r"C:\gone",
            r"C:\afile.txt",
            r"c:\KEEP\",
            r"C:\keep",
        ];
        let findings = analyze_fixture(
            &entries,
            &[r"C:\keep", r"C:\afile.txt", r"c:\KEEP\"],
            &[r"C:\keep", r"c:\KEEP\"],
        );
        let kinds: Vec<&FindingKind> = findings.iter().map(|f| &f.kind).collect();
        assert!(kinds.contains(&&FindingKind::Empty));
        assert!(kinds.contains(&&FindingKind::Missing));
        assert!(kinds.contains(&&FindingKind::NotDirectory));
        assert_eq!(
            findings
                .iter()
                .filter(|f| matches!(f.kind, FindingKind::Duplicate { .. }))
                .count(),
            2,
            "both later copies of C:\\keep are duplicates: {findings:?}"
        );
    }

    #[test]
    fn detects_shadowed_programs_after_the_winner() {
        let entries = [r"C:\node-a", r"C:\other", r"C:\node-b"];
        let findings = analyze_fixture(&entries, &entries, &entries);
        let shadowed: Vec<&Finding> = findings
            .iter()
            .filter(|f| matches!(f.kind, FindingKind::Shadowed { .. }))
            .collect();
        assert_eq!(shadowed.len(), 1, "findings: {findings:?}");
        assert_eq!(shadowed[0].index, 2);
        match &shadowed[0].kind {
            FindingKind::Shadowed { program, winner } => {
                assert_eq!(program, "node");
                assert_eq!(winner, r"C:\node-a");
            }
            other => panic!("expected shadowed, got {other:?}"),
        }
    }

    #[test]
    fn remove_entries_preserves_text_and_expansion_segments() {
        let value = r"%USERPROFILE%\bin;C:\gone;;C:\keep";
        assert_eq!(remove_entries(value, &[1, 2]), r"%USERPROFILE%\bin;C:\keep");
        assert_eq!(remove_entries(value, &[]), value);
    }

    #[test]
    fn remove_matching_skips_entries_that_changed_since_scan() {
        let value = r"C:\a;C:\b;C:\c";
        let (next, applied) = remove_matching(
            value,
            &[(1, r"C:\b".to_string()), (2, r"C:\CHANGED".to_string())],
        );
        assert_eq!(next, r"C:\a;C:\c");
        assert_eq!(applied, vec![true, false]);
    }

    /// Live read-only probe against this machine's real PATH. Run
    /// manually with `--ignored`; prints one line per finding.
    #[test]
    #[ignore = "reads the real registry PATH"]
    fn scan_live_probe() {
        for finding in super::scan() {
            eprintln!(
                "{}[{}] {} — {}",
                finding.hive.label(),
                finding.index,
                finding.entry,
                finding.detail()
            );
        }
    }

    #[test]
    fn normalize_entry_unifies_slashes_and_case() {
        assert_eq!(normalize_entry("C:/Keep/"), normalize_entry(r"c:\keep"));
    }
}
