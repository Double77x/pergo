//! List filtering, selection, and shared toolbar controls.

use super::super::PergoApp;
use crate::ui::theme;
use gpui_kit::component::input::InputState;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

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
            hidden_len: self.config.hidden_packages.len(),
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
    /// buttons clip instead of collapsing together.
    pub(in crate::gui) fn toolbar_compact(&self, threshold: f32) -> bool {
        self.list_card_width() < threshold
    }

    /// Toolbar search box shared by every list card.
    pub(in crate::gui) fn filter_box(&self) -> Div {
        self.filter_box_min(120.0)
    }

    /// Toolbar search box with the shared list-filter look, bound to `input`.
    pub(in crate::gui) fn search_field(input: &Entity<InputState>, min_w: f32) -> Div {
        div()
            .h(theme::H_CTL_SM)
            .flex_1()
            .min_w(px(min_w))
            .px(theme::GAP_MD)
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .rounded(theme::R_8)
            .bg(theme::wash())
            .border_1()
            .border_color(theme::line())
            .child(
                gpui_kit::component::Icon::new(gpui_kit::component::IconName::Search)
                    .size(px(14.))
                    .flex_none()
                    .text_color(theme::text_subtle()),
            )
            .child(
                gpui_kit::component::input::Input::new(input)
                    .appearance(false)
                    .bordered(false)
                    .h_full()
                    .px(px(0.))
                    .cleanable(true)
                    .text_size(px(13.)),
            )
    }

    /// Toolbar search box with a custom minimum width for compact toolbars.
    pub(in crate::gui) fn filter_box_min(&self, min_w: f32) -> Div {
        Self::search_field(&self.filter, min_w)
    }
}
