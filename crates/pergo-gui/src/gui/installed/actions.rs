//! Installed tab actions: uninstall, leftover scan, and location.

use super::super::{
    JobKind, LeftoverState, Modal, PergoApp, QueuedAction, QueuedKind, Tab, plural, workers,
};
use crate::ui::icons;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
use pergo_core::base::model::{CleanupTarget, InstalledItem};
use pergo_core::base::util;
use pergo_core::sources::cache::UninstallRecord;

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
        for target in &targets {
            if let Some(row) = self
                .installed
                .iter_mut()
                .find(|row| row.source == target.source && row.id == target.id)
            {
                row.selected = false;
            }
        }
        self.status = format!(
            "Uninstalling {} {}...",
            util::format_count(targets.len()),
            plural(targets.len(), "item", "items")
        );
        let label = if targets.len() == 1 {
            format!("Uninstalling {}", targets[0].name)
        } else {
            format!("Uninstalling {} items", util::format_count(targets.len()))
        };
        let items = Self::installed_job_items(&targets);
        let job_id =
            self.begin_running_job(JobKind::Uninstall, label.clone(), items, targets.len());
        self.push_log_run(label);
        workers::spawn_uninstall_installed(
            self.tx.clone(),
            targets,
            self.config.stop_on_error,
            job_id,
        );
        cx.notify();
    }

    /// Ask to repair Installed rows (Windows Installer programs only),
    /// with confirmation when enabled.
    pub(in crate::gui) fn request_repair_installed(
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
                format!("Repair {}", targets[0].name)
            } else {
                format!("Repair {} items", util::format_count(targets.len()))
            };
            self.queue_or_run(
                QueuedAction {
                    label,
                    kind: QueuedKind::RepairInstalled(targets),
                },
                cx,
            );
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::RepairInstalled(targets));
            cx.notify();
        } else {
            self.start_repair_installed(targets, cx);
        }
    }

    pub(in crate::gui) fn start_repair_installed(
        &mut self,
        targets: Vec<InstalledItem>,
        cx: &mut Context<Self>,
    ) {
        if targets.is_empty() {
            return;
        }
        self.modal = None;
        for target in &targets {
            if let Some(row) = self
                .installed
                .iter_mut()
                .find(|row| row.source == target.source && row.id == target.id)
            {
                row.selected = false;
            }
        }
        self.status = format!(
            "Repairing {} {}...",
            util::format_count(targets.len()),
            plural(targets.len(), "item", "items")
        );
        let label = if targets.len() == 1 {
            format!("Repairing {}", targets[0].name)
        } else {
            format!("Repairing {} items", util::format_count(targets.len()))
        };
        let items = Self::installed_job_items(&targets);
        let job_id = self.begin_running_job(JobKind::Repair, label.clone(), items, targets.len());
        self.push_log_run(label);
        workers::spawn_repair_installed(self.tx.clone(), targets, job_id);
        cx.notify();
    }

    /// Ask to move one JS global install to another manager, with
    /// confirmation when enabled. Every move goes through the shared
    /// queue: it runs at once when idle and queued behind any running
    /// job otherwise.
    pub(in crate::gui) fn request_swap_manager(
        &mut self,
        item: InstalledItem,
        target: String,
        cx: &mut Context<Self>,
    ) {
        if self.progress_active() {
            self.queue_swap_manager(item, target, cx);
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::SwapManager {
                item: Box::new(item),
                target,
            });
            cx.notify();
        } else {
            self.queue_swap_manager(item, target, cx);
        }
    }

    /// Enter one move in the shared queue (runs at once when idle).
    pub(in crate::gui) fn queue_swap_manager(
        &mut self,
        item: InstalledItem,
        target: String,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        let label = format!("Move {} to {target}", item.name);
        self.queue_or_run(
            QueuedAction {
                label,
                kind: QueuedKind::SwapManager {
                    item: Box::new(item),
                    target,
                },
            },
            cx,
        );
    }

    /// Start moving one Installed row to another manager at the same
    /// version: the target install runs first, then the source copy is
    /// removed and its leftovers are scanned.
    pub(in crate::gui) fn start_swap_manager(
        &mut self,
        item: InstalledItem,
        target: String,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        if let Some(row) = self
            .installed
            .iter_mut()
            .find(|row| row.source == item.source && row.id == item.id)
        {
            row.selected = false;
        }
        let name = item.name.clone();
        let source = item.source.clone();
        self.status = format!("Moving {name} from {source} to {target}...");
        let items = Self::installed_job_items(std::slice::from_ref(&item));
        let job_id = self.begin_running_job(
            JobKind::Swap,
            format!("Moving {name} from {source} to {target}"),
            items,
            1,
        );
        self.push_log_run(format!("Moving {name} from {source} to {target}"));
        workers::spawn_swap_manager(self.tx.clone(), item, target, job_id);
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
            .map(pergo_core::cleanup::leftover::target_for)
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
        if self.begin_leftover_scan(names, icon_keys, cx) {
            workers::spawn_leftover_scan_items(self.tx.clone(), items);
        }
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
        if self.begin_leftover_scan(names, icon_keys, cx) {
            workers::spawn_leftover_scan(self.tx.clone(), cleanup);
        }
    }

    /// Reset the leftover view and switch to it before a scan starts.
    /// Returns false when a scan is already running, so callers do not
    /// spawn a second one over the first.
    fn begin_leftover_scan(
        &mut self,
        names: Vec<String>,
        icon_keys: Vec<String>,
        cx: &mut Context<Self>,
    ) -> bool {
        // One leftover scan at a time from every entry point; a repeat
        // click keeps the running scan and its results.
        if self.leftovers.scanning {
            return false;
        }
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
        self.push_log_run(format!("Scanning leftovers for: {scan_label}"));
        cx.notify();
        true
    }

    /// Open the install folder of one Installed row.
    pub(in crate::gui) fn open_installed_location(&mut self, item: &InstalledItem) {
        match pergo_core::sources::programs::open_install_location(&item.to_program()) {
            Ok(()) => self.push_log(format!("Opened the folder for {}.", item.name)),
            Err(e) => self.log_error(e),
        }
    }
}
