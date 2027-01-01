//! Leftover view shown after an uninstall or from Scan leftovers.

use super::table::{
    Column, table_cells, table_head_scroll_area, table_row, table_virtual_scroll_area,
    virtual_table_body,
};
use super::{LeftoverState, Modal, PergoApp, QueuedAction, QueuedKind, workers};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{
    adaptive_button, app_icon, group_segment_end, group_segment_start, selected_pill,
    sidebar_row_action, toolbar_group, truncated_text,
};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::model::LeftoverItem;
use pergo_core::base::util;
use std::rc::Rc;

const COLUMNS: [Column; 3] = [Column::Path, Column::Type, Column::Details];

/// Display text of one leftover field, for column autofit sampling.
pub(super) fn leftover_column_text(
    item: &pergo_core::base::model::LeftoverItem,
    col: Column,
) -> String {
    match col {
        Column::Path => item.path.clone(),
        Column::Type => item.kind.label().to_string(),
        Column::Details => item.detail.clone(),
        Column::Size => pergo_core::base::util::format_bytes(item.size),
        _ => String::new(),
    }
}

impl PergoApp {
    /// Return from the leftover view to the Installed table.
    pub(super) fn leave_leftovers(&mut self) {
        self.leftovers_open = false;
        self.leftovers = LeftoverState::default();
        self.view_sort = None;
    }

