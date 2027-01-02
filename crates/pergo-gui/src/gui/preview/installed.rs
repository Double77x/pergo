//! Installed item preview pane.

use super::super::PergoApp;
use super::super::installed::source_label;
use super::super::package_options::saved_options_summary;
use super::{InfoRow, icon_tile, non_empty, text_block};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{icon_button, source_color, source_icon, toolbar_group, truncated_text};
use gpui_kit::component::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::model::InstalledItem;
use pergo_core::base::util;

impl PergoApp {
    pub(super) fn render_installed_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let shell = self.preview_shell();
        let selected: Vec<&InstalledItem> = self
            .installed
            .iter()
            .filter(|item| item.selected && self.installed_visible(item))
            .collect();
        let count = selected.len();
        if count == 0 {
            return shell.into_any_element();
        }
        let pos = self.preview_index.min(count - 1);
        let Some(item) = selected.get(pos) else {
            return shell.into_any_element();
        };
        if count > 1 {
            return shell
                .child(self.installed_preview_body(item, cx))
                .child(Self::preview_pager(pos, count, cx))
                .into_any_element();
        }
        shell
            .child(self.installed_preview_body(item, cx))
            .into_any_element()
    }

    fn installed_preview_body(&self, item: &InstalledItem, cx: &mut Context<Self>) -> AnyElement {
        let dot = source_color(&item.source);
        let ready = !self.is_busy() && !self.installed_scanning;
        let mut icon_actions: Vec<AnyElement> = Vec::new();
        let target = item.clone();
        icon_actions.push(
            icon_button(
                "preview-open-location",
                IconName::FolderOpen,
                "Open location",
                true,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_installed_location(&target);
                cx.notify();
            }))
            .into_any_element(),
        );
        let copy_id = item.id.clone();
        icon_actions.push(
            icon_button("preview-copy-id", IconName::Copy, "Copy ID", true)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_to_clipboard(copy_id.clone(), "ID", cx);
                }))
                .into_any_element(),
        );
        let options_name = item.name.clone();
        let options_source = item.source.clone();
        let options_id = item.id.clone();
        icon_actions.push(
            icon_button("preview-options", IconName::Info, "Uninstall options", true)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_uninstall_options(
                        options_name.clone(),
                        options_source.clone(),
                        options_id.clone(),
                        window,
                        cx,
                    );
                }))
                .into_any_element(),
        );
        let repairable =
            pergo_core::sources::programs::repair_command(&item.to_program()).is_some();
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme::GAP_SM)
            .child({
                let target = item.clone();
                theme::button(
                    "preview-uninstall",
                    "Uninstall",
                    // Queues behind a running job or scan, like the
                    // toolbar button.
                    if ready {
                        ButtonKind::Danger
                    } else {
                        ButtonKind::Standard
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.request_uninstall_installed(vec![target.clone()], cx);
                }))
            })
            .child({
                let target = item.clone();
                theme::button(
                    "preview-leftovers",
                    "Scan leftovers",
                    if self.leftovers.scanning {
                        ButtonKind::Disabled
                    } else {
                        ButtonKind::Standard
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.scan_leftovers_for(std::slice::from_ref(&target), cx);
                }))
            })
            .when(repairable, |d| {
                let target = item.clone();
                d.child(
                    theme::button("preview-repair", "Repair", ButtonKind::Standard).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.request_repair_installed(vec![target.clone()], cx);
                        }),
                    ),
                )
            })
            .child(toolbar_group(icon_actions));
        let subtitle = div()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .min_w_0()
            .child(source_icon(&item.source))
            .child(
                div()
                    .flex_none()
                    .text_size(theme::FS_12)
                    .text_color(dot)
                    .child(item.source.clone()),
            )
            .child(
                truncated_text("preview-id", item.id.clone())
                    .flex_1()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_subtle()),
            );
        let icon_key = if item.icon_key.is_empty() {
            format!("{}|{}", item.source, item.id)
        } else {
            item.icon_key.clone()
        };
        let icon = self.icons.get(&icon_key);
        let header = div()
            .flex()
            .items_start()
            .gap(theme::GAP_MD)
            .child(icon_tile(icon, &item.source))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme::GAP_XS)
                    .child(
                        div()
                            .text_size(theme::FS_15)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(item.name.clone()),
                    )
                    .child(subtitle),
            );
        let mut rows = vec![InfoRow::plain(
            IconName::Inbox,
            "Source",
            source_label(&item.source),
        )];
        if let Some(publisher) = non_empty(&item.publisher) {
            rows.push(InfoRow::copy(
                IconName::Info,
                "Publisher",
                publisher.to_string(),
            ));
        }
        if let Some(version) = non_empty(&item.version) {
            rows.push(InfoRow::copy(
                IconName::FileText,
                "Version",
                version.to_string(),
            ));
        }
        if item.size_kb > 0 {
            rows.push(InfoRow::copy(
                IconName::HardDrive,
                "Size",
                util::format_bytes(item.size_kb * 1024),
            ));
        } else if self
            .size_in_flight
            .contains(&(item.source.clone(), item.id.clone()))
        {
            rows.push(InfoRow::copy(IconName::HardDrive, "Size", "…".to_string()));
        }
        let install_date = util::date_label(&item.install_date);
        if !install_date.is_empty() {
            rows.push(InfoRow::copy(IconName::Info, "Installed", install_date));
        }
        if let Some(location) = non_empty(&item.install_location) {
            rows.push(InfoRow::copy(
                IconName::FolderOpen,
                "Location",
                location.to_string(),
            ));
        }
        if let Some(website) = non_empty(&item.website) {
            rows.push(InfoRow::copy(
                IconName::FolderOpen,
                "Website",
                website.to_string(),
            ));
        }
        if let Some(uninstall) = non_empty(&item.uninstall_command) {
            rows.push(InfoRow::copy(
                IconName::FileText,
                "Uninstall",
                uninstall.to_string(),
            ));
        }
        if let Some(key) = non_empty(&item.registry_key) {
            rows.push(InfoRow::copy(
                IconName::FileText,
                "Registry key",
                key.to_string(),
            ));
        }
        if let Some(summary) =
            saved_options_summary(self.config.package_options_for(&item.source, &item.id))
        {
            rows.push(InfoRow::plain(IconName::Info, "Options", summary));
        }
        let mut body = div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(header)
            .child(actions)
            .child(Self::info_block(rows, cx));
        if let Some(comment) = non_empty(&item.comment) {
            body = body.child(text_block("Comment", comment.to_string()));
        }
        div()
            .id("preview-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(div().p(theme::CARD_PAD).child(body))
            .into_any_element()
    }
}
