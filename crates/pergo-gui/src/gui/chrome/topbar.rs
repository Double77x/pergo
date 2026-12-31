//! Top bar: tabs, drag area, and native window caption buttons.

use super::super::{PergoApp, Tab};
use crate::ui::theme;
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

impl PergoApp {
    fn tab_button(
        &self,
        id: &'static str,
        icon: AssetIconName,
        label: &'static str,
        target: Tab,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = !self.leftovers_open && self.tab == target;
        let base = div()
            .id(id)
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::GAP_MD)
            .rounded(theme::R_8)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.set_tab(target, cx)));
        let el = if active {
            base.bg(theme::list_selection())
        } else {
            base.hover(|s| s.bg(theme::wash()))
        };
        el.child(Icon::new(icon).size(px(14.)).text_color(if active {
            theme::signal()
        } else {
            theme::text_subtle()
        }))
        .child(
            div()
                .text_size(rems(0.8125))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    theme::text()
                } else {
                    theme::text_muted()
                })
                .child(label),
        )
    }

    /// A native caption button: marked with its `WindowControlArea` so
    /// Windows handles the click itself (minimise, maximise/restore, close,
    /// and the snap-layouts flyout on maximised hover). No click handler and
    /// no tooltip popover — either would swallow the native behaviour.
    fn caption_button(
        id: &'static str,
        icon: IconName,
        area: WindowControlArea,
        close: bool,
    ) -> Stateful<Div> {
        let base = div()
            .id(id)
            .group(id)
            .h_full()
            .w(px(46.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme::text_muted())
                    .group_hover(id, move |s| {
                        s.text_color(if close {
                            theme::on_signal()
                        } else {
                            theme::text()
                        })
                    })
                    .child(Icon::new(icon).size(px(14.))),
            );
        let base = if close {
            base.hover(|s| s.bg(theme::danger()))
        } else {
            base.hover(|s| s.bg(theme::wash_strong()))
        };
        base.window_control_area(area)
    }

    pub(in crate::gui) fn render_top_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let maximized = window.is_maximized();
        let max_icon = if maximized {
            IconName::WindowRestore
        } else {
            IconName::WindowMaximize
        };
        let caption = div()
            .h_full()
            .flex()
            .items_center()
            .flex_none()
            .child(Self::caption_button(
                "win-min",
                IconName::WindowMinimize,
                WindowControlArea::Min,
                false,
            ))
            .child(Self::caption_button(
                "win-max",
                max_icon,
                WindowControlArea::Max,
                false,
            ))
            .child(Self::caption_button(
                "win-close",
                IconName::WindowClose,
                WindowControlArea::Close,
                true,
            ));
        div()
            .h(theme::H_BAR)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_LG)
            .pl(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .flex_none()
                    .child(self.render_queue_popover(cx))
                    .child(self.tab_button(
                        "tab-updates",
                        AssetIconName::ArrowUp,
                        "Updates",
                        Tab::Updates,
                        cx,
                    ))
                    .child(self.tab_button(
                        "tab-installed",
                        AssetIconName::HardDrive,
                        "Installed",
                        Tab::Installed,
                        cx,
                    ))
                    .child(self.tab_button(
                        "tab-install",
                        AssetIconName::PackagePlus,
                        "Install",
                        Tab::Install,
                        cx,
                    ))
                    .child(self.tab_button(
                        "tab-caches",
                        AssetIconName::Broom,
                        "Caches",
                        Tab::Caches,
                        cx,
                    ))
                    .child(self.tab_button(
                        "tab-disk",
                        AssetIconName::ChartPie,
                        "Disk usage",
                        Tab::DiskUsage,
                        cx,
                    ))
                    .child(self.tab_button(
                        "tab-autorun",
                        AssetIconName::Rocket,
                        "Autorun",
                        Tab::Autorun,
                        cx,
                    ))
                    .child(self.tab_button(
                        "tab-tools",
                        AssetIconName::Wrench,
                        "Tools",
                        Tab::Tools,
                        cx,
                    ))
                    .child(self.tab_button(
                        "tab-runtimes",
                        AssetIconName::Layers,
                        "Runtimes",
                        Tab::Runtimes,
                        cx,
                    )),
            )
            .child(
                div()
                    .id("title-drag")
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(caption)
    }
}
