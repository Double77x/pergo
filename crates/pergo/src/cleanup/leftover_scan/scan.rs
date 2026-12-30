//! Registry, filesystem, and Store scan rules for one target.

use super::guard::{Guard, is_protected_location};
use super::tokens::{Tokens, compact_alnum, lower_for_match};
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

pub(super) struct Scan {
    pub(super) tokens: Tokens,
    guard: Guard,
    reg: Box<dyn RegistryAccess>,
    pub(super) items: Vec<LeftoverItem>,
    seen: HashSet<String>,
    compact_phrases: Vec<String>,
}

impl Scan {
    pub(super) fn with_parts(
        target: &CleanupTarget,
        guard: Guard,
        reg: Box<dyn RegistryAccess>,
    ) -> Self {
        let tokens = Tokens::for_target(target);
        let compact_phrases = tokens.compact_phrases();
        Self {
            tokens,
            guard,
            reg,
            items: Vec::new(),
            seen: HashSet::new(),
            compact_phrases,
        }
    }

    fn push_reg_key(&mut self, root: Root, key_path: &str, label: &str) {
        let display = format!("{}\\{}", root.short(), key_path);
        if !self.seen.insert(display.to_lowercase()) {
            return;
        }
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
    }

    fn push_reg_value(&mut self, root: Root, key_path: &str, value_name: &str, data: &str) {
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
    }

    fn push_path(&mut self, kind: LeftoverKind, path: &Path, label: &str) {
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
    }

    fn matches_value(&self, text: &str) -> bool {
        if text.is_empty() {
            return false;
        }
        // One normalized copy serves the token match and the mention check.
        let lower = lower_for_match(text);
        self.tokens.any_word_lower(&lower, true) && !self.guard.mentions_installed_lower(&lower)
    }

    fn scan_values(&mut self, root: Root, key_path: &str, key: &RegHandle) {
        if self.guard.is_blocked_key(root, key_path) {
            return;
        }
        for (value_name, data) in self.reg.values(key) {
            if value_name.is_empty() && data.is_empty() {
                continue;
            }
            let name_match = if value_name.is_empty() {
                false
            } else {
                let lower = lower_for_match(&value_name);
                self.tokens.any_word_lower(&lower, true)
                    && !self.guard.mentions_installed_lower(&lower)
            };
            let data_match = self.matches_value(&data);
            if name_match || data_match {
                self.push_reg_value(root, key_path, &value_name, &data);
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
            let mut matched = self.tokens.any_word(&name, true);
            if !matched && values_too {
                for (value_name, data) in self.reg.values(&child) {
                    if (!value_name.is_empty() && self.matches_value(&value_name))
                        || self.matches_value(&data)
                    {
                        matched = true;
                        break;
                    }
                }
            }
            if matched {
                self.push_reg_key(root, &path, &name);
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
                let matched =
                    self.tokens.any_word(&name, true) || self.matches_value(&display_name);
                if matched {
                    let label = if display_name.trim().is_empty() {
                        name.clone()
                    } else {
                        display_name.trim().to_string()
                    };
                    self.push_reg_key(root, &path, &label);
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
                if self.tokens.any_word(&name, true) {
                    self.push_reg_key(root, &path, &name);
                    continue;
                }
                if name.eq_ignore_ascii_case("Applications") {
                    self.scan_subkey_names(root, &path, false);
                }
            }
        }
    }

    fn scan_software_key(&mut self, root: Root, key_path: &str, depth: usize) {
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

        let mut matched = if depth == 0 {
            self.tokens.phrase_matches(name, true)
        } else {
            self.tokens.any_word(name, true)
        };
        if !matched
            && depth > 0
            && let Some(parent) = key_path
                .rsplit_once('\\')
                .and_then(|(p, _)| p.rsplit('\\').next())
        {
            let combined = format!("{}{}", compact_alnum(parent), compact_alnum(name));
            if self.compact_phrases.contains(&combined) {
                matched = true;
            }
        }
        if matched && !has_installed_child {
            self.push_reg_key(root, key_path, name);
            return;
        }

        if depth >= 1 {
            self.scan_values(root, key_path, &key);
            return;
        }
        for child in sub {
            if self.guard.is_installed_name(&child) {
                continue;
            }
            let path = format!("{key_path}\\{child}");
            self.scan_software_key(root, &path, depth + 1);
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
                self.scan_software_key(root, &path, 0);
            }
        }
    }

    fn scan_dir(
        &mut self,
        dir: &Path,
        depth: usize,
        files: bool,
        skip_names: &[&str],
        items: &mut Vec<(LeftoverKind, PathBuf, &'static str)>,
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
                let installed = self.guard.is_installed_name(&name)
                    || self.guard.path_overlaps_location(&path)
                    || self.guard.contains_installed_child(&path);
                let matched = self.tokens.any_word(&name, true);
                if matched && !installed {
                    items.push((LeftoverKind::Folder, path, "Leftover folder"));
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
                if self.tokens.any_word(stem, true)
                    && !self.guard.path_overlaps_location(&path)
                    && !self.guard.mentions_installed(&name)
                    && !is_protected_location(&path)
                {
                    items.push((LeftoverKind::File, path, "Leftover file"));
                }
            }
        }
    }

    pub(super) fn scan_filesystem(&mut self) {
        let roots = FsRoots::from_env();
        self.scan_filesystem_roots(&roots);
    }

    pub(super) fn scan_filesystem_roots(&mut self, roots: &FsRoots) {
        let mut found: Vec<(LeftoverKind, PathBuf, &'static str)> = Vec::new();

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
                    if self.tokens.any_word(&name, true)
                        && !is_protected_location(&path)
                        && !self.guard.is_installed_name(&name)
                        && !self.guard.path_overlaps_location(&path)
                    {
                        found.push((LeftoverKind::Folder, path, "App data folder"));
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

        for (kind, path, label) in found {
            self.push_path(kind, &path, label);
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
                self.push_reg_key(key_ref.root, &key_path, label);
            }
        }
        for root in &target.source_roots {
            if is_protected_location(root) {
                continue;
            }
            if root.is_dir() {
                self.push_path(LeftoverKind::Folder, root, "Package folder");
            } else if root.is_file() {
                self.push_path(LeftoverKind::File, root, "Package file");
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
                self.push_path(LeftoverKind::Folder, location, "Install folder");
            } else if location.is_file() {
                self.push_path(LeftoverKind::File, location, "Install file");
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
                self.push_path(LeftoverKind::Folder, &data, "Store app data");
            }
            let container = local
                .join("Microsoft")
                .join("Windows")
                .join("AppContainer")
                .join("Storage")
                .join(family);
            if container.is_dir() {
                self.push_path(LeftoverKind::Folder, &container, "Store app container");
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
                self.push_reg_key(Root::Hkcu, &path, full);
            }
        }
        for name in [full, family] {
            let path = format!("{STORE_SYSTEM_APP_DATA_BASE}\\{name}");
            if self.reg.open(Root::Hkcu, &path, View::Bit64).is_some() {
                self.push_reg_key(Root::Hkcu, &path, name);
            }
        }
    }
}
