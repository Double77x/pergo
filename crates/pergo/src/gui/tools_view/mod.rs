//! Tools tab: Windows tools, Browsers cleaner, Office cleaner, Windows
//! cleaner, Evidence remover, Unrecoverable delete, and Broken entries
//! (`system/dead_registry.rs`).
//!
//! Broken entries scans on open or Refresh. Delete asks for confirmation,
//! backs up the key first (a failed backup blocks that delete), deletes the
//! key, and removes matching rows from the Installed list and cache.

mod cleaners;
mod render;

use super::{JobKind, Modal, PergoApp, QueuedAction, QueuedKind, ToolPage, plural, workers};
use crate::base::model::{BrokenEntry, CleanItem};
use crate::base::util;
use crate::cleanup::cleaner::CleanKind;
use crate::cleanup::evidence;
use crate::cleanup::unrecoverable;
use crate::system::backup;
use crate::system::registry;
use crate::system::tools::{self, TOOLS};
use crate::tui::app::Mode;
use crate::ui::dialogs;
use crate::ui::theme;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use std::collections::HashSet;

fn card(toolbar: Div, list: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .rounded(theme::R_CARD)
        .bg(theme::card())
        .border_1()
        .border_color(theme::card_border())
        .overflow_hidden()
        .child(toolbar)
        .child(list)
}

fn toolbar(title: &'static str) -> Div {
    div()
        .h(theme::H_CARD_HEAD)
        .flex_none()
        .flex()
        .items_center()
        .gap(theme::GAP_MD)
        .px(theme::CARD_PAD)
        .border_b_1()
        .border_color(theme::divider())
        .child(theme::type_card_heading(div()).flex_none().child(title))
}

fn kind_key(kind: CleanKind) -> &'static str {
    match kind {
        CleanKind::Browsers => "browsers",
        CleanKind::Office => "office",
        CleanKind::Windows => "windows",
    }
}

/// Busy label while a cleaner page scans.
fn cleaner_scan_label(kind: CleanKind) -> &'static str {
    match kind {
        CleanKind::Browsers => "Scanning Browsers cleaner",
        CleanKind::Office => "Scanning Office cleaner",
        CleanKind::Windows => "Scanning Windows cleaner",
    }
}

impl PergoApp {
    pub(super) fn broken_entry_indices(&self) -> Vec<usize> {
        let filter = self.filter_text.to_lowercase();
        self.broken_entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                filter.is_empty()
                    || entry.name.to_lowercase().contains(&filter)
                    || entry.publisher.to_lowercase().contains(&filter)
                    || entry.version.to_lowercase().contains(&filter)
                    || entry.reason.to_lowercase().contains(&filter)
                    || entry.registry_key.to_lowercase().contains(&filter)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub(super) fn toggle_all_broken_entries(&mut self) {
        let idxs = self.broken_entry_indices();
        if idxs.is_empty() {
            return;
        }
        let all = idxs.iter().all(|&i| {
            self.broken_entries
                .get(i)
                .is_some_and(|entry| entry.selected)
        });
        for i in idxs {
            if let Some(entry) = self.broken_entries.get_mut(i) {
                entry.selected = !all;
            }
        }
    }

    /// Open the confirmation modal for the selected broken entries, or start
    /// the delete directly when confirmation is off.
    pub(super) fn start_broken_entry_delete(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let selected: Vec<BrokenEntry> = self
            .broken_entries
            .iter()
            .filter(|entry| entry.selected)
            .cloned()
            .collect();
        if selected.is_empty() {
            self.push_log("Select broken entries to remove first.".to_string());
            cx.notify();
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::BrokenEntriesDelete);
            cx.notify();
        } else {
            self.do_broken_entry_delete(cx);
        }
    }

