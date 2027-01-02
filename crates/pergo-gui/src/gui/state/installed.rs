//! Installed scan state, leftovers, icons, and folder-size fill.

use super::super::table::Column;
use super::super::{LeftoverState, PergoApp, Tab, scan, workers};
use crate::ui::icons;
use pergo_core::base::cancel;
use pergo_core::base::model::{InstalledItem, LeftoverItem, Package};
use pergo_core::base::util;
use pergo_core::sources::{cache, inventory};
use std::collections::{HashMap, HashSet};

/// True when a path contains a `WindowsApps` segment, ignoring ASCII case.
fn has_windowsapps_path(location: &str) -> bool {
    let needle = b"\\windowsapps\\";
    location
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

/// True when an Installed row's size still needs computing from its folder:
/// unknown yet, with a real folder to walk. Store apps are excluded (their
/// `WindowsApps` folders are not walked), as are `WindowsApps` paths generally.
fn size_is_candidate(item: &InstalledItem) -> bool {
    item.size_kb == 0
        && !item.store_app
        && item.source != "ms_store"
        && !item.install_location.trim().is_empty()
        && !has_windowsapps_path(&item.install_location)
}

/// Pick the best Installed row to pair with an Updates package, for opening
/// its folder or reusing its icon. A row with an install folder wins over one
/// without; inside each group, prefer the same source and id, then the same
/// id, then the same name (ignoring case).
fn resolve_installed_target<'a>(
    pkg: &Package,
    installed: &'a [InstalledItem],
    raw: &'a [InstalledItem],
) -> Option<&'a InstalledItem> {
    best_installed_target(pkg, installed.iter().chain(raw.iter()))
}

/// Best candidate by the folder-then-match-rank score, in iteration
/// order for ties. Callers pass candidates in scan order.
fn best_installed_target<'a>(
    pkg: &Package,
    candidates: impl Iterator<Item = &'a InstalledItem>,
) -> Option<&'a InstalledItem> {
    let mut best: Option<((u8, u8), &InstalledItem)> = None;
    for item in candidates {
        let rank = if item.source == pkg.source && item.id == pkg.id {
            0
        } else if item.id == pkg.id {
            1
        } else if !pkg.name.trim().is_empty()
            && item.name.trim().eq_ignore_ascii_case(pkg.name.trim())
        {
            2
        } else {
            continue;
        };
        let lacks_folder = u8::from(item.install_location.trim().is_empty());
        let score = (lacks_folder, rank);
        if best.is_none_or(|(best_score, _)| score < best_score) {
            best = Some((score, item));
        }
    }
    best.map(|(_, item)| item)
}

impl PergoApp {
    /// Start a fresh Installed scan after rows change.
    pub(in crate::gui) fn refresh_installed(&mut self) {
        if self.installed_scanning {
            self.installed_rescan = true;
            return;
        }
        self.installed_cached = false;
        self.installed_loaded = false;
        self.installed_raw.clear();
        self.installed.clear();
        self.bump_installed_generation();
        self.ensure_installed_scan();
    }

