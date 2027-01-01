//! Hidden upgrades: hiding packages from Updates, skipping a version or a
//! major version, and restoring them later.

use super::table::{Column, table_head_scroll_area, table_virtual_scroll_area, virtual_table_body};
use super::{PergoApp, UpdatesExtra, plural};
use crate::ui::icons;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{app_icon, rail_row, source_color, source_icon, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::config::HiddenPackage;
use pergo_core::base::model::{InstalledItem, Package};
use pergo_core::base::util;
use pergo_core::sources::update_rules;
use std::rc::Rc;

const COLUMNS: [Column; 5] = [
    Column::Name,
    Column::Id,
    Column::Version,
    Column::Source,
    Column::Rule,
];

/// Width of the fixed Restore column at the right end of each row.
const ACTION_W: f32 = 84.0;

impl PergoApp {
    /// Number of upgrade rows not held by a saved rule or the age policy.
    pub(super) fn visible_upgrade_count(&self) -> usize {
        self.packages
            .iter()
            .filter(|p| self.is_upgrade_allowed(p))
            .count()
    }

    fn clear_row_selection(&mut self, pkg: &Package) {
        if let Some(row) = self
            .packages
            .iter_mut()
            .find(|p| p.source == pkg.source && p.id == pkg.id)
        {
            row.selected = false;
        }
    }

    fn apply_rule_change(&mut self, pkg: &Package) {
        self.config.save();
        self.bump_packages_generation();
        self.clear_row_selection(pkg);
        self.refresh_upgrade_status();
    }

    pub(super) fn hide_package(&mut self, pkg: &Package) {
        self.config.hide_package(pkg);
        self.apply_rule_change(pkg);
    }

    pub(super) fn skip_package_version(&mut self, pkg: &Package, version: &str) {
        if version.trim().is_empty() {
            return;
        }
        self.config.skip_version(pkg, version);
        self.apply_rule_change(pkg);
    }

    pub(super) fn skip_package_major(&mut self, pkg: &Package) {
        self.config.skip_major(pkg);
        self.apply_rule_change(pkg);
    }

    pub(super) fn restore_hidden(&mut self, source: &str, id: &str) {
        self.config.restore_package(source, id);
        self.config.save();
        self.bump_packages_generation();
        self.refresh_upgrade_status();
    }

    fn restore_all_hidden(&mut self) {
        self.config.hidden_packages.clear();
        self.config.save();
        self.bump_packages_generation();
        self.refresh_upgrade_status();
    }

    /// Indices into `config.hidden_packages` that match the filter, in the
    /// active sort order.
    pub(super) fn hidden_indices(&self) -> Vec<usize> {
        let f = self.filter_text.to_lowercase();
        let mut idxs: Vec<usize> = self
            .config
            .hidden_packages
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                f.is_empty()
                    || super::table::contains_ci(&p.name, &f)
                    || super::table::contains_ci(&p.id, &f)
                    || super::table::contains_ci(&p.source, &f)
                    || super::table::contains_ci(&update_rules::rule_label(p), &f)
                    || super::table::contains_ci(&self.hidden_installed_version(p), &f)
            })
            .map(|(i, _)| i)
            .collect();
        self.sort_view_indices(&mut idxs);
        idxs
    }

    /// Display text of one hidden-package field, for column autofit sampling.
    pub(super) fn hidden_column_text(&self, p: &HiddenPackage, col: Column) -> String {
        match col {
            Column::Name => p.name.clone(),
            Column::Id => p.id.clone(),
            Column::Version => {
                let version = self.hidden_installed_version(p);
                if version.trim().is_empty() {
                    "-".to_string()
                } else {
                    version
                }
            }
            Column::Source => p.source.clone(),
            Column::Rule => update_rules::rule_label(p),
            _ => String::new(),
        }
    }

    /// Currently installed version for a hidden entry: the live upgrade
    /// row's current version, else the matching Installed row's version.
    pub(super) fn hidden_installed_version(&self, p: &HiddenPackage) -> String {
        if let Some(row) = self
            .packages
            .iter()
            .find(|pkg| pkg.source == p.source && pkg.id == p.id)
            && !row.current.trim().is_empty()
        {
            return row.current.clone();
        }
        let same = |item: &InstalledItem| item.source == p.source && item.id == p.id;
        self.installed
            .iter()
            .chain(self.installed_raw.iter())
            .find(|item| same(item))
            .or_else(|| {
                self.installed
                    .iter()
                    .chain(self.installed_raw.iter())
                    .find(|item| {
                        item.id == p.id
                            || (!p.name.trim().is_empty()
                                && item.name.eq_ignore_ascii_case(&p.name))
                    })
            })
            .map_or_else(String::new, |item| item.version.clone())
    }

    /// Sidebar row that opens the hidden packages view.
    pub(super) fn render_hidden_sidebar_row(&self, rail: bool, cx: &mut Context<Self>) -> Div {
        let active = self.updates_extra == Some(UpdatesExtra::Hidden);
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
                        this.updates_extra = Some(UpdatesExtra::Hidden);
                        this.source_filter = None;
                        this.view_sort = None;
                        this.load_missing_icons();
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
                        this.updates_extra = Some(UpdatesExtra::Hidden);
                        this.source_filter = None;
                        this.view_sort = None;
                        this.load_missing_icons();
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
        let idxs = self.hidden_indices();
        let total = self.config.hidden_packages.len();
        let hint = "Right click a package in Updates and choose Skip version, Skip major versions, or Hide from updates.";
        let status = if self.filter_text.is_empty() {
            if total == 0 {
                format!("No hidden or skipped packages. {hint}")
            } else {
                format!(
                    "{total} hidden or skipped {}. They stay out of updates until restored.",
                    plural(total, "package", "packages")
                )
            }
        } else {
            format!(
                "{} of {total} hidden or skipped {} match the filter.",
                idxs.len(),
                plural(total, "package", "packages")
            )
        };
        let kind = if total > 0 {
            ButtonKind::Standard
        } else {
            ButtonKind::Disabled
        };
        let compact = self.toolbar_compact(980.0);
        let toolbar = div()
            .h(theme::H_CARD_HEAD)
            .flex_none()
            .flex()
            .items_center()
            .gap(if compact {
                theme::GAP_SM
            } else {
                theme::GAP_MD
            })
            .px(theme::CARD_PAD)
            .border_b_1()
            .border_color(theme::divider())
            .child(theme::type_card_heading(div()).flex_none().child("Hidden"))
            .child(
                truncated_text("hidden-status", status)
                    .flex_1()
                    .min_w_0()
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle()),
            )
            .child(self.filter_box_min(if compact { 64.0 } else { 120.0 }))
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
            )
            .child(self.render_table_columns_button(&COLUMNS, &[], "hidden", compact, cx));
        let default_keys: Vec<&'static str> = COLUMNS.iter().map(|col| col.key()).collect();
        let cols: Vec<Column> = self
            .config
            .visible_columns_for("hidden", &default_keys, &[])
            .iter()
            .filter_map(|key| Column::from_key(key))
            .collect();
        let widths = self.fitted_widths_extra(&cols, "hidden", ACTION_W);
        let table_width = self.table_width_for_extra(&cols, &widths, ACTION_W);
        let header = self.render_columns_header_plain(&cols, "hidden", ACTION_W, cx);
        let card = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(theme::R_CARD)
            .bg(theme::card())
            .border_1()
            .border_color(theme::card_border())
            .overflow_hidden()
            .child(toolbar);
        if idxs.is_empty() {
            let empty_list = div()
                .id("hidden-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.hidden_scroll.vertical)
                .px(px(8.))
                .py(theme::GAP_XS)
                .flex()
                .flex_col();
            let empty_list = if total == 0 {
                empty_list.child(crate::ui::widgets::empty_state(
                    IconName::EyeOff,
                    "No hidden or skipped packages",
                    hint,
                ))
            } else {
                empty_list.child(crate::ui::widgets::empty_state(
                    IconName::EyeOff,
                    "No hidden or skipped packages match the filter",
                    "Change the filter to see the other hidden or skipped packages.",
                ))
            };
            card.child(table_head_scroll_area(
                "hidden-table-head",
                &self.hidden_scroll,
                header,
            ))
            .child(empty_list)
        } else {
            let row_width = (table_width - 16.0).max(0.0);
            let cols = Rc::new(cols);
            let widths = Rc::new(widths);
            let body = virtual_table_body(
                cx,
                "hidden-rows",
                &self.hidden_scroll,
                row_width,
                idxs,
                move |app, i, cx| app.render_hidden_row(i, &cols, &widths, cx),
            );
            card.child(table_virtual_scroll_area(
                "hidden-table-scroll",
                &self.hidden_scroll,
                div()
                    .w(px(table_width))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(body),
            ))
        }
    }

    fn render_hidden_row(
        &self,
        i: usize,
        cols: &[Column],
        widths: &[f32],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(p) = self.config.hidden_packages.get(i) else {
            return Empty.into_any_element();
        };
        let source = p.source.clone();
        let id = p.id.clone();
        let dot = source_color(&p.source);
        let icon = self.icons.get(&icons::package_key_for(&p.source, &p.id));
        let version = {
            let version = self.hidden_installed_version(p);
            if version.trim().is_empty() {
                "-".to_string()
            } else {
                version
            }
        };
        let rule = update_rules::rule_label(p);
        let mut cells = div()
            .flex()
            .items_center()
            .gap(theme::COL_GAP)
            .w_full()
            .pl(theme::ROW_PAD_L)
            .pr(theme::ROW_PAD_R);
        for (col, width) in cols.iter().copied().zip(widths.iter().copied()) {
            let content = match col {
                Column::Name => div()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .min_w_0()
                    .child(app_icon(icon))
                    .child(
                        truncated_text(("hidden-name", i), p.name.clone())
                            .flex_1()
                            .min_w_0()
                            .text_size(rems(0.8125))
                            .text_color(theme::text()),
                    )
                    .into_any_element(),
                Column::Id => truncated_text(("hidden-id", i), p.id.clone())
                    .text_size(rems(0.8125))
                    .text_color(theme::text_muted())
                    .into_any_element(),
                Column::Version => truncated_text(("hidden-version", i), version.clone())
                    .text_size(rems(0.8125))
                    .text_color(theme::text_muted())
                    .into_any_element(),
                Column::Source => div()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .min_w_0()
                    .child(source_icon(&p.source))
                    .child(
                        truncated_text(("hidden-source", i), p.source.clone())
                            .flex_1()
                            .min_w_0()
                            .text_size(rems(0.8125))
                            .text_color(dot),
                    )
                    .into_any_element(),
                Column::Rule => truncated_text(("hidden-rule", i), rule.clone())
                    .text_size(rems(0.8125))
                    .text_color(theme::text_muted())
                    .into_any_element(),
                _ => Empty.into_any_element(),
            };
            cells = cells.child(div().w(px(width)).flex_none().min_w_0().child(content));
        }
        cells = cells.child(
            div()
                .w(px(ACTION_W))
                .flex_none()
                .flex()
                .justify_end()
                .child(
                    theme::button(("hidden-restore", i), "Restore", ButtonKind::Standard).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.restore_hidden(&source, &id);
                            cx.notify();
                        }),
                    ),
                ),
        );
        div()
            .id(("hidden-row", i))
            .w_full()
            .h(theme::H_ROW)
            .flex_none()
            .flex()
            .items_center()
            .rounded(theme::R_8)
            .hover(|s| s.bg(theme::wash()))
            .child(cells)
            .into_any_element()
    }
}
