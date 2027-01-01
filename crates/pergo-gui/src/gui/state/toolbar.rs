//! List filtering, selection, and shared toolbar controls.

use super::super::PergoApp;
use crate::ui::theme;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

/// Stable hash of the saved update rules, so the filtered-list cache sees
/// a changed rule (Hide, Skip version, Skip major) even without a bump.
fn rules_hash(rules: &[pergo_core::base::config::HiddenPackage]) -> u64 {
    use pergo_core::base::config::HoldRule;
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for rule in rules {
        rule.source.hash(&mut hasher);
        rule.id.hash(&mut hasher);
        rule.name.hash(&mut hasher);
        rule.version.hash(&mut hasher);
        let kind: u8 = match rule.rule {
            HoldRule::Hide => 0,
            HoldRule::SkipVersion => 1,
            HoldRule::SkipMajor => 2,
        };
        kind.hash(&mut hasher);
    }
    hasher.finish()
}

impl PergoApp {
    pub(in crate::gui) fn search_indices(&self) -> Vec<usize> {
        let f = self.filter_text.to_lowercase();
        (0..self.packages.len())
            .filter(|&i| {
                let p = &self.packages[i];
                if !self.is_upgrade_allowed(p) {
                    return false;
                }
                f.is_empty()
                    || super::super::table::contains_ci(&p.name, &f)
                    || super::super::table::contains_ci(&p.id, &f)
                    || super::super::table::contains_ci(&p.source, &f)
            })
            .collect()
    }

    /// Mark the package list or its policy inputs changed, invalidating
    /// the `filtered_indices` cache.
    pub(in crate::gui) fn bump_packages_generation(&mut self) {
        self.packages_generation = self.packages_generation.wrapping_add(1);
    }

    pub(in crate::gui) fn filtered_indices(&self) -> Vec<usize> {
        let key = super::super::PackagesIndicesKey {
            generation: self.packages_generation,
            len: self.packages.len(),
            filter: self.filter_text.clone(),
            source_filter: self.source_filter.clone(),
            sort: self.sort,
            min_release_age_days: self.config.min_release_age_days,
            rules_hash: rules_hash(&self.config.hidden_packages),
        };
        if let Some((cached_key, idxs)) = self.filtered_packages_cache.borrow().as_ref()
            && *cached_key == key
        {
            return idxs.clone();
        }
        let idxs = self.search_indices();
        let mut idxs = match &self.source_filter {
            Some(source) => idxs
                .into_iter()
                .filter(|&i| &self.packages[i].source == source)
                .collect(),
            None => idxs,
        };
        self.sort_package_indices(&mut idxs);
        *self.filtered_packages_cache.borrow_mut() = Some((key, idxs.clone()));
        idxs
    }

    /// Flip one source group's collapsed state (shared across grouped views).
    pub(in crate::gui) fn toggle_group_collapsed(&mut self, source: &str) {
        if !self.collapsed.remove(source) {
            self.collapsed.insert(source.to_string());
        }
    }

    pub(in crate::gui) fn toggle_all_filtered(&mut self) {
        let idxs = self.filtered_indices();
        self.toggle_rows(&idxs);
    }

    pub(in crate::gui) fn toggle_rows(&mut self, idxs: &[usize]) {
        let all = !idxs.is_empty()
            && idxs
                .iter()
                .all(|&i| self.packages.get(i).is_some_and(|p| p.selected));
        for &i in idxs {
            if let Some(p) = self.packages.get_mut(i) {
                p.selected = !all;
            }
        }
    }

    pub(in crate::gui) fn selection_state(&self, idxs: &[usize]) -> theme::CheckState {
        use theme::CheckState;
        let selected = idxs
            .iter()
            .filter(|&&i| self.packages.get(i).is_some_and(|p| p.selected))
            .count();
        if selected == 0 {
            CheckState::Unchecked
        } else if selected == idxs.len() {
            CheckState::Checked
        } else {
            CheckState::Indeterminate
        }
    }

    /// Width of the list card body after the sidebar and details pane.
    pub(in crate::gui) fn list_card_width(&self) -> f32 {
        crate::gui::table::main_card_inner_width(self.viewport_width, self.details_layout_enabled())
    }

    /// True when the toolbar should collapse its button labels to icons.
    /// `threshold` is compared against the list card's inner width and must
    /// exceed the view's fully labeled toolbar width (including the busy
    /// progress cluster and every utility-group button), or the rightmost
    /// buttons clip instead of collapsing together. The threshold scales
    /// with the interface font size, since wider labels need the extra room.
    pub(in crate::gui) fn toolbar_compact(&self, threshold: f32) -> bool {
        self.list_card_width() < threshold * theme::font_scale()
    }

    /// Toolbar search box shared by every list card.
    pub(in crate::gui) fn filter_box(&self) -> Div {
        self.filter_box_min(120.0)
    }

    /// Toolbar search box with a custom minimum width for compact toolbars.
    /// The shared box itself lives in `ui::widgets::search_field`.
    pub(in crate::gui) fn filter_box_min(&self, min_w: f32) -> Div {
        crate::ui::widgets::search_field(&self.filter, min_w, !self.filter_text.is_empty(), None)
    }
}
