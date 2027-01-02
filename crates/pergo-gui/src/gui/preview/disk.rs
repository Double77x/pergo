//! Disk usage preview pane: the hovered or selected tile, its kind,
//! sizes and path, with Mark/Unmark, Open location and Copy path
//! actions. Follows the shared preview shell (icon tile, action row,
//! Info block) used by the other tabs.

use super::super::PergoApp;
use super::InfoRow;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{icon_button, toolbar_group, truncated_text};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::cleanup::disk_usage::{
    Category, Metric, NodeKind, category_of, guard::refuse_reason, reclaim_of,
};

impl PergoApp {
    pub(super) fn render_disk_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let shell = self.preview_shell();
        let (Some(tree), Some(node)) = (self.disk.tree.clone(), self.disk.pane_node()) else {
            return shell.into_any_element();
        };
        let kind = tree.kind(node);
        let category = category_of(&tree, node);
        let reclaim = reclaim_of(&tree, node);
        let path = tree.path_of(node);
        let path_text = path.display().to_string();
        let name = if node == 0 {
            path_text.clone()
        } else {
            tree.name(node).to_string()
        };
        let subtitle = match reclaim {
            Some(reclaim) => format!("{} · {}", category.label(), reclaim.label()),
            None if category != Category::Other => category.label().to_string(),
            None => match kind {
                NodeKind::Directory => "Folder".to_string(),
                NodeKind::File => "File".to_string(),
                NodeKind::Link => "Link".to_string(),
                NodeKind::Other => "Item".to_string(),
            },
        };
        let blocked = refuse_reason(&path, &self.disk.root);
        let covering = self.disk.covering_mark(&tree, node);
        let is_marked = self.disk.marked.contains(&node);

