//! Tools tab views: cleaner pages, Evidence remover, and Unrecoverable delete.

use super::super::PergoApp;
use super::{card, kind_key, toolbar};
use crate::base::util;
use crate::cleanup::{cleaner::CleanKind, evidence};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{selected_pill, toolbar_group, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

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
            .child(
                theme::button_with_icon(
                    SharedString::from(format!("cleaner-scan-{key}")),
                    AssetIconName::ScanSearch,
                    "Scan",
                    if busy {
                        ButtonKind::Disabled
                    } else {
                        ButtonKind::Standard
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.is_busy() {
                        this.start_cleaner_scan(kind);
                        cx.notify();
                    }
                })),
            )
            .child(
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
                        ButtonKind::Disabled
                    } else if busy {
                        ButtonKind::Standard
                    } else {
                        ButtonKind::Danger
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_cleaner_clean(kind, cx);
                })),
            );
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
                                        .text_size(px(13.))
                                        .text_color(theme::text()),
                                )
                                .child(
                                    truncated_text(("cleaner-detail", i), item.detail.clone())
                                        .text_size(px(12.))
                                        .text_color(theme::text_subtle()),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(theme::text_muted())
                                .child(format!("{} files", util::format_count(item.files))),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(80.))
                                .text_size(px(12.))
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

    pub(super) fn render_evidence(&self, cx: &mut Context<Self>) -> Div {
        let selected = self.evidence_drives.iter().filter(|d| d.selected).count();
        let selected_free: u64 = self
            .evidence_drives
            .iter()
            .filter(|d| d.selected)
            .map(|d| d.free_bytes)
            .sum();
        let busy = self.is_busy();
        let toolbar = toolbar("Evidence remover")
            .child(div().flex_1().min_w_0())
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(theme::text_subtle())
                    .child(format!(
                        "{selected} selected ({})",
                        util::format_bytes(selected_free)
                    )),
            )
            .child(
                theme::button_with_icon(
                    "evidence-refresh",
                    AssetIconName::RefreshCw,
                    "Refresh",
                    if busy {
                        ButtonKind::Disabled
                    } else {
                        ButtonKind::Standard
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.is_busy() {
                        this.evidence_drives = evidence::drives();
                        this.evidence_scanned = true;
                        cx.notify();
                    }
                })),
            )
            .child(
                theme::button_with_icon(
                    "evidence-erase",
                    if busy {
                        AssetIconName::ListPlus
                    } else {
                        AssetIconName::Eraser
                    },
                    if busy {
                        "Queue erase"
                    } else {
                        "Erase free space"
                    },
                    if selected == 0 {
                        ButtonKind::Disabled
                    } else if busy {
                        ButtonKind::Standard
                    } else {
                        ButtonKind::Danger
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.start_evidence_erase(cx);
                })),
            );
        let mut list = div()
            .id("evidence-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px(px(8.))
            .py(theme::GAP_XS)
            .flex()
            .flex_col()
            .gap(theme::ROW_GAP);
        if self.evidence_drives.is_empty() {
            list = list.child(crate::ui::widgets::empty_state(
                IconName::HardDrive,
                "No fixed drives found",
                "Refresh to list the drives again.",
            ));
        }
        for (i, drive) in self.evidence_drives.iter().enumerate() {
            list = list.child(
                div()
                    .id(("evidence-row", i))
                    .h(theme::H_ROW)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(theme::ROW_PAD_L)
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .when(drive.selected, |s| s.bg(theme::list_selection()))
                    .hover(move |s| {
                        s.bg(if drive.selected {
                            theme::list_selection()
                        } else {
                            theme::wash()
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(entry) = this.evidence_drives.get_mut(i) {
                            entry.selected = !entry.selected;
                        }
                        cx.notify();
                    }))
                    .child(theme::checkbox(("evidence-cb", i), drive.selected))
                    .child(
                        div()
                            .flex_none()
                            .w(px(60.))
                            .text_size(px(14.))
                            .text_color(theme::text())
                            .child(drive.root.clone()),
                    )
                    .child(div().flex_1().min_w_0().child(truncated_text(
                        ("evidence-free", i),
                        format!(
                            "{} free of {}",
                            util::format_bytes(drive.free_bytes),
                            util::format_bytes(drive.total_bytes)
                        ),
                    ))),
            );
        }
        card(toolbar, list)
    }

    pub(super) fn render_unrecoverable(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.is_busy();
        let count = self.unrecoverable.len();
        let add_kind = if busy {
            ButtonKind::QuietDisabled
        } else {
            ButtonKind::Quiet
        };
        let toolbar = toolbar("Unrecoverable delete")
            .child(div().flex_1().min_w_0())
            .child(toolbar_group(vec![
                theme::button_with_icon(
                    "unrec-add-files",
                    AssetIconName::FilePlus,
                    "Add files...",
                    add_kind,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.is_busy() {
                        this.add_unrecoverable_files(window);
                        cx.notify();
                    }
                }))
                .into_any_element(),
                theme::button_with_icon(
                    "unrec-add-folder",
                    AssetIconName::FolderPlus,
                    "Add folder...",
                    add_kind,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.is_busy() {
                        this.add_unrecoverable_folder(window);
                        cx.notify();
                    }
                }))
                .into_any_element(),
            ]))
            .child(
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
                        ButtonKind::Disabled
                    } else if busy {
                        ButtonKind::Standard
                    } else {
                        ButtonKind::Danger
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.start_unrecoverable_delete(cx);
                })),
            );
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
                IconName::Delete,
                "No files queued",
                "Add files or folders to delete permanently.",
            ));
        }
        for (i, item) in self.unrecoverable.iter().enumerate() {
            list = list.child(
                div()
                    .id(("unrec-row", i))
                    .h(theme::H_ROW)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(theme::ROW_PAD_L)
                    .child(
                        truncated_text(("unrec-path", i), item.path.clone())
                            .flex_1()
                            .text_size(px(13.))
                            .text_color(theme::text()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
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
        card(toolbar, list)
    }
}
