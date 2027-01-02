//! Caches sidebar, combined cache and junk table card, and rows.

use super::super::table::{
    Column, GroupedRow, source_group_header, table_cells, table_head_scroll_area, table_row,
    table_virtual_scroll_area, virtual_grouped_body, virtual_table_body,
};
use super::super::{CacheView, JobKind, PergoApp};
use super::rows::{CacheRowKey, columns, defaults, extras};
use crate::ui::icons;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{
    adaptive_button, group_segment_end, group_segment_start, menu_item, queue_badge_slot, rail_row,
    section_label, selected_pill, source_icon, toolbar_group, truncated_text,
};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::Icon;
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::model::JunkCategory;
use pergo_core::base::util;
use pergo_core::managers;
use pergo_core::messages::Mode;
use std::rc::Rc;

/// Rail icon for one junk category.
fn junk_category_icon(cat: JunkCategory) -> AnyElement {
    let icon = match cat {
        JunkCategory::UserTemp | JunkCategory::ProfileCache => AssetIconName::FolderOpen,
        JunkCategory::DevCache => AssetIconName::Code,
        JunkCategory::WindowsTemp | JunkCategory::ExplorerCache => AssetIconName::Monitor,
        JunkCategory::BrowserCache => AssetIconName::Globe,
        JunkCategory::CrashDumps | JunkCategory::ShaderCache => AssetIconName::Boxes,
        JunkCategory::RecentFiles => AssetIconName::FileText,
        JunkCategory::UpdateCache => AssetIconName::RefreshCw,
        JunkCategory::Prefetch => AssetIconName::Rocket,
        JunkCategory::JunkFiles => AssetIconName::Broom,
        JunkCategory::RecycleBin => AssetIconName::Trash,
    };
    Icon::new(icon)
        .size(px(14.))
        .text_color(theme::text_subtle())
        .into_any_element()
}

