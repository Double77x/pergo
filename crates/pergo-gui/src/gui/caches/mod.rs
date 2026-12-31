//! Caches tab: package manager cache clearing and junk cleanup share one
//! table, one selection, and one Clear selected job.

mod render;
mod rows;

use super::{JobKind, Modal, PergoApp, QueuedAction, QueuedKind, workers};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
use pergo_core::base::model::JunkGroup;
use pergo_core::base::util;
use pergo_core::managers;
use pergo_core::messages::Mode;
pub(in crate::gui) use rows::CacheRowKey;
use std::path::{Path, PathBuf};

/// Busy label while the junk scan runs.
pub(super) const JUNK_SCAN_LABEL: &str = "Scanning junk files";

impl PergoApp {
    /// Start a background junk scan for the Caches tab. The scan only
    /// reads folders, so it runs alongside a queued job like the package
    /// cache size scan; only another lightweight scan (the `busy` label)
    /// blocks it. A cache clear rescans when it finishes, so results
    /// caught mid-clear never linger.
    pub(super) fn start_junk_scan(&mut self) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(JUNK_SCAN_LABEL.to_string());
        self.busy_started = Some(std::time::Instant::now());
        self.status = format!("{JUNK_SCAN_LABEL}...");
        self.push_log_run(JUNK_SCAN_LABEL.to_string());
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
        self.cache_dirs.clear();
        self.cache_stats_loaded = false;
        self.cache_stats_in_flight = managers::CACHE_MANAGERS.len();
        workers::spawn_cache_stats(&self.tx, managers::CACHE_MANAGERS);
    }

    pub(super) fn request_clear_caches(&mut self, cx: &mut Context<Self>) {
        let names = self.selected_cache_names();
        let groups = self.selected_junk();
        self.request_clear_targets(names, groups, cx);
    }

    /// Ask to clear one cache or junk row, from its context menu or preview.
    pub(super) fn request_clear_cache_row(&mut self, key: &CacheRowKey, cx: &mut Context<Self>) {
        match key {
            CacheRowKey::Manager(name) => {
                self.request_clear_targets(vec![name.clone()], Vec::new(), cx);
            }
            CacheRowKey::Junk(i) => {
                let Some(mut group) = self.junk.get(*i).cloned() else {
                    return;
                };
                group.selected = true;
                self.request_clear_targets(Vec::new(), vec![group], cx);
            }
        }
    }

    /// Confirm and queue a cache or junk clear for explicit targets.
    fn request_clear_targets(
        &mut self,
        names: Vec<String>,
        groups: Vec<JunkGroup>,
        cx: &mut Context<Self>,
    ) {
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
            self.modal = Some(Modal::ClearCaches { names, groups });
            cx.notify();
        } else {
            self.queue_clear_caches(names, groups, cx);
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
        } else if names.is_empty() && groups.len() == 1 {
            format!("Clear {}", groups[0].name)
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

    /// Run a confirmed cache and junk clear (queued when busy).
    pub(super) fn do_clear_targets(
        &mut self,
        names: Vec<String>,
        groups: Vec<JunkGroup>,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        if names.is_empty() && groups.is_empty() {
            return;
        }
        self.queue_clear_caches(names, groups, cx);
    }

    /// Main folder of one package manager cache, preferring an existing
    /// folder so an uncreated fallback path never opens an error.
    pub(super) fn cache_location(&self, name: &str) -> Option<PathBuf> {
        let dirs = self.cache_dirs.get(name)?;
        dirs.iter()
            .find(|dir| dir.is_dir())
            .or_else(|| dirs.first())
            .cloned()
    }

    /// Open the first folder or file behind one junk group or cache in
    /// Explorer, or reveal the file when the location is a file.
    pub(super) fn open_cache_location(&mut self, path: &Path) {
        let result = if path.is_dir() {
            util::open_folder(path)
        } else {
            util::reveal_file(path)
        };
        match result {
            Ok(()) => self.push_log(format!("Opened {}.", path.display())),
            Err(e) => self.log_error(e),
        }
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
        self.push_log_run(format!("Clearing selected items: {}", detail.join(", ")));
        workers::spawn_clean_gui(self.tx.clone(), names, groups);
        cx.notify();
    }
}
