//! Installed tab table card and row rendering.

use super::super::installed_columns;
use super::super::table::{
    Column, GroupedRow, source_group_header, table_cells, table_head_scroll_area, table_row,
    table_virtual_scroll_area, virtual_grouped_body, virtual_table_body,
};
use super::super::{JobKind, PergoApp};
use crate::base::util;
use crate::tui::app::Mode;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{adaptive_button, selected_pill, toolbar_group};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use std::rc::Rc;

impl PergoApp {
    pub(in crate::gui) fn render_installed_card(&self, cx: &mut Context<Self>) -> Div {
        let cols = installed_columns::visible(self);
        let widths = self.fitted_widths(&cols, "installed");
        let table_width = self.table_width_for(&cols, &widths);
        let selected = self
            .installed
            .iter()
            .filter(|it| it.selected && self.installed_visible(it))
            .count();
        let busy = self.is_busy() || self.installed_scanning;
        let scanning = self.installed_scanning;
        let updating = self.mode == Mode::Updating && self.job == JobKind::Uninstall;
        let idxs = self.installed_indices();
        let list_empty = idxs.is_empty();
        let all_selected = !idxs.is_empty()
            && idxs
                .iter()
                .all(|&i| self.installed.get(i).is_some_and(|it| it.selected));
        let select_label = if all_selected {
            "Deselect all"
        } else {
            "Select all"
        };
        let mut right = div().flex_none().flex().items_center().gap(px(8.));
        if updating {
            let (cur, tot) = self.progress;
            right = right
                .child(theme::progress(self.overall_frac(), px(120.)))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(theme::text_subtle())
                        .child(format!(
                            "{}/{}",
                            util::format_count(cur),
                            util::format_count(tot)
                        )),
                );
        } else if scanning && self.installed_progress.1 > 0 {
            let (cur, tot) = self.installed_progress;
            right = right
                .child(theme::progress(self.installed_scan_frac(), px(120.)))
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(theme::text_subtle())
                        .child(format!(
                            "{}/{}",
                            util::format_count(cur),
                            util::format_count(tot)
                        )),
                );
        } else {
            right = right.child(selected_pill(
                format!("{} selected", util::format_count(selected)),
                selected > 0,
            ));
        }
        let compact = self.toolbar_compact(1250.0);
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
                    .child("Installed"),
            )
            .child(self.filter_box_min(if compact { 64.0 } else { 120.0 }))
            .child(right)
            .child(
                adaptive_button(
                    "inst-scan-leftovers",
                    AssetIconName::Search,
                    "Scan leftovers",
                    if busy || selected == 0 {
                        ButtonKind::Disabled
                    } else {
                        ButtonKind::Standard
                    },
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.is_busy() && !this.installed_scanning {
                        this.start_leftover_from_selection(cx);
                    }
                })),
            )
            .child(
                adaptive_button(
                    "inst-uninstall",
                    if busy {
                        AssetIconName::ListPlus
                    } else {
                        AssetIconName::Trash
                    },
                    if busy {
                        "Queue uninstall"
                    } else {
                        "Uninstall selected"
                    },
                    if selected == 0 {
                        ButtonKind::Disabled
                    } else if busy {
                        ButtonKind::Standard
                    } else {
                        ButtonKind::Danger
                    },
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.is_busy() && !this.installed_scanning {
                        let targets = this.selected_installed();
                        this.request_uninstall_installed(targets, cx);
                    }
                })),
            )
            .child(toolbar_group(vec![
                adaptive_button(
                    "inst-select-all",
                    AssetIconName::SquareCheck,
                    select_label,
                    if idxs.is_empty() {
                        ButtonKind::QuietDisabled
                    } else {
                        ButtonKind::Quiet
                    },
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_all_installed();
                    cx.notify();
                }))
                .into_any_element(),
                adaptive_button(
                    "inst-group-toggle",
                    if self.installed_grouped {
                        AssetIconName::Ungroup
                    } else {
                        AssetIconName::Group
                    },
                    if self.installed_grouped {
                        "Ungroup"
                    } else {
                        "Group"
                    },
                    ButtonKind::Quiet,
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.installed_grouped = !this.installed_grouped;
                    cx.notify();
                }))
                .into_any_element(),
                self.render_table_columns_button(
                    &installed_columns::defaults(),
                    &installed_columns::extras(),
                    "installed",
                    compact,
                    cx,
                ),
                self.render_preview_toggle(compact, cx).into_any_element(),
            ]));
        let state = self.installed_selection_state(&idxs);
        let header = self.render_columns_header(&cols, "installed", state, cx);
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
            let mut empty = div()
                .id("installed-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.installed_scroll.vertical)
                .px(px(8.))
                .py(theme::GAP_XS)
                .flex()
                .flex_col();
            if self.installed_scanning && self.installed.is_empty() {
                empty = empty.child(crate::ui::widgets::loading_state(
                    "Loading items",
                    "Rows appear as each source finishes.",
                ));
            } else if self.installed.is_empty() {
                empty = empty.child(crate::ui::widgets::empty_state(
                    IconName::HardDrive,
                    "No items installed",
                    "Check a source on the left, or change the filter.",
                ));
            } else {
                empty = empty.child(crate::ui::widgets::empty_state(
                    IconName::HardDrive,
                    "No matching items",
                    "Change the filter to see more items.",
                ));
            }
            card.child(table_head_scroll_area(
                "installed-table-head",
                &self.installed_scroll,
                header,
            ))
            .child(empty)
        } else {
            let row_width = (table_width - 16.0).max(0.0);
            let cols = Rc::new(cols);
            let widths = Rc::new(widths);
            let body = if self.installed_grouped {
                let rows = self.grouped_installed_rows(&idxs);
                virtual_grouped_body(
                    cx,
                    "installed-rows",
                    &self.installed_scroll,
                    row_width,
                    rows,
                    move |app, i, cx| app.render_installed_row(i, &cols, &widths, cx),
                    |app, row, cx| {
                        let GroupedRow::Header { source, indices } = row else {
                            return Empty.into_any_element();
                        };
                        let selected = indices
                            .iter()
                            .filter(|&&i| app.installed.get(i).is_some_and(|it| it.selected))
                            .count();
                        let count_label = if selected > 0 {
                            format!(
                                "{} of {}",
                                util::format_count(selected),
                                util::format_count(indices.len())
                            )
                        } else {
                            util::format_count(indices.len())
                        };
                        let check = app.installed_selection_state(indices);
                        let collapse_source = source.clone();
                        let select_indices = indices.clone();
                        source_group_header(
                            source,
                            source,
                            crate::ui::widgets::source_icon_sized(source, 20.0),
                            count_label,
                            app.collapsed.contains(source),
                            Some(check),
                            move |this, cx| {
                                this.toggle_group_collapsed(&collapse_source);
                                cx.notify();
                            },
                            move |this, cx| {
                                this.toggle_installed_group(&select_indices);
                                cx.notify();
                            },
                            cx,
                        )
                        .into_any_element()
                    },
                )
            } else {
                virtual_table_body(
                    cx,
                    "installed-rows",
                    &self.installed_scroll,
                    row_width,
                    idxs,
                    move |app, i, cx| app.render_installed_row(i, &cols, &widths, cx),
                )
            };
            card.child(table_virtual_scroll_area(
                "installed-table-scroll",
                &self.installed_scroll,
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

    fn render_installed_row(
        &self,
        i: usize,
        cols: &[Column],
        widths: &[f32],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(item) = self.installed.get(i) else {
            return Empty.into_any_element();
        };
        let selected = item.selected;
        let cells = table_cells(("inst-cb", i), selected, cols, widths, |col, _| {
            installed_columns::render_cell(self, i, item, col)
        });
        let is_registry = item.source == "programs" && item.registry_ref.is_some();
        let app = cx.entity().downgrade();
        table_row(("inst-row", i), selected)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(it) = this.installed.get_mut(i) {
                    it.selected = !it.selected;
                }
                cx.notify();
            }))
            .context_menu(move |menu, _, _| {
                let app_action = app.clone();
                let app_leftover = app.clone();
                let app_open = app.clone();
                let app_remove = app.clone();
                let app_copy_name = app.clone();
                let app_copy_id = app.clone();
                let app_copy_line = app.clone();
                let mut menu = menu
                    .item(
                        PopupMenuItem::new("Uninstall")
                            .icon(Icon::new(IconName::Delete))
                            .danger()
                            .on_click(move |_, _, cx| {
                                let _ = app_action.update(cx, |this, cx| {
                                    if let Some(target) = this.installed.get(i).cloned() {
                                        this.request_uninstall_installed(vec![target], cx);
                                    }
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Scan leftovers")
                            .icon(Icon::new(IconName::Search))
                            .on_click(move |_, _, cx| {
                                let _ = app_leftover.update(cx, |this, cx| {
                                    if let Some(target) = this.installed.get(i).cloned() {
                                        this.scan_leftovers_for(&[target], cx);
                                    }
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Open location")
                            .icon(Icon::new(IconName::FolderOpen))
                            .on_click(move |_, _, cx| {
                                let _ = app_open.update(cx, |this, cx| {
                                    if let Some(target) = this.installed.get(i).cloned() {
                                        this.open_installed_location(&target);
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                if is_registry {
                    menu = menu.item(
                        PopupMenuItem::new("Remove entry")
                            .icon(Icon::new(IconName::Delete))
                            .danger()
                            .on_click(move |_, _, cx| {
                                let _ = app_remove.update(cx, |this, cx| {
                                    if let Some(target) = this.installed.get(i).cloned() {
                                        this.open_remove_entry_confirm(target, cx);
                                    }
                                });
                            }),
                    );
                }
                menu.separator()
                    .item(
                        PopupMenuItem::new("Copy name")
                            .icon(Icon::new(IconName::Copy))
                            .on_click(move |_, _, cx| {
                                let _ = app_copy_name.update(cx, |this, cx| {
                                    let text = this
                                        .installed
                                        .get(i)
                                        .map_or_default(|item| item.name.clone());
                                    this.copy_to_clipboard(text, "Name", cx);
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Copy ID")
                            .icon(Icon::new(IconName::Copy))
                            .on_click(move |_, _, cx| {
                                let _ = app_copy_id.update(cx, |this, cx| {
                                    let text = this
                                        .installed
                                        .get(i)
                                        .map_or_default(|item| item.id.clone());
                                    this.copy_to_clipboard(text, "ID", cx);
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Copy version line")
                            .icon(Icon::new(IconName::Copy))
                            .on_click(move |_, _, cx| {
                                let _ = app_copy_line.update(cx, |this, cx| {
                                    let Some(item) = this.installed.get(i) else {
                                        return;
                                    };
                                    let text = if item.version.trim().is_empty() {
                                        format!("{} ({})", item.name, item.source)
                                    } else {
                                        format!("{} {} ({})", item.name, item.version, item.source)
                                    };
                                    this.copy_to_clipboard(text, "Version", cx);
                                });
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new("Open config folder")
                            .icon(Icon::new(IconName::FolderOpen))
                            .on_click(|_, _, _| crate::ui::widgets::open_config_folder()),
                    )
            })
            .child(cells)
            .into_any_element()
    }
}
