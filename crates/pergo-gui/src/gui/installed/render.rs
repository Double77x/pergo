//! Installed tab table card and row rendering.

use super::super::installed_columns;
use super::super::table::{
    Column, GroupedRow, source_group_header, table_cells, table_head_scroll_area, table_row,
    table_virtual_scroll_area, virtual_grouped_body, virtual_table_body,
};
use super::super::{JobKind, PergoApp};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{
    adaptive_button, group_segment_end, group_segment_start, menu_item, selected_pill,
    toolbar_group,
};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::Icon;
use gpui_kit::component::menu::ContextMenuExt;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::messages::Mode;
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
        let mut right = div().flex_none().flex().items_center().gap(px(8.));
        if updating {
            let frac = self.overall_frac();
            right = right.child(theme::progress(frac, px(120.))).child(
                div()
                    .flex_none()
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child(util::format_percent(frac)),
            );
        } else if scanning && self.installed_progress.1 > 0 {
            let frac = self.installed_scan_frac();
            right = right.child(theme::progress(frac, px(120.))).child(
                div()
                    .flex_none()
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child(util::format_percent(frac)),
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
            .child(toolbar_group(vec![
                group_segment_start(
                    adaptive_button(
                        "inst-scan-leftovers",
                        AssetIconName::Search,
                        "Scan leftovers",
                        // Read-only scan: runs during a job too (the scan
                        // starter ignores repeats while one is running).
                        if selected == 0 || self.leftovers.scanning {
                            ButtonKind::JoinedDisabled
                        } else {
                            ButtonKind::JoinedStandard
                        },
                        !compact,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_leftover_from_selection(cx);
                    })),
                )
                .into_any_element(),
                group_segment_end(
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
                            ButtonKind::JoinedDisabled
                        } else if busy {
                            ButtonKind::JoinedStandard
                        } else {
                            ButtonKind::JoinedDanger
                        },
                        !compact,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        // Queues behind the running job or scan.
                        let targets = this.selected_installed();
                        this.request_uninstall_installed(targets, cx);
                    })),
                )
                .into_any_element(),
            ]))
            .child(toolbar_group(vec![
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
                    AssetIconName::HardDrive,
                    "No items installed",
                    "Check a source on the left, or change the filter.",
                ));
            } else {
                empty = empty.child(crate::ui::widgets::empty_state(
                    AssetIconName::HardDrive,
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
        let website = item.website.trim().to_string();
        let website = (!website.is_empty()).then_some(website);
        // JS globals can move to another manager; a target that already
        // has this package installed is shown disabled.
        let swap_items: Vec<(String, bool)> = if pergo_core::managers::is_swap_self_id(&item.id) {
            Vec::new()
        } else {
            pergo_core::managers::swap_targets(&item.source)
                .into_iter()
                .map(|target| {
                    let installed = self
                        .installed
                        .iter()
                        .any(|row| row.source == target && row.id == item.id);
                    (target.to_string(), installed)
                })
                .collect()
        };
        let swap_item = item.clone();
        let repairable =
            pergo_core::sources::programs::repair_command(&item.to_program()).is_some();
        let app = cx.entity().downgrade();
        table_row(("inst-row", i), selected)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(it) = this.installed.get_mut(i) {
                    it.selected = !it.selected;
                }
                cx.notify();
            }))
            .context_menu(move |menu, window, cx| {
                let swap_items = swap_items.clone();
                let swap_item = swap_item.clone();
                let app_action = app.clone();
                let app_leftover = app.clone();
                let app_open = app.clone();
                let app_disk = app.clone();
                let app_copy_name = app.clone();
                let app_copy_id = app.clone();
                let app_copy_line = app.clone();
                let app_repair = app.clone();
                let mut menu = menu
                    .item(
                        menu_item(AssetIconName::Trash, "Uninstall")
                            .danger()
                            .on_click(move |_, _, cx| {
                                let _ = app_action.update(cx, |this, cx| {
                                    if let Some(target) = this.installed.get(i).cloned() {
                                        this.request_uninstall_installed(vec![target], cx);
                                    }
                                });
                            }),
                    )
                    .item(menu_item(AssetIconName::Search, "Scan leftovers").on_click(
                        move |_, _, cx| {
                            let _ = app_leftover.update(cx, |this, cx| {
                                if let Some(target) = this.installed.get(i).cloned() {
                                    this.scan_leftovers_for(&[target], cx);
                                }
                            });
                        },
                    ))
                    .item(
                        menu_item(AssetIconName::FolderOpen, "Open location").on_click(
                            move |_, _, cx| {
                                let _ = app_open.update(cx, |this, cx| {
                                    if let Some(target) = this.installed.get(i).cloned() {
                                        this.open_installed_location(&target);
                                    }
                                    cx.notify();
                                });
                            },
                        ),
                    )
                    .item(
                        menu_item(AssetIconName::ChartPie, "Explore in Disk usage").on_click(
                            move |_, window, cx| {
                                let _ = app_disk.update(cx, |this, cx| {
                                    if let Some(target) = this.installed.get(i).cloned() {
                                        this.open_disk_for_installed(&target, window, cx);
                                    }
                                });
                            },
                        ),
                    );
                if repairable {
                    menu = menu.item(menu_item(AssetIconName::Wrench, "Repair").on_click(
                        move |_, _, cx| {
                            let _ = app_repair.update(cx, |this, cx| {
                                if let Some(target) = this.installed.get(i).cloned() {
                                    this.request_repair_installed(vec![target], cx);
                                }
                            });
                        },
                    ));
                }
                if !swap_items.is_empty() {
                    let app_swap = app.clone();
                    menu = menu.submenu_with_icon(
                        Some(
                            Icon::new(AssetIconName::RefreshCw)
                                .size(px(14.))
                                .relative()
                                .top(px(1.)),
                        ),
                        "Move to manager",
                        window,
                        cx,
                        move |menu, _, _| {
                            let app_swap = app_swap.clone();
                            let swap_item = swap_item.clone();
                            let mut menu = menu;
                            for (target, installed) in &swap_items {
                                let app_t = app_swap.clone();
                                let item_t = swap_item.clone();
                                let target_t = target.clone();
                                let label = if *installed {
                                    format!("Move to {target} (already installed)")
                                } else {
                                    format!("Move to {target}")
                                };
                                menu = menu.item(
                                    menu_item(AssetIconName::RefreshCw, label)
                                        .disabled(*installed)
                                        .on_click(move |_, _, cx| {
                                            let item_t = item_t.clone();
                                            let target_t = target_t.clone();
                                            let _ = app_t.update(cx, |this, cx| {
                                                this.request_swap_manager(item_t, target_t, cx);
                                            });
                                        }),
                                );
                            }
                            menu
                        },
                    );
                }
                if let Some(url) = website.clone() {
                    let app_website = app.clone();
                    menu = menu.item(menu_item(AssetIconName::Globe, "Open website").on_click(
                        move |_, _, cx| {
                            let url = url.clone();
                            let _ = app_website.update(cx, |this, cx| {
                                this.open_website(&url, cx);
                                cx.notify();
                            });
                        },
                    ));
                }
                menu.separator()
                    .item(
                        menu_item(AssetIconName::Copy, "Copy name").on_click(move |_, _, cx| {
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
                        menu_item(AssetIconName::Copy, "Copy ID").on_click(move |_, _, cx| {
                            let _ = app_copy_id.update(cx, |this, cx| {
                                let text =
                                    this.installed.get(i).map_or_default(|item| item.id.clone());
                                this.copy_to_clipboard(text, "ID", cx);
                            });
                        }),
                    )
                    .item(
                        menu_item(AssetIconName::Copy, "Copy version line").on_click(
                            move |_, _, cx| {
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
                            },
                        ),
                    )
            })
            .child(cells)
            .into_any_element()
    }
}
