//! Shared log card: header summary, progress, actions, and log lines.

use super::super::{PergoApp, motion};
use crate::base::util;
use crate::tui::app::{ItemState, Mode};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{icon_button, toolbar_group, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::base::SelectableText;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

impl PergoApp {
    pub(super) fn render_log(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let expanded = self.log_expanded || self.log_fullscreen;
        let sample = motion::presence("log-panel", expanded, motion::PANEL, window, cx);
        let body_progress = if sample.should_render() {
            sample.progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let busy = self.mode == Mode::Updating;
        let can_stop =
            self.mode == Mode::Updating || self.mode == Mode::Scanning || self.installed_scanning;
        let has_log = !self.log.is_empty();
        let (cur, tot) = self.progress;
        let summary = if busy {
            self.current_job_item().map_or_else(
                || "Working…".to_string(),
                |item| format!("{} · {}", item.source, item.name),
            )
        } else if let Some(label) = &self.busy {
            label.clone()
        } else if let Some(line) = self.log.iter().rev().find(|line| !line.trim().is_empty()) {
            line.trim().to_string()
        } else {
            "Scan results and update output appear here.".to_string()
        };
        let toggle = div()
            .id("log-toggle")
            .flex_1()
            .min_w_0()
            .h(px(30.))
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .rounded(theme::R_8)
            .cursor_pointer()
            .hover(|s| s.bg(theme::wash()))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.log_fullscreen {
                    // From fullscreen the chevron collapses the log entirely.
                    this.log_fullscreen = false;
                    this.log_expanded = false;
                } else {
                    this.log_expanded = !this.log_expanded;
                }
                cx.notify();
            }))
            .child(
                Icon::new(if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .size(px(14.))
                .flex_none()
                .text_color(theme::text_subtle()),
            )
            .child(
                Icon::new(IconName::SquareTerminal)
                    .size(px(14.))
                    .flex_none()
                    .text_color(theme::text_subtle()),
            )
            .child(theme::type_card_heading(div()).flex_none().child("Log"))
            .child(
                truncated_text("log-summary", summary)
                    .flex_1()
                    .min_w_0()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_subtle()),
            );
        let mut header = div()
            .h(theme::H_CARD_HEAD)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::CARD_PAD)
            .when(expanded || body_progress > 0.0, |s| {
                s.border_b_1().border_color(theme::divider())
            })
            .child(toggle);
        if busy {
            if let Some(item) = self.current_job_item() {
                match item.state {
                    ItemState::Running(Some(f)) => {
                        let f = f.clamp(0.0, 1.0);
                        header = header.child(theme::progress(f, px(90.))).child(
                            div()
                                .flex_none()
                                .text_size(theme::FS_12)
                                .text_color(theme::text_subtle())
                                .child(format!("{:.0}%", (f * 100.0).clamp(0.0, 100.0))),
                        );
                    }
                    ItemState::Running(None) => {
                        // No reported fraction: estimate from elapsed time
                        // against this operation's recent durations, or pulse
                        // while there is no history yet.
                        let (f, has_history) = self
                            .current_item_estimate()
                            .unwrap_or((util::indeterminate_fraction(0), false));
                        let label = if has_history {
                            format!("{:.0}%", (f * 100.0).clamp(0.0, 100.0))
                        } else {
                            "…".to_string()
                        };
                        header = header.child(theme::progress(f, px(90.))).child(
                            div()
                                .flex_none()
                                .text_size(theme::FS_12)
                                .text_color(theme::text_subtle())
                                .child(label),
                        );
                    }
                    _ => {
                        header = header.child(
                            div()
                                .flex_none()
                                .text_size(theme::FS_12)
                                .text_color(theme::text_subtle())
                                .child("…"),
                        );
                    }
                }
            } else {
                header = header
                    .child(theme::progress(self.overall_frac(), px(120.)))
                    .child(
                        div()
                            .flex_none()
                            .text_size(theme::FS_12)
                            .text_color(theme::text_subtle())
                            .child(format!(
                                "{}/{}",
                                util::format_count(cur),
                                util::format_count(tot)
                            )),
                    );
            }
        } else if self.log_copied {
            header = header.child(
                div()
                    .flex_none()
                    .text_size(theme::FS_12)
                    .text_color(theme::synced())
                    .child("Copied"),
            );
        }
        let stop_kind = if can_stop {
            ButtonKind::Danger
        } else {
            ButtonKind::Disabled
        };
        header = header.child(toolbar_group(vec![
            icon_button("log-copy", IconName::Copy, "Copy log", has_log)
                .on_click(cx.listener(|this, _, _, cx| this.copy_log(cx)))
                .into_any_element(),
            icon_button("log-save", IconName::FileText, "Save log", has_log)
                .on_click(cx.listener(|this, _, window, cx| this.save_log(window, cx)))
                .into_any_element(),
            icon_button(
                "log-expand",
                if self.log_fullscreen {
                    AssetIconName::ArrowDownToLine
                } else {
                    AssetIconName::ArrowUpToLine
                },
                if self.log_fullscreen {
                    "Restore log"
                } else {
                    "Expand log"
                },
                true,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if this.log_fullscreen {
                    this.log_fullscreen = false;
                } else {
                    this.log_fullscreen = true;
                    this.log_expanded = true;
                }
                cx.notify();
            }))
            .into_any_element(),
            theme::button_with_icon("log-stop", AssetIconName::CircleStop, "Stop", stop_kind)
                .rounded_tl(px(0.))
                .rounded_bl(px(0.))
                .rounded_tr(theme::R_8)
                .rounded_br(theme::R_8)
                .on_click(cx.listener(|this, _, _, cx| this.stop_job(cx)))
                .into_any_element(),
        ]));
        let card = div()
            .flex_none()
            .flex()
            .flex_col()
            .rounded(theme::R_CARD)
            .bg(theme::card())
            .border_1()
            .border_color(theme::card_border())
            .overflow_hidden();
        if !sample.should_render() || body_progress <= 0.0 {
            return card.h(theme::H_CARD_HEAD).child(header);
        }
        let body_height = f32::from(theme::H_LOG) - f32::from(theme::H_CARD_HEAD);
        let card_height = f32::from(theme::H_CARD_HEAD) + body_height * body_progress;
        let mut lines = div()
            .id("log-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.log_scroll)
            .track_focus(&self.log_focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.log_focus, cx);
                }),
            )
            .flex()
            .flex_col()
            .gap(theme::GAP_XS);
        if self.log.is_empty() {
            lines = lines.child(
                div()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_disabled())
                    .child("Scan results and update output appear here."),
            );
        }
        for (idx, line) in self.log.iter().enumerate() {
            let color = if line.starts_with("    FAIL") || line.contains("FAIL") {
                theme::danger()
            } else if line.starts_with("    ok:") || line.trim_start() == "ok" {
                theme::synced()
            } else if line.starts_with('[') {
                theme::text()
            } else {
                theme::text_muted()
            };
            lines = lines.child(
                theme::type_mono(div())
                    .flex_none()
                    .line_height(px(18.))
                    .text_color(color)
                    .child(
                        SelectableText::new(("log-line", idx), line.clone())
                            .document_order(idx as u64),
                    ),
            );
        }
        let card = if self.log_fullscreen {
            card.flex_1().min_h_0()
        } else {
            card.h(px(card_height))
        };
        card.child(header).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .px(theme::CARD_PAD)
                .py(px(8.))
                .opacity(body_progress)
                .child(lines)
                .vertical_scrollbar(&self.log_scroll),
        )
    }
}
