//! Autorun column selection, filtering, grouping, selection, and refresh.

use super::super::PergoApp;
use super::super::table::{Column, GroupedRow, autorun_matches_kind};
use super::super::{AutorunFilter, workers};
use super::{
    AUTORUN_COLUMNS, AUTORUN_EXTRAS, SERVICE_COLUMNS, SERVICE_EXTRAS, TASK_COLUMNS, TASK_EXTRAS,
};
use crate::ui::theme;
use pergo_core::base::model::{AutorunEntry, AutorunKind};

impl PergoApp {
    pub(super) fn is_services_view(&self) -> bool {
        self.autorun_filter == AutorunFilter::Services
    }

    pub(super) fn is_tasks_view(&self) -> bool {
        self.autorun_filter == AutorunFilter::Tasks
    }

    pub(super) fn autorun_scope(&self) -> &'static str {
        if self.is_services_view() {
            "services"
        } else if self.is_tasks_view() {
            "tasks"
        } else {
            "autorun"
        }
    }

    pub(super) fn autorun_extras(&self) -> &'static [Column] {
        if self.is_services_view() {
            &SERVICE_EXTRAS
        } else if self.is_tasks_view() {
            &TASK_EXTRAS
        } else {
            &AUTORUN_EXTRAS
        }
    }

    pub(super) fn autorun_defaults(&self) -> &'static [Column] {
        if self.is_services_view() {
            &SERVICE_COLUMNS
        } else if self.is_tasks_view() {
            &TASK_COLUMNS
        } else {
            &AUTORUN_COLUMNS
        }
    }

    pub(super) fn autorun_columns(&self) -> Vec<Column> {
        let scope = self.autorun_scope();
        let defaults: Vec<&'static str> = self
            .autorun_defaults()
            .iter()
            .map(|col| col.key())
            .collect();
        let extras: Vec<&'static str> = self.autorun_extras().iter().map(|col| col.key()).collect();
        self.config
            .visible_columns_for(scope, &defaults, &extras)
            .iter()
            .filter_map(|key| Column::from_key(key))
            .collect()
    }

    /// Load autorun items: cached rows arrive first when available, then
    /// the background check validates services and tasks and replaces them.
    pub(in crate::gui) fn load_autorun(&mut self) {
        self.status = "Loading autorun items...".to_string();
        workers::spawn_autorun_load(self.tx.clone());
    }

    /// Rescan every startup entry, file, service, and task (explicit
    /// refresh). The results arrive via `AppMsg::AutorunLoaded`.
    pub(in crate::gui) fn refresh_autorun(&mut self) {
        self.status = "Scanning autorun items...".to_string();
        self.push_log_run("Scanning autorun items".to_string());
        workers::spawn_autorun_scan(self.tx.clone());
    }

    pub(in crate::gui) fn autorun_indices(&self) -> Vec<usize> {
        let f = self.filter_text.to_lowercase();
        let mut idxs: Vec<usize> = self
            .autorun
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if !autorun_matches_kind(e, self.autorun_filter) {
                    return false;
                }
                f.is_empty()
                    || super::super::table::contains_ci(&e.name, &f)
                    || super::super::table::contains_ci(&e.command, &f)
                    || super::super::table::contains_ci(&e.location, &f)
                    || super::super::table::contains_ci(&e.description, &f)
            })
            .map(|(i, _)| i)
            .collect();
        self.sort_view_indices(&mut idxs);
        idxs
    }

    pub(super) fn selected_autorun(&self) -> Vec<AutorunEntry> {
        if self.leftovers_open {
            return Vec::new();
        }
        self.autorun_indices()
            .into_iter()
            .filter_map(|i| self.autorun.get(i).filter(|e| e.selected).cloned())
            .collect()
    }

    pub(in crate::gui) fn toggle_all_autorun(&mut self) {
        let idxs = self.autorun_indices();
        if idxs.is_empty() {
            return;
        }
        let all = idxs
            .iter()
            .all(|&i| self.autorun.get(i).is_some_and(|e| e.selected));
        for i in idxs {
            if let Some(e) = self.autorun.get_mut(i) {
                e.selected = !all;
            }
        }
    }

    pub(super) fn autorun_selection_state(&self, idxs: &[usize]) -> theme::CheckState {
        if idxs.is_empty() {
            return theme::CheckState::Unchecked;
        }
        let selected = idxs
            .iter()
            .filter(|&&i| self.autorun.get(i).is_some_and(|e| e.selected))
            .count();
        if selected == 0 {
            theme::CheckState::Unchecked
        } else if selected == idxs.len() {
            theme::CheckState::Checked
        } else {
            theme::CheckState::Indeterminate
        }
    }

    /// Flatten sorted indices into kind-grouped virtual rows (Registry run,
    /// Run once, Startup file, Service, Scheduled task). Collapsed groups
    /// contribute only their header. Header keys are namespaced
    /// `autorun:<label>`.
    pub(super) fn grouped_autorun_rows(&self, idxs: &[usize]) -> Vec<GroupedRow> {
        let mut rows = Vec::new();
        for kind in [
            AutorunKind::Run,
            AutorunKind::RunOnce,
            AutorunKind::StartupFile,
            AutorunKind::Service,
            AutorunKind::ScheduledTask,
        ] {
            let indices: Vec<usize> = idxs
                .iter()
                .copied()
                .filter(|&i| self.autorun.get(i).is_some_and(|e| e.kind == kind))
                .collect();
            if indices.is_empty() {
                continue;
            }
            let key = format!("autorun:{}", kind.label());
            rows.push(GroupedRow::Header {
                source: key.clone(),
                indices: indices.clone(),
            });
            if !self.collapsed.contains(&key) {
                rows.extend(indices.into_iter().map(GroupedRow::Item));
            }
        }
        rows
    }
}