impl PergoApp {
    #[allow(clippy::too_many_arguments)]
    fn cache_sidebar_row(
        id: &str,
        label: String,
        count: String,
        active: bool,
        view: CacheView,
        icon: AnyElement,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if rail {
            let tip = if count.is_empty() {
                label
            } else {
                format!("{label} · {count}")
            };
            return rail_row(
                SharedString::from(format!("cache-side-{id}")),
                tip,
                active,
                icon,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.cache_view = view.clone();
                this.view_sort = None;
                cx.notify();
            }));
        }
        let label_id = SharedString::from(format!("cache-side-label-{id}"));
        div()
            .id(SharedString::from(format!("cache-side-{id}")))
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .rounded(theme::R_8)
            .cursor_pointer()
            .when(active, |s| s.bg(theme::list_selection()))
            .hover(move |s| {
                s.bg(if active {
                    theme::list_selection()
                } else {
                    theme::wash()
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.cache_view = view.clone();
                this.view_sort = None;
                cx.notify();
            }))
            .child(
                truncated_text(label_id, label)
                    .flex_1()
                    .text_size(rems(0.8125))
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::text_muted()
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child(count),
            )
    }

    pub(in crate::gui) fn render_cache_sidebar(
        &self,
        width: f32,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = div()
            .id("cache-side-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .px(px(8.))
            .py(px(8.));
        let managers_list = self.cache_managers();
        if !rail {
            list = list.child(
                div()
                    .px(px(8.))
                    .pt(px(4.))
                    .child(section_label("Package caches")),
            );
        }
        list = list.child(Self::cache_sidebar_row(
            "all",
            "All caches".to_string(),
            util::format_count(managers_list.len()),
            self.cache_view == CacheView::AllCaches,
            CacheView::AllCaches,
            source_icon("junk"),
            rail,
            cx,
        ));
        for name in managers_list {
            let active = matches!(&self.cache_view, CacheView::Manager(n) if n == name);
            list = list.child(Self::cache_sidebar_row(
                &format!("mgr-{name}"),
                name.to_string(),
                String::new(),
                active,
                CacheView::Manager(name.to_string()),
                source_icon(name),
                rail,
                cx,
            ));
        }
        if !rail {
            list = list.child(
                div()
                    .px(px(8.))
                    .pt(theme::GAP_SM)
                    .child(section_label("Junk files")),
            );
        }
        let total_size: u64 = self.junk.iter().map(|g| g.size).sum();
        let total_label = if self.junk.is_empty() {
            "-".to_string()
        } else {
            util::format_bytes(total_size)
        };
        list = list.child(Self::cache_sidebar_row(
            "junk-all",
            "All junk".to_string(),
            total_label,
            self.cache_view == CacheView::Junk(None),
            CacheView::Junk(None),
            source_icon("junk"),
            rail,
            cx,
        ));
        for cat in JunkCategory::ALL {
            let has = self.junk.iter().any(|g| g.category == cat);
            if !has && self.junk_scanned {
                continue;
            }
            let size: u64 = self
                .junk
                .iter()
                .filter(|g| g.category == cat)
                .map(|g| g.size)
                .sum();
            let count_label = if size > 0 {
                util::format_bytes(size)
            } else {
                "-".to_string()
            };
            list = list.child(Self::cache_sidebar_row(
                &format!("junk-{}", cat.label()),
                cat.label().to_string(),
                count_label,
                self.cache_view == CacheView::Junk(Some(cat)),
                CacheView::Junk(Some(cat)),
                junk_category_icon(cat),
                rail,
                cx,
            ));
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
            .child(Self::sidebar_header("Caches", rail, cx))
            .child(list)
            .child(self.render_sidebar_footer(Vec::new(), true, rail, cx))
    }

    pub(in crate::gui) fn render_cache_card(&self, cx: &mut Context<Self>) -> Div {
        let cols = columns(self);
        let widths = self.fitted_widths(&cols, "caches");
        let table_width = self.table_width_for(&cols, &widths);
        let rows = self.cache_rows();
        let list_empty = rows.is_empty();
        let scanning_junk = self.busy.as_deref() == Some(super::JUNK_SCAN_LABEL);
        let state = self.cache_selection_state(&rows);
        let names = self.selected_cache_names();
        let junk_groups = self.selected_junk();
        let selected_count = names.len() + junk_groups.len();
        let selected_bytes: u64 = junk_groups.iter().map(|g| g.size).sum();
        let busy = self.is_busy();
        let updating = self.mode == Mode::Updating && self.job == JobKind::Cache;
        let selected_label = if selected_bytes > 0 {
            format!(
                "{} selected ({})",
                util::format_count(selected_count),
                util::format_bytes(selected_bytes)
            )
        } else {
            format!("{} selected", util::format_count(selected_count))
        };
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
        } else {
            right = right.child(selected_pill(selected_label, selected_count > 0));
        }
        let compact = self.toolbar_compact(1020.0);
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
            .child(theme::type_card_heading(div()).flex_none().child("Caches"))
            .child(self.filter_box_min(if compact { 64.0 } else { 120.0 }))
            .child(right)
            .child(toolbar_group(vec![
                group_segment_start(
                    adaptive_button(
                        "cache-scan",
                        AssetIconName::ScanSearch,
                        "Scan",
                        // The scan is read-only, so a running job does not
                        // disable it; another lightweight scan does.
                        if self.busy.is_some() {
                            ButtonKind::JoinedDisabled
                        } else {
                            ButtonKind::JoinedStandard
                        },
                        !compact,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.busy.is_none() {
                            this.start_junk_scan();
                            cx.notify();
                        }
                    })),
                )
                .into_any_element(),
                group_segment_end(
                    adaptive_button(
                        "cache-clear",
                        if busy {
                            AssetIconName::ListPlus
                        } else {
                            AssetIconName::Trash
                        },
                        if busy {
                            "Queue clear"
                        } else {
                            "Clear selected"
                        },
                        if selected_count == 0 {
                            ButtonKind::JoinedDisabled
                        } else if busy {
                            ButtonKind::JoinedStandard
                        } else {
                            ButtonKind::JoinedDanger
                        },
                        !compact,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.request_clear_caches(cx);
                    })),
                )
                .into_any_element(),
            ]))
            .child(toolbar_group(vec![
                adaptive_button(
                    "cache-group-toggle",
                    if self.caches_grouped {
                        AssetIconName::Ungroup
                    } else {
                        AssetIconName::Group
                    },
                    if self.caches_grouped {
                        "Ungroup"
                    } else {
                        "Group"
                    },
                    ButtonKind::Quiet,
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.caches_grouped = !this.caches_grouped;
                    cx.notify();
                }))
                .into_any_element(),
                self.render_table_columns_button(&defaults(), &extras(), "caches", compact, cx),
                self.render_preview_toggle(compact, cx).into_any_element(),
            ]));
        let header = self.render_columns_header(&cols, "caches", state, cx);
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
                .id("cache-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.caches_scroll.vertical)
                .px(px(8.))
                .py(theme::GAP_XS)
                .flex()
                .flex_col();
            let empty_list = if scanning_junk && self.filter_text.is_empty() {
                empty_list.child(crate::ui::widgets::loading_state(
                    "Scanning caches",
                    "Cache sizes and junk files appear as each scan finishes.",
                ))
            } else {
                empty_list.child(crate::ui::widgets::empty_state(
                    AssetIconName::Broom,
                    "No cache rows",
                    "Check a package manager in Settings or change the filter.",
                ))
            };
            card.child(table_head_scroll_area(
                "cache-table-head",
                &self.caches_scroll,
                header,
            ))
            .child(empty_list)
        } else {
            let row_width = (table_width - 16.0).max(0.0);
            let idxs: Vec<usize> = (0..rows.len()).collect();
            let rows = Rc::new(rows);
            let cols = Rc::new(cols);
            let widths = Rc::new(widths);
            let body = if self.caches_grouped {
                let grouped = self.grouped_cache_rows(&rows);
                let header_rows = Rc::clone(&rows);
                let item_rows = Rc::clone(&rows);
                virtual_grouped_body(
                    cx,
                    "cache-rows",
                    &self.caches_scroll,
                    row_width,
                    grouped,
                    move |app, pos, cx| app.render_cache_row(pos, &item_rows, &cols, &widths, cx),
                    move |app, row, cx| {
                        let GroupedRow::Header { source, indices } = row else {
                            return Empty.into_any_element();
                        };
                        let (label, icon) = match source.as_str() {
                            "caches:windows" => ("Windows junk", AssetIconName::Monitor),
                            "caches:user" => ("User junk", AssetIconName::FolderOpen),
                            _ => ("Package caches", AssetIconName::Boxes),
                        };
                        let total: u64 = indices
                            .iter()
                            .filter_map(|&pos| header_rows.get(pos))
                            .map(|key| app.cache_row_size(key))
                            .sum();
                        let count_label = if total > 0 {
                            util::format_bytes(total)
                        } else {
                            "-".to_string()
                        };
                        let check = app.cache_positions_state(&header_rows, indices);
                        let collapse_key = source.clone();
                        let select_keys: Vec<CacheRowKey> = indices
                            .iter()
                            .filter_map(|&pos| header_rows.get(pos))
                            .cloned()
                            .collect();
                        source_group_header(
                            source,
                            label,
                            Icon::new(icon)
                                .size(px(20.))
                                .flex_none()
                                .text_color(theme::text_subtle())
                                .into_any_element(),
                            count_label,
                            app.collapsed.contains(source),
                            Some(check),
                            move |this, cx| {
                                this.toggle_group_collapsed(&collapse_key);
                                cx.notify();
                            },
                            move |this, cx| {
                                let all =
                                    select_keys.iter().all(|key| this.cache_row_selected(key));
                                this.set_cache_rows_selected(&select_keys, !all);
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
                    "cache-rows",
                    &self.caches_scroll,
                    row_width,
                    idxs,
                    move |app, pos, cx| app.render_cache_row(pos, &rows, &cols, &widths, cx),
                )
            };
            card.child(table_virtual_scroll_area(
                "cache-table-scroll",
                &self.caches_scroll,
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

    fn render_cache_row(
        &self,
        pos: usize,
        rows: &[CacheRowKey],
        cols: &[Column],
        widths: &[f32],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(key) = rows.get(pos) else {
            return Empty.into_any_element();
        };
        let selected = self.cache_row_selected(key);
        let row_id = match key {
            CacheRowKey::Manager(name) => format!("cache-row-{name}"),
            CacheRowKey::Junk(i) => self
                .junk
                .get(*i)
                .map_or_else(|| format!("junk-row-{i}"), |g| format!("junk-row-{}", g.id)),
        };
        let (icon_src, junk_icon, name, detail, size, files, command) = match key {
            CacheRowKey::Manager(name) => {
                let (label, cmd) = managers::cache_info(name).unwrap_or(("", ""));
                let (size, files) = self.cache_stats.get(name).map_or_else(
                    || ("-".to_string(), "-".to_string()),
                    |(bytes, files)| (util::format_bytes(*bytes), util::format_count(*files)),
                );
                (
                    name.as_str(),
                    None,
                    name.clone(),
                    label.to_string(),
                    size,
                    files,
                    cmd.to_string(),
                )
            }
            CacheRowKey::Junk(i) => {
                let Some(g) = self.junk.get(*i) else {
                    return Empty.into_any_element();
                };
                let icon = self.icons.get(&icons::junk_key(g));
                (
                    "junk",
                    icon,
                    g.name.clone(),
                    g.detail.clone(),
                    if g.size > 0 {
                        util::format_bytes(g.size)
                    } else {
                        "-".to_string()
                    },
                    if g.files > 0 {
                        util::format_count(g.files)
                    } else {
                        "-".to_string()
                    },
                    "-".to_string(),
                )
            }
        };
        let queue_position = match key {
            CacheRowKey::Manager(name) => self.queue_position_cache(Some(name), None),
            CacheRowKey::Junk(i) => {
                self.queue_position_cache(None, self.junk.get(*i).map(|group| group.id.as_str()))
            }
        };
        let toggle_key = key.clone();
        let ctx_key = key.clone();
        let ctx_name = name.clone();
        let ctx_manager = match key {
            CacheRowKey::Manager(name) => Some(name.clone()),
            CacheRowKey::Junk(_) => None,
        };
        let ctx_open_path = match key {
            CacheRowKey::Junk(i) => self.junk.get(*i).and_then(|g| g.paths.first().cloned()),
            CacheRowKey::Manager(name) => self.cache_location(name),
        };
        let ctx_paths = match key {
            CacheRowKey::Junk(i) => self.junk.get(*i).filter(|g| !g.paths.is_empty()).map(|g| {
                g.paths
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\r\n")
            }),
            CacheRowKey::Manager(name) => self
                .cache_dirs
                .get(name)
                .filter(|dirs| !dirs.is_empty())
                .map(|dirs| {
                    dirs.iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\r\n")
                }),
        };
        let ctx_command = ctx_manager
            .as_deref()
            .and_then(managers::cache_info)
            .map(|(_, cmd)| cmd.to_string());
        let ctx_is_manager = ctx_manager.is_some();
        let app = cx.entity().downgrade();
        table_row(SharedString::from(row_id), selected)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_cache_row(&toggle_key);
                cx.notify();
            }))
            .context_menu(move |menu, _, _| {
                let clear_app = app.clone();
                let clear_key = ctx_key.clone();
                let mut menu = menu.item(
                    menu_item(
                        AssetIconName::Trash,
                        if ctx_is_manager {
                            "Clear cache"
                        } else {
                            "Clear"
                        },
                    )
                    .danger()
                    .on_click(move |_, _, cx| {
                        let key = clear_key.clone();
                        let _ = clear_app.update(cx, |this, cx| {
                            this.request_clear_cache_row(&key, cx);
                            cx.notify();
                        });
                    }),
                );
                if let Some(path) = ctx_open_path.clone() {
                    let disk_path = path.clone();
                    let disk_is_dir = path.is_dir();
                    let open_app = app.clone();
                    menu = menu.item(
                        menu_item(AssetIconName::FolderOpen, "Open location").on_click(
                            move |_, _, cx| {
                                let path = path.clone();
                                let _ = open_app.update(cx, |this, cx| {
                                    this.open_cache_location(&path);
                                    cx.notify();
                                });
                            },
                        ),
                    );
                    if disk_is_dir {
                        let disk_app = app.clone();
                        menu = menu.item(
                            menu_item(AssetIconName::ChartPie, "Explore in Disk usage").on_click(
                                move |_, window, cx| {
                                    let path = disk_path.clone();
                                    let _ = disk_app.update(cx, |this, cx| {
                                        this.explore_in_disk(path, window, cx);
                                    });
                                },
                            ),
                        );
                    }
                }
                let name_app = app.clone();
                let name_text = ctx_name.clone();
                menu = menu
                    .separator()
                    .item(
                        menu_item(AssetIconName::Copy, "Copy name").on_click(move |_, _, cx| {
                            let text = name_text.clone();
                            let _ = name_app.update(cx, |this, cx| {
                                this.copy_to_clipboard(text, "Name", cx);
                            });
                        }),
                    );
                if let Some(command) = ctx_command.clone() {
                    let command_app = app.clone();
                    menu = menu.item(menu_item(AssetIconName::Copy, "Copy command").on_click(
                        move |_, _, cx| {
                            let text = command.clone();
                            let _ = command_app.update(cx, |this, cx| {
                                this.copy_to_clipboard(text, "Command", cx);
                            });
                        },
                    ));
                }
                if let Some(paths) = ctx_paths.clone() {
                    let path_app = app.clone();
                    menu = menu.item(menu_item(AssetIconName::Copy, "Copy path").on_click(
                        move |_, _, cx| {
                            let text = paths.clone();
                            let _ = path_app.update(cx, |this, cx| {
                                this.copy_to_clipboard(text, "Path", cx);
                            });
                        },
                    ));
                }
                menu
            })
            .child(table_cells(
                ("cache-cb", pos),
                selected,
                cols,
                widths,
                |col, _| match col {
                    Column::Name => div()
                        .flex()
                        .items_center()
                        .gap(theme::GAP_SM)
                        .w_full()
                        .min_w_0()
                        .child(match junk_icon {
                            Some(image) => img(image.clone())
                                .size(px(16.))
                                .flex_none()
                                .into_any_element(),
                            None => source_icon(icon_src),
                        })
                        .child(queue_badge_slot(queue_position, self.queue_paused))
                        .child(
                            truncated_text(("cache-name", pos), name.clone())
                                .flex_1()
                                .text_size(rems(0.8125))
                                .text_color(theme::text()),
                        )
                        .into_any_element(),
                    Column::Details => truncated_text(("cache-detail", pos), detail.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Size => truncated_text(("cache-size", pos), size.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Files => truncated_text(("cache-files", pos), files.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Command => truncated_text(("cache-cmd", pos), command.clone())
                        .text_size(rems(0.75))
                        .text_color(theme::text_subtle())
                        .into_any_element(),
                    _ => Empty.into_any_element(),
                },
            ))
            .into_any_element()
    }
}
