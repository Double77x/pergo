//! Hidden upgrades: hiding packages from Updates and restoring them later.

use super::{PergoApp, plural};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{column_label, rail_row, source_color, source_icon, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::config::HiddenPackage;
use pergo_core::base::model::Package;
use pergo_core::base::util;

impl PergoApp {
    /// Number of upgrade rows not hidden by the user or the age policy.
    pub(super) fn visible_upgrade_count(&self) -> usize {
        self.packages
            .iter()
            .filter(|p| self.is_upgrade_allowed(p))
            .count()
    }

    pub(super) fn hide_package(&mut self, pkg: &Package) {
        self.config.hide_package(pkg);
        self.config.save();
        self.bump_packages_generation();
        if let Some(row) = self
            .packages
            .iter_mut()
            .find(|p| p.source == pkg.source && p.id == pkg.id)
        {
            row.selected = false;
        }
        self.refresh_upgrade_status();
    }

    pub(super) fn restore_hidden(&mut self, source: &str, id: &str) {
        self.config.restore_package(source, id);
        self.config.save();
        self.bump_packages_generation();
    }

    fn restore_all_hidden(&mut self) {
        self.config.hidden_packages.clear();
        self.config.save();
        self.bump_packages_generation();
    }

    fn filtered_hidden(&self) -> Vec<HiddenPackage> {
        let f = self.filter_text.to_lowercase();
        self.config
            .hidden_packages
            .iter()
            .filter(|p| {
                f.is_empty()
                    || super::table::contains_ci(&p.name, &f)
                    || super::table::contains_ci(&p.id, &f)
                    || super::table::contains_ci(&p.source, &f)
            })
            .cloned()
            .collect()
    }

    /// Sidebar row that opens the hidden packages view.
    pub(super) fn render_hidden_sidebar_row(&self, rail: bool, cx: &mut Context<Self>) -> Div {
        let active = self.hidden_view;
        let count = self.config.hidden_packages.len();
        if rail {
            return div()
                .flex_none()
                .px(px(8.))
                .pt(px(4.))
                .pb(px(4.))
                .border_t_1()
                .border_color(theme::divider())
                .child(
                    rail_row(
                        "src-hidden",
                        format!("Hidden · {}", util::format_count(count)),
                        active,
                        Icon::new(IconName::EyeOff)
                            .size(px(14.))
                            .text_color(if active {
                                theme::signal()
                            } else {
                                theme::text_subtle()
                            })
                            .into_any_element(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.hidden_view = true;
                        this.source_filter = None;
                        cx.notify();
                    })),
                );
        }
        div()
            .flex_none()
            .px(px(8.))
            .pt(px(4.))
            .pb(px(4.))
            .border_t_1()
            .border_color(theme::divider())
            .child(
                div()
                    .id("src-hidden")
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .when(active, |s| s.bg(theme::list_selection()))
                    .hover(|s| {
                        s.bg(if active {
                            theme::list_selection()
                        } else {
                            theme::wash()
                        })
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.hidden_view = true;
                        this.source_filter = None;
                        cx.notify();
                    }))
                    .child(
                        Icon::new(IconName::EyeOff)
                            .size(px(14.))
                            .text_color(if active {
                                theme::signal()
                            } else {
                                theme::text_subtle()
                            }),
                    )
                    .child(
                        truncated_text("src-hidden-label", "Hidden")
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
                    ),
            )
    }

    /// Main card shown while the hidden packages view is active.
    pub(super) fn render_hidden_card(&self, cx: &mut Context<Self>) -> Div {
        let entries = self.filtered_hidden();
        let total = self.config.hidden_packages.len();
        let status = if self.filter_text.is_empty() {
            if total == 0 {
                "No hidden packages. Right click a package in Updates and choose Hide from updates."
                    .to_string()
            } else {
                format!(
                    "{total} hidden {}. They stay out of updates until restored.",
                    plural(total, "package", "packages")
                )
            }
        } else {
            format!(
                "{} of {total} hidden {} match the filter.",
                entries.len(),
                plural(total, "package", "packages")
            )
        };
        let kind = if total > 0 {
            ButtonKind::Standard
        } else {
            ButtonKind::Disabled
        };
        let toolbar = div()
            .h(theme::H_CARD_HEAD)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_MD)
            .px(theme::CARD_PAD)
            .border_b_1()
            .border_color(theme::divider())
            .child(theme::type_card_heading(div()).flex_none().child("Hidden"))
            .child(
                truncated_text("hidden-status", status)
                    .flex_1()
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle()),
            )
            .child(self.filter_box())
            .child(
                theme::button_with_icon(
                    "hidden-restore-all",
                    AssetIconName::ArchiveRestore,
                    "Restore all",
                    kind,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.config.hidden_packages.is_empty() {
                        this.restore_all_hidden();
                        cx.notify();
                    }
                })),
            );
        let header = div()
            .h(theme::H_TABLE_HEAD)
            .flex_none()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(theme::line())
            .px(px(8.))
            .child(
                div()
                    .h_full()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(theme::COL_GAP)
                    .pl(theme::ROW_PAD_L)
                    .pr(theme::ROW_PAD_R)
                    .child(column_label("Name").flex_1())
                    .child(column_label("ID").flex_1())
                    .child(column_label("Source").w(px(72.)).flex_none())
                    .child(div().w(px(84.)).flex_none()),
            );
        let mut list = div()
            .id("hidden-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px(px(8.))
            .py(theme::GAP_XS)
            .flex()
            .flex_col()
            .gap(theme::ROW_GAP);
        if entries.is_empty() {
            let msg = if total == 0 {
                "No hidden packages."
            } else {
                "No hidden packages match the filter."
            };
            list = list.child(crate::ui::widgets::empty_state(
                IconName::EyeOff,
                if total == 0 {
                    "No hidden packages"
                } else {
                    msg
                },
                if total == 0 {
                    "Right click a package in Updates and choose Hide from updates."
                } else {
                    "Change the filter to see the other hidden packages."
                },
            ));
        } else {
            for (idx, p) in entries.iter().enumerate() {
                let source = p.source.clone();
                let id = p.id.clone();
                let dot = source_color(&p.source);
                list = list.child(
                    div()
                        .id(("hidden-row", idx))
                        .h(theme::H_ROW)
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(theme::COL_GAP)
                        .pl(theme::ROW_PAD_L)
                        .pr(theme::ROW_PAD_R)
                        .rounded(theme::R_8)
                        .hover(|s| s.bg(theme::wash()))
                        .child(
                            truncated_text(("hidden-name", idx), p.name.clone())
                                .flex_1()
                                .text_size(rems(0.8125))
                                .text_color(theme::text()),
                        )
                        .child(
                            truncated_text(("hidden-id", idx), p.id.clone())
                                .flex_1()
                                .text_size(rems(0.8125))
                                .text_color(theme::text_muted()),
                        )
                        .child(
                            div()
                                .w(px(72.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .gap(theme::GAP_SM)
                                .child(source_icon(&p.source))
                                .child(
                                    truncated_text(("hidden-source", idx), p.source.clone())
                                        .flex_1()
                                        .text_size(rems(0.8125))
                                        .text_color(dot),
                                ),
                        )
                        .child(
                            div().w(px(84.)).flex_none().flex().justify_end().child(
                                theme::button(
                                    ("hidden-restore", idx),
                                    "Restore",
                                    ButtonKind::Standard,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.restore_hidden(&source, &id);
                                        cx.notify();
                                    },
                                )),
                            ),
                        ),
                );
            }
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(theme::R_CARD)
            .bg(theme::card())
            .border_1()
            .border_color(theme::card_border())
            .overflow_hidden()
            .child(toolbar)
            .child(header)
            .child(list)
    }
}
