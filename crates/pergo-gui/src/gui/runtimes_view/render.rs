//! Runtimes tab toolbar, table card, and version rows.

use super::super::PergoApp;
use super::super::table::{
    Column, table_cells, table_head_scroll_area, table_row, table_virtual_scroll_area,
    virtual_table_body,
};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{
    adaptive_button, group_segment_end, group_segment_start, menu_item, queue_badge_slot,
    selected_pill, toolbar_group, truncated_text,
};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::IconName;
use gpui_kit::component::menu::ContextMenuExt;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::sources::runtimes;
use std::rc::Rc;

const SCOPE: &str = "runtimes";

impl PergoApp {
    pub(in crate::gui) fn render_runtimes_card(&self, cx: &mut Context<Self>) -> Div {
        let cols = self.runtime_columns();
        let widths = self.fitted_widths(&cols, SCOPE);
        let table_width = self.table_width_for(&cols, &widths);
        let idxs = self.runtime_indices();
        let list_empty = idxs.is_empty();
        let state = self.runtime_tool_state();
        let title = state.map_or("Runtimes", |s| s.label);
        let selected = self.selected_runtime_versions();
        let selected_count = selected.len();
        let all_managed = !selected.is_empty() && selected.iter().all(|v| v.managed);
        let can_set_default = selected.len() == 1
            && selected[0].managed
            && !selected[0].default
            && state.is_some_and(|s| runtimes::supports_set_default(s.tool));
        let busy = self.progress_active();
        let compact = self.toolbar_compact(900.0);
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
                    .child(title.to_string()),
            )
            .child(self.filter_box_min(if compact { 64.0 } else { 120.0 }))
            .child(selected_pill(
                format!("{} selected", util::format_count(selected_count)),
                selected_count > 0,
            ))
            .child(toolbar_group(vec![
                group_segment_start(
                    adaptive_button(
                        "rt-install",
                        if busy {
                            AssetIconName::ListPlus
                        } else {
                            AssetIconName::PackagePlus
                        },
                        if busy {
                            "Queue install"
                        } else {
                            "Install version"
                        },
                        if state.is_none() {
                            ButtonKind::JoinedDisabled
                        } else {
                            ButtonKind::JoinedStandard
                        },
                        !compact,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.start_runtime_install(window, cx);
                    })),
                )
                .into_any_element(),
                adaptive_button(
                    "rt-default",
                    if busy {
                        AssetIconName::ListPlus
                    } else {
                        AssetIconName::Star
                    },
                    if busy {
                        "Queue set default"
                    } else {
                        "Set default"
                    },
                    if can_set_default {
                        ButtonKind::JoinedStandard
                    } else {
                        ButtonKind::JoinedDisabled
                    },
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_default_selected_runtime(cx);
                }))
                .into_any_element(),
                group_segment_end(
                    adaptive_button(
                        "rt-uninstall",
                        if busy {
                            AssetIconName::ListPlus
                        } else {
                            AssetIconName::Trash
                        },
                        if busy { "Queue uninstall" } else { "Uninstall" },
                        if !all_managed {
                            ButtonKind::JoinedDisabled
                        } else if busy {
                            ButtonKind::JoinedStandard
                        } else {
                            ButtonKind::JoinedDanger
                        },
                        !compact,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_runtime_uninstall(cx);
                    })),
                )
                .into_any_element(),
            ]))
            .child(toolbar_group(vec![self.render_table_columns_button(
                &super::RUNTIME_COLUMNS,
                &[],
                SCOPE,
                compact,
                cx,
            )]));
        let mut card = div()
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
        if state.is_some_and(|s| s.tool == "fnm" && s.fnm_hook_missing) {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(theme::CARD_PAD)
                    .py(theme::GAP_XS)
                    .border_b_1()
                    .border_color(theme::divider())
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child(
                        "fnm's shell hook is not in your PowerShell profile, so Set default has no effect in new shells until you add it: fnm env --use-on-cd --shell powershell | Out-String | Invoke-Expression",
                    ),
            );
        }
        let header =
            self.render_columns_header(&cols, SCOPE, self.runtime_selection_state(&idxs), cx);
        if list_empty {
            let empty_list = div()
                .id("runtime-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.runtimes_scroll.vertical)
                .px(px(8.))
                .py(theme::GAP_XS)
                .flex()
                .flex_col();
            let empty_list = if !self.runtimes_loaded {
                empty_list.child(crate::ui::widgets::loading_state(
                    "Loading runtimes",
                    "Installed versions from rustup, the Python Install Manager, and fnm are listed here.",
                ))
            } else if state.is_none() {
                empty_list.child(crate::ui::widgets::empty_state(
                    AssetIconName::Layers,
                    "No runtime managers found",
                    "Install rustup, the Python Install Manager, or fnm, then refresh.",
                ))
            } else if state.is_some_and(|s| s.versions.is_empty()) {
                empty_list.child(crate::ui::widgets::empty_state(
                    AssetIconName::PackagePlus,
                    "No versions installed",
                    "Use Install version to add one.",
                ))
            } else {
                empty_list.child(crate::ui::widgets::empty_state(
                    IconName::Search,
                    "No matching versions",
                    "Change the filter to see more versions.",
                ))
            };
            card.child(table_head_scroll_area(
                "runtimes-table-head",
                &self.runtimes_scroll,
                header,
            ))
            .child(empty_list)
        } else {
            let row_width = (table_width - 16.0).max(0.0);
            let cols = Rc::new(cols);
            let widths = Rc::new(widths);
            let body = virtual_table_body(
                cx,
                "runtime-rows",
                &self.runtimes_scroll,
                row_width,
                idxs,
                move |app, i, cx| app.render_runtime_row(i, &cols, &widths, cx),
            );
            card.child(table_virtual_scroll_area(
                "runtimes-table-scroll",
                &self.runtimes_scroll,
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

    fn render_runtime_row(
        &self,
        i: usize,
        cols: &[Column],
        widths: &[f32],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(version) = self.runtime_version_at(i) else {
            return Empty.into_any_element();
        };
        let selected = version.selected;
        let detail = if version.detail.is_empty() {
            "—".to_string()
        } else {
            version.detail.clone()
        };
        let location = if version.location.is_empty() {
            "—".to_string()
        } else {
            version.location.clone()
        };
        let released = if version.released.is_empty() {
            "—".to_string()
        } else {
            version.released.clone()
        };
        let website = if version.website.is_empty() {
            "—".to_string()
        } else {
            version.website.clone()
        };
        let website_url = version.website.clone();
        let version_text = version.version.clone();
        let can_set_default = version.managed
            && !version.default
            && self
                .runtime_tool_state()
                .is_some_and(|s| runtimes::supports_set_default(s.tool));
        let can_uninstall = version.managed;
        let queue_position = self.queue_position_runtime(&self.runtime_tool, &version.spec);
        let app = cx.entity().downgrade();
        table_row(("rt-row", i), selected)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(state) = this
                    .runtimes
                    .iter_mut()
                    .find(|t| t.tool == this.runtime_tool)
                    && let Some(v) = state.versions.get_mut(i)
                {
                    v.selected = !v.selected;
                }
                cx.notify();
            }))
            .context_menu(move |menu, _, _| {
                let mut menu = menu;
                if !website_url.is_empty() {
                    let app = app.clone();
                    let url = website_url.clone();
                    menu = menu.item(menu_item(AssetIconName::Globe, "Open website").on_click(
                        move |_, _, cx| {
                            let _ = app.update(cx, |this, cx| this.open_website(&url, cx));
                        },
                    ));
                }
                if can_set_default {
                    let app = app.clone();
                    menu = menu.item(menu_item(AssetIconName::Star, "Set default").on_click(
                        move |_, _, cx| {
                            let _ = app.update(cx, |this, cx| {
                                this.select_runtime_version_only(i, cx);
                                this.set_default_selected_runtime(cx);
                            });
                        },
                    ));
                }
                if can_uninstall {
                    let app = app.clone();
                    menu = menu.separator().item(
                        menu_item(AssetIconName::Trash, "Uninstall")
                            .danger()
                            .on_click(move |_, _, cx| {
                                let _ = app.update(cx, |this, cx| {
                                    this.select_runtime_version_only(i, cx);
                                    this.start_runtime_uninstall(cx);
                                });
                            }),
                    );
                }
                {
                    let app = app.clone();
                    let text = version_text.clone();
                    menu.item(menu_item(AssetIconName::Copy, "Copy version").on_click(
                        move |_, _, cx| {
                            let _ = app.update(cx, |this, cx| {
                                this.copy_to_clipboard(text.clone(), "Version", cx);
                            });
                        },
                    ))
                }
            })
            .child(table_cells(
                ("rt-cb", i),
                selected,
                cols,
                widths,
                |col, _| match col {
                    Column::Version => div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .w_full()
                        .min_w_0()
                        .child(queue_badge_slot(queue_position, self.queue_paused))
                        .child(
                            truncated_text(("rt-version", i), version.version.clone())
                                .flex_1()
                                .text_size(rems(0.8125))
                                .text_color(theme::text()),
                        )
                        .into_any_element(),
                    Column::Status => {
                        let text = super::runtime_column_text(version, col);
                        if text.is_empty() {
                            truncated_text(("rt-status", i), "—")
                                .text_size(rems(0.8125))
                                .text_color(theme::text_subtle())
                                .into_any_element()
                        } else {
                            truncated_text(("rt-status", i), text)
                                .text_size(rems(0.8125))
                                .text_color(theme::signal())
                                .into_any_element()
                        }
                    }
                    Column::Description => truncated_text(("rt-detail", i), detail.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Released => truncated_text(("rt-released", i), released.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Website => truncated_text(("rt-website", i), website.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Location => truncated_text(("rt-location", i), location.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_subtle())
                        .into_any_element(),
                    _ => Empty.into_any_element(),
                },
            ))
            .into_any_element()
    }
}
