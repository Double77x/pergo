//! Installed tab actions: uninstall, leftover scan, location, and registry
//! entry removal.

use super::super::{
    JobKind, LeftoverState, Modal, PergoApp, QueuedAction, QueuedKind, Tab, plural, workers,
};
use crate::base::model::{CleanupTarget, InstalledItem};
use crate::base::util;
use crate::sources::cache::UninstallRecord;
use crate::tui::app::Mode;
use crate::ui::icons;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;

impl PergoApp {
    /// Ask to uninstall Installed rows, with confirmation when enabled.
    pub(in crate::gui) fn request_uninstall_installed(
        &mut self,
        targets: Vec<InstalledItem>,
        cx: &mut Context<Self>,
    ) {
        if targets.is_empty() {
            self.push_log("Select an item first.".to_string());
            cx.notify();
            return;
        }
        if self.progress_active() {
            let label = if targets.len() == 1 {
                format!("Uninstall {}", targets[0].name)
            } else {
                format!("Uninstall {} items", util::format_count(targets.len()))
            };
            self.queue_or_run(
                QueuedAction {
                    label,
                    kind: QueuedKind::UninstallInstalled(targets),
                },
                cx,
            );
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::UninstallInstalled(targets));
            cx.notify();
        } else {
            self.start_uninstall_installed(targets, cx);
        }
    }

    pub(in crate::gui) fn start_uninstall_installed(
        &mut self,
        targets: Vec<InstalledItem>,
        cx: &mut Context<Self>,
    ) {
        if targets.is_empty() {
            return;
        }
        self.modal = None;
        self.prepare_job();
        self.mode = Mode::Updating;
        self.job = JobKind::Uninstall;
        self.log.clear();
        self.progress = (0, targets.len());
        self.status = format!(
            "Uninstalling {} {}...",
            util::format_count(targets.len()),
            plural(targets.len(), "item", "items")
        );
        self.start_installed_job_items(&targets);
        workers::spawn_uninstall_installed(self.tx.clone(), targets, self.config.stop_on_error);
        cx.notify();
    }

    /// Scan leftovers for the selected Installed rows.
    pub(super) fn start_leftover_from_selection(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_installed();
        if selected.is_empty() {
            self.push_log("Select a program first.".to_string());
            cx.notify();
            return;
        }
        self.scan_leftovers_for(&selected, cx);
    }

    /// Open the leftover view for these rows and scan in the background.
    pub(in crate::gui) fn scan_leftovers_for(
        &mut self,
        targets: &[InstalledItem],
        cx: &mut Context<Self>,
    ) {
        if targets.is_empty() {
            return;
        }
        let names: Vec<String> = targets.iter().map(|p| p.name.clone()).collect();
        let icon_keys: Vec<String> = targets.iter().map(icons::item_key).collect();
        let cleanup: Vec<CleanupTarget> = targets
            .iter()
            .map(crate::cleanup::leftover::target_for)
            .collect();
        self.open_leftover_scan(cleanup, names, icon_keys, cx);
    }

    /// Open the leftover view for saved uninstall records. Targets are built
    /// on the scan worker thread so source-root lookups never block the UI.
    pub(in crate::gui) fn scan_leftovers_for_uninstalled(
        &mut self,
        records: &[UninstallRecord],
        cx: &mut Context<Self>,
    ) {
        if records.is_empty() {
            return;
        }
        let names: Vec<String> = records.iter().map(|r| r.item.name.clone()).collect();
        let icon_keys: Vec<String> = records.iter().map(|r| icons::item_key(&r.item)).collect();
        let items: Vec<InstalledItem> = records.iter().map(|r| r.item.clone()).collect();
        self.begin_leftover_scan(names, icon_keys, cx);
        workers::spawn_leftover_scan_items(self.tx.clone(), items);
    }

    /// Close any modal, switch to the Installed tab, and show the leftover
    /// view while the background scan runs.
    pub(in crate::gui) fn open_leftover_scan(
        &mut self,
        cleanup: Vec<CleanupTarget>,
        names: Vec<String>,
        icon_keys: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if cleanup.is_empty() {
            return;
        }
        self.begin_leftover_scan(names, icon_keys, cx);
        workers::spawn_leftover_scan(self.tx.clone(), cleanup);
    }

    /// Reset the leftover view and switch to it before a scan starts.
    fn begin_leftover_scan(
        &mut self,
        names: Vec<String>,
        icon_keys: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let scan_label = names.join(", ");
        self.modal = None;
        self.tab = Tab::Installed;
        self.leftovers_open = true;
        self.view_sort = None;
        self.leftovers = LeftoverState {
            names,
            icon_keys,
            items: Vec::new(),
            scanning: true,
            done: false,
        };
        self.status = "Scanning for leftover items...".to_string();
        self.push_log(format!("Scanning leftovers for: {scan_label}"));
        cx.notify();
    }

    /// Open the install folder of one Installed row.
    pub(in crate::gui) fn open_installed_location(&mut self, item: &InstalledItem) {
        match crate::sources::programs::open_install_location(&item.to_program()) {
            Ok(()) => self.push_log(format!("Opened the folder for {}.", item.name)),
            Err(e) => self.push_log(format!("    FAIL {e}")),
        }
    }

    pub(in crate::gui) fn open_remove_entry_confirm(
        &mut self,
        item: InstalledItem,
        cx: &mut Context<Self>,
    ) {
        if self.is_busy() {
            return;
        }
        if item.source != "programs" || item.registry_ref.is_none() {
            self.push_log("Only registry programs can remove their entry.".to_string());
            cx.notify();
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::RemoveEntry(Box::new(item)));
            cx.notify();
        } else {
            self.remove_entry(&item, cx);
        }
    }

    /// Delete the registry entry of one program after an optional backup.
    pub(in crate::gui) fn remove_entry(&mut self, item: &InstalledItem, cx: &mut Context<Self>) {
        self.modal = None;
        self.push_log(format!("Removing registry entry: {}", item.registry_key));
        if self.config.backup_before_delete {
            match crate::system::backup::create_registry_backup(&item.registry_key, &item.name) {
                Ok(entry) => self.push_log(format!("    Backup: {}", entry.file)),
                Err(e) => {
                    self.push_log(format!("    FAIL backup failed, entry not removed: {e}"));
                    cx.notify();
                    return;
                }
            }
        }
        if let Some(r) = &item.registry_ref {
            match crate::system::registry::delete_key(r.root, &r.key_path, r.view) {
                Ok(()) => self.push_log(format!("    ok: removed {}", item.name)),
                Err(e) => self.push_log(format!("    FAIL {e}")),
            }
        }
        self.installed_raw
            .retain(|p| !(p.source == item.source && p.id == item.id));
        self.installed
            .retain(|p| !(p.source == item.source && p.id == item.id));
        self.refresh_installed();
        cx.notify();
    }
}