    /// Back up and delete the selected keys, then remove them from the
    /// Installed list and cache.
    pub(super) fn do_broken_entry_delete(&mut self, cx: &mut Context<Self>) {
        self.modal = None;
        let entries: Vec<BrokenEntry> = self
            .broken_entries
            .iter()
            .filter(|entry| entry.selected)
            .cloned()
            .collect();
        if entries.is_empty() {
            return;
        }
        self.push_log(format!(
            "Removing {} broken registry {}...",
            util::format_count(entries.len()),
            plural(entries.len(), "entry", "entries")
        ));
        let mut removed_keys: HashSet<String> = HashSet::new();
        let mut ok = 0usize;
        let mut fail = 0usize;
        for entry in &entries {
            let Some(reg) = &entry.registry else {
                fail += 1;
                continue;
            };
            if self.config.backup_before_delete {
                match backup::create_registry_backup(&entry.registry_key, &entry.name) {
                    Ok(saved) => self.push_log(format!("    Backup: {}", saved.file)),
                    Err(e) => {
                        self.push_log(format!("    FAIL backup failed, entry not removed: {e}"));
                        fail += 1;
                        continue;
                    }
                }
            }
            match registry::delete_key(reg.root, &reg.key_path, reg.view) {
                Ok(()) => {
                    ok += 1;
                    self.push_log(format!("    ok: removed {}", entry.name));
                    removed_keys.insert(entry.registry_key.to_ascii_lowercase());
                }
                Err(e) => {
                    fail += 1;
                    self.push_log(format!("    FAIL {e}"));
                }
            }
        }
        if !removed_keys.is_empty() {
            self.broken_entries
                .retain(|entry| !removed_keys.contains(&entry.registry_key.to_ascii_lowercase()));
            self.installed
                .retain(|item| !removed_keys.contains(&item.registry_key.to_ascii_lowercase()));
            self.installed_raw
                .retain(|item| !removed_keys.contains(&item.registry_key.to_ascii_lowercase()));
            self.save_cache();
        }
        for entry in &mut self.broken_entries {
            entry.selected = false;
        }
        self.broken_scanned = true;
        self.status = format!(
            "Removed {} broken {}, {} failed.",
            util::format_count(ok),
            plural(ok, "entry", "entries"),
            util::format_count(fail)
        );
        let status = self.status.clone();
        self.push_log(status);
        cx.notify();
    }

    fn launch_tool(&mut self, index: usize) {
        let Some(tool) = TOOLS.get(index) else {
            return;
        };
        let name = tool.name;
        match tools::launch(tool) {
            Ok(()) => self.push_log(format!("Opened {name}.")),
            Err(e) => self.push_log(format!("    FAIL {name}: {e}")),
        }
    }

    // --- Tools actions and state ---

    /// Switch the Tools tab page and start its scan when needed.
    pub(super) fn ensure_tool_page(&mut self, page: ToolPage) {
        self.tool_page = page;
        match page {
            ToolPage::Evidence => {
                if !self.evidence_scanned {
                    self.evidence_drives = evidence::drives();
                    self.evidence_scanned = true;
                }
            }
            ToolPage::BrokenEntries if !self.broken_scanned && !self.broken_scanning => {
                self.start_broken_scan();
            }
            ToolPage::Browsers
                if !self.browser_scanned && !self.is_busy() && self.mode != Mode::Updating =>
            {
                self.start_cleaner_scan(CleanKind::Browsers);
            }
            ToolPage::Office
                if !self.office_scanned && !self.is_busy() && self.mode != Mode::Updating =>
            {
                self.start_cleaner_scan(CleanKind::Office);
            }
            ToolPage::Windows
                if !self.windows_scanned && !self.is_busy() && self.mode != Mode::Updating =>
            {
                self.start_cleaner_scan(CleanKind::Windows);
            }
            _ => {}
        }
    }

    /// Refresh the active Tools page from the shared Refresh action.
    pub(super) fn refresh_tool_page(&mut self) {
        match self.tool_page {
            ToolPage::Browsers => {
                self.set_cleaner_scanned(CleanKind::Browsers, false);
                self.start_cleaner_scan(CleanKind::Browsers);
            }
            ToolPage::Office => {
                self.set_cleaner_scanned(CleanKind::Office, false);
                self.start_cleaner_scan(CleanKind::Office);
            }
            ToolPage::Windows => {
                self.set_cleaner_scanned(CleanKind::Windows, false);
                self.start_cleaner_scan(CleanKind::Windows);
            }
            ToolPage::Evidence => {
                self.evidence_drives = evidence::drives();
                self.evidence_scanned = true;
            }
            ToolPage::BrokenEntries => {
                self.start_broken_scan();
            }
            _ => self.push_log("Windows tools are always available.".to_string()),
        }
    }

