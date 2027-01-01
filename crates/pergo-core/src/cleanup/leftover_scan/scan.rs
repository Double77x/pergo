//! Registry, filesystem, and Store scan rules for one target.

use super::guard::{Guard, is_protected_location};
use super::tokens::{Tokens, compact_alnum, lower_for_match};
use super::version::{Class, VersionScope, parse_standalone_version};
use super::{FsRoots, RegHandle, RegistryAccess, preview};
use crate::base::model::{CleanupTarget, LeftoverItem, LeftoverKind};
use crate::base::util;
use crate::cleanup::leftover_data::{
    self, APP_PATH_ROOTS, CLASSES_ROOTS, FS_SKIP_LOCAL, FS_SKIP_LOCAL_LOW, FS_SKIP_PROGRAM_DATA,
    FS_SKIP_PROGRAM_FILES, FS_SKIP_START_MENU, SKIP_CLASSES_TOP, SKIP_SOFTWARE_TOP, SOFTWARE_ROOTS,
    STORE_PACKAGE_KEY_ROOTS, STORE_SYSTEM_APP_DATA_BASE, SUBKEY_SCAN_ROOTS, VALUE_SCAN_ROOTS,
    VALUE_TREE_ROOTS,
};
use crate::system::registry::{Root, View};
use crate::system::registry_paths::UNINSTALL_ROOTS;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MatchKind {
    None,
    /// Shared item that matches the family with no version marker.
    Neutral,
    /// Target-specific match.
    Specific,
}

fn merge_kind(a: MatchKind, b: MatchKind) -> MatchKind {
    match (a, b) {
        (MatchKind::Specific, _) | (_, MatchKind::Specific) => MatchKind::Specific,
        (MatchKind::Neutral, _) | (_, MatchKind::Neutral) => MatchKind::Neutral,
        _ => MatchKind::None,
    }
}

pub(super) struct Scan {
    pub(super) tokens: Tokens,
    guard: Guard,
    reg: Box<dyn RegistryAccess>,
    pub(super) items: Vec<LeftoverItem>,
    seen: HashSet<String>,
    compact_phrases: Vec<String>,
    version: Option<VersionScope>,
    neutral: Vec<usize>,
    other_version_seen: bool,
}

impl Scan {
    pub(super) fn with_parts(
        target: &CleanupTarget,
        guard: Guard,
        reg: Box<dyn RegistryAccess>,
    ) -> Self {
        let tokens = Tokens::for_target(target);
        let compact_phrases = tokens.compact_phrases();
        let version = VersionScope::for_target(target);
        Self {
            tokens,
            guard,
            reg,
            items: Vec::new(),
            seen: HashSet::new(),
            compact_phrases,
            version,
            neutral: Vec::new(),
            other_version_seen: false,
        }
    }

    fn push_reg_key(&mut self, root: Root, key_path: &str, label: &str, neutral: bool) {
        let display = format!("{}\\{}", root.short(), key_path);
        if !self.seen.insert(display.to_lowercase()) {
            return;
        }
        let index = self.items.len();
        self.items.push(LeftoverItem {
            kind: LeftoverKind::RegistryKey,
            path: display,
            detail: format!("Registry key: {label}"),
            root: Some(root),
            key_path: key_path.to_string(),
            value_name: String::new(),
            view: View::Bit64,
            selected: false,
            size: 0,
        });
        if neutral {
            self.neutral.push(index);
        }
    }

    fn push_reg_value(
        &mut self,
        root: Root,
        key_path: &str,
        value_name: &str,
        data: &str,
        neutral: bool,
    ) {
        let display_key = format!("{}\\{}", root.short(), key_path);
        let shown_value = if value_name.is_empty() {
            "(Default)"
        } else {
            value_name
        };
        let id = format!(
            "value|{}|{}",
            display_key.to_lowercase(),
            value_name.to_lowercase()
        );
        if !self.seen.insert(id) {
            return;
        }
        let index = self.items.len();
        self.items.push(LeftoverItem {
            kind: LeftoverKind::RegistryValue,
            path: format!("{display_key} -> {shown_value}"),
            detail: format!("Registry value: {}", preview(data)),
            root: Some(root),
            key_path: key_path.to_string(),
            value_name: value_name.to_string(),
            view: View::Bit64,
            selected: false,
            size: 0,
        });
        if neutral {
            self.neutral.push(index);
        }
    }

