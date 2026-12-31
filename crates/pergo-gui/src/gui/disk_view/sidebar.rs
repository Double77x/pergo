//! Disk usage sidebar: Location rows (profile and drives), the
//! category legend with totals, Worth a look findings, the marked
//! summary and the volume free-space meter. Modelled on the Caches
//! sidebar (section labels, 30 px rows, right-aligned counts, rail
//! form in `widgets::rail_row`).

use super::PergoApp;
use super::canvas::{age_fill, category_fill};
use super::default_root;
use super::same_root;
use crate::ui::theme;
use crate::ui::widgets::{rail_row, section_label, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::Icon;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::cleanup::disk_usage::{AgeBand, Category};
use std::path::PathBuf;

impl PergoApp {
    pub(in crate::gui) fn render_disk_sidebar(
        &self,
        width: f32,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = div()
            .id("disk-side-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .px(theme::GAP_SM)
            .py(theme::GAP_SM);

        if !rail {
            list = list.child(
                div()
                    .px(theme::GAP_SM)
                    .pt(theme::GAP_XS)
                    .child(section_label("Location")),
            );
        }
        // Free-space bar geometry for the active Location row: the
        // meter lives inside that entry, not in a second Disk section
        // repeating the same drive facts.
        let meter_bar: Option<(f32, f32, f32)> = if rail {
            None
        } else {
            self.disk.meter.as_ref().map(|(_, total, free)| {
                let inner = (width - 32.0).max(40.0);
                let used_frac = if *total > 0 {
                    (*total - *free) as f32 / *total as f32
                } else {
                    0.0
                };
                let used_w = inner * used_frac.clamp(0.0, 1.0);
                let marked_bytes = self
                    .disk
                    .tree
                    .as_ref()
                    .map_or(0, |tree| self.disk.marked_bytes(tree));
                let marked_w = if *total > 0 {
                    inner * (marked_bytes as f32 / *total as f32).min(1.0 - used_frac.max(0.0))
                } else {
                    0.0
                };
                (inner, used_w, marked_w.max(0.0))
            })
        };
        let profile = default_root();
        list = list.child(self.disk_location_row(
            "profile",
            "Profile".to_string(),
            String::new(),
            &profile,
            rail,
            meter_bar,
            cx,
        ));
        for drive in &self.disk.drives {
            let label = drive.root.trim_end_matches('\\').to_string();
            let count = format!("{} free", util::format_bytes(drive.free_bytes));
            let root = PathBuf::from(&drive.root);
            list = list.child(self.disk_location_row(
                &format!("drive-{}", label.trim_end_matches(':')),
                label,
                count,
                &root,
                rail,
                meter_bar,
                cx,
            ));
        }

        if !rail {
            if self.config.disk_age_mode {
                if !self.disk.age_totals.is_empty() {
                    list = list.child(
                        div()
                            .px(theme::GAP_SM)
                            .pt(theme::GAP_SM)
                            .child(section_label("Age")),
                    );
                    for (index, (band, bytes)) in self.disk.age_totals.iter().enumerate() {
                        list = list.child(Self::disk_age_legend_row(index, *band, *bytes));
                    }
                }
            } else if !self.disk.category_totals.is_empty() {
                list = list.child(
                    div()
                        .px(theme::GAP_SM)
                        .pt(theme::GAP_SM)
                        .child(section_label("Legend")),
                );
                for (index, (category, bytes)) in self.disk.category_totals.iter().enumerate() {
                    let active = self.disk.category_filter == Some(*category);
                    list = list.child(Self::disk_legend_row(index, *category, *bytes, active, cx));
                }
                if self.disk.reclaimable_bytes > 0 {
                    let reclaim_active = self.disk.reclaim_only;
                    list = list.child(
                        div()
                            .id("disk-legend-reclaimable")
                            .h(px(30.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(theme::GAP_SM)
                            .px(theme::GAP_SM)
                            .rounded(theme::R_8)
                            .cursor_pointer()
                            .when(reclaim_active, |style| style.bg(theme::list_selection()))
                            .hover(move |style| {
                                style.bg(if reclaim_active {
                                    theme::list_selection()
                                } else {
                                    theme::wash()
                                })
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.disk_toggle_reclaim(cx);
                            }))
                            .child(
                                div()
                                    .w(rems(0.75))
                                    .h(rems(0.75))
                                    .flex_none()
                                    .rounded(theme::R_4)
                                    .bg(theme::wash_strong())
                                    .border_1()
                                    .border_color(theme::line_strong()),
                            )
                            .child(
                                truncated_text("disk-legend-reclaimable-label", "Recyclable")
                                    .flex_1()
                                    .text_size(rems(0.8125))
                                    .when(reclaim_active, |text| {
                                        text.font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .text_color(if reclaim_active {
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
                                    .child(util::format_bytes(self.disk.reclaimable_bytes)),
                            ),
                    );
                }
            }

            if !self.disk.findings.is_empty() {
                list = list.child(
                    div()
                        .px(theme::GAP_SM)
                        .pt(theme::GAP_SM)
                        .child(section_label("Worth a look")),
                );
                let tree = self.disk.tree.clone();
                for finding in &self.disk.findings {
                    // Name only: the reason and path read in the
                    // details pane after the jump, not truncated here.
                    let name = tree
                        .as_ref()
                        .map_or_else(String::new, |tree| tree.name(finding.node).to_string());
                    let node = finding.node;
                    let label = name;
                    list = list.child(
                        div()
                            .id(("disk-finding", node))
                            .h(px(30.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(theme::GAP_SM)
                            .px(theme::GAP_SM)
                            .rounded(theme::R_8)
                            .cursor_pointer()
                            .hover(|style| style.bg(theme::wash()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.disk_jump_to(node, cx);
                            }))
                            .child(
                                truncated_text(("disk-finding-name", node), label)
                                    .flex_1()
                                    .text_size(rems(0.8125))
                                    .text_color(theme::text_muted()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(rems(0.75))
                                    .text_color(theme::text_subtle())
                                    .child(util::format_bytes(finding.bytes)),
                            ),
                    );
                }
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
            .child(Self::sidebar_header("Disk usage", rail, cx))
            .child(list)
            .child(Self::render_sidebar_footer(Vec::new(), true, rail, cx))
    }

    #[allow(clippy::too_many_arguments)]
    fn disk_location_row(
        &self,
        id: &str,
        label: String,
        count: String,
        root: &std::path::Path,
        rail: bool,
        meter_bar: Option<(f32, f32, f32)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = same_root(&self.disk.root, root);
        let root = root.to_path_buf();
        if rail {
            let tip = if count.is_empty() {
                label.clone()
            } else {
                format!("{label} · {count}")
            };
            return rail_row(
                SharedString::from(format!("disk-side-{id}")),
                tip,
                active,
                Icon::new(AssetIconName::HardDrive)
                    .size(px(14.))
                    .flex_none()
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::text_subtle()
                    })
                    .into_any_element(),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_disk_usage(root.clone(), cx);
            }))
            .into_any_element();
        }
        let label_id = SharedString::from(format!("disk-side-label-{id}"));
        let row = div()
            .id(SharedString::from(format!("disk-side-{id}")))
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::GAP_SM)
            .rounded(theme::R_8)
            .cursor_pointer()
            .when(active, |style| style.bg(theme::list_selection()))
            .hover(move |style| {
                style.bg(if active {
                    theme::list_selection()
                } else {
                    theme::wash()
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_disk_usage(root.clone(), cx);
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
                    .child(count),
            );
        // The active root carries its volume bar inside the same
        // entry: used portion in the signal colour, the marked slice
        // in danger at its end. No second Disk section repeating the
        // drive facts the row above already shows.
        if active && let Some((inner, used_w, marked_w)) = meter_bar {
            return div()
                .flex_none()
                .flex()
                .flex_col()
                .child(row)
                .child(
                    div()
                        .mx(theme::GAP_SM)
                        .mb(theme::GAP_SM)
                        .relative()
                        .w(px(inner))
                        .h(theme::GAP_XS)
                        .rounded(theme::R_4)
                        .bg(theme::wash_strong())
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .w(px(used_w))
                                .h_full()
                                .rounded(theme::R_4)
                                .bg(theme::signal()),
                        )
                        .child(
                            div()
                                .absolute()
                                .left(px(used_w))
                                .top_0()
                                .w(px(marked_w))
                                .h_full()
                                .bg(theme::danger()),
                        ),
                )
                .into_any_element();
        }
        row.into_any_element()
    }

    /// Read-only age band row: swarm colour and allocated bytes in
    /// the band. Not clickable because Age mode has no isolation
    /// filter; switching back to Category restores its legend.
    fn disk_age_legend_row(index: usize, band: AgeBand, bytes: u64) -> Stateful<Div> {
        div()
            .id(("disk-age-row", index))
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::GAP_SM)
            .child(
                div()
                    .w(rems(0.75))
                    .h(rems(0.75))
                    .flex_none()
                    .rounded(theme::R_4)
                    .bg(age_fill(band, 0)),
            )
            .child(
                truncated_text(("disk-age-legend", index), band.label())
                    .flex_1()
                    .text_size(rems(0.8125))
                    .text_color(theme::text_muted()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child(util::format_bytes(bytes)),
            )
    }

    fn disk_legend_row(
        index: usize,
        category: Category,
        bytes: u64,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("disk-legend-row", index))
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::GAP_SM)
            .rounded(theme::R_8)
            .cursor_pointer()
            .when(active, |style| style.bg(theme::list_selection()))
            .hover(move |style| {
                style.bg(if active {
                    theme::list_selection()
                } else {
                    theme::wash()
                })
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.disk_toggle_category(category, cx);
            }))
            .child(
                div()
                    .w(rems(0.75))
                    .h(rems(0.75))
                    .flex_none()
                    .rounded(theme::R_4)
                    .bg(category_fill(category, 0)),
            )
            .child(
                truncated_text(("disk-legend", index), category.label())
                    .flex_1()
                    .text_size(rems(0.8125))
                    .when(active, |text| text.font_weight(FontWeight::SEMIBOLD))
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
                    .child(util::format_bytes(bytes)),
            )
    }
}
