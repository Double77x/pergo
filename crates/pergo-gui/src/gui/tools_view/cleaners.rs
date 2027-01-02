//! Tools tab views: cleaner pages and Unrecoverable delete.

use super::super::PergoApp;
use super::{card, kind_key, toolbar};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{
    group_segment_end, group_segment_start, selected_pill, toolbar_group, truncated_text,
};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::cleanup::cleaner::CleanKind;

impl PergoApp {
    pub(super) fn render_cleaner(
        &self,
        cx: &mut Context<Self>,
        kind: CleanKind,
        title: &'static str,
        _subtitle: &'static str,
    ) -> Div {
        let items = self.cleaner_items(kind);
        let scanned = self.cleaner_scanned(kind);
        let selected = items.iter().filter(|i| i.selected).count();
        let selected_size: u64 = items.iter().filter(|i| i.selected).map(|i| i.size).sum();
        let busy = self.is_busy();
        let selected_label = if selected_size > 0 {
            format!(
                "{} selected ({})",
                util::format_count(selected),
                util::format_bytes(selected_size)
            )
        } else {
            format!("{} selected", util::format_count(selected))
        };
        let key = kind_key(kind);
        let scanning = self.busy.as_deref() == Some(super::cleaner_scan_label(kind));
        let toolbar = toolbar(title)
            .child(div().flex_1().min_w_0())
            .child(selected_pill(selected_label, selected > 0))
            .child(toolbar_group(vec![
                group_segment_start(
                    theme::button_with_icon(
                        SharedString::from(format!("cleaner-scan-{key}")),
                        AssetIconName::ScanSearch,
                        "Scan",
                        // Read-only scan: a running job does not disable it;
                        // another lightweight scan does.
                        if self.busy.is_some() {
                            ButtonKind::JoinedDisabled
                        } else {
                            ButtonKind::JoinedStandard
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.busy.is_none() {
                            this.start_cleaner_scan(kind);
                            cx.notify();
                        }
                    })),
                )
                .into_any_element(),
                group_segment_end(
                    theme::button_with_icon(
                        SharedString::from(format!("cleaner-clear-{key}")),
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
                        if selected == 0 {
                            ButtonKind::JoinedDisabled
                        } else if busy {
                            ButtonKind::JoinedStandard
                        } else {
                            ButtonKind::JoinedDanger
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_cleaner_clean(kind, cx);
                    })),
                )
                .into_any_element(),
            ]));
        let mut list = div()
            .id(SharedString::from(format!("cleaner-list-{key}")))
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px(px(8.))
            .py(theme::GAP_XS)
            .flex()
            .flex_col()
            .gap(theme::ROW_GAP);
        if scanning {
            list = list.child(crate::ui::widgets::loading_state(
                "Scanning for items",
                "History and trace items appear when the scan finishes.",
            ));
        } else if !scanned {
            list = list.child(crate::ui::widgets::empty_state(
                AssetIconName::Broom,
                "Ready to scan",
                "Press Scan to look for history and trace items.",
            ));
        } else if items.is_empty() {
            list = list.child(crate::ui::widgets::empty_state(
                IconName::Check,
                "No items found",
                "Nothing to clear for this cleaner.",
            ));
        } else {
            for (i, item) in items.iter().enumerate() {
                list = list.child(
                    div()
                        .id(SharedString::from(format!("cleaner-row-{}", item.id)))
                        .min_h(px(44.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(theme::GAP_SM)
                        .px(theme::ROW_PAD_L)
                        .py(theme::GAP_XS)
                        .rounded(theme::R_8)
                        .cursor_pointer()
                        .when(item.selected, |s| s.bg(theme::list_selection()))
                        .hover(move |s| {
                            s.bg(if item.selected {
                                theme::list_selection()
                            } else {
                                theme::wash()
                            })
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(entry) = this.cleaner_items_mut(kind).get_mut(i) {
                                entry.selected = !entry.selected;
                            }
                            cx.notify();
                        }))
                        .child(theme::checkbox(("cleaner-cb", i), item.selected))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(theme::GAP_XS)
                                .child(
                                    truncated_text(("cleaner-name", i), item.name.clone())
                                        .text_size(rems(0.8125))
                                        .text_color(theme::text()),
                                )
                                .child(
                                    truncated_text(("cleaner-detail", i), item.detail.clone())
                                        .text_size(rems(0.75))
                                        .text_color(theme::text_subtle()),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(rems(0.75))
                                .text_color(theme::text_muted())
                                .child(format!("{} files", util::format_count(item.files))),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(80.))
                                .text_size(rems(0.75))
                                .text_color(theme::text_subtle())
                                .child(if item.size > 0 {
                                    util::format_bytes(item.size)
                                } else {
                                    "-".to_string()
                                }),
                        ),
                );
            }
        }
        card(toolbar, list)
    }

    pub(super) fn render_unrecoverable(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.is_busy();
        let count = self.unrecoverable.len();
        let toolbar = toolbar("Unrecoverable delete")
            .child(div().flex_1().min_w_0())
            .child(toolbar_group(vec![
                group_segment_start(
                    theme::button_with_icon(
                        "unrec-add-files",
                        AssetIconName::FilePlus,
                        "Add files...",
                        ButtonKind::Quiet,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.add_unrecoverable_files(window, cx);
                    })),
                )
                .into_any_element(),
                theme::button_with_icon(
                    "unrec-add-folder",
                    AssetIconName::FolderPlus,
                    "Add folder...",
                    ButtonKind::Quiet,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.add_unrecoverable_folder(window, cx);
                }))
                .into_any_element(),
                group_segment_end(
                    theme::button_with_icon(
                        "unrec-delete",
                        if busy {
                            AssetIconName::ListPlus
                        } else {
                            AssetIconName::Trash
                        },
                        if busy {
                            "Queue delete"
                        } else {
                            "Delete forever"
                        },
                        if count == 0 {
                            ButtonKind::JoinedDisabled
                        } else if busy {
                            ButtonKind::JoinedStandard
                        } else {
                            ButtonKind::JoinedDanger
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_unrecoverable_delete(cx);
                    })),
                )
                .into_any_element(),
            ]));
        let mut list = div()
            .id("unrecoverable-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px(px(8.))
            .py(theme::GAP_XS)
            .flex()
            .flex_col()
            .gap(theme::ROW_GAP);
        if self.unrecoverable.is_empty() {
            list = list.child(crate::ui::widgets::empty_state(
                AssetIconName::Trash,
                "No files queued",
                "Drop files or folders here, or use Add files to delete permanently.",
            ));
        }
        for (i, item) in self.unrecoverable.iter().enumerate() {
            let drag_path = std::path::PathBuf::from(item.path.clone());
            let drag_is_dir = item.is_dir;
            list = list.child(
                div()
                    .id(("unrec-row", i))
                    .h(theme::H_ROW)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(theme::ROW_PAD_L)
                    // Drag a row out to Explorer (or any app accepting
                    // files); the platform renders the file icon.
                    .on_drag(drag_path, |_, _, _, cx| cx.new(|_| Empty))
                    .external_drag_payload(move |path: &std::path::PathBuf, _, _| {
                        Some(gpui::ExternalDragPayload::Files(gpui::FileDragPaths::new(
                            [(path.clone(), drag_is_dir)],
                        )))
                    })
                    .child(
                        truncated_text(("unrec-path", i), item.path.clone())
                            .flex_1()
                            .text_size(rems(0.8125))
                            .text_color(theme::text()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(rems(0.75))
                            .text_color(theme::text_subtle())
                            .child(if item.is_dir {
                                format!("Folder · {}", util::format_bytes(item.size))
                            } else {
                                util::format_bytes(item.size)
                            }),
                    )
                    .child(
                        theme::button(("unrec-remove", i), "Remove", ButtonKind::Standard)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_unrecoverable(i);
                                cx.notify();
                            })),
                    ),
            );
        }
        // Drop files from Explorer onto the list to queue them for
        // permanent deletion (same validation as the Add buttons).
        let drop_app = cx.entity().downgrade();
        list = list.on_drop::<gpui::ExternalPaths>(move |dropped: &gpui::ExternalPaths, _, cx| {
            let paths = dropped.paths().to_vec();
            let _ = drop_app.update(cx, |this, cx| {
                let before = this.unrecoverable.len();
                for path in &paths {
                    this.add_unrecoverable(path, "That file is already in the list.");
                }
                if this.unrecoverable.len() == before && !paths.is_empty() {
                    this.push_log("No new files added.".to_string());
                }
                cx.notify();
            });
        });
        card(toolbar, list)
    }
}