    pub(super) fn render_leftovers_sidebar(
        &self,
        width: f32,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = div()
            .id("leftover-side-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .px(px(8.))
            .py(px(8.));
        for (i, name) in self.leftovers.names.iter().enumerate() {
            let icon = self
                .leftovers
                .icon_keys
                .get(i)
                .and_then(|key| self.icons.get(key))
                .or_else(|| {
                    self.installed
                        .iter()
                        .find(|it| &it.name == name)
                        .and_then(|it| {
                            let key = if it.icon_key.is_empty() {
                                format!("{}|{}", it.source, it.id)
                            } else {
                                it.icon_key.clone()
                            };
                            self.icons.get(&key)
                        })
                });
            if rail {
                let tip = name.clone();
                list = list.child(
                    div()
                        .id(("leftover-rail", i))
                        .h(px(30.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(theme::R_8)
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone())
                                .build(window, cx)
                        })
                        .child(app_icon(icon)),
                );
                continue;
            }
            list = list.child(
                div()
                    .h(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .child(app_icon(icon))
                    .child(
                        truncated_text(("leftover-name", i), name.clone())
                            .flex_1()
                            .text_size(rems(0.8125))
                            .text_color(theme::text_muted()),
                    ),
            );
        }
        let status_text = if self.leftovers.scanning {
            "Scanning...".to_string()
        } else {
            format!(
                "{} items found.",
                util::format_count(self.leftovers.items.len())
            )
        };
        if !rail {
            list = list.child(
                div()
                    .px(px(8.))
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child(status_text),
            );
        }
        div()
            .w(px(width))
            .flex_none()
            .flex()
            .flex_col()
            .rounded(theme::R_CARD)
            .bg(theme::card())
            .border_1()
            .border_color(theme::card_border())
            .overflow_hidden()
            .child(Self::sidebar_header("Leftovers", rail, cx))
            .child(list)
            .child(Self::render_sidebar_footer(
                vec![
                    sidebar_row_action(
                        "side-back",
                        AssetIconName::ChevronLeft,
                        "Back to Installed",
                        rail,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.leave_leftovers();
                        cx.notify();
                    }))
                    .into_any_element(),
                ],
                true,
                rail,
                cx,
            ))
    }

    pub(super) fn render_leftovers_card(&self, cx: &mut Context<Self>) -> Div {
        let default_keys: Vec<&'static str> = COLUMNS.iter().map(|col| col.key()).collect();
        let cols: Vec<Column> = self
            .config
            .visible_columns_for("leftovers", &default_keys, &[])
            .iter()
            .filter_map(|key| Column::from_key(key))
            .collect();
        let widths = self.fitted_widths(&cols, "leftovers");
        let table_width = self.table_width_for(&cols, &widths);
        let selected = self.selected_leftovers().len();
        let busy = self.is_busy() || self.leftovers.scanning;
        let compact = self.toolbar_compact(980.0);
        let toolbar = div()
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
                    .child("Leftover items"),
            )
            .child(self.filter_box_min(if compact { 64.0 } else { 120.0 }))
            .child(selected_pill(
                format!("{} selected", util::format_count(selected)),
                selected > 0,
            ))
            .child(toolbar_group(vec![
                group_segment_start(
                    adaptive_button(
                        "lo-back",
                        AssetIconName::ArrowLeft,
                        "Back",
                        ButtonKind::JoinedStandard,
                        !compact,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.leave_leftovers();
                        cx.notify();
                    })),
                )
                .into_any_element(),
                group_segment_end(
                    adaptive_button(
                        "lo-delete",
                        if busy {
                            AssetIconName::ListPlus
                        } else {
                            AssetIconName::Trash
                        },
                        if busy {
                            "Queue delete"
                        } else {
                            "Delete selected"
                        },
                        if selected == 0 {
                            ButtonKind::JoinedDisabled
                        } else if busy {
                            ButtonKind::JoinedStandard
                        } else {
                            ButtonKind::JoinedDanger
                        },
                        !compact,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.leftovers.scanning {
                            this.start_leftover_delete(cx);
                        }
                    })),
                )
                .into_any_element(),
            ]))
            .child(toolbar_group(vec![self.render_table_columns_button(
                &COLUMNS,
                &[],
                "leftovers",
                compact,
                cx,
            )]));
        let idxs = self.leftovers_indices();
        let list_empty =
            self.leftovers.scanning || self.leftovers.items.is_empty() || idxs.is_empty();
        let state = self.leftovers_selection_state(&idxs);
        let header = self.render_columns_header(&cols, "leftovers", state, cx);
        let card = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(theme::R_CARD)
            .bg(theme::card())
            .border_1()
            .border_color(theme::card_border())
            .overflow_hidden()
            .child(toolbar);
        if list_empty {
            let empty_list = div()
                .id("lo-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.leftovers_scroll.vertical)
                .px(px(8.))
                .py(theme::GAP_XS)
                .flex()
                .flex_col();
            let empty_list = if self.leftovers.scanning {
                empty_list.child(crate::ui::widgets::loading_state(
                    "Scanning for leftover items",
                    "Registry keys, folders, shortcuts, and package data are checked.",
                ))
            } else if self.leftovers.items.is_empty() {
                empty_list.child(crate::ui::widgets::empty_state(
                    IconName::Check,
                    "No leftover items found",
                    "Nothing remained after the uninstall.",
                ))
            } else {
                empty_list.child(crate::ui::widgets::empty_state(
                    IconName::Search,
                    "No matching items",
                    "Change the filter to see more leftover items.",
                ))
            };
            card.child(table_head_scroll_area(
                "leftover-table-head",
                &self.leftovers_scroll,
                header,
            ))
            .child(empty_list)
        } else {
            let row_width = (table_width - 16.0).max(0.0);
            let cols = Rc::new(cols);
            let widths = Rc::new(widths);
            let body = virtual_table_body(
                cx,
                "leftover-rows",
                &self.leftovers_scroll,
                row_width,
                idxs,
                move |app, i, cx| app.render_leftover_row(i, &cols, &widths, cx),
            );
            card.child(table_virtual_scroll_area(
                "leftover-table-scroll",
                &self.leftovers_scroll,
                div()
                    .w(px(table_width))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(body),
            ))
        }
    }

    fn render_leftover_row(
        &self,
        i: usize,
        cols: &[Column],
        widths: &[f32],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(item) = self.leftovers.items.get(i) else {
            return Empty.into_any_element();
        };
        let selected = item.selected;
        table_row(("lo-row", i), selected)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(it) = this.leftovers.items.get_mut(i) {
                    it.selected = !it.selected;
                }
                cx.notify();
            }))
            .child(table_cells(
                ("lo-cb", i),
                selected,
                cols,
                widths,
                |col, _| match col {
                    Column::Path => truncated_text(("lo-path", i), item.path.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text())
                        .into_any_element(),
                    Column::Type => truncated_text(("lo-type", i), item.kind.label().to_string())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Details => truncated_text(("lo-detail", i), item.detail.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_subtle())
                        .into_any_element(),
                    _ => Empty.into_any_element(),
                },
            ))
            .into_any_element()
    }

    pub(super) fn leftovers_indices(&self) -> Vec<usize> {
        let f = self.filter_text.to_lowercase();
        let mut idxs: Vec<usize> = self
            .leftovers
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| {
                f.is_empty()
                    || super::table::contains_ci(&it.path, &f)
                    || super::table::contains_ci(&it.detail, &f)
                    || super::table::contains_ci(it.kind.label(), &f)
            })
            .map(|(i, _)| i)
            .collect();
        self.sort_view_indices(&mut idxs);
        idxs
    }

    pub(super) fn selected_leftovers(&self) -> Vec<LeftoverItem> {
        if !self.leftovers_open {
            return Vec::new();
        }
        self.leftovers_indices()
            .into_iter()
            .filter_map(|i| {
                self.leftovers
                    .items
                    .get(i)
                    .filter(|it| it.selected)
                    .cloned()
            })
            .collect()
    }

    pub(super) fn toggle_all_leftovers(&mut self) {
        let idxs = self.leftovers_indices();
        if idxs.is_empty() {
            return;
        }
        let all = idxs
            .iter()
            .all(|&i| self.leftovers.items.get(i).is_some_and(|it| it.selected));
        for i in idxs {
            if let Some(it) = self.leftovers.items.get_mut(i) {
                it.selected = !all;
            }
        }
    }

    pub(super) fn leftovers_selection_state(&self, idxs: &[usize]) -> theme::CheckState {
        if idxs.is_empty() {
            return theme::CheckState::Unchecked;
        }
        let selected = idxs
            .iter()
            .filter(|&&i| self.leftovers.items.get(i).is_some_and(|it| it.selected))
            .count();
        if selected == 0 {
            theme::CheckState::Unchecked
        } else if selected == idxs.len() {
            theme::CheckState::Checked
        } else {
            theme::CheckState::Indeterminate
        }
    }

    pub(super) fn start_leftover_delete(&mut self, cx: &mut Context<Self>) {
        if self.leftovers.scanning {
            return;
        }
        let items = self.selected_leftovers();
        if items.is_empty() {
            self.push_log("Select leftover items to delete first.".to_string());
            cx.notify();
            return;
        }
        if self.progress_active() {
            self.do_leftover_delete(items, cx);
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::LeftoverDelete);
            cx.notify();
        } else {
            self.do_leftover_delete(items, cx);
        }
    }

    pub(super) fn do_leftover_delete(&mut self, items: Vec<LeftoverItem>, cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }
        if self.progress_active() {
            let label = format!("Delete {} leftover items", util::format_count(items.len()));
            self.queue_or_run(
                QueuedAction {
                    label,
                    kind: QueuedKind::LeftoverDelete(items),
                },
                cx,
            );
            return;
        }
        self.modal = None;
        self.status = format!(
            "Removing {} leftover items...",
            util::format_count(items.len())
        );
        let heading = format!(
            "Removing {} leftover items",
            util::format_count(items.len())
        );
        let job_id = self.begin_running_job(
            super::JobKind::LeftoverDelete,
            heading.clone(),
            Vec::new(),
            items.len(),
        );
        self.push_log_run(heading);
        workers::spawn_leftover_delete(
            self.tx.clone(),
            job_id,
            items,
            self.config.backup_before_delete,
        );
        cx.notify();
    }
}