    pub(super) fn on_installed_source(
        &mut self,
        source: &str,
        result: Result<Vec<InstalledItem>, String>,
    ) {
        if self.installed_cached {
            self.installed.clear();
            self.installed_raw.clear();
            self.installed_cached = false;
            self.bump_installed_generation();
        }
        match result {
            // Nothing new arrived, so the deduped list cannot change.
            Ok(items) if items.is_empty() => return,
            Ok(items) => self.installed_raw.extend(items),
            Err(e) => {
                self.push_log(format!("ERR: {source}: {e}"));
                return;
            }
        }
        // Dedupe walks the whole raw list, so during a scan it runs at most
        // every 250 ms instead of once per source. The scan-done handler
        // always runs a final dedupe with every row included.
        let due = self
            .last_dedupe
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(250));
        if due {
            self.last_dedupe = Some(std::time::Instant::now());
            self.refresh_installed_deduped();
        }
    }

    /// Rebuild the deduped installed list from the raw rows, keeping the
    /// current selection by (source, id).
    fn refresh_installed_deduped(&mut self) {
        let selected: HashSet<(&str, &str)> = self
            .installed
            .iter()
            .filter(|i| i.selected)
            .map(|i| (i.source.as_str(), i.id.as_str()))
            .collect();
        let mut next = inventory::dedupe(&self.installed_raw);
        for item in &mut next {
            item.selected = selected.contains(&(item.source.as_str(), item.id.as_str()));
        }
        drop(selected);
        self.installed_duplicate_keys = inventory::duplicate_groups(&self.installed_raw)
            .iter()
            .flat_map(|group| group.iter().map(|row| format!("{}|{}", row.source, row.id)))
            .collect();
        self.installed = next;
        self.bump_installed_generation();
    }

    pub(super) fn on_installed_scan_done(&mut self) {
        if std::mem::take(&mut self.stop_requested) {
            cancel::reset();
            self.installed_scanning = false;
            self.set_status_and_log("Installed scan stopped.".to_string());
            return;
        }
        if let Some(started) = self.inst_step_started.take() {
            self.record_duration("scan-installed", started.elapsed().as_millis() as u64);
        }
        self.inst_scan_started = None;
        if self.installed_cached {
            self.installed.clear();
            self.installed_raw.clear();
            self.installed_cached = false;
            self.bump_installed_generation();
        }
        self.installed_scanning = false;
        if self.installed_rescan {
            self.installed_rescan = false;
            self.installed_loaded = false;
            self.ensure_installed_scan();
            return;
        }
        self.refresh_installed_deduped();
        self.installed_loaded = true;
        self.save_cache();
        self.uninstalled = cache::prune_uninstalled_for_installed(&self.installed);
        // A package icon requested before Installed rows arrived may have been
        // marked missing. Retry rows that now have a matching Installed item.
        for pkg in &self.packages {
            let key = icons::package_key(pkg);
            if !self.icons.contains_key(&key)
                && resolve_installed_target(pkg, &self.installed, &self.installed_raw).is_some()
            {
                self.icons_requested.remove(&key);
            }
        }
        self.load_missing_icons();
    }

    pub(super) fn on_leftovers_started(&mut self, names: &[String]) {
        self.leftovers_open = true;
        self.tab = Tab::Installed;
        self.leftovers = LeftoverState {
            names: names.to_vec(),
            icon_keys: Vec::new(),
            items: Vec::new(),
            scanning: true,
            done: false,
        };
        self.view_sort = None;
        self.status = "Scanning for leftover items...".to_string();
        self.push_log_run(format!("Scanning leftovers for: {}", names.join(", ")));
        self.refresh_installed();
    }

    pub(super) fn on_leftovers_done(&mut self, items: Vec<LeftoverItem>) {
        self.leftovers.scanning = false;
        self.leftovers.done = true;
        let count = items.len();
        self.leftovers.items = items;
        let summary = if count == 0 {
            "No leftover items found.".to_string()
        } else if count == 1 {
            "1 leftover item found.".to_string()
        } else {
            format!("{} leftover items found.", util::format_count(count))
        };
        self.set_status_and_log(summary);
    }

    /// Website URL for an Updates row: release metadata first, then a
    /// matching Installed row when it has one.
    pub(in crate::gui) fn package_website(&self, pkg: &Package) -> Option<String> {
        let from_info = self
            .package_info
            .get(&pergo_core::sources::release::info_key(
                &pkg.source,
                &pkg.id,
            ))
            .and_then(|info| info.homepage.as_deref())
            .map(str::trim)
            .filter(|url| !url.is_empty());
        if let Some(url) = from_info {
            return Some(url.to_string());
        }
        self.installed
            .iter()
            .find(|item| item.source == pkg.source && item.id == pkg.id)
            .map(|item| item.website.trim())
            .filter(|url| !url.is_empty())
            .map(str::to_string)
    }

    /// Open the install folder of one Updates package row. Tries manager
    /// folder conventions first, then the best matching Installed row from any
    /// source (winget update rows for MSI/EXE apps live under `programs`).
    pub(in crate::gui) fn open_package_location(&mut self, pkg: &Package) {
        if let Some(dir) = icons::package_location(&pkg.source, &pkg.id) {
            match util::open_folder(&dir) {
                Ok(()) => self.push_log(format!("Opened the folder for {}.", pkg.name)),
                Err(e) => self.log_error(e),
            }
            return;
        }
        if let Some(item) =
            resolve_installed_target(pkg, &self.installed, &self.installed_raw).cloned()
        {
            self.open_installed_location(&item);
            return;
        }
        self.log_error(format!("No install folder found for {}.", pkg.name));
    }

    /// Ask the GUI to load app icons that are not in the icon map yet. Keys
    /// already requested are skipped so source updates do not start duplicate
    /// icon threads for the same rows.
    pub(in crate::gui) fn load_missing_icons(&mut self) {
        let mut requests: Vec<icons::IconRequest> = Vec::new();
        // Installed rows are queued unbuilt; the icon worker builds their
        // requests (which probe the filesystem) off the UI thread.
        let mut items = Vec::new();
        for item in &self.installed {
            let key = icons::item_key(item);
            if self.icons.contains_key(&key) || self.icons_requested.contains(&key) {
                continue;
            }
            self.icons_requested.insert(key);
            items.push(item.clone());
        }
        // Index installed rows once, so resolving each package below is a
        // map lookup instead of a fresh scan of both lists. Candidates
        // keep scan order (see `best_installed_target` tie-breaking).
        let mut by_source_id: HashMap<(&str, &str), (usize, &InstalledItem)> = HashMap::new();
        let mut by_id: HashMap<&str, Vec<(usize, &InstalledItem)>> = HashMap::new();
        let mut by_name: HashMap<String, Vec<(usize, &InstalledItem)>> = HashMap::new();
        for (order, item) in self
            .installed
            .iter()
            .chain(self.installed_raw.iter())
            .enumerate()
        {
            by_source_id
                .entry((item.source.as_str(), item.id.as_str()))
                .or_insert((order, item));
            by_id
                .entry(item.id.as_str())
                .or_default()
                .push((order, item));
            let name_key = item.name.trim().to_ascii_lowercase();
            if !name_key.is_empty() {
                by_name.entry(name_key).or_default().push((order, item));
            }
        }
        // Hidden and skipped entries can outlive their Updates row (a
        // package with no newer version, or a fresh app start), so queue
        // their icons too; the shared key check skips duplicates.
        let hidden_packages: Vec<Package> = self
            .config
            .hidden_packages
            .iter()
            .map(|entry| Package {
                name: entry.name.clone(),
                id: entry.id.clone(),
                current: String::new(),
                available: String::new(),
                source: entry.source.clone(),
                selected: false,
            })
            .collect();
        let mut packages = Vec::new();
        for pkg in self.packages.iter().chain(hidden_packages.iter()) {
            let key = icons::package_key(pkg);
            if self.icons.contains_key(&key) || self.icons_requested.contains(&key) {
                continue;
            }
            self.icons_requested.insert(key);
            let mut candidates: Vec<(usize, &InstalledItem)> = Vec::new();
            if let Some(pair) = by_source_id.get(&(pkg.source.as_str(), pkg.id.as_str())) {
                candidates.push(*pair);
            }
            if let Some(list) = by_id.get(pkg.id.as_str()) {
                candidates.extend(list.iter().copied());
            }
            let pkg_name = pkg.name.trim();
            if !pkg_name.is_empty()
                && let Some(list) = by_name.get(&pkg_name.to_ascii_lowercase())
            {
                candidates.extend(list.iter().copied());
            }
            candidates.sort_by_key(|&(order, _)| order);
            candidates.dedup_by(|a, b| a.0 == b.0);
            let installed =
                best_installed_target(pkg, candidates.into_iter().map(|(_, item)| item)).cloned();
            packages.push((pkg.clone(), installed));
        }
        for record in &self.uninstalled {
            let key = icons::item_key(&record.item);
            if self.icons.contains_key(&key) || self.icons_requested.contains(&key) {
                continue;
            }
            self.icons_requested.insert(key);
            items.push(record.item.clone());
        }
        for entry in &self.autorun {
            let key = icons::autorun_key(entry);
            if self.icons.contains_key(&key) || self.icons_requested.contains(&key) {
                continue;
            }
            if let Some(request) = icons::autorun_request(entry) {
                self.icons_requested.insert(request.key.clone());
                requests.push(request);
            }
        }
        for group in &self.junk {
            let key = icons::junk_key(group);
            if self.icons.contains_key(&key) || self.icons_requested.contains(&key) {
                continue;
            }
            if let Some(request) = icons::junk_request(group) {
                self.icons_requested.insert(request.key.clone());
                requests.push(request);
            }
        }
        if !requests.is_empty() || !items.is_empty() || !packages.is_empty() {
            workers::spawn_icons(self.tx.clone(), requests, items, packages);
        }
    }

    /// Queue folder-size computation for Installed rows that need it, when
    /// the Installed tab is showing and either the Size column or the
    /// details pane needs the value. Called every render; the attempted set
    /// makes repeat calls cheap no-ops.
    pub(in crate::gui) fn ensure_size_fill(&mut self) {
        if self.tab != Tab::Installed {
            return;
        }
        let size_visible = self
            .config
            .is_column_visible("installed", Column::Size.key(), false);
        if !size_visible && !self.details_layout_enabled() {
            return;
        }
        // Cheap exit once every candidate has been attempted: counting
        // candidates reads fields only, while the loop below clones a
        // key per candidate before checking the attempted set.
        let candidates = self
            .installed
            .iter()
            .filter(|item| size_is_candidate(item))
            .count();
        if self.size_attempted.len() >= candidates {
            return;
        }
        let mut jobs = Vec::new();
        for item in &self.installed {
            if !size_is_candidate(item) {
                continue;
            }
            let key = (item.source.clone(), item.id.clone());
            if self.size_attempted.contains(&key) {
                continue;
            }
            self.size_attempted.insert(key.clone());
            self.size_in_flight.insert(key.clone());
            let path = util::expand_env(item.install_location.trim().trim_matches('"'));
            jobs.push((key, std::path::PathBuf::from(path)));
        }
        if !jobs.is_empty() {
            workers::spawn_size_fill(self.tx.clone(), jobs);
        }
    }

    pub(super) fn ensure_installed_scan(&mut self) {
        if self.installed_scanning || (self.installed_loaded && !self.installed_cached) {
            return;
        }
        if !self.installed_cached {
            self.installed.clear();
            self.installed_raw.clear();
            self.bump_installed_generation();
        }
        self.installed_scanning = true;
        self.size_in_flight.clear();
        self.size_attempted.clear();
        self.installed_progress = (0, 0);
        self.installed_scanning_name.clear();
        // Scan every source and keep the rows cached. Source checkboxes and the
        // system-component option filter the cached list without a new scan.
        let sources: Vec<String> = inventory::SOURCES
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        scan::spawn_installed_scan_gui(self.tx.clone(), sources, true);
    }

    /// Save the installed list for the next start.
    pub(in crate::gui) fn save_cache(&self) {
        cache::save(&self.installed);
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_installed_target;
    use pergo_core::base::model::{InstalledItem, Package};

    fn pkg(source: &str, id: &str, name: &str) -> Package {
        Package {
            name: name.to_string(),
            id: id.to_string(),
            current: String::new(),
            available: String::new(),
            source: source.to_string(),
            selected: false,
        }
    }

    fn item(source: &str, id: &str, name: &str, location: &str) -> InstalledItem {
        InstalledItem {
            source: source.to_string(),
            id: id.to_string(),
            name: name.to_string(),
            install_location: location.to_string(),
            ..InstalledItem::default()
        }
    }

    #[test]
    fn location_target_matches_across_sources_and_prefers_folder() {
        let p = pkg("winget", "ArtCraft.PhotoCraft", "PhotoCraft");
        let empty = item("programs", r"HKLM\Uninstall\PhotoCraft", "PhotoCraft", "");
        let located = item(
            "programs",
            r"HKLM\Uninstall\PhotoCraftOther",
            "PhotoCraft",
            r"C:\Program Files\ArtCraft\PhotoCraft",
        );
        let installed = [empty];
        let raw = [located];
        let Some(found) = resolve_installed_target(&p, &installed, &raw) else {
            panic!("cross-source name match");
        };
        assert_eq!(
            found.install_location,
            r"C:\Program Files\ArtCraft\PhotoCraft"
        );
    }

    #[test]
    fn location_target_prefers_same_source_and_id() {
        let p = pkg("winget", "Example.App", "Example App");
        let other = item(
            "programs",
            r"HKLM\Uninstall\Example",
            "Example App",
            r"C:\Program Files\Example",
        );
        let same_source = item("winget", "Example.App", "Other Name", r"C:\Winget");
        let installed = [other];
        let raw = [same_source];
        let Some(found) = resolve_installed_target(&p, &installed, &raw) else {
            panic!("same source row");
        };
        assert_eq!(found.install_location, r"C:\Winget");
    }

    #[test]
    fn location_target_returns_none_without_match() {
        let p = pkg("winget", "Missing.App", "Missing App");
        let other = item(
            "programs",
            r"HKLM\Uninstall\Other",
            "Other App",
            r"C:\Other",
        );
        assert!(resolve_installed_target(&p, &[other], &[]).is_none());
    }
}
