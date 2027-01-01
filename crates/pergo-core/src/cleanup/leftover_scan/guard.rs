//! Installed-program guard: prevents flagging files, keys, and names that
//! belong to another installed program.

use super::tokens::{lower_for_match, normalize_text, token_matches_lower};
use crate::base::model::CleanupTarget;
use crate::base::util;
use crate::cleanup::leftover::norm_path;
use crate::cleanup::leftover_data::UNSAFE_FOLDER_PARTS;
use crate::sources::programs;
use crate::system::registry::{self, Root};
use aho_corasick::AhoCorasick;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) fn is_protected_location(path: &Path) -> bool {
    if crate::cleanup::leftover::is_protected_path(path) {
        return true;
    }
    let text = norm_path(path);
    if text.len() <= 3 && text.ends_with(':') {
        return true;
    }
    UNSAFE_FOLDER_PARTS.iter().any(|part| text.contains(part))
}

/// Registry key id used by the guard set: `HIVE|lowercase key path`.
pub(super) fn guard_key(root: Root, key_path: &str) -> String {
    format!("{}|{}", root.short(), key_path.to_lowercase())
}

pub(super) struct Guard {
    pub(super) keys: HashSet<String>,
    pub(super) names: HashSet<String>,
    pub(super) locations: Arc<HashSet<String>>,
    /// All location substrings in one automaton, so a mention check is a
    /// single pass instead of one substring search per installed program.
    location_matcher: Option<Arc<AhoCorasick>>,
    /// Names of at least four characters (the ones the mention check
    /// considers) in one automaton, used to reject non-mentions fast.
    name_matcher: Option<Arc<AhoCorasick>>,
    name_patterns: Vec<String>,
}

/// Build the multi-pattern matcher for `patterns`, or `None` when there are
/// none to match.
fn build_matcher(patterns: &[String]) -> Option<Arc<AhoCorasick>> {
    if patterns.is_empty() {
        None
    } else {
        AhoCorasick::new(patterns).ok().map(Arc::new)
    }
}

/// Target-independent part of the guard: every installed program's key,
/// name, and locations. Built once per batch scan; each target's guard is
/// derived by filtering out the target's own keys and name.
pub(super) struct GuardBase {
    keys: HashSet<String>,
    names: HashSet<String>,
    locations: Arc<HashSet<String>>,
    location_matcher: Option<Arc<AhoCorasick>>,
}

impl GuardBase {
    pub(super) fn load() -> Self {
        let mut keys = HashSet::new();
        let mut names = HashSet::new();
        let mut locations = HashSet::new();
        for p in programs::scan_registry() {
            keys.insert(guard_key(p.root, &p.key_path));
            let name = normalize_text(&p.name);
            if !name.is_empty() {
                names.insert(name);
            }
            let mut program_locations = Vec::new();
            let shown = util::expand_env(p.install_location.trim().trim_matches('"'));
            if !shown.is_empty() {
                program_locations.push(shown);
            }
            if let Some(key) = registry::open(p.root, &p.key_path, p.view) {
                for value_name in ["InstallLocation", "InstallDir"] {
                    if let Some(value) = registry::get_string(&key, value_name) {
                        let expanded = util::expand_env(value.trim().trim_matches('"'));
                        if !expanded.is_empty() {
                            program_locations.push(expanded);
                        }
                    }
                }
            }
            for command in [&p.uninstall_string, &p.quiet_uninstall_string] {
                let (exe, _) = util::parse_command_line(command);
                let exe = util::expand_env(exe.trim().trim_matches('"'));
                if Path::new(&exe)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                    && let Some(dir) = Path::new(&exe).parent()
                    && dir.is_dir()
                    && !is_protected_location(dir)
                {
                    program_locations.push(dir.to_string_lossy().into_owned());
                }
            }
            for location in program_locations {
                let path = PathBuf::from(&location);
                if !path.is_absolute() || is_protected_location(&path) {
                    continue;
                }
                let normalized = norm_path(&path);
                if !normalized.is_empty() {
                    locations.insert(normalized);
                }
            }
        }
        let location_patterns: Vec<String> = locations
            .iter()
            .filter(|location| !location.is_empty())
            .cloned()
            .collect();
        Self {
            keys,
            names,
            locations: Arc::new(locations),
            location_matcher: build_matcher(&location_patterns),
        }
    }
}

