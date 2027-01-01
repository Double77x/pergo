//! Preview pane shell, toggle, Info block, and pagination footer.

use super::super::{PergoApp, Tab, motion};
use super::{InfoRow, preview_open, preview_width};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{adaptive_button, icon_button, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;

/// The hidden table, leftovers view, Autorun and Tools have no preview pane.
impl PergoApp {
    /// True when the active tab has a row that can show in the details pane.
    pub(super) fn preview_has_selection(&self) -> bool {
        match self.tab {
            Tab::Updates if self.updates_extra.is_none() => {
                self.active().iter().any(|p| self.is_selected_update(p))
            }
            Tab::Installed if !self.leftovers_open => self
                .installed
                .iter()
                .any(|item| item.selected && self.installed_visible(item)),
            Tab::Install => self.install_preview_candidate().is_some(),
            Tab::Caches => self
                .cache_rows()
                .iter()
                .any(|key| self.cache_row_selected(key)),
            Tab::DiskUsage => self.disk.tree.is_some() && self.disk.pane_node().is_some(),
            _ => false,
        }
    }

    /// True when the details pane takes layout width (enabled and selected).
    pub(in crate::gui) fn details_layout_enabled(&self) -> bool {
        self.config.show_preview && self.preview_has_selection()
    }

    /// Toolbar toggle that shows or hides the preview pane.
    pub(in crate::gui) fn render_preview_toggle(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        adaptive_button(
            "preview-toggle",
            AssetIconName::PanelRight,
            "Details",
            ButtonKind::Quiet,
            !compact,
        )
        .when(self.config.show_preview, |s| s.bg(theme::wash_strong()))
        .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx)))
    }

    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        self.config.show_preview = !self.config.show_preview;
        self.config.save();
        cx.notify();
    }

    pub(super) fn preview_shell(&self) -> Div {
        div()
            .w(px(preview_width(self.viewport_width)))
            .flex_none()
            .min_h_0()
            .h_full()
            .flex()
            .flex_col()
            .rounded(theme::R_CARD)
            .bg(theme::card())
            .border_1()
            .border_color(theme::card_border())
            .overflow_hidden()
    }

    /// One label and value row in the Info block. Labels take their
    /// natural width and values right-align to a common edge (the
    /// copy icon slot is reserved on plain rows so copyable and
    /// plain values line up). Click a copyable value to copy it and
    /// show the confirmation toast.
    fn info_row(idx: usize, row: InfoRow, cx: &mut Context<Self>) -> Div {
        let label = row.label;
        let value_text = theme::type_detail(
            truncated_text(("preview-value", idx), row.value).text_align(TextAlign::Right),
        )
        .flex_1();
        let value = if let Some(copy) = row.copy {
            div()
                .id(("preview-copy", idx))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(theme::GAP_XS)
                .rounded(theme::R_4)
                .cursor_pointer()
                .hover(|s| s.bg(theme::wash()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_to_clipboard(copy.clone(), label, cx);
                }))
                .child(value_text)
                .child(
                    Icon::new(IconName::Copy)
                        .size(px(12.))
                        .flex_none()
                        .text_color(theme::text_subtle()),
                )
        } else {
            div()
                .id(("preview-value-plain", idx))
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(theme::GAP_XS)
                .child(value_text)
                .child(div().w(rems(0.75)).flex_none())
        };
        div()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .child(
                Icon::new(row.icon)
                    .size(px(14.))
                    .flex_none()
                    .text_color(theme::text_subtle()),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_subtle())
                    .child(label),
            )
            .child(value)
    }

    /// Info section built from label and value rows.
    pub(super) fn info_block(rows: Vec<InfoRow>, cx: &mut Context<Self>) -> Div {
        let mut block = div()
            .flex()
            .flex_col()
            .gap(theme::GAP_SM)
            .child(theme::type_panel_label(div()).child("Info"));
        for (idx, row) in rows.into_iter().enumerate() {
            block = block.child(Self::info_row(idx, row, cx));
        }
        block
    }

    /// The details pane for the active tab, animated in and out.
    pub(in crate::gui) fn render_details_panel(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let supported = match self.tab {
            Tab::Updates if self.updates_extra.is_none() => true,
            Tab::Installed if !self.leftovers_open => true,
            Tab::Install | Tab::Caches | Tab::DiskUsage => true,
            _ => false,
        };
        let open = supported && preview_open(self.viewport_width, self.details_layout_enabled());
        let sample = motion::presence("details-panel", open, motion::PANEL, window, cx);
        if !sample.should_render() || !supported {
            return None;
        }
        let content = match self.tab {
            Tab::Updates => self.render_package_preview(cx),
            Tab::Installed => self.render_installed_preview(cx),
            Tab::Install => self.render_install_preview(cx),
            Tab::Caches => self.render_cache_preview(cx),
            Tab::DiskUsage => self.render_disk_preview(cx),
            Tab::Autorun | Tab::Tools | Tab::Runtimes | Tab::History => return None,
        };
        let progress = sample.progress.clamp(0.0, 1.0);
        let width = preview_width(self.viewport_width);
        let gap = f32::from(theme::CARD_GAP);
        Some(
            div()
                .w(px((width + gap) * progress))
                .pl(px(gap * progress))
                .flex_none()
                .min_h_0()
                .h_full()
                .overflow_hidden()
                .opacity(progress)
                .child(div().w(px(width)).h_full().flex().child(content))
                .into_any_element(),
        )
    }

    /// Move to the previous or next selected row shown in the details pane.
    fn step_preview(&mut self, delta: isize, count: usize, cx: &mut Context<Self>) {
        if count == 0 {
            return;
        }
        let current = self.preview_index.min(count - 1) as isize;
        self.preview_index = (current + delta).clamp(0, count as isize - 1) as usize;
        cx.notify();
    }

    /// Pagination footer shown at the bottom of the pane when several rows
    /// are selected.
    pub(super) fn preview_pager(pos: usize, count: usize, cx: &mut Context<Self>) -> Div {
        let can_prev = pos > 0;
        let can_next = pos + 1 < count;
        let prev = icon_button(
            "preview-prev",
            IconName::ChevronLeft,
            "Previous selected item",
            can_prev,
        )
        .when(can_prev, |el| {
            el.on_click(cx.listener(move |this, _, _, cx| {
                this.step_preview(-1, count, cx);
            }))
        });
        let next = icon_button(
            "preview-next",
            IconName::ChevronRight,
            "Next selected item",
            can_next,
        )
        .when(can_next, |el| {
            el.on_click(cx.listener(move |this, _, _, cx| {
                this.step_preview(1, count, cx);
            }))
        });
        div()
            .h(theme::H_CARD_HEAD)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::CARD_PAD)
            .border_t_1()
            .border_color(theme::divider())
            .child(prev)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_nowrap()
                    .text_center()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_muted())
                    .child(format!(
                        "{} of {} selected",
                        util::format_count(pos + 1),
                        util::format_count(count)
                    )),
            )
            .child(next)
    }
}
