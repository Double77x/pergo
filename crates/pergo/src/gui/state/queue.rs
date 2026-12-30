//! Action queue and shared busy/log helpers.

use super::super::log_format::{LogKind, LogLine};
use super::super::{Modal, PergoApp, QueuedAction, QueuedKind};
use crate::base::model::Package;
use crate::tui::app::Mode;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
use std::io::Write as _;

/// Visible log lines kept in memory for the log card.
const VISIBLE_LOG_LIMIT: usize = 600;
/// Session log lines kept for Copy log, Save log, and auto-save.
const SESSION_LOG_LIMIT: usize = 20_000;

impl PergoApp {
    /// True while a destructive job or a scan in another view runs.
    pub(in crate::gui) fn is_busy(&self) -> bool {
        self.mode == Mode::Updating || self.busy.is_some()
    }

    /// Set the status line and add the same text to the log.
    pub(in crate::gui) fn set_status_and_log(&mut self, text: String) {
        self.status.clone_from(&text);
        self.push_log(text);
    }

    /// Add an error line to the log; it renders in red.
    pub(in crate::gui) fn log_error(&mut self, detail: impl std::fmt::Display) {
        self.push_log(format!("FAIL {detail}"));
    }

    pub(in crate::gui) fn push_log(&mut self, line: String) {
        let entry = LogLine::parse(line);
        if entry.kind == LogKind::Header
            && self
                .log
                .last()
                .is_some_and(|prev| !matches!(prev.kind, LogKind::Blank | LogKind::Run))
        {
            self.append_log_entry(LogLine::blank());
        }
        self.append_log_entry(entry);
        self.log_scroll.scroll_to_bottom();
    }

    /// Start a new log section with two blank lines, then a divider and
    /// coloured marker labelled with what is about to run.
    pub(in crate::gui) fn push_log_run(&mut self, label: impl Into<String>) {
        let label = label.into();
        let has_content = self
            .session_log
            .iter()
            .rev()
            .any(|entry| entry.kind != LogKind::Blank);
        if has_content {
            while self
                .session_log
                .iter()
                .rev()
                .take_while(|entry| entry.kind == LogKind::Blank)
                .count()
                < 2
            {
                self.append_log_entry(LogLine::blank());
            }
        }
        self.append_log_entry(LogLine::run(label));
        self.log_scroll.scroll_to_bottom();
    }

    fn append_log_entry(&mut self, entry: LogLine) {
        if entry.kind == LogKind::Blank
            && self
                .session_log
                .iter()
                .rev()
                .take_while(|prev| prev.kind == LogKind::Blank)
                .count()
                >= 2
        {
            return;
        }
        if let Some(file) = &mut self.auto_log_file {
            let _ = write!(file, "{}\r\n", entry.export_text());
        }
        self.session_log.push(entry.clone());
        // Drain past the cap in chunks: trimming on every line past the cap
        // would shift the whole buffer each time.
        if self.session_log.len() > SESSION_LOG_LIMIT {
            let excess = self.session_log.len() - SESSION_LOG_LIMIT + 100;
            self.session_log.drain(..excess);
        }
        self.log.push(entry);
        if self.log.len() > VISIBLE_LOG_LIMIT {
            let excess = self.log.len() - VISIBLE_LOG_LIMIT + 60;
            self.log.drain(..excess);
        }
    }

    /// Flush buffered session log lines to disk. `drain` calls this after
    /// each batch, so a verbose job costs one write per batch, not per line.
    pub(super) fn flush_auto_log(&mut self) {
        if let Some(file) = &mut self.auto_log_file {
            let _ = file.flush();
        }
    }

