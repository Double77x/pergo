//! Settings Uninstalled page: programs removed through Pergo, with leftover
//! scan and history cleanup actions.

use super::super::installed::source_label;
use super::{Modal, PergoApp, section};
use crate::ui::icons;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{app_icon, icon_button, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::sources::cache::{self, UninstallRecord};

impl PergoApp {
    fn filtered_uninstalled(&self) -> Vec<UninstallRecord> {
        let query = self.uninstalled_query.trim().to_lowercase();
        if query.is_empty() {
            return self.uninstalled.clone();
        }
        self.uninstalled
            .iter()
            .filter(|record| {
                let item = &record.item;
                super::super::table::contains_ci(&item.name, &query)
                    || super::super::table::contains_ci(&item.id, &query)
                    || super::super::table::contains_ci(&item.publisher, &query)
                    || super::super::table::contains_ci(&item.source, &query)
                    || super::super::table::contains_ci(&source_label(&item.source), &query)
            })
            .cloned()
            .collect()
    }

    fn remove_uninstalled_record(&mut self, source: &str, id: &str) {
        self.uninstalled = cache::remove_uninstalled(source, id);
    }

    pub(super) fn render_settings_uninstalled(&self, cx: &mut Context<Self>) -> Div {
        let total = self.uninstalled.len();
        let entries = self.filtered_uninstalled();
        let scan_kind = if total == 0 {
            ButtonKind::Disabled
        } else {
            ButtonKind::Standard
        };
        let clear_kind = if total == 0 {
            ButtonKind::Disabled
        } else {
            ButtonKind::Danger
        };
        let toolbar = div()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .child(crate::ui::widgets::search_field(
                &self.uninstalled_filter,
                64.0,
                !self.uninstalled_query.is_empty(),
                None,
            ))
            .child(
                theme::button_with_icon(
                    "uninstalled-scan-all",
                    AssetIconName::Search,
                    "Scan all leftovers",
                    scan_kind,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.uninstalled.is_empty() {
                        let records = this.uninstalled.clone();
                        this.scan_leftovers_for_uninstalled(&records, cx);
                    }
                })),
            )
            .child(
                theme::button_with_icon(
                    "uninstalled-clear",
                    AssetIconName::Trash,
                    "Clear list",
                    clear_kind,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.uninstalled.is_empty() {
                        return;
                    }
                    this.modal = Some(Modal::ClearUninstalls);
                    cx.notify();
                })),
            );
        let mut rows: Vec<AnyElement> = Vec::new();
        if total == 0 {
            rows.push(
                div()
                    .h(px(200.))
                    .flex()
                    .child(crate::ui::widgets::empty_state(
                        AssetIconName::ArchiveRestore,
                        "No uninstalled programs",
                        "Programs you uninstall with Pergo stay here for leftover scans.",
                    ))
                    .into_any_element(),
            );
        } else if entries.is_empty() {
            rows.push(
                div()
                    .h(px(200.))
                    .flex()
                    .child(crate::ui::widgets::empty_state(
                        AssetIconName::Search,
                        "No matching programs",
                        "Change the filter to see other uninstalled programs.",
                    ))
                    .into_any_element(),
            );
        } else {
            let last = entries.len() - 1;
            for (idx, record) in entries.iter().enumerate() {
                let item = &record.item;
                let source = item.source.clone();
                let id = item.id.clone();
                let click_record = record.clone();
                let scan_record = record.clone();
                let icon = self.icons.get(&icons::item_key(item));
                let meta = format!(
                    "{} · {}",
                    source_label(&item.source),
                    util::epoch_date_label(record.uninstalled_at)
                );
                rows.push(
                    div()
                        .id(("uninstalled-row", idx))
                        .h(theme::H_ROW_TALL)
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(theme::GAP_SM)
                        .px(theme::LIST_ROW_PAD)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::wash_strong()))
                        .when(idx < last, |s| s.border_b_1().border_color(theme::line()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.scan_leftovers_for_uninstalled(
                                std::slice::from_ref(&click_record),
                                cx,
                            );
                        }))
                        .child(app_icon(icon))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(theme::GAP_XS)
                                .child(
                                    truncated_text(("uninstalled-name", idx), item.name.clone())
                                        .line_height(rems(1.125))
                                        .text_size(rems(0.8125))
                                        .text_color(theme::text()),
                                )
                                .child(
                                    truncated_text(("uninstalled-meta", idx), meta)
                                        .line_height(rems(1.125))
                                        .text_size(rems(0.75))
                                        .text_color(theme::text_subtle()),
                                ),
                        )
                        .child(
                            theme::button_with_icon(
                                ("uninstalled-scan", idx),
                                AssetIconName::Search,
                                "Scan leftovers",
                                ButtonKind::Standard,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.scan_leftovers_for_uninstalled(
                                        std::slice::from_ref(&scan_record),
                                        cx,
                                    );
                                },
                            )),
                        )
                        .child(
                            icon_button(
                                ("uninstalled-remove", idx),
                                AssetIconName::X,
                                "Remove from list",
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.remove_uninstalled_record(&source, &id);
                                    cx.notify();
                                },
                            )),
                        )
                        .into_any_element(),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(
                div()
                    .text_size(rems(0.8125))
                    .text_color(theme::text_muted())
                    .child(
                        "Programs you uninstall with Pergo stay here. Scan for leftovers if you skipped cleanup.",
                    ),
            )
            .child(toolbar)
            .child(section("Recent uninstalls", rows))
    }
}