    pub(super) fn cleaner_items(&self, kind: CleanKind) -> &[CleanItem] {
        match kind {
            CleanKind::Browsers => &self.browser_items,
            CleanKind::Office => &self.office_items,
            CleanKind::Windows => &self.windows_items,
        }
    }

    pub(super) fn cleaner_items_mut(&mut self, kind: CleanKind) -> &mut Vec<CleanItem> {
        match kind {
            CleanKind::Browsers => &mut self.browser_items,
            CleanKind::Office => &mut self.office_items,
            CleanKind::Windows => &mut self.windows_items,
        }
    }

    pub(super) fn cleaner_scanned(&self, kind: CleanKind) -> bool {
        match kind {
            CleanKind::Browsers => self.browser_scanned,
            CleanKind::Office => self.office_scanned,
            CleanKind::Windows => self.windows_scanned,
        }
    }

    pub(super) fn set_cleaner_scanned(&mut self, kind: CleanKind, scanned: bool) {
        match kind {
            CleanKind::Browsers => self.browser_scanned = scanned,
            CleanKind::Office => self.office_scanned = scanned,
            CleanKind::Windows => self.windows_scanned = scanned,
        }
    }

    /// Start a background broken entries scan, with busy status and log
    /// feedback like the other scans.
    pub(super) fn start_broken_scan(&mut self) {
        if self.broken_scanning || self.is_busy() || self.mode == Mode::Updating {
            return;
        }
        self.broken_scanning = true;
        self.busy = Some("Scanning broken registry entries".to_string());
        self.busy_started = Some(std::time::Instant::now());
        self.status = "Scanning broken registry entries...".to_string();
        self.push_log("Scanning broken registry entries...".to_string());
        workers::spawn_broken_scan(self.tx.clone());
    }

    pub(super) fn start_cleaner_scan(&mut self, kind: CleanKind) {
        if self.is_busy() || self.mode == Mode::Updating {
            return;
        }
        let label = cleaner_scan_label(kind);
        self.busy = Some(label.to_string());
        self.busy_started = Some(std::time::Instant::now());
        self.status = format!("{label}...");
        workers::spawn_cleaner_scan(self.tx.clone(), kind);
    }

