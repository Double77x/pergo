//! Action queue and shared busy/log helpers.

use super::super::log_format::{LogKind, LogLine};
use super::super::{Modal, PergoApp, QueuedAction, QueuedKind};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
use pergo_core::base::model::Package;
use pergo_core::messages::{ItemState, Mode};
use std::io::Write as _;
use std::time::{Duration, Instant};

/// Visible log lines kept in memory for the log card.
const VISIBLE_LOG_LIMIT: usize = 600;
/// Session log lines kept for Copy log, Save log, and auto-save.
const SESSION_LOG_LIMIT: usize = 20_000;
/// How long the log must go quiet before a paused follow resumes by itself.
const LOG_FOLLOW_IDLE: Duration = Duration::from_secs(10);
/// Distance from the bottom (px) that still counts as at the bottom.
const LOG_BOTTOM_EPS: f32 = 8.0;

/// True when a scroll offset sits at (or within a line of) the bottom:
/// GPUI offsets run from `0` at the top to `-max_offset` at the bottom.
fn log_at_bottom(offset_y: f32, max_offset_y: f32) -> bool {
    offset_y + max_offset_y <= LOG_BOTTOM_EPS
}

/// True when two queued actions target the same package(s), used to drop
/// duplicates within one expanded batch before they reach the queue.
fn queued_actions_overlap(a: &QueuedAction, b: &QueuedAction) -> bool {
    match (&a.kind, &b.kind) {
        (QueuedKind::Update(x), QueuedKind::Update(y)) => x
            .iter()
            .any(|p| y.iter().any(|q| p.source == q.source && p.id == q.id)),
        (QueuedKind::Update(x), QueuedKind::UninstallPackage(y))
        | (QueuedKind::UninstallPackage(y), QueuedKind::Update(x)) => {
            x.iter().any(|p| p.source == y.source && p.id == y.id)
        }
        (QueuedKind::UninstallPackage(x), QueuedKind::UninstallPackage(y)) => {
            x.source == y.source && x.id == y.id
        }
        (QueuedKind::UninstallInstalled(x), QueuedKind::UninstallInstalled(y)) => x
            .iter()
            .any(|p| y.iter().any(|q| p.source == q.source && p.id == q.id)),
        (QueuedKind::InstallOne(x), QueuedKind::InstallOne(y)) => {
            x.source == y.source && x.id == y.id
        }
        (QueuedKind::ClearCaches { names: x, .. }, QueuedKind::ClearCaches { names: y, .. }) => {
            x.iter().any(|name| y.contains(name))
        }
        _ => false,
    }
}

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
        if self.log_follow {
            self.log_scroll.scroll_to_bottom();
        }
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
        if self.log_follow {
            self.log_scroll.scroll_to_bottom();
        }
    }

    /// Wipe the session log from the window: both the visible lines and
    /// the full session buffer behind Copy/Save. Lines written to an
    /// auto-save file stay in that file; the next line starts a fresh
    /// section there too.
    pub(in crate::gui) fn clear_log(&mut self, cx: &mut Context<Self>) {
        if self.session_log.is_empty() && self.log.is_empty() {
            return;
        }
        self.session_log.clear();
        self.log.clear();
        self.log_copied = false;
        self.log_follow = true;
        self.log_last_activity = Instant::now();
        self.log_scroll.scroll_to_bottom();
        cx.notify();
    }

    /// Re-enable auto-scroll from the floating button: back to the newest
    /// line, following again from here.
    pub(in crate::gui) fn resume_log_follow(&mut self, cx: &mut Context<Self>) {
        self.log_follow = true;
        self.log_last_activity = Instant::now();
        self.log_scroll.scroll_to_bottom();
        cx.notify();
    }

    /// Keep `log_follow` in step with the scroll handle. Wheel-up pauses
    /// immediately in the log pane; this covers scrollbar drags and
    /// scrolling back to the bottom, plus the idle resume: after
    /// [`LOG_FOLLOW_IDLE`] without log output, follow turns back on.
    /// Returns true when the follow state changed.
    pub(super) fn sync_log_follow(&mut self) -> bool {
        if !self.log_follow && self.log_last_activity.elapsed() >= LOG_FOLLOW_IDLE {
            self.log_follow = true;
            self.log_scroll.scroll_to_bottom();
            return true;
        }
        if !(self.log_expanded || self.log_fullscreen) {
            return false;
        }
        let max_y = f32::from(self.log_scroll.max_offset().y);
        if max_y <= 0.0 {
            return false;
        }
        let at_bottom = log_at_bottom(f32::from(self.log_scroll.offset().y), max_y);
        if self.log_follow == at_bottom {
            return false;
        }
        self.log_follow = at_bottom;
        true
    }

    fn append_log_entry(&mut self, entry: LogLine) {
        self.log_last_activity = Instant::now();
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
        // Let the buffer overshoot by a chunk before trimming: draining
        // on every line past the cap would memmove the whole buffer each
        // time, which a verbose job turns into visible jank.
        if self.session_log.len() > SESSION_LOG_LIMIT + 1000 {
            let excess = self.session_log.len() - SESSION_LOG_LIMIT;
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
                .map(|name| pergo_core::system::logs::logs_dir().join(name))
                .filter(|path| path.is_file())
        }) {
            self.auto_log_file = pergo_core::system::logs::open_append(&moved);
            self.auto_log_path = Some(moved);
            return;
        }
        match pergo_core::system::logs::start_session() {
            Ok(path) => {
                let mut writer = pergo_core::system::logs::open_append(&path);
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

    /// 1-based place of a runtime version in the pending uninstall batch,
    /// for the badge on its Runtimes row. Runtime actions bypass the
    /// shared queue (one at a time on their own busy flag), so positions
    /// come from the pending batch instead.
    pub(in crate::gui) fn queue_position_runtime(&self, tool: &str, spec: &str) -> Option<usize> {
        self.runtime_pending_uninstall
            .iter()
            .position(|(pending_tool, pending_spec)| pending_tool == tool && pending_spec == spec)
            .map(|idx| idx + 1)
    }

    /// Run `action` now when idle and unpaused, else append it to the queue.
    /// Bulk actions expand into one entry per item first, so a multi-select
    /// queued in one go appears in the queue exactly like queueing each item
    /// independently: the first item runs immediately when idle, the rest
    /// wait (and can be reordered or cancelled individually).
    pub(in crate::gui) fn queue_or_run(&mut self, action: QueuedAction, cx: &mut Context<Self>) {
        self.deselect_queued_targets(&action.kind);
        // Drop expanded actions whose target is already waiting in the
        // queue (or in this batch) or running now: re-running an update
        // right after itself is at best wasted work and, for pinned
        // reinstalls, turned a failed first attempt into a second one
        // against a tool the first attempt had already removed.
        let mut fresh: Vec<QueuedAction> = Vec::new();
        for queued in action.expand() {
            if self.action_already_queued(&queued)
                || fresh
                    .iter()
                    .any(|accepted| queued_actions_overlap(accepted, &queued))
            {
                self.push_log(format!("Already queued: {}", queued.label));
            } else {
                fresh.push(queued);
            }
        }
        let mut actions = fresh.into_iter();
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

    /// True when this action's target is already waiting in the queue or
    /// running in the current job.
    fn action_already_queued(&self, action: &QueuedAction) -> bool {
        let running = |source: &str, id: &str| {
            self.job_items.iter().any(|job| {
                job.source == source
                    && job.id == id
                    && matches!(job.state, ItemState::Running(_) | ItemState::Pending)
            })
        };
        match &action.kind {
            QueuedKind::Update(pkgs) => pkgs.iter().any(|pkg| {
                running(&pkg.source, &pkg.id)
                    || self.queue_position_package(&pkg.source, &pkg.id).is_some()
            }),
            QueuedKind::UninstallPackage(pkg) => {
                running(&pkg.source, &pkg.id)
                    || self.queue_position_package(&pkg.source, &pkg.id).is_some()
            }
            QueuedKind::UninstallInstalled(items) => items.iter().any(|item| {
                running(&item.source, &item.id)
                    || self
                        .queue_position_installed(&item.source, &item.id)
                        .is_some()
            }),
            QueuedKind::InstallOne(candidate) => {
                running(&candidate.source, &candidate.id)
                    || self
                        .queue_position_candidate(&candidate.source, &candidate.id)
                        .is_some()
            }
            QueuedKind::ClearCaches { names, groups } => {
                names
                    .iter()
                    .any(|name| self.queue_position_cache(Some(name), None).is_some())
                    || groups
                        .iter()
                        .any(|group| self.queue_position_cache(None, Some(&group.id)).is_some())
            }
            _ => false,
        }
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

#[cfg(test)]
mod tests {
    use super::super::super::{QueuedAction, QueuedKind};
    use super::{log_at_bottom, queued_actions_overlap};
    use pergo_core::base::model::Package;

    fn pkg(id: &str) -> Package {
        Package {
            name: id.to_string(),
            id: id.to_string(),
            current: "1.0.0".to_string(),
            available: "2.0.0".to_string(),
            source: "uvtool".to_string(),
            selected: false,
        }
    }

    #[test]
    fn queued_overlap_detects_same_target() {
        let update = |id: &str| QueuedAction {
            label: format!("Update {id}"),
            kind: QueuedKind::Update(vec![pkg(id)]),
        };
        let ruff = update("ruff");
        assert!(queued_actions_overlap(&ruff, &update("ruff")));
        assert!(!queued_actions_overlap(&ruff, &update("ty")));
        let uninstall = QueuedAction {
            label: "Uninstall ruff".to_string(),
            kind: QueuedKind::UninstallPackage(pkg("ruff")),
        };
        assert!(queued_actions_overlap(&ruff, &uninstall));
    }

    #[test]
    fn log_bottom_detection() {
        // Content fits the viewport: always at the bottom.
        assert!(log_at_bottom(0.0, 0.0));
        // Exactly at the bottom, and within a line of it.
        assert!(log_at_bottom(-100.0, 100.0));
        assert!(log_at_bottom(-96.0, 100.0));
        // Reading history: halfway and at the top are not the bottom.
        assert!(!log_at_bottom(-50.0, 100.0));
        assert!(!log_at_bottom(0.0, 100.0));
    }
}
