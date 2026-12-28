//! Action queue and shared busy/log helpers.

use super::super::{PergoApp, QueuedAction, QueuedKind};
use crate::tui::app::Mode;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;

impl PergoApp {
    /// True while a destructive job or a scan in another view runs.
    pub(in crate::gui) fn is_busy(&self) -> bool {
        self.mode == Mode::Updating || self.busy.is_some()
    }

    pub(in crate::gui) fn push_log(&mut self, line: String) {
        self.log.push(line);
        if self.log.len() > 600 {
            let excess = self.log.len() - 600;
            self.log.drain(..excess);
        }
        self.log_scroll.scroll_to_bottom();
    }

    /// True when starting a queued action now would collide with running work.
    pub(in crate::gui) fn queue_busy(&self) -> bool {
        self.progress_active() || self.install.searching
    }

    /// Run `action` now when idle and unpaused, else append it to the queue.
    /// Bulk actions expand into one entry per item first, so a multi-select
    /// queued in one go appears in the queue exactly like queueing each item
    /// independently: the first item runs immediately when idle, the rest
    /// wait (and can be reordered or cancelled individually).
    pub(in crate::gui) fn queue_or_run(&mut self, action: QueuedAction, cx: &mut Context<Self>) {
        let mut actions = action.expand().into_iter();
        if !(self.queue_paused || !self.queue.is_empty() || self.queue_busy())
            && let Some(first) = actions.next()
        {
            self.dispatch_queued(first, cx);
        }
        for queued in actions {
            self.push_log(format!("Queued: {}", queued.label));
            self.queue.push(queued);
        }
        cx.notify();
    }

    /// Start the next queued action when the app is idle and not paused.
    pub(in crate::gui) fn maybe_start_next_queued(&mut self, cx: &mut Context<Self>) {
        if self.queue_paused || self.queue.is_empty() || self.queue_busy() {
            return;
        }
        let action = self.queue.remove(0);
        self.push_log(format!("Running queued: {}", action.label));
        self.dispatch_queued(action, cx);
    }

    fn dispatch_queued(&mut self, action: QueuedAction, cx: &mut Context<Self>) {
        match action.kind {
            QueuedKind::Update(pkgs) => self.start_update_packages(pkgs),
            QueuedKind::UninstallPackage(pkg) => self.start_uninstall_package(pkg),
            QueuedKind::UninstallInstalled(items) => {
                self.start_uninstall_installed(items, cx);
            }
            QueuedKind::ClearCaches { names, groups } => {
                self.start_clear_caches(names, groups, cx);
            }
            QueuedKind::InstallOne(candidate) => self.do_install(&candidate, cx),
            QueuedKind::CleanerClean { kind, items } => {
                self.start_cleaner_clean_items(kind, items, cx);
            }
            QueuedKind::EvidenceErase(roots) => {
                self.start_evidence_erase_roots(roots, cx);
            }
            QueuedKind::LeftoverDelete(items) => self.do_leftover_delete(items, cx),
            QueuedKind::UnrecoverableDelete(items) => {
                self.start_unrecoverable_delete_items(items, cx);
            }
        }
    }
}