impl Guard {
    pub(super) fn from_base(base: &GuardBase, target: &CleanupTarget) -> Self {
        let target_keys: HashSet<String> = target
            .registry_keys
            .iter()
            .map(|r| guard_key(r.root, &r.key_path))
            .collect();
        let target_name = normalize_text(&target.name);
        let mut guard = Self::new(
            base.keys
                .iter()
                .filter(|key| !target_keys.contains(*key))
                .cloned()
                .collect(),
            base.names
                .iter()
                .filter(|name| **name != target_name)
                .cloned()
                .collect(),
            Arc::clone(&base.locations),
        );
        // Locations are never filtered per target, so reuse the base
        // automaton instead of rebuilding it in `Self::new`.
        guard.location_matcher.clone_from(&base.location_matcher);
        guard
    }

    /// Build a guard from its sets, deriving the mention matchers. The name
    /// patterns are the names of at least four characters, matching the
    /// threshold the mention check has always applied.
    pub(super) fn new(
        keys: HashSet<String>,
        names: HashSet<String>,
        locations: Arc<HashSet<String>>,
    ) -> Self {
        let name_patterns: Vec<String> = names
            .iter()
            .filter(|name| name.chars().count() >= 4)
            .cloned()
            .collect();
        let location_patterns: Vec<String> = locations
            .iter()
            .filter(|location| !location.is_empty())
            .cloned()
            .collect();
        Self {
            keys,
            names,
            locations,
            location_matcher: build_matcher(&location_patterns),
            name_matcher: build_matcher(&name_patterns),
            name_patterns,
        }
    }

    /// True when `key_path` or one of its parent keys belongs to an installed
    /// program. Walks the key path, so the cost is one hash lookup per level.
    pub(super) fn is_blocked_key(&self, root: Root, key_path: &str) -> bool {
        let full = guard_key(root, key_path);
        let mut end = full.len();
        loop {
            if self.keys.contains(&full[..end]) {
                return true;
            }
            let Some(pos) = full[..end].rfind('\\') else {
                return false;
            };
            end = pos;
        }
    }

    pub(super) fn is_installed_name(&self, name: &str) -> bool {
        let lower = normalize_text(name);
        !lower.is_empty() && self.names.contains(&lower)
    }

    /// True when `path` equals or sits under an installed program location.
    pub(super) fn path_overlaps_location(&self, path: &Path) -> bool {
        let text = norm_path(path);
        if text.is_empty() {
            return false;
        }
        let mut end = text.len();
        loop {
            if self.locations.contains(&text[..end]) {
                return true;
            }
            let Some(pos) = text[..end].rfind('\\') else {
                return false;
            };
            end = pos;
        }
    }

    pub(super) fn contains_installed_child(&self, dir: &Path) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if self.is_installed_name(&name) {
                    return true;
                }
                let child = entry.path();
                if self.path_overlaps_location(&child) {
                    return true;
                }
            }
        }
        false
    }

    /// True when another installed program belongs to the same name family,
    /// for example another Python version, so shared items stay protected.
    pub(super) fn has_other_family(&self, scope: &super::version::VersionScope) -> bool {
        self.names
            .iter()
            .any(|name| scope.other_installed(&name.to_lowercase()))
    }

    pub(super) fn mentions_installed(&self, text: &str) -> bool {
        self.mentions_installed_lower(&lower_for_match(text))
    }

    /// [`Self::mentions_installed`] for text already normalized by
    /// `lower_for_match`. The automata reject almost every text in one
    /// pass over it; when a name pattern is present, the exact boundary
    /// matcher decides, so the result is unchanged.
    pub(super) fn mentions_installed_lower(&self, lower: &str) -> bool {
        if let Some(ac) = &self.location_matcher
            && ac.is_match(lower)
        {
            return true;
        }
        if let Some(ac) = &self.name_matcher
            && ac.is_match(lower)
        {
            return self
                .name_patterns
                .iter()
                .any(|name| token_matches_lower(lower, name, true));
        }
        false
    }
}
