//! Action queue and shared busy/log helpers.

use super::super::log_format::{LogKind, LogLine};
use super::super::{JobItem, JobKind, Modal, PergoApp, QueuedAction, QueuedKind};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
use pergo_core::base::model::Package;
use pergo_core::messages::{ItemState, Mode};
use pergo_core::sources::runtimes::RuntimeAction;
use std::io::Write as _;

/// Resources one queued action locks. Two actions that lock the same
/// package, manager, disk, or registry never run at the same time.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResourceSet {
    pub(crate) packages: Vec<(String, String)>,
    pub(crate) managers: Vec<String>,
    pub(crate) disk: bool,
    pub(crate) registry: bool,
}

fn lock_package(set: &mut ResourceSet, source: &str, id: &str) {
    let pair = (source.to_string(), id.to_string());
    if !set.packages.contains(&pair) {
        set.packages.push(pair);
    }
    lock_manager(set, source);
}

fn lock_manager(set: &mut ResourceSet, manager: &str) {
    if !set.managers.iter().any(|existing| existing == manager) {
        set.managers.push(manager.to_string());
    }
}

/// Lock set for one queued action kind.
pub(crate) fn resources_of(kind: &QueuedKind) -> ResourceSet {
    let mut set = ResourceSet::default();
    match kind {
        QueuedKind::Update(pkgs)
        | QueuedKind::InstallBundle(pkgs)
        | QueuedKind::Rollback { packages: pkgs, .. } => {
            for pkg in pkgs {
                lock_package(&mut set, &pkg.source, &pkg.id);
            }
        }
        QueuedKind::UninstallPackage(pkg) => lock_package(&mut set, &pkg.source, &pkg.id),
        QueuedKind::UninstallInstalled(items) => {
            for item in items {
                lock_package(&mut set, &item.source, &item.id);
            }
        }
        QueuedKind::RepairInstalled(items) => {
            for item in items {
                lock_package(&mut set, &item.source, &item.id);
            }
            // Repairs run through Windows Installer, like registry work.
            set.registry = true;
        }
        QueuedKind::InstallOne(candidate) => {
            lock_package(&mut set, &candidate.source, &candidate.id);
        }
        QueuedKind::SwapManager { item, target } => {
            lock_package(&mut set, &item.source, &item.id);
            lock_manager(&mut set, target);
        }
        QueuedKind::ClearCaches { names, .. } => {
            for name in names {
                lock_manager(&mut set, name);
            }
        }
        QueuedKind::Runtime { tool, .. } => lock_manager(&mut set, tool),
        QueuedKind::CleanerClean { .. }
        | QueuedKind::FreeSpace(_)
        | QueuedKind::LeftoverDelete(_)
        | QueuedKind::UnrecoverableDelete(_)
        | QueuedKind::DiskDelete { .. } => set.disk = true,
        QueuedKind::AutorunRun(_)
        | QueuedKind::AutorunRemove(_)
        | QueuedKind::AutorunService { .. }
        | QueuedKind::AutorunTask { .. }
        | QueuedKind::PathFix(_)
        | QueuedKind::BrokenDelete(_) => set.registry = true,
        QueuedKind::Tool(_) => {
            set.disk = true;
            set.registry = true;
        }
    }
    set
}

/// Fallback locks for jobs started outside the queue dispatcher.
pub(crate) fn fallback_resources(kind: JobKind, items: &[JobItem]) -> ResourceSet {
    let mut set = ResourceSet::default();
    for item in items {
        lock_package(&mut set, &item.source, &item.id);
    }
    match kind {
        JobKind::Cleaner
        | JobKind::FreeSpace
        | JobKind::LeftoverDelete
        | JobKind::Unrecoverable
        | JobKind::DiskDelete
        | JobKind::DiskDeletePermanent => set.disk = true,
        JobKind::Autorun | JobKind::BrokenDelete => set.registry = true,
        JobKind::Tool => {
            set.disk = true;
            set.registry = true;
        }
        _ => {}
    }
    set
}