        let mut icon_actions: Vec<AnyElement> = Vec::new();
        icon_actions.push(
            icon_button(
                "preview-disk-open",
                IconName::FolderOpen,
                "Open location",
                true,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.disk_open_location(cx);
            }))
            .into_any_element(),
        );
        let copy_path = path_text.clone();
        icon_actions.push(
            theme::button_with_icon(
                "preview-disk-copy-path",
                IconName::Copy,
                "Path",
                ButtonKind::Quiet,
            )
            .tooltip(|window, cx| Tooltip::new("Copy path").build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.copy_to_clipboard(copy_path.clone(), "Path", cx);
            }))
            .into_any_element(),
        );

        let mut actions = div().flex().flex_wrap().items_center().gap(theme::GAP_SM);
        if self.disk_search_active() {
            actions = actions.child(
                theme::button(
                    "preview-disk-show-treemap",
                    "Show in treemap",
                    ButtonKind::Standard,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.disk_search_show_in_treemap(node, window, cx);
                })),
            );
        }
        if let Some(reason) = &blocked {
            actions = actions.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_subtle())
                    .child(reason.clone()),
            );
        } else if covering.is_some() {
            actions = actions.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_subtle())
                    .child("Inside a marked folder. Unmark the folder to mark this on its own."),
            );
        } else {
            actions = actions.child(
                theme::button(
                    "preview-disk-mark",
                    if is_marked {
                        "Unmark"
                    } else {
                        "Mark for removal"
                    },
                    if is_marked {
                        ButtonKind::Danger
                    } else {
                        ButtonKind::Standard
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.disk_toggle_mark(cx);
                })),
            );
        }
        actions = actions.child(toolbar_group(icon_actions));

        let mut rows = vec![InfoRow::plain(
            IconName::HardDrive,
            "Size",
            util::format_bytes(tree.allocated(node)),
        )];
        if tree.apparent_bytes(node) != tree.allocated(node) {
            rows.push(InfoRow::plain(
                IconName::FileText,
                "Apparent size",
                util::format_bytes(tree.apparent_bytes(node)),
            ));
        }
        let root_total = tree.allocated(0);
        if root_total > 0 && node != 0 {
            let share = tree.allocated(node) as f64 * 100.0 / root_total as f64;
            rows.push(InfoRow::plain(
                IconName::Inbox,
                "Share of scan",
                format!("{share:.1}%"),
            ));
        }
        rows.push(InfoRow::plain(
            IconName::FileText,
            "Files",
            util::format_count(tree.files(node) as usize),
        ));
        if kind.is_dir() {
            rows.push(InfoRow::plain(
                IconName::FolderOpen,
                "Folders",
                util::format_count(tree.dirs(node).saturating_sub(1) as usize),
            ));
        }
        let mtime = tree.mtime(node);
        if mtime > 0 {
            rows.push(InfoRow::plain(
                IconName::Inbox,
                "Last modified",
                util::timestamp_label(mtime as u64),
            ));
        }
        rows.push(InfoRow::copy(
            IconName::FolderOpen,
            "Path",
            path_text.clone(),
        ));

        let tile = div()
            .size(px(56.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(14.))
            .bg(theme::wash())
            .border_1()
            .border_color(theme::line())
            .child(
                Icon::new(if kind.is_dir() {
                    IconName::FolderOpen
                } else {
                    IconName::FileText
                })
                .size(px(28.))
                .text_color(theme::text_muted()),
            );
        let header = div()
            .flex()
            .items_start()
            .gap(theme::GAP_MD)
            .child(tile)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme::GAP_XS)
                    .child(
                        truncated_text("preview-disk-name", name)
                            .text_size(theme::FS_15)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(theme::FS_12)
                            .text_color(theme::text_subtle())
                            .child(subtitle),
                    ),
            );

        let mut body = div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(header)
            .child(actions)
            .child(Self::info_block(rows, cx));

        if kind.is_dir() && tree.has_children(node) {
            // Bar graph of the largest children: each bar is the
            // child's share of this folder under the active metric,
            // in the child's category colour.
            let metric = self.disk_metric();
            let metric_value = |id: u32| -> u64 {
                match metric {
                    Metric::Files => u64::from(tree.files(id)),
                    Metric::ApparentBytes => tree.apparent_bytes(id),
                    Metric::Bytes => tree.allocated(id),
                }
            };
            let parent_value = metric_value(node) as f64;
            // Rows are flush with the Info block above (no row
            // padding): names, bars and the size values share its
            // left and right edges.
            let track_w = (super::preview_width(self.viewport_width)
                - f32::from(theme::CARD_PAD) * 2.0)
                .max(40.0);
            let mut children_block = div()
                .flex()
                .flex_col()
                .gap(theme::GAP_MD)
                .child(theme::type_panel_label(div()).child("Largest inside"));
            // Top 5 by the active metric, selected locally: tree
            // child order is fixed at scan time and toggles do not
            // re-sort it, so the pane cannot rely on it.
            let mut ranked: Vec<u32> = tree.children(node).collect();
            if ranked.len() > 5 {
                ranked.select_nth_unstable_by(4, |&a, &b| metric_value(b).cmp(&metric_value(a)));
                ranked.truncate(5);
            }
            ranked.sort_by_key(|&id| std::cmp::Reverse(metric_value(id)));
            for child in ranked {
                let child_name = tree.name(child).to_string();
                let child_value = metric_value(child);
                let child_size = tree.size_text(child, metric);
                let fill_w = if parent_value > 0.0 {
                    track_w * ((child_value as f64 / parent_value).clamp(0.0, 1.0) as f32)
                } else {
                    0.0
                };
                let fill_color =
                    crate::gui::disk_view::canvas::category_fill(category_of(&tree, child), 1);
                children_block = children_block.child(
                    div()
                        .id(("preview-disk-child", child))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(theme::GAP_XS)
                        .py(theme::GAP_XS)
                        .rounded(theme::R_8)
                        .cursor_pointer()
                        .hover(|style| style.bg(theme::wash()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.disk_select(child, true, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(theme::GAP_SM)
                                .child(
                                    truncated_text(("preview-disk-child-name", child), child_name)
                                        .flex_1()
                                        .text_size(theme::FS_13)
                                        .text_color(theme::text()),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_size(theme::FS_12)
                                        .text_color(theme::text_subtle())
                                        .child(child_size),
                                ),
                        )
                        .child(
                            div()
                                .w(px(track_w))
                                .h(theme::GAP_XS)
                                .rounded(theme::R_4)
                                .bg(theme::wash_strong())
                                .child(
                                    div()
                                        .w(px(fill_w))
                                        .h_full()
                                        .rounded(theme::R_4)
                                        .bg(fill_color),
                                ),
                        ),
                );
            }
            body = body.child(children_block);
        }

        shell
            .child(
                div()
                    .id("preview-disk-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(div().p(theme::CARD_PAD).child(body)),
            )
            .into_any_element()
    }
}