    fn push_path(&mut self, kind: LeftoverKind, path: &Path, label: &str, neutral: bool) {
        let display = path.to_string_lossy().into_owned();
        if is_protected_location(path) || !self.seen.insert(display.to_lowercase()) {
            return;
        }
        let size = if path.is_dir() {
            util::dir_stats(path).0
        } else {
            std::fs::metadata(path).map_or(0, |m| m.len())
        };
        let detail = if size > 0 {
            format!("{label} · {}", util::format_bytes(size))
        } else {
            label.to_string()
        };
        let index = self.items.len();
        self.items.push(LeftoverItem {
            kind,
            path: display,
            detail,
            root: None,
            key_path: String::new(),
            value_name: String::new(),
            view: View::Bit64,
            selected: false,
            size,
        });
        if neutral {
            self.neutral.push(index);
        }
    }

    /// Classify a token match using the version scope when the target name
    /// has an explicit version. `other_version_seen` records evidence that
    /// another version of the family exists.
    fn classify_token(&mut self, lower: &str, matched: bool) -> MatchKind {
        if !matched {
            return MatchKind::None;
        }
        let class = match &self.version {
            None => return MatchKind::Specific,
            Some(scope) => scope.classify_lower(lower),
        };
        match class {
            Class::Other => {
                self.other_version_seen = true;
                MatchKind::None
            }
            Class::Neutral => MatchKind::Neutral,
            Class::Same | Class::NoMatch => MatchKind::Specific,
        }
    }

    fn match_text(&mut self, text: &str) -> MatchKind {
        let lower = lower_for_match(text);
        let matched = self.tokens.any_word_lower(&lower, true);
        self.classify_token(&lower, matched)
    }

    fn match_value(&mut self, text: &str) -> MatchKind {
        if text.is_empty() {
            return MatchKind::None;
        }
        // One normalized copy serves the token match and the mention check.
        let lower = lower_for_match(text);
        let matched = self.tokens.any_word_lower(&lower, true)
            && !self.guard.mentions_installed_lower(&lower);
        self.classify_token(&lower, matched)
    }

