//! Install tab sidebar, results table card, and result rows.

use super::super::table::{
    GroupedRow, source_group_header, table_head_scroll_area, table_row, table_virtual_scroll_area,
    virtual_grouped_body, virtual_table_body,
};
use super::super::{PergoApp, plural};
use super::columns::InstallColumn;
use super::{COL_ACTION, TABLE_GAP};
use crate::base::util;
use crate::sources::release::info_key;
use crate::tui::app::Mode;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{
    column_label, queue_badge_slot, rail_row, source_color, source_icon, source_icon_sized,
    toolbar_group, truncated_text,
};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use std::rc::Rc;

impl PergoApp {
    pub(in crate::gui) fn render_install_sidebar(
        &self,
        width: f32,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let active = self.source_filter.clone();
        let total = self.install.results.len();
        let mut list = div()
            .id("install-source-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .px(px(8.))
            .py(px(8.));
        let all_active = active.is_none();
        if rail {
            list = list.child(
                rail_row(
                    "install-src-all",
                    format!("All sources · {}", util::format_count(total)),
                    all_active,
                    Icon::new(IconName::Inbox)
                        .size(px(14.))
                        .text_color(if all_active {
                            theme::signal()
                        } else {
                            theme::text_subtle()
                        })
                        .into_any_element(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.source_filter = None;
                    cx.notify();
                })),
            );
        } else {
            list = list.child(
                div()
                    .id("install-src-all")
                    .h(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .when(all_active, |s| s.bg(theme::list_selection()))
                    .hover(|s| s.bg(theme::list_selection()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.source_filter = None;
                        cx.notify();
                    }))
                    .child(
                        Icon::new(IconName::Inbox)
                            .size(px(14.))
                            .text_color(if all_active {
                                theme::signal()
                            } else {
                                theme::text_subtle()
                            }),
                    )
                    .child(
                        truncated_text("install-src-all-label", "All sources")
                            .flex_1()
                            .text_size(px(13.))
                            .text_color(if all_active {
                                theme::text()
                            } else {
                                theme::text_muted()
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(theme::text_subtle())
                            .child(util::format_count(total)),
                    ),
            );
        }
        for name in ["winget", "scoop", "choco", "npm", "pnpm", "pip", "uv"] {
            let count = self
                .install
                .results
                .iter()
                .filter(|c| c.source == name)
                .count();
            if count == 0 {
                continue;
            }
            let is_active = active.as_deref() == Some(name);
            let key = name.to_string();
            if rail {
                let rail_key = key.clone();
                list = list.child(
                    rail_row(
                        SharedString::from(format!("install-src-{name}")),
                        format!("{name} · {}", util::format_count(count)),
                        is_active,
                        source_icon(name),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.source_filter.as_deref() == Some(rail_key.as_str()) {
                            this.source_filter = None;
                        } else {
                            this.source_filter = Some(rail_key.clone());
                        }
                        cx.notify();
                    })),
                );
                continue;
            }
            list = list.child(
                div()
                    .id(SharedString::from(format!("install-src-{name}")))
                    .h(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .when(is_active, |s| s.bg(theme::list_selection()))
                    .hover(|s| {
                        s.bg(if is_active {
                            theme::list_selection()
                        } else {
                            theme::wash()
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.source_filter.as_deref() == Some(key.as_str()) {
                            this.source_filter = None;
                        } else {
                            this.source_filter = Some(key.clone());
                        }
                        cx.notify();
                    }))
                    .child(source_icon(name))
                    .child(
                        truncated_text(
                            SharedString::from(format!("install-src-label-{name}")),
                            name.to_string(),
                        )
                        .flex_1()
                        .text_size(px(13.))
                        .text_color(if is_active {
                            theme::text()
                        } else {
                            theme::text_muted()
                        }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(theme::text_subtle())
                            .child(util::format_count(count)),
                    ),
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
            .child(Self::sidebar_header("Sources", rail, cx))
            .child(list)
            .child(Self::render_sidebar_footer(Vec::new(), false, rail, cx))
    }

    pub(in crate::gui) fn render_install_card(&self, cx: &mut Context<Self>) -> Div {
        let cols = self.visible_install_columns();
        let widths = self.fitted_install_widths(&cols);
        let table_width = self.install_table_width(&cols);
        let busy_install = self.install_job_running();
        let waiting = if self.install.pending_sources.is_empty() {
            "package managers".to_string()
        } else {
            self.install.pending_sources.join(", ")
        };
        let status_text = if self.install.searching && self.install.results.is_empty() {
            format!(
                "Searching for \"{}\"... waiting for {waiting}",
                self.install.query
            )
        } else if self.install.searching {
            let n = self.install.results.len();
            format!(
                "{} {} for \"{}\". Waiting for {waiting}...",
                util::format_count(n),
                plural(n, "result", "results"),
                self.install.query
            )
        } else if !self.install.searched {
            "Search the enabled package managers. Press Enter to search.".to_string()
        } else {
            let n = self.install.results.len();
            format!(
                "{} {} for \"{}\". Select a row for details.",
                util::format_count(n),
                plural(n, "result", "results"),
                self.install.query
            )
        };
        let loading = self.install.searching || busy_install;
        let compact = self.toolbar_compact(800.0);
        let mut toolbar_right = div().flex_none().flex().items_center().gap(px(8.));
        if busy_install {
            let (cur, tot) = self.progress;
            toolbar_right = toolbar_right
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
        }
        let search_kind = if loading || self.install.text.trim().is_empty() {
            ButtonKind::Disabled
        } else {
            ButtonKind::Primary
        };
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
            .child(theme::type_card_heading(div()).flex_none().child("Install"))
            .child(Self::search_field(
                &self.install.input,
                if compact { 64.0 } else { 120.0 },
            ))
            .child(
                truncated_text("install-status", status_text)
                    .flex_1()
                    .text_size(px(12.))
                    .text_color(theme::text_subtle()),
            )
            .child(toolbar_right)
            .child(
                crate::ui::widgets::adaptive_button(
                    "install-search",
                    AssetIconName::Search,
                    "Search",
                    search_kind,
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| this.run_install_search(cx))),
            )
            .child(toolbar_group(vec![
                crate::ui::widgets::adaptive_button(
                    "install-group-toggle",
                    if self.install_grouped {
                        AssetIconName::Ungroup
                    } else {
                        AssetIconName::Group
                    },
                    if self.install_grouped {
                        "Ungroup"
                    } else {
                        "Group"
                    },
                    ButtonKind::Quiet,
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.install_grouped = !this.install_grouped;
                    cx.notify();
                }))
                .into_any_element(),
                self.render_install_columns_button(compact, cx),
                self.render_preview_toggle(compact, cx).into_any_element(),
            ]));
        let mut header_row = div()
            .h_full()
            .w_full()
            .flex()
            .items_center()
            .gap(px(TABLE_GAP))
            .pl(theme::ROW_PAD_L)
            .pr(theme::ROW_PAD_R);
        for (&col, width) in cols.iter().zip(widths.iter().copied()) {
            let arrow = match self.install.sort {
                Some((c, true)) if c == col => " ↑",
                Some((c, false)) if c == col => " ↓",
                _ => "",
            };
            header_row = header_row.child(
                div()
                    .relative()
                    .h_full()
                    .w(px(width))
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id(SharedString::from(format!("install-sort-{}", col.key())))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_install_sort(col);
                                cx.notify();
                            }))
                            .child(column_label(SharedString::from(format!(
                                "{}{arrow}",
                                col.label()
                            )))),
                    )
                    .child(self.install_resize_handle(col, cx)),
            );
        }
        header_row = header_row.child(div().w(px(COL_ACTION)).flex_none());
        let header = div()
            .h(theme::H_TABLE_HEAD)
            .flex_none()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(theme::line())
            .px(px(8.))
            .child(header_row);
        let mut visible: Vec<usize> = self
            .install
            .results
            .iter()
            .enumerate()
            .filter(|(_, c)| self.source_filter.as_deref().is_none_or(|f| c.source == f))
            .map(|(i, _)| i)
            .collect();
        self.sort_install_rows(&mut visible);
        let list_empty = visible.is_empty();
        let searching = self.install.searching;
        let empty_state = if !self.install.searched {
            (
                AssetIconName::PackagePlus,
                "Search for packages",
                "Type a name above and press Enter to search.",
            )
        } else if self.install.results.is_empty() {
            (
                AssetIconName::PackagePlus,
                "No packages found",
                "Try another name. PyPI needs an exact package name.",
            )
        } else {
            (
                AssetIconName::PackagePlus,
                "No results from this source",
                "Choose All sources or search again.",
            )
        };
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
            let list = div()
                .id("install-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.install_scroll.vertical)
                .px(px(8.))
                .py(theme::GAP_XS)
                .flex()
                .flex_col();
            let list = if searching {
                list.child(crate::ui::widgets::loading_state(
                    "Searching packages",
                    "Results appear as each source answers.",
                ))
            } else {
                list.child(crate::ui::widgets::empty_state(
                    empty_state.0,
                    empty_state.1,
                    empty_state.2,
                ))
            };
            card.child(table_head_scroll_area(
                "install-table-head",
                &self.install_scroll,
                header,
            ))
            .child(list)
        } else {
            let row_width = (table_width - 16.0).max(0.0);
            let cols = Rc::new(cols);
            let widths = Rc::new(widths);
            let body = if self.install_grouped {
                let rows = self.grouped_install_rows(&visible);
                virtual_grouped_body(
                    cx,
                    "install-rows",
                    &self.install_scroll,
                    row_width,
                    rows,
                    move |app, idx, cx| app.render_install_row(idx, &cols, &widths, cx),
                    |app, row, cx| {
                        let GroupedRow::Header { source, indices } = row else {
                            return Empty.into_any_element();
                        };
                        let collapse_source = source.clone();
                        source_group_header(
                            source,
                            source,
                            source_icon_sized(source, 20.0),
                            util::format_count(indices.len()),
                            app.collapsed.contains(source),
                            None,
                            move |this, cx| {
                                this.toggle_group_collapsed(&collapse_source);
                                cx.notify();
                            },
                            |_, _| {},
                            cx,
                        )
                        .into_any_element()
                    },
                )
            } else {
                virtual_table_body(
                    cx,
                    "install-rows",
                    &self.install_scroll,
                    row_width,
                    visible,
                    move |app, idx, cx| app.render_install_row(idx, &cols, &widths, cx),
                )
            };
            card.child(table_virtual_scroll_area(
                "install-table-scroll",
                &self.install_scroll,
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

    fn render_install_row(
        &self,
        idx: usize,
        cols: &[InstallColumn],
        widths: &[f32],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(c) = self.install.results.get(idx) else {
            return Empty.into_any_element();
        };
        let selected = self.install.selected == Some(idx);
        let key = info_key(&c.source, &c.id);
        let pending = self.install.pending.contains(&key);
        let empty_text = if pending { "…" } else { "—" };
        let idle = self.mode == Mode::Ready && !self.install.searching;
        let installing = self.install_job_running();
        let job_state = if installing {
            self.job_item_state(&c.source, &c.id)
        } else {
            None
        };
        let install_candidate = c.clone();
        let dot = source_color(&c.source);
        let mut row = table_row(("install-row", idx), selected)
            .gap(px(TABLE_GAP))
            .pl(theme::ROW_PAD_L)
            .pr(theme::ROW_PAD_R)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_install_result(idx, cx);
            }));
        for (col, width) in cols.iter().copied().zip(widths.iter().copied()) {
            let cell: AnyElement = match col {
                InstallColumn::Name => div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .w_full()
                    .min_w_0()
                    .child(queue_badge_slot(
                        self.queue_position_candidate(&c.source, &c.id),
                        self.queue_paused,
                    ))
                    .child(
                        truncated_text(("inst-name", idx), c.name.clone())
                            .flex_1()
                            .text_size(theme::FS_14)
                            .text_color(theme::text()),
                    )
                    .into_any_element(),
                InstallColumn::Id => truncated_text(("inst-id", idx), c.id.clone())
                    .text_size(px(13.))
                    .text_color(theme::text_muted())
                    .into_any_element(),
                InstallColumn::Version => {
                    let version = if c.version.trim().is_empty() {
                        empty_text.to_string()
                    } else {
                        c.version.clone()
                    };
                    truncated_text(("inst-version", idx), version)
                        .text_size(px(13.))
                        .text_color(theme::text_muted())
                        .into_any_element()
                }
                InstallColumn::Source => div()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .child(source_icon(&c.source))
                    .child(
                        truncated_text(("inst-source", idx), c.source.clone())
                            .flex_1()
                            .text_size(px(13.))
                            .text_color(dot),
                    )
                    .into_any_element(),
                InstallColumn::Released
                | InstallColumn::Created
                | InstallColumn::Downloads
                | InstallColumn::Website
                | InstallColumn::Publisher
                | InstallColumn::Description => {
                    let raw = match col {
                        InstallColumn::Released => c.release_date.as_str(),
                        InstallColumn::Created => c.created.as_str(),
                        InstallColumn::Downloads => c.downloads.as_str(),
                        InstallColumn::Website => c.homepage.as_str(),
                        InstallColumn::Publisher => c.publisher.as_str(),
                        InstallColumn::Description => c.description.as_str(),
                        _ => "",
                    };
                    let empty = raw.trim().is_empty();
                    let text = if empty {
                        empty_text.to_string()
                    } else {
                        raw.to_string()
                    };
                    let id = SharedString::from(format!("inst-{}-{idx}", col.key()));
                    truncated_text(id, text)
                        .text_size(px(13.))
                        .text_color(if empty {
                            theme::text_subtle()
                        } else {
                            theme::text_muted()
                        })
                        .into_any_element()
                }
            };
            row = row.child(div().w(px(width)).flex_none().min_w_0().child(cell));
        }
        let action: AnyElement = match job_state {
            Some(state) => div()
                .w(px(COL_ACTION))
                .flex_none()
                .child(self.job_cell(state, &c.source, &c.id))
                .into_any_element(),
            None => div()
                .w(px(COL_ACTION))
                .flex_none()
                .flex()
                .justify_end()
                .child(
                    theme::button(
                        ("install-btn", idx),
                        if idle { "Install" } else { "Queue" },
                        if idle {
                            ButtonKind::Primary
                        } else {
                            ButtonKind::Standard
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.request_install(install_candidate.clone(), cx);
                    })),
                )
                .into_any_element(),
        };
        row.child(action).into_any_element()
    }
}