    /// Start (or restart) the auto-saved session log in the current data
    /// folder, writing every log line collected so far.
    pub(in crate::gui) fn start_auto_log(&mut self) {
        if let Some(moved) = self.auto_log_path.take().and_then(|old| {
            old.file_name()
                .map(|name| crate::system::logs::logs_dir().join(name))
                .filter(|path| path.is_file())
        }) {
            self.auto_log_file = crate::system::logs::open_append(&moved);
            self.auto_log_path = Some(moved);
            return;
        }
        match crate::system::logs::start_session() {
            Ok(path) => {
                let mut writer = crate::system::logs::open_append(&path);
                if let Some(file) = &mut writer {
                    for line in &self.session_log {
                        let _ = write!(file, "{}\r\n", line.export_text());
                    }
                }
                self.auto_log_path = Some(path.clone());
                self.auto_log_file = writer;
                self.push_log(format!("Saving logs to {}.", path.display()));
            }
            Err(e) => {
                self.auto_log_path = None;
                self.auto_log_file = None;
                self.push_log(format!("Failed to start the log file: {e}"));
            }
        }
    }

    /// True when starting a queued action now would collide with running work.
    pub(in crate::gui) fn queue_busy(&self) -> bool {
        self.progress_active() || self.install.searching
    }

    /// Clear the selection of the rows `kind` acts on, for the Updates,
    /// Installed, Install, and Caches views. Called as actions enter the
    /// queue, so a queued row shows its badge unselected and cannot be
    /// queued twice by accident.
    fn deselect_queued_targets(&mut self, kind: &QueuedKind) {
        match kind {
            QueuedKind::Update(pkgs) => {
                for pkg in pkgs {
                    if let Some(row) = self
                        .packages
                        .iter_mut()
                        .find(|row| row.source == pkg.source && row.id == pkg.id)
                    {
                        row.selected = false;
                    }
                }
            }
            QueuedKind::UninstallPackage(pkg) => {
                if let Some(row) = self
                    .packages
                    .iter_mut()
                    .find(|row| row.source == pkg.source && row.id == pkg.id)
                {
                    row.selected = false;
                }
            }
            QueuedKind::UninstallInstalled(items) => {
                for item in items {
                    if let Some(row) = self
                        .installed
                        .iter_mut()
                        .find(|row| row.source == item.source && row.id == item.id)
                    {
                        row.selected = false;
                    }
                }
            }
            QueuedKind::ClearCaches { names, groups } => {
                for name in names {
                    self.cache_selected.remove(name);
                }
                for group in groups {
                    if let Some(row) = self.junk.iter_mut().find(|row| row.id == group.id) {
                        row.selected = false;
                    }
                }
            }
            QueuedKind::InstallOne(candidate) => {
                self.install
                    .clear_selection_for(&candidate.source, &candidate.id);
            }
            _ => {}
        }
    }

    /// 1-based place of a package in the waiting queue, for the badge on
    /// its Updates row. `None` when it is not queued.
    pub(in crate::gui) fn queue_position_package(&self, source: &str, id: &str) -> Option<usize> {
        self.queue
            .iter()
            .position(|action| match &action.kind {
                QueuedKind::Update(pkgs) => {
                    pkgs.iter().any(|pkg| pkg.source == source && pkg.id == id)
                }
                QueuedKind::UninstallPackage(pkg) => pkg.source == source && pkg.id == id,
                _ => false,
            })
            .map(|idx| idx + 1)
    }

    /// 1-based place of an Installed row in the waiting queue, for its badge.
    pub(in crate::gui) fn queue_position_installed(&self, source: &str, id: &str) -> Option<usize> {
        self.queue
            .iter()
            .position(|action| match &action.kind {
                QueuedKind::UninstallInstalled(items) => items
                    .iter()
                    .any(|item| item.source == source && item.id == id),
                _ => false,
            })
            .map(|idx| idx + 1)
    }

    /// 1-based place of an Install candidate in the waiting queue.
    pub(in crate::gui) fn queue_position_candidate(&self, source: &str, id: &str) -> Option<usize> {
        self.queue
            .iter()
            .position(|action| match &action.kind {
                QueuedKind::InstallOne(candidate) => {
                    candidate.source == source && candidate.id == id
                }
                _ => false,
            })
            .map(|idx| idx + 1)
    }