    /// True when `dir` holds versioned children of the target family, for
    /// example `Python\Python314` or `uv\python\cpython-3.14.11`. Such a
    /// folder is a shared container and must never be selected as a whole.
    fn version_container(&mut self, dir: &Path) -> bool {
        let Some(scope) = self.version.clone() else {
            return false;
        };
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        let mut container = false;
        let mut other = false;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(class) = scope.classify_loose(&name) {
                container = true;
                if class == Class::Other {
                    other = true;
                }
            }
        }
        if other {
            self.other_version_seen = true;
        }
        container
    }

    fn shared_blocked(&self) -> bool {
        if self.other_version_seen {
            return true;
        }
        let Some(scope) = self.version.as_ref() else {
            return false;
        };
        self.guard.has_other_family(scope)
    }

    /// Drop shared (neutral) matches when another version of the family is
    /// present. Call after the registry and filesystem scans finish.
    pub(super) fn finish(&mut self) {
        if self.neutral.is_empty() {
            return;
        }
        if !self.shared_blocked() {
            self.neutral.clear();
            return;
        }
        let mut drop = vec![false; self.items.len()];
        for index in self.neutral.drain(..) {
            if let Some(flag) = drop.get_mut(index) {
                *flag = true;
            }
        }
        let mut index = 0usize;
        self.items.retain(|_| {
            let keep = !drop.get(index).copied().unwrap_or(false);
            index += 1;
            keep
        });
    }

    fn scan_values(&mut self, root: Root, key_path: &str, key: &RegHandle) {
        if self.guard.is_blocked_key(root, key_path) {
            return;
        }
        for (value_name, data) in self.reg.values(key) {
            if value_name.is_empty() && data.is_empty() {
                continue;
            }
            let name_kind = if value_name.is_empty() {
                MatchKind::None
            } else {
                self.match_value(&value_name)
            };
            let data_kind = self.match_value(&data);
            let kind = merge_kind(name_kind, data_kind);
            if kind != MatchKind::None {
                self.push_reg_value(
                    root,
                    key_path,
                    &value_name,
                    &data,
                    kind == MatchKind::Neutral,
                );
            }
        }
    }

    fn scan_value_location(&mut self, root: Root, path: &str) {
        if self.guard.is_blocked_key(root, path) {
            return;
        }
        let Some(key) = self.reg.open(root, path, View::Bit64) else {
            return;
        };
        self.scan_values(root, path, &key);
    }

    fn scan_value_tree(&mut self, root: Root, base: &str, depth: usize) {
        if self.guard.is_blocked_key(root, base) {
            return;
        }
        let Some(key) = self.reg.open(root, base, View::Bit64) else {
            return;
        };
        self.scan_values(root, base, &key);
        if depth == 0 {
            return;
        }
        for name in self.reg.subkeys(&key) {
            if leftover_data::list_contains_ignore_ascii_case(SKIP_SOFTWARE_TOP, &name)
                && base.eq_ignore_ascii_case("SOFTWARE")
            {
                continue;
            }
            if self.guard.is_installed_name(&name) {
                continue;
            }
            let path = format!("{base}\\{name}");
            self.scan_value_tree(root, &path, depth - 1);
        }
    }

    fn scan_subkey_names(&mut self, root: Root, base: &str, values_too: bool) {
        if self.guard.is_blocked_key(root, base) {
            return;
        }
        let Some(key) = self.reg.open(root, base, View::Bit64) else {
            return;
        };
        for name in self.reg.subkeys(&key) {
            let path = format!("{base}\\{name}");
            if self.guard.is_blocked_key(root, &path) || self.guard.is_installed_name(&name) {
                continue;
            }
            let Some(child) = self.reg.open(root, &path, View::Bit64) else {
                continue;
            };
            let mut kind = self.match_text(&name);
            if kind == MatchKind::None && values_too {
                for (value_name, data) in self.reg.values(&child) {
                    let value_kind = if value_name.is_empty() {
                        MatchKind::None
                    } else {
                        self.match_value(&value_name)
                    };
                    let data_kind = self.match_value(&data);
                    let merged = merge_kind(value_kind, data_kind);
                    if merged != MatchKind::None {
                        kind = merged;
                        break;
                    }
                }
            }
            if kind != MatchKind::None {
                self.push_reg_key(root, &path, &name, kind == MatchKind::Neutral);
            } else if values_too {
                self.scan_values(root, &path, &child);
            }
        }
    }

    fn scan_uninstall_keys(&mut self) {
        for def in UNINSTALL_ROOTS {
            let (root, base) = (def.root, def.path);
            if self.guard.is_blocked_key(root, base) {
                continue;
            }
            let Some(key) = self.reg.open(root, base, View::Bit64) else {
                continue;
            };
            for name in self.reg.subkeys(&key) {
                let path = format!("{base}\\{name}");
                if self.guard.is_blocked_key(root, &path) {
                    continue;
                }
                let Some(child) = self.reg.open(root, &path, View::Bit64) else {
                    continue;
                };
                let display_name = self
                    .reg
                    .get_string(&child, "DisplayName")
                    .unwrap_or_default();
                let name_kind = self.match_text(&name);
                let display_kind = self.match_value(&display_name);
                let kind = merge_kind(name_kind, display_kind);
                if kind != MatchKind::None {
                    let label = if display_name.trim().is_empty() {
                        name.clone()
                    } else {
                        display_name.trim().to_string()
                    };
                    self.push_reg_key(root, &path, &label, kind == MatchKind::Neutral);
                }
            }
        }
    }

    fn scan_app_paths(&mut self) {
        for &(root, base) in APP_PATH_ROOTS {
            self.scan_subkey_names(root, base, true);
        }
    }

    pub(super) fn scan_registry_locations(&mut self) {
        self.scan_uninstall_keys();

        for &(root, base) in SUBKEY_SCAN_ROOTS {
            self.scan_subkey_names(root, base, true);
        }

        for &(root, base) in VALUE_SCAN_ROOTS {
            self.scan_value_location(root, base);
        }

        self.scan_app_paths();

        for &(root, base) in VALUE_TREE_ROOTS {
            self.scan_value_tree(root, base, 2);
        }

        self.scan_classes();
        self.scan_software_trees();
    }

    fn scan_classes(&mut self) {
        for &(root, base) in CLASSES_ROOTS {
            if self.guard.is_blocked_key(root, base) {
                continue;
            }
            let Some(key) = self.reg.open(root, base, View::Bit64) else {
                continue;
            };
            for name in self.reg.subkeys(&key) {
                if leftover_data::list_contains_ignore_ascii_case(SKIP_CLASSES_TOP, &name) {
                    continue;
                }
                let path = format!("{base}\\{name}");
                if self.guard.is_blocked_key(root, &path) || self.guard.is_installed_name(&name) {
                    continue;
                }
                match self.match_text(&name) {
                    MatchKind::Specific => {
                        self.push_reg_key(root, &path, &name, false);
                        continue;
                    }
                    MatchKind::Neutral => {
                        self.push_reg_key(root, &path, &name, true);
                        continue;
                    }
                    MatchKind::None => {}
                }
                if name.eq_ignore_ascii_case("Applications") {
                    self.scan_subkey_names(root, &path, false);
                }
            }
        }
    }

    fn scan_software_key(
        &mut self,
        root: Root,
        key_path: &str,
        depth: usize,
        in_family_container: bool,
    ) {
        if self.guard.is_blocked_key(root, key_path) {
            return;
        }
        let Some(key) = self.reg.open(root, key_path, View::Bit64) else {
            return;
        };
        let Some(name) = key_path.rsplit('\\').next() else {
            return;
        };
        if self.guard.is_installed_name(name) {
            return;
        }
        let sub = self.reg.subkeys(&key);
        let has_installed_child = sub.iter().any(|c| self.guard.is_installed_name(c));

        if in_family_container
            && let Some(class) = self.version.as_ref().and_then(|scope| {
                parse_standalone_version(name).map(|parts| scope.classify_parts(&parts))
            })
        {
            match class {
                Class::Same => {
                    if !has_installed_child {
                        self.push_reg_key(root, key_path, name, false);
                    }
                }
                Class::Other => self.other_version_seen = true,
                _ => {}
            }
            return;
        }

        let token_matched = if depth == 0 {
            self.tokens.phrase_matches(name, true)
        } else {
            self.tokens.any_word(name, true)
        };
        let lower_name = lower_for_match(name);
        let kind = self.classify_token(&lower_name, token_matched);
        let mut neutral = kind == MatchKind::Neutral;
        let mut matched = kind != MatchKind::None;
        if !matched
            && depth > 0
            && let Some(parent) = key_path
                .rsplit_once('\\')
                .and_then(|(p, _)| p.rsplit('\\').next())
        {
            let combined = format!("{}{}", compact_alnum(parent), compact_alnum(name));
            if self.compact_phrases.contains(&combined) {
                matched = true;
                neutral = false;
            }
        }
        if matched && neutral && self.version.is_some() {
            // Shared family container: never select the whole key. Descend
            // into its family/version children so only target-version keys
            // are flagged.
            let is_container = sub.iter().any(|child| {
                parse_standalone_version(child).is_some()
                    || self
                        .version
                        .as_ref()
                        .is_some_and(|scope| scope.mentions_family_loose(child))
            });
            if is_container {
                for child in &sub {
                    if self.guard.is_installed_name(child) {
                        continue;
                    }
                    let child_version = parse_standalone_version(child).is_some();
                    let child_family = self
                        .version
                        .as_ref()
                        .is_some_and(|scope| scope.mentions_family_loose(child));
                    if !child_version && !child_family {
                        continue;
                    }
                    let path = format!("{key_path}\\{child}");
                    self.scan_software_key(root, &path, depth + 1, true);
                }
                return;
            }
        }
        if matched && !has_installed_child {
            self.push_reg_key(root, key_path, name, neutral);
            return;
        }

        if depth >= 1 {
            self.scan_values(root, key_path, &key);
            return;
        }
        for child in &sub {
            if self.guard.is_installed_name(child) {
                continue;
            }
            let path = format!("{key_path}\\{child}");
            self.scan_software_key(root, &path, depth + 1, in_family_container);
        }
    }

    fn scan_software_trees(&mut self) {
        for &(root, base) in SOFTWARE_ROOTS {
            if self.guard.is_blocked_key(root, base) {
                continue;
            }
            let Some(key) = self.reg.open(root, base, View::Bit64) else {
                continue;
            };
            for name in self.reg.subkeys(&key) {
                if leftover_data::list_contains_ignore_ascii_case(SKIP_SOFTWARE_TOP, &name) {
                    continue;
                }
                let path = format!("{base}\\{name}");
                self.scan_software_key(root, &path, 0, false);
            }
        }
    }

    fn scan_dir(
        &mut self,
        dir: &Path,
        depth: usize,
        files: bool,
        skip_names: &[&str],
        items: &mut Vec<(LeftoverKind, PathBuf, &'static str, bool)>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if skip_names.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                continue;
            }
            if ft.is_dir() {
                if is_protected_location(&path) {
                    continue;
                }
                let kind = self.match_text(&name);
                let neutral = kind == MatchKind::Neutral;
                let matched = kind != MatchKind::None;
                let installed = self.guard.is_installed_name(&name)
                    || self.guard.path_overlaps_location(&path)
                    || self.guard.contains_installed_child(&path);
                if matched && neutral && self.version.is_some() && self.version_container(&path) {
                    // Shared family container: keep the folder and evaluate
                    // its children so only target-version folders are flagged.
                    if depth > 0 {
                        self.scan_dir(&path, depth - 1, files, skip_names, items);
                    }
                    continue;
                }
                if matched && !installed {
                    items.push((LeftoverKind::Folder, path, "Leftover folder", neutral));
                    continue;
                }
                // Recurse unless this is an installed program folder. A
                // matching parent can still hold other leftover folders when
                // it also contains another installed program.
                if depth > 0 && (!installed || matched) {
                    self.scan_dir(&path, depth - 1, files, skip_names, items);
                }
            } else if ft.is_file() && files {
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(&name);
                let kind = self.match_text(stem);
                if kind != MatchKind::None
                    && !self.guard.path_overlaps_location(&path)
                    && !self.guard.mentions_installed(&name)
                    && !is_protected_location(&path)
                {
                    items.push((
                        LeftoverKind::File,
                        path,
                        "Leftover file",
                        kind == MatchKind::Neutral,
                    ));
                }
            }
        }
    }

    pub(super) fn scan_filesystem(&mut self) {
        let roots = FsRoots::from_env();
        self.scan_filesystem_roots(&roots);
    }

    pub(super) fn scan_filesystem_roots(&mut self, roots: &FsRoots) {
        let mut found: Vec<(LeftoverKind, PathBuf, &'static str, bool)> = Vec::new();

        if let Some(roaming) = roots.roaming.as_ref() {
            let start_menu = roaming.join("Microsoft").join("Windows").join("Start Menu");
            let start = start_menu.join("Programs");
            if start.is_dir() {
                self.scan_dir(&start, 4, true, FS_SKIP_START_MENU, &mut found);
            }
            let startup = start.join("Startup");
            if startup.is_dir() {
                self.scan_dir(&startup, 1, true, &[], &mut found);
            }
            if start_menu.is_dir() {
                self.scan_dir(&start_menu, 0, true, &["programs"], &mut found);
            }
            if let Ok(entries) = std::fs::read_dir(roaming) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.eq_ignore_ascii_case("Microsoft") || !path.is_dir() {
                        continue;
                    }
                    let kind = self.match_text(&name);
                    let neutral = kind == MatchKind::Neutral;
                    let matched = kind != MatchKind::None;
                    let blocked = is_protected_location(&path)
                        || self.guard.is_installed_name(&name)
                        || self.guard.path_overlaps_location(&path);
                    if matched && !blocked {
                        if neutral && self.version.is_some() && self.version_container(&path) {
                            self.scan_dir(&path, 1, false, FS_SKIP_START_MENU, &mut found);
                        } else {
                            found.push((LeftoverKind::Folder, path, "App data folder", neutral));
                        }
                    } else {
                        self.scan_dir(&path, 1, false, FS_SKIP_START_MENU, &mut found);
                    }
                }
            }
        }

        if let Some(program_data) = roots.program_data.as_ref() {
            let start = program_data
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs");
            if start.is_dir() {
                self.scan_dir(&start, 4, true, FS_SKIP_START_MENU, &mut found);
            }
            self.scan_dir(program_data, 2, false, FS_SKIP_PROGRAM_DATA, &mut found);
        }

        if let Some(local) = roots.local.as_ref() {
            self.scan_dir(local, 2, false, FS_SKIP_LOCAL, &mut found);
            let programs_dir = local.join("Programs");
            if programs_dir.is_dir() {
                self.scan_dir(&programs_dir, 2, false, &[], &mut found);
            }
        }

        if let Some(profile) = roots.user_profile.as_ref() {
            let desktop = profile.join("Desktop");
            if desktop.is_dir() {
                self.scan_dir(&desktop, 0, true, &[], &mut found);
            }
            let local_low = profile.join("AppData").join("LocalLow");
            if local_low.is_dir() {
                self.scan_dir(&local_low, 2, false, FS_SKIP_LOCAL_LOW, &mut found);
            }
            let public_desktop = profile.parent().map(|p| p.join("Public").join("Desktop"));
            if let Some(dir) = public_desktop
                && dir.is_dir()
            {
                self.scan_dir(&dir, 0, true, &[], &mut found);
            }
        }
        if let Some(public) = roots.public.as_ref() {
            let dir = public.join("Desktop");
            if dir.is_dir() {
                self.scan_dir(&dir, 0, true, &[], &mut found);
            }
        }

        for root in &roots.program_files {
            self.scan_dir(root, 2, false, FS_SKIP_PROGRAM_FILES, &mut found);
        }

        for (kind, path, label, neutral) in found {
            self.push_path(kind, &path, label, neutral);
        }
    }

    pub(super) fn push_exact_paths(&mut self, target: &CleanupTarget) {
        for key_ref in &target.registry_keys {
            if self
                .reg
                .open(key_ref.root, &key_ref.key_path, key_ref.view)
                .is_some()
            {
                let label = key_ref.key_path.rsplit('\\').next().unwrap_or("key");
                let key_path = key_ref.key_path.clone();
                self.push_reg_key(key_ref.root, &key_path, label, false);
            }
        }
        for root in &target.source_roots {
            if is_protected_location(root) {
                continue;
            }
            if root.is_dir() {
                self.push_path(LeftoverKind::Folder, root, "Package folder", false);
            } else if root.is_file() {
                self.push_path(LeftoverKind::File, root, "Package file", false);
            }
        }
        for location in &target.install_locations {
            if is_protected_location(location) {
                continue;
            }
            if location.is_dir() {
                if self.guard.path_overlaps_location(location) {
                    continue;
                }
                self.push_path(LeftoverKind::Folder, location, "Install folder", false);
            } else if location.is_file() {
                self.push_path(LeftoverKind::File, location, "Install file", false);
            }
        }
    }

    pub(super) fn scan_store(&mut self, target: &CleanupTarget) {
        let Some(family) = target.store_family.as_deref().map(str::trim) else {
            return;
        };
        if family.is_empty() {
            return;
        }
        if let Some(local) = util::env_path("LOCALAPPDATA") {
            let data = local.join("Packages").join(family);
            if data.is_dir() {
                self.push_path(LeftoverKind::Folder, &data, "Store app data", false);
            }
            let container = local
                .join("Microsoft")
                .join("Windows")
                .join("AppContainer")
                .join("Storage")
                .join(family);
            if container.is_dir() {
                self.push_path(
                    LeftoverKind::Folder,
                    &container,
                    "Store app container",
                    false,
                );
            }
        }
        let Some(full) = target.store_full_name.as_deref().map(str::trim) else {
            return;
        };
        if full.is_empty() {
            return;
        }
        for base in STORE_PACKAGE_KEY_ROOTS {
            let path = format!("{base}\\{full}");
            if self.reg.open(Root::Hkcu, &path, View::Bit64).is_some() {
                self.push_reg_key(Root::Hkcu, &path, full, false);
            }
        }
        for name in [full, family] {
            let path = format!("{STORE_SYSTEM_APP_DATA_BASE}\\{name}");
            if self.reg.open(Root::Hkcu, &path, View::Bit64).is_some() {
                self.push_reg_key(Root::Hkcu, &path, name, false);
            }
        }
    }
}
