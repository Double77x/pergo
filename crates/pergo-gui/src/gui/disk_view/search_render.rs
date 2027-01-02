//! Disk usage search results table: virtualized file rows with the
//! shared headers, columns popover, details selection, and context menu.

use super::super::PergoApp;
use super::super::table::{
    Column, table_cells_plain, table_row, table_virtual_scroll_area, virtual_table_body,
};
use super::search::{extension_text, modified_text, parent_folder_text};
use crate::ui::theme;
use crate::ui::widgets::{empty_state, loading_state, menu_item, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::menu::ContextMenuExt;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use std::rc::Rc;

impl PergoApp {
    /// The file table shown instead of the treemap while a search query
    /// is active.
    pub(in crate::gui) fn render_disk_search_results(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(snapshot) = self.current_disk_search() else {
            return loading_state(
                "Searching files",
                "Matching file names and extensions in this scan.",
            )
            .into_any_element();
        };
        let matches = self.disk_search_matches();
        let cols = self.search_columns();
        let scope = "search";
        let widths = self.fitted_widths(&cols, scope);
        let table_width = self.table_width_for(&cols, &widths);
        let header = self.render_columns_header_plain(&cols, scope, 0.0, cx);
        if matches.ids.is_empty() {
            let body = if snapshot.done {
                empty_state(
                    IconName::Search,
                    "No matching files",
                    "Try a shorter name, another word, or a file extension.",
                )
                .into_any_element()
            } else {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_subtle())
                    .child("Searching files...")
                    .into_any_element()
            };
            return div()
                .w(px(table_width))
                .h_full()
                .flex()
                .flex_col()
                .child(header)
                .child(body)
                .into_any_element();
        }
        let row_width = (table_width - 16.0).max(0.0);
        let cols = Rc::new(cols);
        let widths = Rc::new(widths);
        let idxs: Vec<usize> = matches.ids.clone();
        let body = virtual_table_body(
            cx,
            "disk-search-rows",
            &self.disk.search.scroll,
            row_width,
            idxs,
            move |app, i, cx| app.render_disk_search_row(i, &cols, &widths, cx),
        );
        table_virtual_scroll_area(
            "disk-search-table-scroll",
            &self.disk.search.scroll,
            div()
                .w(px(table_width))
                .h_full()
                .flex()
                .flex_col()
                .child(header)
                .child(body),
        )
        .into_any_element()
    }

    fn render_disk_search_row(
        &self,
        i: usize,
        cols: &[Column],
        widths: &[f32],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tree) = self.disk.tree.as_ref() else {
            return Empty.into_any_element();
        };
        let Ok(node) = u32::try_from(i) else {
            return Empty.into_any_element();
        };
        if i >= tree.len() {
            return Empty.into_any_element();
        }
        let selected = self.disk.selected == Some(node);
        let menu_app = cx.entity().downgrade();
        table_row(("disk-search-row", i), selected)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.disk_search_select(node, cx);
            }))
            .context_menu(move |menu, _window, _cx| {
                let Some(entity) = menu_app.upgrade() else {
                    return menu;
                };
                let show_app = entity.clone();
                let open_app = entity.clone();
                let copy_app = entity.clone();
                menu.item(
                    menu_item(AssetIconName::ChartPie, "Show in treemap").on_click(
                        move |_, window, cx| {
                            show_app.update(cx, |this, cx| {
                                this.disk_search_show_in_treemap(node, window, cx);
                            });
                        },
                    ),
                )
                .item(
                    menu_item(AssetIconName::FolderOpen, "Open location").on_click(
                        move |_, _, cx| {
                            open_app.update(cx, |this, cx| {
                                this.disk_search_open_location(node, cx);
                            });
                        },
                    ),
                )
                .item(
                    menu_item(AssetIconName::Copy, "Copy path").on_click(move |_, _, cx| {
                        copy_app.update(cx, |this, cx| {
                            this.disk_search_copy_path(node, cx);
                        });
                    }),
                )
            })
            .child(table_cells_plain(cols, widths, |col, _| match col {
                Column::Name => div()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .w_full()
                    .min_w_0()
                    .child(
                        Icon::new(IconName::File)
                            .size(px(14.))
                            .flex_none()
                            .text_color(theme::text_subtle()),
                    )
                    .child(
                        truncated_text(("disk-search-name", i), tree.name(node).to_string())
                            .flex_1()
                            .text_size(theme::FS_13)
                            .text_color(theme::text()),
                    )
                    .into_any_element(),
                Column::Location => {
                    truncated_text(("disk-search-loc", i), parent_folder_text(tree, node))
                        .text_size(theme::FS_12)
                        .text_color(theme::text_subtle())
                        .into_any_element()
                }
                Column::Size => truncated_text(
                    ("disk-search-size", i),
                    util::format_bytes(tree.own_apparent(node)),
                )
                .text_size(theme::FS_13)
                .text_color(theme::text_muted())
                .into_any_element(),
                Column::Type => {
                    truncated_text(("disk-search-type", i), extension_text(tree.name(node)))
                        .text_size(theme::FS_13)
                        .text_color(theme::text_muted())
                        .into_any_element()
                }
                Column::Modified => {
                    truncated_text(("disk-search-modified", i), modified_text(tree, node))
                        .text_size(theme::FS_12)
                        .text_color(theme::text_subtle())
                        .into_any_element()
                }
                _ => Empty.into_any_element(),
            }))
            .into_any_element()
    }
}