    /// 1-based place of a Caches row (manager name or junk group id) in
    /// the waiting queue, for its badge.
    pub(in crate::gui) fn queue_position_cache(
        &self,
        manager: Option<&str>,
        junk_id: Option<&str>,
    ) -> Option<usize> {
        self.queue
            .iter()
            .position(|action| match &action.kind {
                QueuedKind::ClearCaches { names, groups } => {
                    manager.is_some_and(|name| names.iter().any(|queued| queued == name))
                        || junk_id.is_some_and(|id| groups.iter().any(|group| group.id == id))
                }
                _ => false,
            })
            .map(|idx| idx + 1)
    }

    /// Run `action` now when idle and unpaused, else append it to the queue.
    /// Bulk actions expand into one entry per item first, so a multi-select
    /// queued in one go appears in the queue exactly like queueing each item
    /// independently: the first item runs immediately when idle, the rest
    /// wait (and can be reordered or cancelled individually).
    pub(in crate::gui) fn queue_or_run(&mut self, action: QueuedAction, cx: &mut Context<Self>) {
        self.deselect_queued_targets(&action.kind);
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

    /// Record a package whose new version uses a different install method
    /// and pause the queue until the user answers the prompt for it.
    pub(super) fn note_installer_type_changed(&mut self, pkg: Package) {
        if !self
            .installer_type_changed
            .iter()
            .any(|p| p.source == pkg.source && p.id == pkg.id)
        {
            self.installer_type_changed.push(pkg);
        }
        if !self.queue_paused {
            self.installer_auto_paused = true;
            self.queue_paused = true;
        }
    }

    /// Open the prompt for the first waiting package when nothing else is
    /// open or running. A prompt never replaces another modal.
    pub(in crate::gui) fn show_next_installer_prompt(&mut self) {
        if self.modal.is_some() || self.queue_busy() {
            return;
        }
        let Some(pkg) = self.installer_type_changed.first().cloned() else {
            return;
        };
        if !self.queue_paused {
            self.installer_auto_paused = true;
            self.queue_paused = true;
        }
        self.modal = Some(Modal::InstallerTypeChanged(pkg));
    }

    /// Answer the open install method prompt. Reinstalling runs straight
    /// away, ahead of the paused queue. Skipping resumes the queue at once
    /// when no prompts remain. When prompts remain after a reinstall, the
    /// next prompt waits for that job to finish (see `drain`).
    pub(in crate::gui) fn resolve_installer_type_changed(
        &mut self,
        reinstall: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(pkg) = self.installer_type_changed.first().cloned() else {
            self.modal = None;
            cx.notify();
            return;
        };
        self.installer_type_changed.remove(0);
        self.modal = None;
        if reinstall {
            self.start_reinstall_package(pkg);
        } else {
            let label = if pkg.name.trim().is_empty() {
                pkg.id.clone()
            } else {
                pkg.name.clone()
            };
            self.push_log(format!("Skipped {label}. The old version stays installed."));
        }
        if self.installer_type_changed.is_empty() {
            if self.installer_auto_paused {
                self.queue_paused = false;
                self.installer_auto_paused = false;
            }
            self.maybe_start_next_queued(cx);
        } else if !reinstall {
            self.show_next_installer_prompt();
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
            QueuedKind::FreeSpace(targets) => {
                self.start_free_space_targets(targets, cx);
            }
            QueuedKind::LeftoverDelete(items) => self.do_leftover_delete(items, cx),
            QueuedKind::UnrecoverableDelete(items) => {
                self.start_unrecoverable_delete_items(items, cx);
            }
            QueuedKind::Tool(index) => {
                self.start_tool(index, cx);
            }
        }
    }
}

/// Flush the buffered session log when the app goes away, so the last lines
/// of a session are not lost with the buffer.
impl Drop for PergoApp {
    fn drop(&mut self) {
        self.flush_auto_log();
    }
}
