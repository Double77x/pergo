//! Tools tab: Zero Write and Trim free-space page.

use super::super::PergoApp;
use super::{card, toolbar};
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
use pergo_core::base::model::{DriveKind, FreeSpaceMethod};
use pergo_core::base::util;
use pergo_core::cleanup::free_space;

/// Add a leading `~` to estimates that are not already "under ..." text.
fn estimate_label(seconds: u64) -> String {
    let text = free_space::format_duration(seconds);
    if text.starts_with("under ") {
        text
    } else {
        format!("~{text}")
    }
}

impl PergoApp {
    pub(super) fn render_free_space(&self, cx: &mut Context<Self>) -> Div {
        let targets = self.selected_free_space_targets();
        let selected = targets.len();
        let has_zero = targets
            .iter()
            .any(|t| matches!(t.method, FreeSpaceMethod::ZeroWrite { .. }));
        let has_trim = targets
            .iter()
            .any(|t| matches!(t.method, FreeSpaceMethod::Trim));
        let estimate = self.selected_free_space_zero_seconds();
        let busy = self.is_busy();
        let idle_label = match (has_zero, has_trim) {
            (true, true) => "Start selected",
            (true, false) => "Zero write",
            (false, true) => "Trim",
            (false, false) => "Start",
        };
        let queue_label = match (has_zero, has_trim) {
            (true, true) => "Queue selected",
            (true, false) => "Queue zero write",
            (false, true) => "Queue trim",
            (false, false) => "Queue",
        };
        let action_kind = if selected == 0 {
            ButtonKind::JoinedDisabled
        } else if busy {
            ButtonKind::JoinedStandard
        } else if has_zero {
            ButtonKind::JoinedDanger
        } else {
            ButtonKind::JoinedPrimary
        };
        let mut toolbar = toolbar("Zero Write and Trim")
            .child(div().flex_1().min_w_0())
            .when(has_zero, |bar| {
                bar.child(
                    div()
                        .flex_none()
                        .text_size(rems(0.75))
                        .text_color(theme::text_subtle())
                        .child(format!("Estimated time: {}", estimate_label(estimate))),
                )
            })
            .child(selected_pill(format!("{selected} selected"), selected > 0));
        toolbar = toolbar.child(toolbar_group(vec![
            group_segment_start(
                theme::button_with_icon(
                    "free-space-refresh",
                    AssetIconName::RefreshCw,
                    "Refresh",
                    ButtonKind::JoinedStandard,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.free_space_drives = free_space::drives();
                    this.free_space_scanned = true;
                    cx.notify();
                })),
            )
            .into_any_element(),
            group_segment_end(
                theme::button_with_icon(
                    "free-space-run",
                    AssetIconName::Eraser,
                    if busy { queue_label } else { idle_label },
                    action_kind,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.start_free_space(cx);
                })),
            )
            .into_any_element(),
        ]));

        let mut list = div()
            .id("free-space-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px(px(8.))
            .py(theme::GAP_XS)
            .flex()
            .flex_col()
            .gap(theme::ROW_GAP);
        if self.free_space_drives.is_empty() {
            list = list.child(crate::ui::widgets::empty_state(
                IconName::HardDrive,
                "No drives found",
                "Refresh to list local and external drives again.",
            ));
        }
        let passes = self.free_space_passes;
        for (i, drive) in self.free_space_drives.iter().enumerate() {
            let method = free_space::method_for(drive, passes);
            let selectable = method.is_some();
            let selected_row = drive.selected;
            let drive_type = drive.kind.label(drive.removable);
            let place = if drive.removable {
                "Removable"
            } else {
                "Local disk"
            };
            let (method_label, method_note) = match method {
                Some(FreeSpaceMethod::ZeroWrite { passes }) => {
                    let seconds = free_space::estimate_write_seconds(
                        drive.free_bytes,
                        drive.removable,
                        passes,
                    );
                    (
                        FreeSpaceMethod::ZeroWrite { passes }.label(),
                        estimate_label(seconds),
                    )
                }
                Some(FreeSpaceMethod::Trim) => ("Trim".to_string(), "Low wear".to_string()),
                None if drive.kind == DriveKind::Unknown => {
                    ("Drive type unknown".to_string(), "No action".to_string())
                }
                None => ("Trim not supported".to_string(), "No action".to_string()),
            };
            let mut row = div()
                .id(("free-space-row", i))
                .h(theme::H_ROW_TALL)
                .flex_none()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .px(theme::ROW_PAD_L)
                .py(theme::GAP_SM)
                .rounded(theme::R_8)
                .when(selected_row, |s| s.bg(theme::list_selection()))
                .child(theme::checkbox(("free-space-cb", i), selected_row))
                .child(
                    div()
                        .flex_none()
                        .w(px(52.))
                        .text_size(rems(0.8125))
                        .text_color(if selectable {
                            theme::text()
                        } else {
                            theme::text_subtle()
                        })
                        .child(drive.root.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(theme::GAP_XS)
                        .child(
                            truncated_text(
                                ("free-space-size", i),
                                format!(
                                    "{} free of {}",
                                    util::format_bytes(drive.free_bytes),
                                    util::format_bytes(drive.total_bytes)
                                ),
                            )
                            .text_size(rems(0.8125))
                            .text_color(if selectable {
                                theme::text()
                            } else {
                                theme::text_subtle()
                            }),
                        )
                        .child(
                            truncated_text(
                                ("free-space-kind", i),
                                format!("{place} · {drive_type}"),
                            )
                            .text_size(rems(0.75))
                            .text_color(theme::text_subtle()),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(theme::GAP_XS)
                        .child(
                            truncated_text(("free-space-method", i), method_label)
                                .text_size(rems(0.8125))
                                .text_color(if selectable {
                                    theme::text()
                                } else {
                                    theme::text_subtle()
                                }),
                        )
                        .child(
                            div()
                                .text_size(rems(0.75))
                                .text_color(theme::text_subtle())
                                .child(method_note),
                        ),
                );
            if selectable {
                row = row
                    .cursor_pointer()
                    .hover(move |s| {
                        s.bg(if selected_row {
                            theme::list_selection()
                        } else {
                            theme::wash()
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(entry) = this.free_space_drives.get_mut(i)
                            && free_space::method_for(entry, this.free_space_passes).is_some()
                        {
                            entry.selected = !entry.selected;
                        }
                        cx.notify();
                    }));
            }
            list = list.child(row);
        }

        let hdd_present = self
            .free_space_drives
            .iter()
            .any(|drive| drive.kind == DriveKind::Hdd);
        let mut note = div()
            .flex_none()
            .mx(theme::GAP_SM)
            .mt(theme::GAP_SM)
            .px(theme::LIST_ROW_PAD)
            .py(theme::GAP_SM)
            .rounded(theme::R_8)
            .bg(theme::wash())
            .border_1()
            .border_color(theme::line())
            .flex()
            .flex_col()
            .gap(theme::GAP_SM);
        if hdd_present {
            let dec_kind = if self.free_space_passes > free_space::MIN_PASSES {
                ButtonKind::Standard
            } else {
                ButtonKind::Disabled
            };
            let inc_kind = if self.free_space_passes < free_space::MAX_PASSES {
                ButtonKind::Standard
            } else {
                ButtonKind::Disabled
            };
            let passes_row = div()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .child(
                    div()
                        .flex_none()
                        .text_size(rems(0.8125))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::text())
                        .child("Zero-write passes"),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(theme::GAP_XS)
                        .child(
                            theme::button("free-space-pass-dec", "-", dec_kind).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if this.free_space_passes > free_space::MIN_PASSES {
                                        this.free_space_passes -= 1;
                                        cx.notify();
                                    }
                                }),
                            ),
                        )
                        .child(
                            div()
                                .w(px(56.))
                                .flex_none()
                                .flex()
                                .justify_center()
                                .text_size(rems(0.8125))
                                .text_color(theme::text())
                                .child(self.free_space_passes.to_string()),
                        )
                        .child(
                            theme::button("free-space-pass-inc", "+", inc_kind).on_click(
                                cx.listener(|this, _, _, cx| {
                                    if this.free_space_passes < free_space::MAX_PASSES {
                                        this.free_space_passes += 1;
                                        cx.notify();
                                    }
                                }),
                            ),
                        ),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        truncated_text(
                            "free-space-pass-hint",
                            "1 pass is enough. More passes add time.",
                        )
                        .text_size(rems(0.75))
                        .text_color(theme::text_subtle()),
                    ),
                );
            note = note.child(passes_row);
        }
        note = note
            .child(theme::type_detail(div()).child(
                "Hard disks: Zero write overwrites free space with zeros. One temporary file fills the free space, keeps 32 MB free for Windows, and is deleted when done. Existing files do not change. Deleted data cannot be recovered. 1 pass is enough, and more passes only add time.",
            ))
            .child(theme::type_detail(div()).child(
                "SSDs: Trim marks free space as unused and sends Trim or UNMAP hints. It writes no data, adds very little wear, and needs administrator rights. Trim is not a secure erase. USB flash drives often do not support Trim.",
            ))
            .child(theme::type_detail(div()).child(
                "To erase a whole SSD, use Windows Sanitize or crypto erase on a data disk. Encryption from the start protects free space better.",
            ));
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(note)
            .child(list);
        card(toolbar, body)
    }
}