    pub(super) fn start_cleaner_clean(&mut self, kind: CleanKind, cx: &mut Context<Self>) {
        let selected = self
            .cleaner_items(kind)
            .iter()
            .filter(|i| i.selected)
            .count();
        if selected == 0 {
            self.push_log("Select items to clean first.".to_string());
            cx.notify();
            return;
        }
        if self.progress_active() {
            self.do_cleaner_clean(kind, cx);
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::CleanerConfirm(kind));
            cx.notify();
        } else {
            self.do_cleaner_clean(kind, cx);
        }
    }

    pub(super) fn do_cleaner_clean(&mut self, kind: CleanKind, cx: &mut Context<Self>) {
        let items: Vec<CleanItem> = self
            .cleaner_items(kind)
            .iter()
            .filter(|i| i.selected)
            .cloned()
            .collect();
        if items.is_empty() {
            return;
        }
        self.modal = None;
        let label = format!("Clean {} traces", super::cleaner_label(kind));
        self.queue_or_run(
            QueuedAction {
                label,
                kind: QueuedKind::CleanerClean { kind, items },
            },
            cx,
        );
    }

    pub(super) fn start_cleaner_clean_items(
        &mut self,
        kind: CleanKind,
        items: Vec<CleanItem>,
        cx: &mut Context<Self>,
    ) {
        self.prepare_job();
        self.mode = Mode::Updating;
        self.job = JobKind::Cleaner;
        self.cleaner_job = Some(kind);
        self.log.clear();
        self.log_expanded = true;
        self.progress = (0, 1);
        self.status = format!("Cleaning {} traces...", super::cleaner_label(kind));
        self.push_log(format!(
            "Cleaning {} selected items...",
            util::format_count(items.len())
        ));
        workers::spawn_cleaner_clean(self.tx.clone(), kind, items);
        cx.notify();
    }

    pub(super) fn start_evidence_erase(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<String> = self
            .evidence_drives
            .iter()
            .filter(|d| d.selected)
            .map(|d| d.root.clone())
            .collect();
        if roots.is_empty() {
            self.push_log("Select a drive first.".to_string());
            cx.notify();
            return;
        }
        if self.progress_active() {
            self.do_evidence_erase(cx);
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::EvidenceConfirm);
            cx.notify();
        } else {
            self.do_evidence_erase(cx);
        }
    }

    pub(super) fn do_evidence_erase(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<String> = self
            .evidence_drives
            .iter()
            .filter(|d| d.selected)
            .map(|d| d.root.clone())
            .collect();
        if roots.is_empty() {
            return;
        }
        self.modal = None;
        let label = format!("Erase free space · {}", roots.join(", "));
        self.queue_or_run(
            QueuedAction {
                label,
                kind: QueuedKind::EvidenceErase(roots),
            },
            cx,
        );
    }

    pub(super) fn start_evidence_erase_roots(
        &mut self,
        roots: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        self.prepare_job();
        self.mode = Mode::Updating;
        self.job = JobKind::Evidence;
        self.log.clear();
        self.log_expanded = true;
        self.progress = (0, 1);
        self.status = "Erasing free space on selected drives...".to_string();
        self.push_log(format!("Erasing free space on: {}", roots.join(", ")));
        workers::spawn_evidence_erase(self.tx.clone(), roots);
        cx.notify();
    }

    fn add_unrecoverable(&mut self, path: &std::path::Path, already_msg: &'static str) {
        match unrecoverable::item_for(path) {
            Ok(item) => {
                if self
                    .unrecoverable
                    .iter()
                    .any(|i| i.path.eq_ignore_ascii_case(&item.path))
                {
                    self.push_log(already_msg.to_string());
                } else {
                    self.push_log(format!("Queued for permanent delete: {}", item.path));
                    self.unrecoverable.push(item);
                }
            }
            Err(e) => self.push_log(format!("    FAIL {e}")),
        }
    }

    pub(super) fn add_unrecoverable_files(&mut self, window: &mut Window) {
        let Some(hwnd) = dialogs::window_hwnd(window) else {
            self.push_log("Could not open the file dialog.".to_string());
            return;
        };
        let files = dialogs::open_files_dialog(hwnd);
        let before = self.unrecoverable.len();
        for path in &files {
            self.add_unrecoverable(path, "That file is already in the list.");
        }
        if self.unrecoverable.len() == before {
            self.push_log("No new files added.".to_string());
        }
    }

    pub(super) fn add_unrecoverable_folder(&mut self, window: &mut Window) {
        let Some(hwnd) = dialogs::window_hwnd(window) else {
            self.push_log("Could not open the folder dialog.".to_string());
            return;
        };
        let Some(path) = dialogs::open_folder_dialog(hwnd) else {
            return;
        };
        self.add_unrecoverable(&path, "That folder is already in the list.");
    }

    pub(super) fn remove_unrecoverable(&mut self, index: usize) {
        if index < self.unrecoverable.len() {
            let item = self.unrecoverable.remove(index);
            self.push_log(format!("Removed from queue: {}", item.path));
        }
    }

    pub(super) fn start_unrecoverable_delete(&mut self, cx: &mut Context<Self>) {
        if self.unrecoverable.is_empty() {
            self.push_log("Add files or folders first.".to_string());
            cx.notify();
            return;
        }
        if self.progress_active() {
            self.do_unrecoverable_delete(cx);
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::UnrecoverableConfirm);
            cx.notify();
        } else {
            self.do_unrecoverable_delete(cx);
        }
    }

    pub(super) fn do_unrecoverable_delete(&mut self, cx: &mut Context<Self>) {
        if self.unrecoverable.is_empty() {
            return;
        }
        let items = self.unrecoverable.clone();
        self.modal = None;
        let label = format!("Delete {} items forever", util::format_count(items.len()));
        self.queue_or_run(
            QueuedAction {
                label,
                kind: QueuedKind::UnrecoverableDelete(items),
            },
            cx,
        );
    }

    pub(super) fn start_unrecoverable_delete_items(
        &mut self,
        items: Vec<crate::base::model::UnrecoverableItem>,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        self.prepare_job();
        self.mode = Mode::Updating;
        self.job = JobKind::Unrecoverable;
        self.log.clear();
        self.log_expanded = true;
        self.progress = (0, items.len());
        self.status = format!(
            "Overwriting and deleting {} items...",
            util::format_count(items.len())
        );
        workers::spawn_unrecoverable_delete(self.tx.clone(), items);
        cx.notify();
    }
}