/// True when two lock sets share a package, manager, disk, or registry.
pub(crate) fn conflicts(a: &ResourceSet, b: &ResourceSet) -> bool {
    a.disk && b.disk
        || a.registry && b.registry
        || a.packages
            .iter()
            .any(|package| b.packages.contains(package))
        || a.managers
            .iter()
            .any(|manager| b.managers.contains(manager))
}

/// Index of the first queued action that can start now: capacity available
/// and no lock conflict with a running job. FIFO except skipped blocked
/// entries. With capacity 1 and nothing running this is the head.
pub(crate) fn pick_next_compatible(
    queue: &[QueuedAction],
    running: &[ResourceSet],
    capacity: usize,
) -> Option<usize> {
    if capacity == 0 || running.len() >= capacity {
        return None;
    }
    queue.iter().position(|action| {
        let resources = resources_of(&action.kind);
        !running.iter().any(|active| conflicts(&resources, active))
    })
}

/// Visible log lines kept in memory for the log card.
const VISIBLE_LOG_LIMIT: usize = 600;
/// Session log lines kept for Copy log, Save log, and auto-save.
const SESSION_LOG_LIMIT: usize = 20_000;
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
        (QueuedKind::RepairInstalled(x), QueuedKind::RepairInstalled(y)) => x
            .iter()
            .any(|p| y.iter().any(|q| p.source == q.source && p.id == q.id)),
        (QueuedKind::RepairInstalled(x), QueuedKind::UninstallInstalled(y))
        | (QueuedKind::UninstallInstalled(y), QueuedKind::RepairInstalled(x)) => x
            .iter()
            .any(|p| y.iter().any(|q| p.source == q.source && p.id == q.id)),
        (QueuedKind::SwapManager { item: x, .. }, QueuedKind::SwapManager { item: y, .. }) => {
            x.source == y.source && x.id == y.id
        }
        (QueuedKind::SwapManager { item: x, .. }, QueuedKind::UninstallInstalled(y))
        | (QueuedKind::UninstallInstalled(y), QueuedKind::SwapManager { item: x, .. }) => {
            y.iter().any(|q| q.source == x.source && q.id == x.id)
        }
        (QueuedKind::InstallOne(x), QueuedKind::InstallOne(y)) => {
            x.source == y.source && x.id == y.id
        }
        (QueuedKind::InstallBundle(x), QueuedKind::InstallBundle(y)) => x
            .iter()
            .any(|p| y.iter().any(|q| p.source == q.source && p.id == q.id)),
        (QueuedKind::InstallBundle(x), QueuedKind::Update(y))
        | (QueuedKind::Update(y), QueuedKind::InstallBundle(x)) => x
            .iter()
            .any(|p| y.iter().any(|q| p.source == q.source && p.id == q.id)),
        (QueuedKind::InstallBundle(x), QueuedKind::InstallOne(y))
        | (QueuedKind::InstallOne(y), QueuedKind::InstallBundle(x)) => {
            x.iter().any(|p| p.source == y.source && p.id == y.id)
        }
        (QueuedKind::InstallBundle(x), QueuedKind::UninstallPackage(y))
        | (QueuedKind::UninstallPackage(y), QueuedKind::InstallBundle(x)) => {
            x.iter().any(|p| p.source == y.source && p.id == y.id)
        }
        (QueuedKind::Rollback { packages: x, .. }, QueuedKind::Rollback { packages: y, .. }) => x
            .iter()
            .any(|p| y.iter().any(|q| p.source == q.source && p.id == q.id)),
        (QueuedKind::Rollback { packages: x, .. }, QueuedKind::Update(y))
        | (QueuedKind::Update(y), QueuedKind::Rollback { packages: x, .. }) => x
            .iter()
            .any(|p| y.iter().any(|q| p.source == q.source && p.id == q.id)),
        (QueuedKind::Rollback { packages: x, .. }, QueuedKind::InstallOne(y))
        | (QueuedKind::InstallOne(y), QueuedKind::Rollback { packages: x, .. }) => {
            x.iter().any(|p| p.source == y.source && p.id == y.id)
        }
        (QueuedKind::Rollback { packages: x, .. }, QueuedKind::UninstallPackage(y))
        | (QueuedKind::UninstallPackage(y), QueuedKind::Rollback { packages: x, .. }) => {
            x.iter().any(|p| p.source == y.source && p.id == y.id)
        }
        (QueuedKind::Rollback { packages: x, .. }, QueuedKind::InstallBundle(y))
        | (QueuedKind::InstallBundle(y), QueuedKind::Rollback { packages: x, .. }) => x
            .iter()
            .any(|p| y.iter().any(|q| p.source == q.source && p.id == q.id)),
        (QueuedKind::Rollback { packages: x, .. }, QueuedKind::UninstallInstalled(y))
        | (QueuedKind::UninstallInstalled(y), QueuedKind::Rollback { packages: x, .. }) => x
            .iter()
            .any(|p| y.iter().any(|q| p.source == q.source && p.id == q.id)),
        (QueuedKind::Rollback { packages: x, .. }, QueuedKind::RepairInstalled(y))
        | (QueuedKind::RepairInstalled(y), QueuedKind::Rollback { packages: x, .. }) => x
            .iter()
            .any(|p| y.iter().any(|q| p.source == q.source && p.id == q.id)),
        (QueuedKind::ClearCaches { names: x, .. }, QueuedKind::ClearCaches { names: y, .. }) => {
            x.iter().any(|name| y.contains(name))
        }
        (
            QueuedKind::Runtime {
                tool: tool_a,
                action: action_a,
                ..
            },
            QueuedKind::Runtime {
                tool: tool_b,
                action: action_b,
                ..
            },
        ) => {
            tool_a == tool_b
                && runtime_action_specs(action_a)
                    .iter()
                    .any(|spec| runtime_action_specs(action_b).contains(spec))
        }
        (QueuedKind::AutorunRun(x), QueuedKind::AutorunRun(y))
        | (QueuedKind::AutorunRemove(x), QueuedKind::AutorunRemove(y)) => {
            x.iter().any(|e| y.iter().any(|other| e.id == other.id))
        }
        (
            QueuedKind::AutorunService { entries: x, .. },
            QueuedKind::AutorunService { entries: y, .. },
        )
        | (
            QueuedKind::AutorunTask { entries: x, .. },
            QueuedKind::AutorunTask { entries: y, .. },
        ) => x.iter().any(|e| y.iter().any(|other| e.id == other.id)),
        (QueuedKind::PathFix(x), QueuedKind::PathFix(y)) => x.iter().any(|e| {
            y.iter()
                .any(|other| e.hive == other.hive && e.index == other.index)
        }),
        (QueuedKind::BrokenDelete(x), QueuedKind::BrokenDelete(y)) => x.iter().any(|e| {
            y.iter()
                .any(|other| e.registry_key.eq_ignore_ascii_case(&other.registry_key))
        }),
        _ => false,
    }
}

