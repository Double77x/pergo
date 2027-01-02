//! Installed tab source sidebar: per-source visibility checks and counts.

use super::super::PergoApp;
use super::source_label;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{rail_row, sidebar_row_action, source_icon, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::Icon;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::sources::inventory;

impl PergoApp {
    pub(in crate::gui) fn render_installed_sidebar(
        &self,
        width: f32,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let show_system = self.config.show_system_components;
        // One pass over the list instead of one filter per source.
        let mut tallies: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for item in &self.installed {
            if show_system || !item.system_component {
                *tallies.entry(item.source.as_str()).or_default() += 1;
            }
        }
        let counts: Vec<(&'static str, usize)> = inventory::SOURCES
            .iter()
            .map(|&source| (source, tallies.get(source).copied().unwrap_or(0)))
            .collect();
        let mut list = div()
            .id("installed-source-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .px(px(8.))
            .py(px(8.));
        for (source, count) in counts {
            // A source with nothing installed gets no row: the sidebar
            // lists only sources that contribute items to the list.
            if count == 0 {
                continue;
            }
            let checked = self.config.is_manager_enabled(source);
            let key = source.to_string();
            if rail {
                let rail_key = key.clone();
                list = list.child(
                    rail_row(
                        SharedString::from(format!("inst-src-{source}")),
                        format!(
                            "{} · {} · {}",
                            source_label(source),
                            util::format_count(count),
                            if checked { "shown" } else { "hidden" }
                        ),
                        checked,
                        div()
                            .when(!checked, |s| s.opacity(0.45))
                            .child(source_icon(source))
                            .into_any_element(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_manager(&rail_key);
                        cx.notify();
                    })),
                );
                continue;
            }
            list = list.child(
                div()
                    .id(SharedString::from(format!("inst-src-{source}")))
                    .h(px(30.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::wash()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_manager(&key);
                        cx.notify();
                    }))
                    .child(theme::checkbox(
                        SharedString::from(format!("inst-src-cb-{source}")),
                        checked,
                    ))
                    .child(source_icon(source))
                    .child(
                        truncated_text(
                            SharedString::from(format!("inst-src-label-{source}")),
                            source_label(source),
                        )
                        .flex_1()
                        .text_size(rems(0.8125))
                        .text_color(if checked {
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
                    ),
            );
        }
        // Duplicates filter: rows installed more than once. Shown while
        // active even with a zero count so the filter can always be
        // switched off again.
        let duplicate_count = self
            .installed
            .iter()
            .filter(|it| (show_system || !it.system_component) && self.is_duplicate_row(it))
            .count();
        if duplicate_count > 0 || self.installed_duplicates_only {
            let active = self.installed_duplicates_only;
            if rail {
                list = list.child(
                    rail_row(
                        SharedString::from("inst-duplicates"),
                        format!("Duplicates · {}", util::format_count(duplicate_count)),
                        active,
                        Icon::new(AssetIconName::Copy)
                            .size(px(14.))
                            .text_color(if active {
                                theme::text()
                            } else {
                                theme::text_subtle()
                            })
                            .into_any_element(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.installed_duplicates_only = !this.installed_duplicates_only;
                        cx.notify();
                    })),
                );
            } else {
                list = list.child(
                    div()
                        .id(SharedString::from("inst-duplicates"))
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
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.installed_duplicates_only = !this.installed_duplicates_only;
                            cx.notify();
                        }))
                        .child(theme::checkbox(
                            SharedString::from("inst-duplicates-cb"),
                            active,
                        ))
                        .child(
                            Icon::new(AssetIconName::Copy)
                                .size(px(14.))
                                .text_color(theme::text_subtle())
                                .into_any_element(),
                        )
                        .child(
                            truncated_text(
                                SharedString::from("inst-duplicates-label"),
                                "Duplicates",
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
                                .child(util::format_count(duplicate_count)),
                        ),
                );
            }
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
            .child(if rail {
                div().px(px(8.)).pb(px(4.)).child(
                    rail_row(
                        "inst-src-select-all",
                        if inventory::SOURCES
                            .iter()
                            .all(|source| self.config.is_manager_enabled(source))
                        {
                            "Clear all sources".to_string()
                        } else {
                            "Select all sources".to_string()
                        },
                        false,
                        Icon::new(AssetIconName::SquareCheck)
                            .size(px(14.))
                            .text_color(theme::text_subtle())
                            .into_any_element(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_all_sources();
                        cx.notify();
                    })),
                )
            } else {
                div().px(px(8.)).pb(px(4.)).flex().child(
                    theme::button(
                        "inst-src-select-all",
                        if inventory::SOURCES
                            .iter()
                            .all(|source| self.config.is_manager_enabled(source))
                        {
                            "Clear all"
                        } else {
                            "Select all"
                        },
                        ButtonKind::Standard,
                    )
                    .flex_1()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_all_sources();
                        cx.notify();
                    })),
                )
            })
            .child(list)
            .child(self.render_sidebar_footer(
                vec![
                    sidebar_row_action(
                        "side-hunter",
                        AssetIconName::Crosshair,
                        "Hunter mode",
                        rail,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_hunter();
                        cx.notify();
                    }))
                    .into_any_element(),
                    sidebar_row_action("side-backups", AssetIconName::Archive, "Backups", rail)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_backups();
                            cx.notify();
                        }))
                        .into_any_element(),
                    sidebar_row_action(
                        "side-bundle-export",
                        AssetIconName::Download,
                        "Export bundle",
                        rail,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        let selected = this.selected_installed();
                        let items = if selected.is_empty() {
                            this.installed.clone()
                        } else {
                            selected
                        };
                        this.export_bundle(items, window, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
                ],
                true,
                rail,
                cx,
            ))
    }
}
