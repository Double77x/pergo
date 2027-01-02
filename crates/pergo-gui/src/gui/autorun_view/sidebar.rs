//! Autorun tab sidebar: startup, registry, and services filters.

use super::super::table::autorun_matches_kind;
use super::super::{AutorunFilter, PergoApp};
use crate::ui::theme;
use crate::ui::widgets::{rail_row, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::Icon;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;

impl PergoApp {
    fn autorun_sidebar_row(
        &self,
        filter: AutorunFilter,
        label: &'static str,
        count: usize,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.autorun_filter == filter;
        if rail {
            let icon = match filter {
                AutorunFilter::All => AssetIconName::Rocket,
                AutorunFilter::Registry => AssetIconName::Boxes,
                AutorunFilter::Startup => AssetIconName::FolderOpen,
                AutorunFilter::Services => AssetIconName::Cog,
                AutorunFilter::Tasks => AssetIconName::Clock,
            };
            return rail_row(
                SharedString::from(format!("auto-side-{}", filter.label())),
                format!("{label} · {}", util::format_count(count)),
                active,
                Icon::new(icon)
                    .size(px(14.))
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::text_subtle()
                    })
                    .into_any_element(),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.autorun_filter = filter;
                this.view_sort = None;
                cx.notify();
            }));
        }
        let label_id = SharedString::from(format!("auto-side-label-{}", filter.label()));
        div()
            .id(SharedString::from(format!("auto-side-{}", filter.label())))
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
                this.autorun_filter = filter;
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
                    .child(util::format_count(count)),
            )
    }

    pub(in crate::gui) fn render_autorun_sidebar(
        &self,
        width: f32,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let entries = [
            (AutorunFilter::All, "All startup items"),
            (AutorunFilter::Registry, "Registry"),
            (AutorunFilter::Startup, "Startup folder"),
            (AutorunFilter::Services, "Services"),
            (AutorunFilter::Tasks, "Scheduled tasks"),
        ];
        let mut list = div()
            .id("autorun-side-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .px(px(8.))
            .py(px(8.));
        for (filter, label) in entries {
            let count = self
                .autorun
                .iter()
                .filter(|e| autorun_matches_kind(e, filter))
                .count();
            list = list.child(self.autorun_sidebar_row(filter, label, count, rail, cx));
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
            .child(Self::sidebar_header("Autorun", rail, cx))
            .child(list)
            .child(self.render_sidebar_footer(Vec::new(), true, rail, cx))
    }
}
