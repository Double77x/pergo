//! Autorun actions: run, remove, service enable/disable, and open folder.
//! Mutating actions go through the shared queue on background threads,
//! like every other view, so they never block the UI or lock out a
//! second click while work is running.

use super::super::{JobKind, Modal, PergoApp, QueuedAction, QueuedKind, workers};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
use pergo_core::base::model::{AutorunEntry, AutorunKind};
use pergo_core::system::autorun;

impl PergoApp {
    pub(super) fn run_selected_autorun(&mut self, cx: &mut Context<Self>) {
        let entries = self.selected_autorun();
        if entries.is_empty() {
            self.push_log("Select a startup item first.".to_string());
            cx.notify();
            return;
        }
        let label = if entries.len() == 1 {
            format!("Run {}", entries[0].name)
        } else {
            format!(
                "Run {} items",
                pergo_core::base::util::format_count(entries.len())
            )
        };
        self.queue_or_run(
            QueuedAction {
                label,
                kind: QueuedKind::AutorunRun(entries),
            },
            cx,
        );
    }

    pub(super) fn start_autorun_remove(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_autorun();
        if selected.is_empty() {
            self.push_log("Select a startup item first.".to_string());
            cx.notify();
            return;
        }
        // Windows-provided scheduled tasks are listed but never removed.
        let skipped = selected
            .iter()
            .filter(|e| autorun::is_system_task(e))
            .count();
        let entries: Vec<AutorunEntry> = selected
            .into_iter()
            .filter(|e| !autorun::is_system_task(e))
            .collect();
        if skipped > 0 {
            self.push_log(format!(
                "Skipped {skipped} Windows-provided scheduled {} (cannot be removed from Pergo).",
                if skipped == 1 { "task" } else { "tasks" }
            ));
        }
        if entries.is_empty() {
            cx.notify();
            return;
        }
        if self.progress_active() {
            self.do_autorun_remove(&entries, cx);
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::AutorunRemove(entries));
            cx.notify();
        } else {
            self.do_autorun_remove(&entries, cx);
        }
    }

    pub(in crate::gui) fn do_autorun_remove(
        &mut self,
        entries: &[AutorunEntry],
        cx: &mut Context<Self>,
    ) {
        if entries.is_empty() {
            return;
        }
        self.modal = None;
        let label = if entries.len() == 1 {
            format!("Remove {}", entries[0].name)
        } else {
            format!(
                "Remove {} items",
                pergo_core::base::util::format_count(entries.len())
            )
        };
        self.queue_or_run(
            QueuedAction {
                label,
                kind: QueuedKind::AutorunRemove(entries.to_vec()),
            },
            cx,
        );
    }

    /// Enable/disable toggle for the selected services and scheduled
    /// tasks. In the All view a mixed selection queues one action per
    /// kind; in the Services/Tasks views only that kind is selected.
    pub(super) fn toggle_selected_autorun(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_autorun();
        let services: Vec<AutorunEntry> = selected
            .iter()
            .filter(|e| e.kind == AutorunKind::Service)
            .cloned()
            .collect();
        let tasks: Vec<AutorunEntry> = selected
            .iter()
            .filter(|e| e.kind == AutorunKind::ScheduledTask)
            .cloned()
            .collect();
        if services.is_empty() && tasks.is_empty() {
            self.push_log("Select a service or scheduled task first.".to_string());
            cx.notify();
            return;
        }
        if !services.is_empty() {
            let enable = services.iter().all(|e| e.start == Some(4));
            let verb = if enable { "Enable" } else { "Disable" };
            let label = if services.len() == 1 {
                format!("{verb} service {}", services[0].name)
            } else {
                format!(
                    "{verb} {} services",
                    pergo_core::base::util::format_count(services.len())
                )
            };
            self.queue_or_run(
                QueuedAction {
                    label,
                    kind: QueuedKind::AutorunService {
                        entries: services,
                        enable,
                    },
                },
                cx,
            );
        }
        if !tasks.is_empty() {
            let enable = tasks.iter().all(|e| !e.enabled);
            let verb = if enable { "Enable" } else { "Disable" };
            let label = if tasks.len() == 1 {
                format!("{verb} task {}", tasks[0].name)
            } else {
                format!(
                    "{verb} {} tasks",
                    pergo_core::base::util::format_count(tasks.len())
                )
            };
            self.queue_or_run(
                QueuedAction {
                    label,
                    kind: QueuedKind::AutorunTask {
                        entries: tasks,
                        enable,
                    },
                },
                cx,
            );
        }
    }

    /// Shared dispatch setup for one queued autorun batch.
    fn begin_autorun_job(
        &mut self,
        count: usize,
        status: String,
        heading: String,
        cx: &mut Context<Self>,
    ) -> u64 {
        self.status = status;
        let job_id = self.begin_running_job(JobKind::Autorun, heading.clone(), Vec::new(), count);
        self.push_log_run(heading);
        cx.notify();
        job_id
    }

    pub(in crate::gui) fn start_autorun_run_items(
        &mut self,
        entries: Vec<AutorunEntry>,
        cx: &mut Context<Self>,
    ) {
        let heading = if entries.len() == 1 {
            format!("Running {}", entries[0].name)
        } else {
            format!(
                "Running {} items",
                pergo_core::base::util::format_count(entries.len())
            )
        };
        let job_id = self.begin_autorun_job(
            entries.len(),
            "Running autorun items...".to_string(),
            heading,
            cx,
        );
        workers::spawn_autorun_run(self.tx.clone(), job_id, entries);
    }

    pub(in crate::gui) fn start_autorun_remove_items(
        &mut self,
        entries: Vec<AutorunEntry>,
        cx: &mut Context<Self>,
    ) {
        let heading = if entries.len() == 1 {
            format!("Removing {} ({})", entries[0].name, entries[0].kind.label())
        } else {
            format!(
                "Removing {} autorun items",
                pergo_core::base::util::format_count(entries.len())
            )
        };
        let job_id = self.begin_autorun_job(
            entries.len(),
            "Removing autorun items...".to_string(),
            heading,
            cx,
        );
        workers::spawn_autorun_remove(
            self.tx.clone(),
            job_id,
            entries,
            self.config.backup_before_delete,
        );
    }

    pub(in crate::gui) fn start_autorun_service_items(
        &mut self,
        entries: Vec<AutorunEntry>,
        enable: bool,
        cx: &mut Context<Self>,
    ) {
        let verb = if enable { "Enable" } else { "Disable" };
        let heading = if entries.len() == 1 {
            format!("{verb} service {}", entries[0].name)
        } else {
            format!(
                "{verb} {} services",
                pergo_core::base::util::format_count(entries.len())
            )
        };
        let job_id = self.begin_autorun_job(
            entries.len(),
            if enable {
                "Enabling services...".to_string()
            } else {
                "Disabling services...".to_string()
            },
            heading,
            cx,
        );
        workers::spawn_autorun_service(self.tx.clone(), job_id, entries, enable);
    }

    pub(in crate::gui) fn start_autorun_task_items(
        &mut self,
        entries: Vec<AutorunEntry>,
        enable: bool,
        cx: &mut Context<Self>,
    ) {
        let verb = if enable { "Enable" } else { "Disable" };
        let heading = if entries.len() == 1 {
            format!("{verb} task {}", entries[0].name)
        } else {
            format!(
                "{verb} {} tasks",
                pergo_core::base::util::format_count(entries.len())
            )
        };
        let job_id = self.begin_autorun_job(
            entries.len(),
            if enable {
                "Enabling tasks...".to_string()
            } else {
                "Disabling tasks...".to_string()
            },
            heading,
            cx,
        );
        workers::spawn_autorun_task(self.tx.clone(), job_id, entries, enable);
    }

    pub(super) fn open_selected_autorun_folder(&mut self) {
        let Some(entry) = self.selected_autorun().into_iter().next() else {
            self.push_log("Select one startup item first.".to_string());
            return;
        };
        match autorun::open_entry_folder(&entry) {
            Ok(()) => self.push_log(format!("Opened the folder for {}.", entry.name)),
            Err(e) => self.log_error(e),
        }
    }
}
