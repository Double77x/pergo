//! Shared log card: header summary, progress, actions, and log lines.

use super::super::log_format::{LogKind, LogLine};
use super::super::{PergoApp, motion};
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
use pergo_core::base::util;
use pergo_core::messages::{ItemState, Mode};

/// Log lines rendered at once, counted back from the newest. The full log
/// is capped at 600 lines, but building hundreds of selectable-text
/// elements every frame is the main cost of repainting during a job, when
/// only a handful are on screen. Older lines stay reachable through Copy
/// and Save, which export the whole session log.
const LOG_RENDER_WINDOW: usize = 120;

/// Estimated height of one log line including its gap, for the spacer
/// that stands in for lines before the rendered window. Wrapped long
/// lines make the estimate rough; at the bottom (where jobs run) the
/// scroll position comes from the actual rendered heights anyway.
fn log_line_height(entry: &LogLine) -> f32 {
    let base = match entry.kind {
        LogKind::Blank => 10.,
        LogKind::Run => 28.,
        _ => 22.,
    };
    base * theme::font_scale()
}

/// Text beside a job item's progress bar: a percent when the worker reports
/// one or there is duration history to estimate from, else the item's `x/y`
/// position in the job.
fn item_progress_label(has_history: bool, fraction: f32, cur: usize, tot: usize) -> String {
    if has_history {
        util::format_percent(fraction)
    } else if tot > 0 {
        format!(
            "{}/{}",
            util::format_count(cur.saturating_add(1).min(tot)),
            util::format_count(tot)
        )
    } else {
        "…".to_string()
    }
}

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
        let has_log = !self.session_log.is_empty();
        let (cur, tot) = self.progress;
        let summary = if busy {
            self.current_job_item().map_or_else(
                || "Working…".to_string(),
                |item| format!("{} · {}", item.source, item.name),
            )
        } else if let Some(label) = &self.busy {
            label.clone()
        } else if let Some(line) = self
            .log
            .iter()
            .rev()
            .find(|line| !line.text.trim().is_empty())
        {
            line.text.trim().to_string()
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
            .px(theme::GAP_SM)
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
                                .child(util::format_percent(f)),
                        );
                    }
                    ItemState::Running(None) => {
                        // No reported fraction: estimate from elapsed time
                        // against this operation's recent durations, or creep
                        // while there is no history yet.
                        let (f, has_history) = self
                            .current_item_estimate()
                            .unwrap_or((util::indeterminate_fraction(0), false));
                        let label = item_progress_label(has_history, f, cur, tot);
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
            icon_button("log-clear", AssetIconName::Eraser, "Clear log", has_log)
                .on_click(cx.listener(|this, _, _, cx| this.clear_log(cx)))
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
            // Scrolling up pauses follow immediately, before the next log
            // line can scroll the view back down. GPUI reports a positive
            // delta for scrolling down, so wheel-up is negative here.
            // The container's own scrolling continues (propagation is not
            // stopped); scrolling back to the bottom resumes follow in
            // `sync_log_follow`.
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let delta_y = match event.delta {
                    ScrollDelta::Pixels(delta) => delta.y,
                    ScrollDelta::Lines(delta) => px(delta.y),
                };
                if delta_y < px(0.) && this.log_follow {
                    this.log_follow = false;
                    cx.notify();
                }
            }))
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
        let skip = self.log.len().saturating_sub(LOG_RENDER_WINDOW);
        if skip > 0 {
            let skipped_height: f32 = self.log[..skip].iter().map(log_line_height).sum();
            lines = lines.child(div().flex_none().h(px(skipped_height)));
        }
        for (idx, entry) in self.log.iter().enumerate().skip(skip) {
            if entry.kind == LogKind::Blank {
                lines = lines.child(div().flex_none().h(px(6.)));
                continue;
            }
            if entry.kind == LogKind::Run {
                lines = lines.child(
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(theme::GAP_XS)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(theme::GAP_SM)
                                .child(
                                    div()
                                        .size(px(8.))
                                        .flex_none()
                                        .rounded_full()
                                        .bg(theme::signal()),
                                )
                                .child(
                                    theme::type_mono(div())
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(theme::FS_12)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::text())
                                        .child(entry.text.clone()),
                                ),
                        )
                        .child(div().w_full().h(px(1.)).bg(theme::divider())),
                );
                continue;
            }
            let (color, weight) = match entry.kind {
                LogKind::Header => (theme::text(), FontWeight::SEMIBOLD),
                LogKind::Success => (theme::synced(), FontWeight::NORMAL),
                LogKind::Error => (theme::danger(), FontWeight::NORMAL),
                LogKind::Output | LogKind::Info | LogKind::Blank | LogKind::Run => {
                    (theme::text_muted(), FontWeight::NORMAL)
                }
            };
            lines = lines.child(
                theme::type_mono(div())
                    .flex_none()
                    .line_height(rems(1.125))
                    .font_weight(weight)
                    .text_color(color)
                    .child(
                        SelectableText::new(("log-line", idx), entry.text.clone())
                            .document_order(idx as u64),
                    ),
            );
        }
        let card = if self.log_fullscreen {
            card.flex_1().min_h_0()
        } else {
            card.h(px(card_height))
        };
        let mut body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px(theme::CARD_PAD)
            .py(px(8.))
            .opacity(body_progress)
            .child(lines)
            .vertical_scrollbar(&self.log_scroll);
        if expanded && !self.log_follow {
            body = body.child(Self::log_follow_button(cx));
        }
        card.child(header).child(body)
    }

    /// Floating pill at the body's bottom right, shown while auto-scroll
    /// is paused: one click jumps back to the newest line. Sits clear of
    /// the vertical scrollbar pinned to the right edge.
    fn log_follow_button(cx: &mut Context<Self>) -> Stateful<Div> {
        theme::button_with_icon(
            "log-follow",
            AssetIconName::ArrowDownToLine,
            "Latest",
            ButtonKind::Standard,
        )
        .absolute()
        .right(px(24.))
        .bottom(px(12.))
        .rounded(px(999.))
        .bg(theme::overlay())
        .on_click(cx.listener(|this, _, _, cx| {
            this.resume_log_follow(cx);
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{LOG_RENDER_WINDOW, item_progress_label, log_line_height};
    use crate::gui::log_format::{LogKind, LogLine};

    #[test]
    fn log_line_heights_cover_each_kind() {
        let line = |kind: LogKind| LogLine {
            kind,
            text: String::new(),
        };
        assert_eq!(log_line_height(&line(LogKind::Blank)), 10.);
        assert_eq!(log_line_height(&line(LogKind::Run)), 28.);
        assert_eq!(log_line_height(&line(LogKind::Output)), 22.);
        assert_eq!(log_line_height(&line(LogKind::Error)), 22.);
        assert_eq!(LOG_RENDER_WINDOW, 120);
    }

    #[test]
    fn item_progress_label_uses_percent_or_item_count() {
        assert_eq!(item_progress_label(true, 0.456, 0, 2), "46%");
        assert_eq!(item_progress_label(false, 0.1, 0, 2), "1/2");
        assert_eq!(item_progress_label(false, 0.1, 1, 2), "2/2");
        assert_eq!(item_progress_label(false, 0.1, 0, 0), "…");
    }
}
