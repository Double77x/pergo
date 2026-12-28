//! Updates toolbar: scan progress, selected count, update, and view actions.

use super::super::PergoApp;
use crate::base::util;
use crate::tui::app::Mode;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{adaptive_button, selected_pill, toolbar_group};
use gpui_kit::assets::IconName as AssetIconName;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

impl PergoApp {
    pub(super) fn render_toolbar(&self, filtered: &[usize], cx: &mut Context<Self>) -> Div {
        let busy = matches!(self.mode, Mode::Scanning | Mode::Updating);
        let (cur, tot) = if self.mode == Mode::Scanning {
            self.scan_progress
        } else {
            self.progress
        };
        let updating = self.mode == Mode::Updating;
        let frac = if updating {
            self.overall_frac()
        } else {
            self.scan_frac()
        };
        let frac_text = if updating {
            format!("{:.0}%", (frac * 100.0).clamp(0.0, 100.0))
        } else {
            format!("{}/{}", util::format_count(cur), util::format_count(tot))
        };
        let selected = self
            .packages
            .iter()
            .filter(|p| self.is_selected_update(p))
            .count();
        let mut right = div().flex_none().flex().items_center().gap(px(8.));
        if busy {
            if tot > 0 {
                right = right.child(theme::progress(frac, px(120.))).child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(theme::text_subtle())
                        .child(frac_text),
                );
            }
        } else {
            right = right.child(selected_pill(
                format!("{} selected", util::format_count(selected)),
                selected > 0,
            ));
        }
        let queueing = self.progress_active();
        let kind = if self.mode == Mode::Ready {
            ButtonKind::Primary
        } else {
            ButtonKind::Standard
        };
        let all_selected = !filtered.is_empty()
            && filtered
                .iter()
                .all(|&i| self.packages.get(i).is_some_and(|p| p.selected));
        let compact = self.toolbar_compact(1050.0);
        div()
            .h(theme::H_CARD_HEAD)
            .flex_none()
            .flex()
            .items_center()
            .gap(if compact {
                theme::GAP_SM
            } else {
                theme::GAP_MD
            })
            .px(theme::CARD_PAD)
            .border_b_1()
            .border_color(theme::divider())
            .child(
                theme::type_card_heading(div())
                    .flex_none()
                    .child("Upgrades"),
            )
            .child(self.filter_box_min(if compact { 64.0 } else { 120.0 }))
            .child(right)
            .child(
                adaptive_button(
                    "update",
                    if queueing {
                        AssetIconName::ListPlus
                    } else {
                        AssetIconName::ArrowUp
                    },
                    if queueing {
                        "Queue update"
                    } else {
                        "Update selected"
                    },
                    kind,
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| this.start_update(cx))),
            )
            .child(toolbar_group(vec![
                adaptive_button(
                    "pkg-select-all",
                    AssetIconName::SquareCheck,
                    if all_selected {
                        "Deselect all"
                    } else {
                        "Select all"
                    },
                    if filtered.is_empty() {
                        ButtonKind::QuietDisabled
                    } else {
                        ButtonKind::Quiet
                    },
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_all_filtered();
                    cx.notify();
                }))
                .into_any_element(),
                adaptive_button(
                    "pkg-group-toggle",
                    if self.updates_grouped {
                        AssetIconName::Ungroup
                    } else {
                        AssetIconName::Group
                    },
                    if self.updates_grouped {
                        "Ungroup"
                    } else {
                        "Group"
                    },
                    ButtonKind::Quiet,
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.updates_grouped = !this.updates_grouped;
                    cx.notify();
                }))
                .into_any_element(),
                self.render_columns_button(compact, cx),
                self.render_preview_toggle(compact, cx).into_any_element(),
            ]))
    }
}
