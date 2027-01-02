//! Installed tab filtering, grouping, and selection queries.

use super::super::PergoApp;
use super::super::table::{Column, GroupedRow};
use super::source_label;
use crate::ui::theme;
use pergo_core::base::model::InstalledItem;
use pergo_core::sources::inventory;

/// Cache key for [`PergoApp::installed_indices`]: everything the result
/// depends on. `generation` bumps at every installed-list mutation site;
/// the lengths are a belt-and-braces check on top of it.
#[derive(PartialEq)]
pub(in crate::gui) struct InstalledIndicesKey {
    generation: u64,
    len: usize,
    raw_len: usize,
    filter: String,
    source_filter: Option<String>,
    sort: Option<(Column, bool)>,
    show_system: bool,
    enabled_mask: u16,
    duplicates_only: bool,
}

impl PergoApp {
    /// Mark the installed list changed, invalidating the indices cache.
    pub(in crate::gui) fn bump_installed_generation(&mut self) {
        self.installed_generation = self.installed_generation.wrapping_add(1);
    }

    /// True when an Installed row passes the source and system filters.
    pub(in crate::gui) fn installed_visible(&self, item: &InstalledItem) -> bool {
        self.config.is_manager_enabled(&item.source)
            && (self.config.show_system_components || !item.system_component)
    }

    /// True when a deduped row belongs to a duplicate group.
    pub(super) fn is_duplicate_row(&self, item: &InstalledItem) -> bool {
        self.installed_duplicate_keys
            .contains(&format!("{}|{}", item.source, item.id))
    }

    pub(super) fn selected_installed(&self) -> Vec<InstalledItem> {
        self.installed
            .iter()
            .filter(|i| i.selected && self.installed_visible(i))
            .cloned()
            .collect()
    }

    pub(in crate::gui) fn installed_indices(&self) -> Vec<usize> {
        let mut enabled_mask: u16 = 0;
        for (bit, source) in inventory::SOURCES.iter().enumerate() {
            if self.config.is_manager_enabled(source) {
                enabled_mask |= 1 << bit;
            }
        }
        let key = InstalledIndicesKey {
            generation: self.installed_generation,
            len: self.installed.len(),
            raw_len: self.installed_raw.len(),
            filter: self.filter_text.clone(),
            source_filter: self.source_filter.clone(),
            sort: self.view_sort,
            show_system: self.config.show_system_components,
            enabled_mask,
            duplicates_only: self.installed_duplicates_only,
        };
        if let Some((cached_key, idxs)) = self.installed_indices_cache.borrow().as_ref()
            && *cached_key == key
        {
            return idxs.clone();
        }
        let f = key.filter.to_lowercase();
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
                if self.installed_duplicates_only
                    && !self
                        .installed_duplicate_keys
                        .contains(&format!("{}|{}", it.source, it.id))
                {
                    return false;
                }
                f.is_empty()
                    || super::super::table::contains_ci(&it.name, &f)
                    || super::super::table::contains_ci(&it.id, &f)
                    || super::super::table::contains_ci(&it.source, &f)
                    || super::super::table::contains_ci(&it.publisher, &f)
                    || super::super::table::contains_ci(&it.registry_key, &f)
                    || super::super::table::contains_ci(source_label(&it.source).as_str(), &f)
            })
            .map(|(i, _)| i)
            .collect();
        self.sort_view_indices(&mut idxs);
        *self.installed_indices_cache.borrow_mut() = Some((key, idxs.clone()));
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
