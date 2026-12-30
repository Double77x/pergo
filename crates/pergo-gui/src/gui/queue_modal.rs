//! Queue popover: actions waiting for the current job to finish, shown as
//! a flyout from the app logo with pause, reorder, and cancel controls.

use super::PergoApp;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{icon_button, section_label, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::popover::{Popover, PopoverState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use std::sync::{Arc, LazyLock};

/// App logo for the queue trigger, decoded once instead of per frame.
static QUEUE_LOGO: LazyLock<Arc<gpui::Image>> = LazyLock::new(|| {
    Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        include_bytes!("../../assets/icon.png").to_vec(),
    ))
});

/// The app logo as the queue popover trigger, with the waiting-count badge.
pub(super) struct QueueTrigger {
    tip: String,
    count: usize,
    paused: bool,
    selected: bool,
    open: bool,
}

impl gpui_kit::base::Selectable for QueueTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl IntoElement for QueueTrigger {
    type Element = AnyElement;

    fn into_element(self) -> Self::Element {
        let tip = self.tip.clone();
        let mut logo = div()
            .id("queue-logo")
            .relative()
            .flex_none()
            .mr(px(6.))
            .cursor_pointer()
            .rounded(theme::R_8)
            .when(self.open || self.count > 0, |s| s.bg(theme::wash_strong()))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(
                div()
                    .flex_none()
                    .child(gpui::img(QUEUE_LOGO.clone()).size(px(28.)).flex_none()),
            );
        if self.count > 0 {
            logo = logo.child(
                div()
                    .absolute()
                    .top(px(-4.))
                    .right(px(-6.))
                    .min_w(px(18.))
                    .h(px(18.) * theme::font_scale())
                    .px(px(4.))
                    .rounded(px(999.))
                    .bg(if self.paused {
                        theme::wash_strong()
                    } else {
                        theme::signal()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(rems(0.75))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if self.paused {
                                theme::text_muted()
                            } else {
                                theme::on_signal()
                            })
                            .child(pergo_core::base::util::format_count(self.count)),
                    ),
            );
        }
        logo.into_any_element()
    }
}

impl PergoApp {
    fn queue_move(&mut self, idx: usize, up: bool, cx: &mut Context<Self>) {
        let target = if up {
            idx.checked_sub(1)
        } else if idx + 1 < self.queue.len() {
            Some(idx + 1)
        } else {
            None
        };
        if let Some(target) = target {
            self.queue.swap(idx, target);
        }
        cx.notify();
    }

    fn queue_cancel(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.queue.len() {
            let action = self.queue.remove(idx);
            self.push_log(format!("Removed from queue: {}", action.label));
        }
        cx.notify();
    }

    fn toggle_queue_paused(&mut self, cx: &mut Context<Self>) {
        self.queue_paused = !self.queue_paused;
        if !self.queue_paused {
            self.maybe_start_next_queued(cx);
        }
        cx.notify();
    }

    /// Queue flyout from the app logo: waiting actions with reorder and
    /// cancel controls, plus pause/resume.
    pub(super) fn render_queue_popover(&self, cx: &mut Context<Self>) -> AnyElement {
        let tip = if self.queue.is_empty() {
            "Queue".to_string()
        } else if self.queue_paused {
            format!(
                "Queue paused · {} waiting",
                pergo_core::base::util::format_count(self.queue.len())
            )
        } else {
            format!(
                "Queue · {} waiting",
                pergo_core::base::util::format_count(self.queue.len())
            )
        };
        let labels: Vec<String> = self.queue.iter().map(|a| a.label.clone()).collect();
        let paused = self.queue_paused;
        let app = cx.entity().downgrade();
        Popover::new("queue-popover")
            .anchor(Anchor::TopLeft)
            .trigger(QueueTrigger {
                tip,
                count: self.queue.len(),
                paused: self.queue_paused,
                selected: false,
                open: false,
            })
            .content(move |_state: &mut PopoverState, _window, _cx| {
                let mut content = div()
                    .flex()
                    .flex_col()
                    .gap(theme::GAP_SM)
                    .min_w(px(300.))
                    .max_w(px(360.))
                    .child(section_label("Queue"));
                if paused {
                    content = content.child(
                        div()
                            .text_size(rems(0.75))
                            .text_color(theme::text_subtle())
                            .child("Paused. The next item starts when you resume."),
                    );
                }
                if labels.is_empty() {
                    content = content.child(
                        div()
                            .text_size(rems(0.75))
                            .text_color(theme::text_muted())
                            .child(
                                "Queue is empty. While a job runs, action buttons can add work here.",
                            ),
                    );
                } else {
                    let mut rows = Vec::new();
                    let last = labels.len() - 1;
                    for (idx, label) in labels.iter().enumerate() {
                        let up_entity = app.clone();
                        let down_entity = app.clone();
                        let cancel_entity = app.clone();
                        let up = icon_button(
                            ("queue-up", idx),
                            AssetIconName::ArrowUp,
                            "Move up",
                            idx > 0,
                        )
                        .when(idx > 0, |el| {
                            el.on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = up_entity.update(cx, |this, cx| {
                                    this.queue_move(idx, true, cx);
                                });
                            })
                        });
                        let down = icon_button(
                            ("queue-down", idx),
                            AssetIconName::ArrowDown,
                            "Move down",
                            idx < last,
                        )
                        .when(idx < last, |el| {
                            el.on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = down_entity.update(cx, |this, cx| {
                                    this.queue_move(idx, false, cx);
                                });
                            })
                        });
                        let row = div()
                            .h(theme::H_ROW)
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(theme::GAP_SM)
                            .px(theme::GAP_XS)
                            .rounded(theme::R_8)
                            .hover(|s| s.bg(theme::wash()))
                            .child(
                                div()
                                    .w(px(20.))
                                    .flex_none()
                                    .text_size(rems(0.75))
                                    .text_color(theme::text_subtle())
                                    .child(format!("{}", idx + 1)),
                            )
                            .child(
                                truncated_text(("queue-label", idx), label.clone())
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(rems(0.8125))
                                    .text_color(theme::text()),
                            )
                            .child(up)
                            .child(down)
                            .child(
                                icon_button(
                                    ("queue-cancel", idx),
                                    AssetIconName::X,
                                    "Remove from queue",
                                    true,
                                )
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let _ = cancel_entity.update(cx, |this, cx| {
                                        this.queue_cancel(idx, cx);
                                    });
                                }),
                            );
                        rows.push(row.into_any_element());
                    }
                    content = content.child(
                        div()
                            .id("queue-list")
                            .max_h(theme::MODAL_LIST_H)
                            .overflow_y_scrollbar()
                            .flex()
                            .flex_col()
                            .children(rows),
                    );
                }
                let pause_entity = app.clone();
                content.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            theme::button_with_icon(
                                "queue-pause",
                                if paused {
                                    AssetIconName::Play
                                } else {
                                    AssetIconName::Pause
                                },
                                if paused {
                                    "Resume queue"
                                } else {
                                    "Pause queue"
                                },
                                ButtonKind::Standard,
                            )
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let _ = pause_entity.update(cx, |this, cx| {
                                    this.toggle_queue_paused(cx);
                                });
                            }),
                        )
                        .child(
                            div()
                                .text_size(rems(0.75))
                                .text_color(theme::text_subtle())
                                .child(format!(
                                    "{} waiting",
                                    pergo_core::base::util::format_count(labels.len())
                                )),
                        ),
                )
            })
            .into_any_element()
    }
}
