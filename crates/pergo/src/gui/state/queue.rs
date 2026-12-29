//! Action queue and shared busy/log helpers.

use super::super::{PergoApp, QueuedAction, QueuedKind};
use super::super::log_format::{LogKind, LogLine};
use crate::tui::app::Mode;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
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
        if let Some(path) = &self.auto_log_path {
            crate::system::logs::append(path, &entry.export_text());
        }
        self.session_log.push(entry.clone());
        if self.session_log.len() > SESSION_LOG_LIMIT {
            let excess = self.session_log.len() - SESSION_LOG_LIMIT;
            self.session_log.drain(..excess);
        }
        self.log.push(entry);
        if self.log.len() > VISIBLE_LOG_LIMIT {
            let excess = self.log.len() - VISIBLE_LOG_LIMIT;
            self.log.drain(..excess);
        }
    }

    pub(in crate::gui) fn start_auto_log(&mut self) {
        if let Some(moved) = self.auto_log_path.take().and_then(|old| {
            old.file_name()
                .map(|name| crate::system::logs::logs_dir().join(name))
                .filter(|path| path.is_file())
        }) {
            self.auto_log_path = Some(moved);
            return;
        }
        match crate::system::logs::start_session() {
            Ok(path) => {
                for line in &self.session_log {
                    crate::system::logs::append(&path, &line.export_text());
                }
                self.auto_log_path = Some(path.clone());
                self.push_log(format!("Saving logs to {}.", path.display()));
            }
            Err(e) => {
                self.auto_log_path = None;
                self.push_log(format!("Failed to start the log file: {e}"));
            }
        }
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
