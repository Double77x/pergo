//! Installed tab filtering, grouping, and selection queries.

use super::super::PergoApp;
use super::super::table::GroupedRow;
use super::source_label;
use crate::base::model::InstalledItem;
use crate::sources::inventory;
use crate::ui::theme;

impl PergoApp {
    /// True when an Installed row passes the source and system filters.
    pub(in crate::gui) fn installed_visible(&self, item: &InstalledItem) -> bool {
        self.config.is_manager_enabled(&item.source)
            && (self.config.show_system_components || !item.system_component)
    }

    pub(super) fn selected_installed(&self) -> Vec<InstalledItem> {
        self.installed
            .iter()
            .filter(|i| i.selected && self.installed_visible(i))
            .cloned()
            .collect()
    }

    pub(in crate::gui) fn installed_indices(&self) -> Vec<usize> {
        let f = self.filter_text.to_lowercase();
        let mut idxs: Vec<usize> = self
            .installed
            .iter()
            .enumerate()
            .filter(|(_, it)| self.installed_visible(it))
            .filter(|(_, it)| {
                if let Some(src) = &self.source_filter
                    && &it.source != src
                {
                    return false;
                }
                f.is_empty()
                    || it.name.to_lowercase().contains(&f)
                    || it.id.to_lowercase().contains(&f)
                    || it.source.to_lowercase().contains(&f)
                    || it.publisher.to_lowercase().contains(&f)
                    || it.registry_key.to_lowercase().contains(&f)
                    || source_label(&it.source).to_lowercase().contains(&f)
            })
            .map(|(i, _)| i)
            .collect();
        self.sort_view_indices(&mut idxs);
        idxs
    }

    /// Flatten sorted indices into source-grouped virtual rows, in sidebar
    /// source order (unknown sources keep first-seen order). Collapsed
    /// groups contribute only their header.
    pub(super) fn grouped_installed_rows(&self, idxs: &[usize]) -> Vec<GroupedRow> {
        let mut order: Vec<String> = inventory::SOURCES
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        for &i in idxs {
            if let Some(item) = self.installed.get(i)
                && !order.iter().any(|s| s == &item.source)
            {
                order.push(item.source.clone());
            }
        }
        let mut rows = Vec::new();
        for source in &order {
            let indices: Vec<usize> = idxs
                .iter()
                .copied()
                .filter(|&i| self.installed.get(i).is_some_and(|it| &it.source == source))
                .collect();
            if indices.is_empty() {
                continue;
            }
            rows.push(GroupedRow::Header {
                source: source.clone(),
                indices: indices.clone(),
            });
            if !self.collapsed.contains(source) {
                rows.extend(indices.into_iter().map(GroupedRow::Item));
            }
        }
        rows
    }

    pub(super) fn toggle_installed_group(&mut self, indices: &[usize]) {
        if indices.is_empty() {
            return;
        }
        let all = indices
            .iter()
            .all(|&i| self.installed.get(i).is_some_and(|it| it.selected));
        for &i in indices {
            if let Some(it) = self.installed.get_mut(i) {
                it.selected = !all;
            }
        }
    }

    pub(in crate::gui) fn toggle_all_installed(&mut self) {
        let idxs = self.installed_indices();
        if idxs.is_empty() {
            return;
        }
        let all = idxs
            .iter()
            .all(|&i| self.installed.get(i).is_some_and(|it| it.selected));
        for i in idxs {
            if let Some(it) = self.installed.get_mut(i) {
                it.selected = !all;
            }
        }
    }

    pub(super) fn installed_selection_state(&self, idxs: &[usize]) -> theme::CheckState {
        if idxs.is_empty() {
            return theme::CheckState::Unchecked;
        }
        let selected = idxs
            .iter()
            .filter(|&&i| self.installed.get(i).is_some_and(|it| it.selected))
            .count();
        if selected == 0 {
            theme::CheckState::Unchecked
        } else if selected == idxs.len() {
            theme::CheckState::Checked
        } else {
            theme::CheckState::Indeterminate
        }
    }
}
