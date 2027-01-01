//! Shared sidebar header/footer and the Updates source sidebar.

use super::super::{PergoApp, Tab};
use crate::ui::theme;
use crate::ui::widgets::{icon_button, rail_row, sidebar_row_action, source_icon, truncated_text};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;

impl PergoApp {
    /// Flip the sidebar between the labelled card and the icon rail.
    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.config.sidebar_collapsed = !self.config.sidebar_collapsed;
        self.config.save();
        cx.notify();
    }

    /// Sidebar card header: the title with a collapse toggle at the right
    /// when expanded, or a centred expand toggle at the top when collapsed.
    pub(in crate::gui) fn sidebar_header(
        title: &'static str,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if rail {
            div()
                .h(theme::H_CARD_HEAD)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("sidebar-expand")
                        .w(px(40.))
                        .h(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(theme::R_8)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::wash()))
                        .tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("Expand sidebar")
                                .build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
                        .child(
                            Icon::new(IconName::PanelLeftOpen)
                                .size(px(16.))
                                .text_color(theme::text_subtle()),
                        ),
                )
        } else {
            div()
                .h(theme::H_CARD_HEAD)
                .flex_none()
                .flex()
                .items_center()
                .px(theme::CARD_PAD)
                .child(
                    div()
                        .flex_1()
                        .child(theme::type_card_heading(div()).child(title)),
                )
                .child(
                    icon_button(
                        "sidebar-collapse",
                        Icon::new(IconName::PanelLeftClose),
                        "Collapse sidebar",
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                )
        }
    }

    /// Shared footer actions for every sidebar card, in the same order.
    /// In rail form the caller passes rail actions as `extra` and the
    /// Refresh/Settings actions render as icon buttons with tooltips.
    pub(in crate::gui) fn render_sidebar_footer(
        &self,
        extra: Vec<AnyElement>,
        refresh: bool,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut footer = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .px(px(8.))
            .py(px(8.))
            .border_t_1()
            .border_color(theme::divider())
            .children(extra);
        if refresh {
            footer = footer.child(
                sidebar_row_action("side-refresh", IconName::RefreshCw, "Refresh", rail).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.refresh(cx);
                        cx.notify();
                    }),
                ),
            );
        }
        footer = footer.child(self.render_history_sidebar_row(rail, cx));
        footer.child(
            sidebar_row_action("side-settings", IconName::Settings, "Settings", rail).on_click(
                cx.listener(|this, _, window, cx| {
                    this.open_settings_page(
                        super::super::settings::SettingsPage::General,
                        window,
                        cx,
                    );
                }),
            ),
        )
    }

    pub(super) fn render_sidebar(&self, width: f32, rail: bool, cx: &mut Context<Self>) -> Div {
        if self.tab == Tab::History {
            return self.render_history_sidebar(width, rail, cx);
        }
        if self.tab == Tab::Caches {
            return self.render_cache_sidebar(width, rail, cx);
        }
        if self.tab == Tab::DiskUsage {
            return self.render_disk_sidebar(width, rail, cx);
        }
        if self.tab == Tab::Install {
            return self.render_install_sidebar(width, rail, cx);
        }
        if self.tab == Tab::Autorun {
            return self.render_autorun_sidebar(width, rail, cx);
        }
        if self.tab == Tab::Tools {
            return self.render_tools_sidebar(width, rail, cx);
        }
        if self.tab == Tab::Runtimes {
            return self.render_runtimes_sidebar(width, rail, cx);
        }
        if self.tab == Tab::Installed {
            if self.leftovers_open {
                return self.render_leftovers_sidebar(width, rail, cx);
            }
            return self.render_installed_sidebar(width, rail, cx);
        }
        let all_idxs = self.search_indices();
        let total = all_idxs.len();
        let groups = self.groups(&all_idxs);
        let active = self.source_filter.clone();
        let mut list = div()
            .id("source-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .px(px(8.))
            .py(px(8.));
        let all_active = active.is_none();
        if rail {
            list = list.child(
                rail_row(
                    "src-all",
                    format!("All packages · {}", util::format_count(total)),
                    all_active,
                    Icon::new(IconName::Inbox)
                        .size(px(14.))
                        .text_color(if all_active {
                            theme::signal()
                        } else {
                            theme::text_subtle()
                        })
                        .into_any_element(),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.source_filter = None;
                    this.updates_extra = None;
                    cx.notify();
                })),
            );
        } else {
            list = list.child(
                div()
                    .id("src-all")
                    .h(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .when(all_active, |s| s.bg(theme::list_selection()))
                    .hover(|s| s.bg(theme::list_selection()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.source_filter = None;
                        this.updates_extra = None;
                        cx.notify();
                    }))
                    .child(
                        Icon::new(IconName::Inbox)
                            .size(px(14.))
                            .text_color(if all_active {
                                theme::signal()
                            } else {
                                theme::text_subtle()
                            }),
                    )
                    .child(
                        truncated_text("src-all-label", "All packages")
                            .flex_1()
                            .text_size(rems(0.8125))
                            .font_weight(if all_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if all_active {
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
                            .child(util::format_count(total)),
                    ),
            );
        }
        for (source, rows) in groups {
            let is_active = active.as_deref() == Some(source.as_str());
            let key = source.clone();
            if rail {
                let rail_key = source.clone();
                list = list.child(
                    rail_row(
                        SharedString::from(format!("src-{source}")),
                        format!("{} · {}", source, util::format_count(rows.len())),
                        is_active,
                        source_icon(&source),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.source_filter =
                            if this.source_filter.as_deref() == Some(rail_key.as_str()) {
                                None
                            } else {
                                Some(rail_key.clone())
                            };
                        this.updates_extra = None;
                        cx.notify();
                    })),
                );
                continue;
            }
            list = list.child(
                div()
                    .id(SharedString::from(format!("src-{source}")))
                    .h(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .when(is_active, |s| s.bg(theme::list_selection()))
                    .hover(|s| {
                        s.bg(if is_active {
                            theme::list_selection()
                        } else {
                            theme::wash()
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.source_filter = if this.source_filter.as_deref() == Some(key.as_str())
                        {
                            None
                        } else {
                            Some(key.clone())
                        };
                        this.updates_extra = None;
                        cx.notify();
                    }))
                    .child(source_icon(&source))
                    .child(
                        truncated_text(
                            SharedString::from(format!("src-label-{source}")),
                            source.clone(),
                        )
                        .flex_1()
                        .text_size(rems(0.8125))
                        .font_weight(if is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if is_active {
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
                            .child(util::format_count(rows.len())),
                    ),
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
            .child(Self::sidebar_header("Sources", rail, cx))
            .child(list)
            .when(self.tab == Tab::Updates, |s| {
                s.child(self.render_hidden_sidebar_row(rail, cx))
            })
            .child(self.render_sidebar_footer(Vec::new(), true, rail, cx))
    }
}
