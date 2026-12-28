//! Installed scan state, leftovers, icons, and folder-size fill.

use super::super::table::Column;
use super::super::{LeftoverState, PergoApp, Tab, scan, workers};
use crate::base::cancel;
use crate::base::model::{InstalledItem, LeftoverItem};
use crate::base::util;
use crate::sources::{cache, inventory};
use crate::ui::icons;
use std::collections::HashSet;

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
        self.installed = next;
    }

    pub(super) fn on_installed_scan_done(&mut self) {
        if std::mem::take(&mut self.stop_requested) {
            cancel::reset();
            self.installed_scanning = false;
            self.status = "Installed scan stopped.".to_string();
            self.push_log("Installed scan stopped.".to_string());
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
        }
        self.installed_scanning = false;
        if self.installed_rescan {
            self.installed_rescan = false;
            self.installed_loaded = false;
            self.ensure_installed_scan();
            return;
        }
        self.installed_loaded = true;
        self.save_cache();
        self.uninstalled = cache::prune_uninstalled_for_installed(&self.installed);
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
        self.push_log(format!("Scanning leftovers for: {}", names.join(", ")));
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
        self.status.clone_from(&summary);
        self.push_log(summary);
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
        if !requests.is_empty() || !items.is_empty() {
            workers::spawn_icons(self.tx.clone(), requests, items);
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
