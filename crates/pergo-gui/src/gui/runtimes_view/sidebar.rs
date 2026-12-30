//! Runtimes tab sidebar: detected runtime managers for this machine.

use super::super::{Modal, PergoApp};
use crate::ui::theme;
use crate::ui::widgets::{rail_row, sidebar_row_action, source_icon_sized, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;

/// Brand icon for a runtime tool from the shared source icons (rustup
/// carries the Rust mark and fnm the Node.js mark).
pub(super) fn runtime_icon(tool: &str, size: f32) -> AnyElement {
    source_icon_sized(tool, size)
}

impl PergoApp {
    pub(in crate::gui) fn render_runtimes_sidebar(
        &self,
        width: f32,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = div()
            .id("runtime-source-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .px(px(8.))
            .py(px(8.));
        for state in &self.runtimes {
            let tool = state.tool.to_string();
            let active = tool == self.runtime_tool;
            if rail {
                list = list.child(
                    rail_row(
                        SharedString::from(format!("rt-src-{tool}")),
                        format!(
                            "{} {} · {}",
                            state.label,
                            state.program_version,
                            util::format_count(state.versions.len())
                        ),
                        active,
                        div()
                            .when(!active, |s| s.opacity(0.45))
                            .child(runtime_icon(state.tool, 16.0))
                            .into_any_element(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_runtime_tool(tool.clone(), cx);
                    })),
                );
                continue;
            }
            let tool_key = tool.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("rt-src-{tool}")))
                    .h(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .when(active, |s| s.bg(theme::list_selection()))
                    .when(!active, |s| s.hover(|s| s.bg(theme::wash())))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_runtime_tool(tool_key.clone(), cx);
                    }))
                    .child(runtime_icon(state.tool, 16.0))
                    .child(
                        truncated_text(
                            SharedString::from(format!("rt-src-label-{tool}")),
                            format!("{} {}", state.label, state.program_version)
                                .trim()
                                .to_string(),
                        )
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
                            .child(util::format_count(state.versions.len())),
                    ),
            );
        }
        if self.runtimes.is_empty() && self.runtimes_loaded {
            list = list.child(
                div()
                    .px(px(8.))
                    .py(theme::GAP_SM)
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child("No runtime managers found on this machine."),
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
            .child(Self::sidebar_header("Runtimes", rail, cx))
            .child(list)
            .child(Self::render_sidebar_footer(
                vec![
                    sidebar_row_action(
                        "rt-install-managers",
                        AssetIconName::PackagePlus,
                        "Install managers",
                        rail,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.modal = Some(Modal::RuntimeManagers);
                        cx.notify();
                    }))
                    .into_any_element(),
                ],
                true,
                rail,
                cx,
            ))
    }

    fn select_runtime_tool(&mut self, tool: String, cx: &mut Context<Self>) {
        self.runtime_tool = tool;
        cx.notify();
    }
}
