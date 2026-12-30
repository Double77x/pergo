//! Runtimes column selection, filtering, selection, and refresh.

use super::super::PergoApp;
use super::super::table::Column;
use super::super::workers;
use super::RUNTIME_COLUMNS;
use crate::ui::theme;
use pergo_core::sources::runtimes::{RuntimeToolState, RuntimeVersion};
use std::cmp::Ordering;

impl PergoApp {
    /// The manager whose versions the card shows, if one is selected.
    pub(in crate::gui) fn runtime_tool_state(&self) -> Option<&RuntimeToolState> {
        self.runtimes.iter().find(|t| t.tool == self.runtime_tool)
    }

    pub(super) fn runtime_columns(&self) -> Vec<Column> {
        let defaults: Vec<&'static str> = RUNTIME_COLUMNS.iter().map(|c| c.key()).collect();
        let extras: Vec<&'static str> = super::RUNTIME_EXTRAS.iter().map(|c| c.key()).collect();
        self.config
            .visible_columns_for("runtimes", &defaults, &extras)
            .iter()
            .filter_map(|key| Column::from_key(key))
            .collect()
    }

    /// Scan the runtime managers on background threads (one per tool).
    /// Results arrive one by one via `AppMsg::RuntimeToolLoaded`.
    pub(in crate::gui) fn refresh_runtimes(&mut self) {
        self.runtimes_loading = true;
        self.runtimes_pending = pergo_core::sources::runtimes::TOOL_IDS.len();
        self.push_log_run("Scanning runtimes".to_string());
        workers::spawn_runtime_scan(&self.tx);
    }

    pub(in crate::gui) fn ensure_runtimes_scan(&mut self) {
        if !self.runtimes_loaded && !self.runtimes_loading {
            self.refresh_runtimes();
        }
    }

    /// Indices into the selected tool's versions, filtered and sorted.
    pub(super) fn runtime_indices(&self) -> Vec<usize> {
        let Some(state) = self.runtime_tool_state() else {
            return Vec::new();
        };
        let f = self.filter_text.to_lowercase();
        let mut idxs: Vec<usize> = state
            .versions
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                f.is_empty()
                    || super::super::table::contains_ci(&v.version, &f)
                    || super::super::table::contains_ci(&v.detail, &f)
                    || super::super::table::contains_ci(&v.spec, &f)
            })
            .map(|(i, _)| i)
            .collect();
        self.sort_view_indices(&mut idxs);
        idxs
    }

    pub(super) fn selected_runtime_versions(&self) -> Vec<RuntimeVersion> {
        let Some(state) = self.runtime_tool_state() else {
            return Vec::new();
        };
        state
            .versions
            .iter()
            .filter(|v| v.selected)
            .cloned()
            .collect()
    }

    pub(in crate::gui) fn toggle_all_runtimes(&mut self) {
        let idxs = self.runtime_indices();
        if idxs.is_empty() {
            return;
        }
        let all = idxs
            .iter()
            .all(|&i| self.runtime_version_at(i).is_some_and(|v| v.selected));
        if let Some(state) = self
            .runtimes
            .iter_mut()
            .find(|t| t.tool == self.runtime_tool)
        {
            for i in idxs {
                if let Some(v) = state.versions.get_mut(i) {
                    v.selected = !all;
                }
            }
        }
    }

    pub(super) fn runtime_version_at(&self, idx: usize) -> Option<&RuntimeVersion> {
        self.runtime_tool_state()?.versions.get(idx)
    }

    pub(super) fn runtime_selection_state(&self, idxs: &[usize]) -> theme::CheckState {
        if idxs.is_empty() {
            return theme::CheckState::Unchecked;
        }
        let selected = idxs
            .iter()
            .filter(|&&i| self.runtime_version_at(i).is_some_and(|v| v.selected))
            .count();
        if selected == 0 {
            theme::CheckState::Unchecked
        } else if selected == idxs.len() {
            theme::CheckState::Checked
        } else {
            theme::CheckState::Indeterminate
        }
    }

    /// Column comparator for runtime versions (used by table sorting).
    pub(in crate::gui) fn compare_runtime_version(
        x: &RuntimeVersion,
        y: &RuntimeVersion,
        col: Column,
    ) -> Ordering {
        match col {
            Column::Status => y
                .default
                .cmp(&x.default)
                .then_with(|| x.available.cmp(&y.available)),
            Column::Version
            | Column::Description
            | Column::Location
            | Column::Released
            | Column::Website => super::runtime_column_text(x, col)
                .to_lowercase()
                .cmp(&super::runtime_column_text(y, col).to_lowercase()),
            _ => Ordering::Equal,
        }
    }
}