/// Version specs a runtime action acts on, for overlap, dedupe, and badges.
fn runtime_action_specs(action: &RuntimeAction) -> Vec<&str> {
    match action {
        RuntimeAction::Install(version) | RuntimeAction::SetDefault(version) => {
            vec![version.as_str()]
        }
        RuntimeAction::Uninstall(specs) => specs.iter().map(String::as_str).collect(),
    }
}

impl PergoApp {
    /// True while a destructive job or a scan in another view runs.
    pub(in crate::gui) fn is_busy(&self) -> bool {
        self.mode == Mode::Updating || self.busy.is_some() || !self.running_jobs.is_empty()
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
        self.log_scroll.scroll_to_bottom();
        cx.notify();
    }

    /// Re-enable auto-scroll from the floating button: back to the newest
    /// line, following again from here.
    pub(in crate::gui) fn resume_log_follow(&mut self, cx: &mut Context<Self>) {
        self.log_follow = true;
        self.log_scroll.scroll_to_bottom();
        cx.notify();
    }

    /// Keep `log_follow` in step with the scroll handle. Wheel-up pauses
    /// immediately in the log pane; this covers scrollbar drags and
    /// scrolling back to the bottom. Follow never resumes on its own
    /// while the user is above the bottom: reading history must not be
    /// yanked back down when the log goes quiet.
    /// Returns true when the follow state changed.
    pub(super) fn sync_log_follow(&mut self) -> bool {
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

    /// Clear the selection of the rows `kind` acts on. Called as actions
    /// enter the queue, so a queued row shows its badge unselected and
    /// cannot be queued twice by accident.
    fn deselect_queued_targets(&mut self, kind: &QueuedKind) {
        match kind {
            QueuedKind::Update(pkgs)
            | QueuedKind::InstallBundle(pkgs)
            | QueuedKind::Rollback { packages: pkgs, .. } => {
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
            QueuedKind::UninstallInstalled(items) | QueuedKind::RepairInstalled(items) => {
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
            QueuedKind::Runtime { tool, action, .. } => {
                let specs = runtime_action_specs(action);
                if let Some(state) = self.runtimes.iter_mut().find(|t| t.tool == tool) {
                    for version in &mut state.versions {
                        if specs.contains(&version.spec.as_str()) {
                            version.selected = false;
                        }
                    }
                }
            }
            QueuedKind::AutorunRun(entries)
            | QueuedKind::AutorunRemove(entries)
            | QueuedKind::AutorunService { entries, .. }
            | QueuedKind::AutorunTask { entries, .. } => {
                for entry in &mut self.autorun {
                    if entries.iter().any(|queued| queued.id == entry.id) {
                        entry.selected = false;
                    }
                }
            }
            QueuedKind::PathFix(findings) => {
                for finding in findings {
                    self.path_selected.remove(finding);
                }
            }
            QueuedKind::BrokenDelete(entries) => {
                for entry in &mut self.broken_entries {
                    if entries.iter().any(|queued| {
                        queued
                            .registry_key
                            .eq_ignore_ascii_case(&entry.registry_key)
                    }) {
                        entry.selected = false;
                    }
                }
            }
            QueuedKind::SwapManager { item, .. } => {
                if let Some(row) = self
                    .installed
                    .iter_mut()
                    .find(|row| row.source == item.source && row.id == item.id)
                {
                    row.selected = false;
                }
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
                QueuedKind::Update(pkgs)
                | QueuedKind::InstallBundle(pkgs)
                | QueuedKind::Rollback { packages: pkgs, .. } => {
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
                QueuedKind::UninstallInstalled(items) | QueuedKind::RepairInstalled(items) => items
                    .iter()
                    .any(|item| item.source == source && item.id == id),
                QueuedKind::SwapManager { item, .. } => item.source == source && item.id == id,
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

    /// 1-based place of a runtime version in the shared waiting queue,
    /// for the badge on its Runtimes row.
    pub(in crate::gui) fn queue_position_runtime(&self, tool: &str, spec: &str) -> Option<usize> {
        self.queue
            .iter()
            .position(|action| match &action.kind {
                QueuedKind::Runtime {
                    tool: queued_tool,
                    action: queued_action,
                    ..
                } => queued_tool == tool && runtime_action_specs(queued_action).contains(&spec),
                _ => false,
            })
            .map(|idx| idx + 1)
    }

    /// 1-based place of an Autorun entry in the waiting queue.
    fn queue_position_autorun(&self, id: &str) -> Option<usize> {
        let contains = |entries: &[pergo_core::base::model::AutorunEntry]| {
            entries.iter().any(|entry| entry.id == id)
        };
        self.queue
            .iter()
            .position(|action| match &action.kind {
                QueuedKind::AutorunRun(entries) | QueuedKind::AutorunRemove(entries) => {
                    contains(entries)
                }
                QueuedKind::AutorunService { entries, .. }
                | QueuedKind::AutorunTask { entries, .. } => contains(entries),
                _ => false,
            })
            .map(|idx| idx + 1)
    }

    /// 1-based place of a broken entry in the waiting queue.
    pub(in crate::gui) fn queue_position_broken(&self, registry_key: &str) -> Option<usize> {
        self.queue
            .iter()
            .position(|action| match &action.kind {
                QueuedKind::BrokenDelete(entries) => entries
                    .iter()
                    .any(|entry| entry.registry_key.eq_ignore_ascii_case(registry_key)),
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
        for queued in fresh {
            let capacity = self.config.max_parallel_operations.max(1) as usize;
            let running: Vec<ResourceSet> = self
                .running_jobs
                .iter()
                .map(|job| job.resources.clone())
                .collect();
            let resources = resources_of(&queued.kind);
            let can_start = !self.queue_paused
                && self.queue.is_empty()
                && running.len() < capacity
                && !running.iter().any(|active| conflicts(&resources, active));
            if can_start {
                self.dispatch_queued(queued, cx);
            } else {
                self.push_log(format!("Queued: {}", queued.label));
                self.queue.push(queued);
            }
        }
        if !self.queue_paused {
            self.maybe_start_next_queued(cx);
        }
        cx.notify();
    }

    /// True when this action's target is already waiting in the queue or
    /// running in the current job.
    fn action_already_queued(&self, action: &QueuedAction) -> bool {
        let running = |source: &str, id: &str| {
            self.running_jobs
                .iter()
                .flat_map(|job| job.items.iter())
                .chain(self.job_items.iter())
                .any(|job| {
                    job.source == source
                        && job.id == id
                        && matches!(job.state, ItemState::Running(_) | ItemState::Pending)
                })
        };
        match &action.kind {
            QueuedKind::Update(pkgs)
            | QueuedKind::InstallBundle(pkgs)
            | QueuedKind::Rollback { packages: pkgs, .. } => pkgs.iter().any(|pkg| {
                running(&pkg.source, &pkg.id)
                    || self.queue_position_package(&pkg.source, &pkg.id).is_some()
            }),
            QueuedKind::UninstallPackage(pkg) => {
                running(&pkg.source, &pkg.id)
                    || self.queue_position_package(&pkg.source, &pkg.id).is_some()
            }
            QueuedKind::UninstallInstalled(items) | QueuedKind::RepairInstalled(items) => {
                items.iter().any(|item| {
                    running(&item.source, &item.id)
                        || self
                            .queue_position_installed(&item.source, &item.id)
                            .is_some()
                })
            }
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
            QueuedKind::Runtime { tool, action, .. } => {
                let specs = runtime_action_specs(action);
                specs
                    .iter()
                    .any(|spec| self.queue_position_runtime(tool, spec).is_some())
                    || self
                        .runtime_running
                        .as_ref()
                        .is_some_and(|(running_tool, running)| {
                            running_tool == tool
                                && runtime_action_specs(running)
                                    .iter()
                                    .any(|spec| specs.contains(spec))
                        })
            }
            QueuedKind::AutorunRun(entries)
            | QueuedKind::AutorunRemove(entries)
            | QueuedKind::AutorunService { entries, .. }
            | QueuedKind::AutorunTask { entries, .. } => entries
                .iter()
                .any(|entry| self.queue_position_autorun(&entry.id).is_some()),
            QueuedKind::BrokenDelete(entries) => entries
                .iter()
                .any(|entry| self.queue_position_broken(&entry.registry_key).is_some()),
            QueuedKind::SwapManager { item, .. } => {
                running(&item.source, &item.id)
                    || self
                        .queue_position_installed(&item.source, &item.id)
                        .is_some()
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
    /// away, ahead of the paused queue. Skipping hides the package from
    /// updates (it can only be updated this way, so leaving it listed
    /// would fail the same way on every scan) and resumes the queue at
    /// once when no prompts remain. When prompts remain after a
    /// reinstall, the next prompt waits for that job to finish (see
    /// `drain`).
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
            self.hide_package(&pkg);
            self.push_log(format!(
                "Hidden {label} from updates. Restore it from Hidden anytime."
            ));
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

    /// Start queued actions while capacity and resource locks allow.
    pub(in crate::gui) fn maybe_start_next_queued(&mut self, cx: &mut Context<Self>) {
        if self.queue_paused || self.queue.is_empty() {
            return;
        }
        let capacity = self.config.max_parallel_operations.max(1) as usize;
        loop {
            let running: Vec<ResourceSet> = self
                .running_jobs
                .iter()
                .map(|job| job.resources.clone())
                .collect();
            let Some(index) = pick_next_compatible(&self.queue, &running, capacity) else {
                break;
            };
            let action = self.queue.remove(index);
            self.push_log(format!("Running queued: {}", action.label));
            self.dispatch_queued(action, cx);
        }
    }

    fn dispatch_queued(&mut self, action: QueuedAction, cx: &mut Context<Self>) {
        self.dispatch_resources = Some(resources_of(&action.kind));
        match action.kind {
            QueuedKind::Update(pkgs) => self.start_update_packages(pkgs),
            QueuedKind::UninstallPackage(pkg) => self.start_uninstall_package(pkg),
            QueuedKind::UninstallInstalled(items) => {
                self.start_uninstall_installed(items, cx);
            }
            QueuedKind::RepairInstalled(items) => {
                self.start_repair_installed(items, cx);
            }
            QueuedKind::ClearCaches { names, groups } => {
                self.start_clear_caches(names, groups, cx);
            }
            QueuedKind::InstallOne(candidate) => self.start_install_candidate(&candidate, cx),
            QueuedKind::InstallBundle(packages) => {
                self.start_install_bundle(packages, cx);
            }
            QueuedKind::Rollback {
                packages,
                options,
                reinstall,
            } => {
                self.start_rollback_packages(packages, options, reinstall, cx);
            }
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
            QueuedKind::Runtime {
                tool,
                tool_label,
                action,
            } => {
                self.start_runtime_action(tool, &tool_label, action, cx);
            }
            QueuedKind::AutorunRun(entries) => {
                self.start_autorun_run_items(entries, cx);
            }
            QueuedKind::AutorunRemove(entries) => {
                self.start_autorun_remove_items(entries, cx);
            }
            QueuedKind::AutorunService { entries, enable } => {
                self.start_autorun_service_items(entries, enable, cx);
            }
            QueuedKind::AutorunTask { entries, enable } => {
                self.start_autorun_task_items(entries, enable, cx);
            }
            QueuedKind::BrokenDelete(entries) => {
                self.start_broken_delete_items(entries, cx);
            }
            QueuedKind::PathFix(findings) => {
                self.start_path_fix_items(findings, cx);
            }
            QueuedKind::DiskDelete { targets, permanent } => {
                self.start_disk_delete_items(targets, permanent, cx);
            }
            QueuedKind::SwapManager { item, target } => {
                self.start_swap_manager(*item, target, cx);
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
    use super::{
        conflicts, log_at_bottom, pick_next_compatible, queued_actions_overlap, resources_of,
        runtime_action_specs,
    };
    use pergo_core::base::model::Package;
    use pergo_core::sources::runtimes::RuntimeAction;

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
    fn queued_overlap_detects_same_swap_row() {
        use pergo_core::base::model::InstalledItem;
        let swap = |id: &str, target: &str| QueuedAction {
            label: format!("Move {id} to {target}"),
            kind: QueuedKind::SwapManager {
                item: Box::new(InstalledItem {
                    source: "npm".to_string(),
                    id: id.to_string(),
                    ..InstalledItem::default()
                }),
                target: target.to_string(),
            },
        };
        assert!(queued_actions_overlap(
            &swap("typescript", "pnpm"),
            &swap("typescript", "bun")
        ));
        assert!(!queued_actions_overlap(
            &swap("typescript", "pnpm"),
            &swap("vitest", "pnpm")
        ));
        let uninstall = QueuedAction {
            label: "Uninstall typescript".to_string(),
            kind: QueuedKind::UninstallInstalled(vec![InstalledItem {
                source: "npm".to_string(),
                id: "typescript".to_string(),
                ..InstalledItem::default()
            }]),
        };
        assert!(queued_actions_overlap(
            &swap("typescript", "pnpm"),
            &uninstall
        ));
        assert!(queued_actions_overlap(
            &uninstall,
            &swap("typescript", "pnpm")
        ));
    }

    fn runtime_action(tool: &str, action: RuntimeAction) -> QueuedAction {
        QueuedAction {
            label: "Runtime".to_string(),
            kind: QueuedKind::Runtime {
                tool: tool.to_string(),
                tool_label: tool.to_string(),
                action,
            },
        }
    }

    #[test]
    fn runtime_overlap_matches_same_tool_and_spec_only() {
        let install = runtime_action("fnm", RuntimeAction::Install("24.0.0".to_string()));
        let same = runtime_action("fnm", RuntimeAction::Install("24.0.0".to_string()));
        let other_version = runtime_action("fnm", RuntimeAction::Install("22.0.0".to_string()));
        let other_tool = runtime_action("nvm", RuntimeAction::Install("24.0.0".to_string()));
        assert!(queued_actions_overlap(&install, &same));
        assert!(!queued_actions_overlap(&install, &other_version));
        assert!(!queued_actions_overlap(&install, &other_tool));
    }

    #[test]
    fn runtime_uninstall_expands_to_one_action_per_spec() {
        let batch = runtime_action(
            "rustup",
            RuntimeAction::Uninstall(vec!["1.85.0".to_string(), "1.86.0".to_string()]),
        );
        let expanded = batch.expand();
        assert_eq!(expanded.len(), 2);
        assert_eq!(expanded[0].label, "Uninstall rustup 1.85.0");
        assert_eq!(expanded[1].label, "Uninstall rustup 1.86.0");
        assert_eq!(
            runtime_action_specs(&RuntimeAction::SetDefault("stable".to_string())),
            vec!["stable"]
        );
    }

    fn pkg_action(source: &str, id: &str) -> QueuedAction {
        QueuedAction {
            label: format!("Update {id}"),
            kind: QueuedKind::Update(vec![Package {
                source: source.to_string(),
                ..pkg(id)
            }]),
        }
    }

    #[test]
    fn resources_conflict_by_manager_package_disk_and_registry() {
        let winget_a = resources_of(&pkg_action("winget", "Git.Git").kind);
        let winget_b = resources_of(&pkg_action("winget", "Node.Node").kind);
        let npm = resources_of(&pkg_action("npm", "typescript").kind);
        assert!(conflicts(&winget_a, &winget_b));
        assert!(!conflicts(&winget_a, &npm));

        let disk = resources_of(&QueuedKind::LeftoverDelete(Vec::new()));
        let disk_two = resources_of(&QueuedKind::FreeSpace(Vec::new()));
        assert!(conflicts(&disk, &disk_two));
        assert!(!conflicts(&disk, &npm));

        let registry = resources_of(&QueuedKind::BrokenDelete(Vec::new()));
        let registry_two = resources_of(&QueuedKind::AutorunRun(Vec::new()));
        assert!(conflicts(&registry, &registry_two));
        assert!(!conflicts(&registry, &npm));

        let swap = resources_of(&QueuedKind::SwapManager {
            item: Box::new(pergo_core::base::model::InstalledItem {
                source: "npm".to_string(),
                id: "typescript".to_string(),
                ..pergo_core::base::model::InstalledItem::default()
            }),
            target: "pnpm".to_string(),
        });
        assert!(conflicts(
            &swap,
            &resources_of(&pkg_action("npm", "ty").kind)
        ));
        assert!(conflicts(
            &swap,
            &resources_of(&pkg_action("pnpm", "ty").kind)
        ));
    }

    #[test]
    fn pick_next_compatible_respects_capacity_and_locks() {
        let queue = vec![
            pkg_action("winget", "Git.Git"),
            pkg_action("winget", "Node.Node"),
            pkg_action("npm", "typescript"),
        ];
        let winget = resources_of(&queue[0].kind);
        let npm = resources_of(&queue[2].kind);

        assert_eq!(pick_next_compatible(&queue, &[], 1), Some(0));
        assert_eq!(
            pick_next_compatible(&queue, std::slice::from_ref(&winget), 1),
            None
        );
        assert_eq!(
            pick_next_compatible(&queue, std::slice::from_ref(&winget), 2),
            Some(2)
        );
        assert_eq!(
            pick_next_compatible(&queue, &[winget.clone(), npm], 2),
            None
        );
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
