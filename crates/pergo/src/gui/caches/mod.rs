//! Caches tab: package manager cache clearing and junk cleanup share one
//! table, one selection, and one Clear selected job.

mod render;
mod rows;

use super::{JobKind, Modal, PergoApp, QueuedAction, QueuedKind, workers};
use crate::base::model::JunkGroup;
use crate::base::util;
use crate::managers;
use crate::tui::app::Mode;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;

/// Busy label while the junk scan runs.
pub(super) const JUNK_SCAN_LABEL: &str = "Scanning junk files";

impl PergoApp {
    /// Start a background junk scan for the Caches tab.
    pub(super) fn start_junk_scan(&mut self) {
        if self.busy.is_some() || self.mode == Mode::Updating {
            return;
        }
        self.busy = Some(JUNK_SCAN_LABEL.to_string());
        self.busy_started = Some(std::time::Instant::now());
        self.status = format!("{JUNK_SCAN_LABEL}...");
        self.push_log(format!("{JUNK_SCAN_LABEL}..."));
        workers::spawn_junk_scan(self.tx.clone());
    }

    /// Start background size scans for the package manager caches. Each
    /// manager finishes on its own thread and updates its row when done.
    pub(super) fn start_cache_stats_scan(&mut self) {
        if self.cache_stats_in_flight > 0 {
            self.cache_stats_rescan = true;
            return;
        }
        self.cache_stats.clear();
        self.cache_stats_loaded = false;
        self.cache_stats_in_flight = managers::CACHE_MANAGERS.len();
        workers::spawn_cache_stats(&self.tx, managers::CACHE_MANAGERS);
    }

    pub(super) fn request_clear_caches(&mut self, cx: &mut Context<Self>) {
        let names = self.selected_cache_names();
        let groups = self.selected_junk();
        if names.is_empty() && groups.is_empty() {
            self.push_log("Select caches or junk files first.".to_string());
            cx.notify();
            return;
        }
        if self.progress_active() {
            self.queue_clear_caches(names, groups, cx);
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::ClearCaches);
            cx.notify();
        } else {
            self.do_clear_caches(cx);
        }
    }

    fn queue_clear_caches(
        &mut self,
        names: Vec<String>,
        groups: Vec<JunkGroup>,
        cx: &mut Context<Self>,
    ) {
        let label = if names.len() == 1 && groups.is_empty() {
            format!("Clear {} cache", names[0])
        } else {
            format!(
                "Clear {} items",
                util::format_count(names.len() + usize::from(!groups.is_empty()))
            )
        };
        self.queue_or_run(
            QueuedAction {
                label,
                kind: QueuedKind::ClearCaches { names, groups },
            },
            cx,
        );
    }

    /// Run cache clearing and junk cleaning in one job (queued when busy).
    pub(super) fn do_clear_caches(&mut self, cx: &mut Context<Self>) {
        let names = self.selected_cache_names();
        let groups = self.selected_junk();
        if names.is_empty() && groups.is_empty() {
            return;
        }
        self.modal = None;
        self.queue_clear_caches(names, groups, cx);
    }

    pub(super) fn start_clear_caches(
        &mut self,
        names: Vec<String>,
        groups: Vec<JunkGroup>,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        self.prepare_job();
        self.mode = Mode::Updating;
        self.job = JobKind::Cache;
        self.log.clear();
        self.log_expanded = true;
        let total = names.len() + usize::from(!groups.is_empty());
        self.progress = (0, total);
        self.status = "Clearing selected caches...".to_string();
        let mut detail = Vec::new();
        if !names.is_empty() {
            detail.push(format!("{} caches", util::format_count(names.len())));
        }
        if !groups.is_empty() {
            let files: usize = groups.iter().map(|g| g.files).sum();
            detail.push(format!("{} junk files", util::format_count(files)));
        }
        self.push_log(format!("Clearing selected items: {}.", detail.join(", ")));
        workers::spawn_clean_gui(self.tx.clone(), names, groups);
        cx.notify();
    }

    /// Cache rows for confirmation text: selected cache count and junk totals.
    pub(super) fn cache_confirm_totals(&self) -> (usize, usize, u64) {
        let names = self.selected_cache_names();
        let groups = self.selected_junk();
        let files: usize = groups.iter().map(|g| g.files).sum();
        let bytes: u64 = groups.iter().map(|g| g.size).sum();
        (names.len(), files, bytes)
    }
}
