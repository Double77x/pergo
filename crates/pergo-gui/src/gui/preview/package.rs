//! Updates package preview pane.

use super::super::PergoApp;
use super::super::package_options::saved_options_summary;
use super::{InfoRow, icon_tile, non_empty, raw_info_row, text_block};
use crate::ui::icons;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{icon_button, source_color, source_icon, toolbar_group, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::model::Package;
use pergo_core::messages::Mode;
use pergo_core::sources::release::info_key;

impl PergoApp {
    pub(super) fn render_package_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let shell = self.preview_shell();
        let selected: Vec<&Package> = self
            .active()
            .iter()
            .filter(|p| self.is_selected_update(p))
            .collect();
        let count = selected.len();
        if count == 0 {
            return shell.into_any_element();
        }
        let pos = self.preview_index.min(count - 1);
        let Some(pkg) = selected.get(pos) else {
            return shell.into_any_element();
        };
        if count > 1 {
            return shell
                .child(self.package_preview_body(pkg, cx))
                .child(Self::preview_pager(pos, count, cx))
                .into_any_element();
        }
        shell
            .child(self.package_preview_body(pkg, cx))
            .into_any_element()
    }

    fn package_preview_body(&self, pkg: &Package, cx: &mut Context<Self>) -> AnyElement {
        let key = info_key(&pkg.source, &pkg.id);
        let pending = self.info_pending.contains(&key);
        let info = self.package_info.get(&key);
        let dot = source_color(&pkg.source);
        let ready = self.mode == Mode::Ready;
        let pkg_action = pkg.clone();
        let pkg_hide = pkg.clone();
        let pkg_skip_version = pkg.clone();
        let pkg_skip_major = pkg.clone();
        let pkg_options = pkg.clone();
        let pkg_id = pkg.id.clone();
        let available = pkg.available.trim().to_string();
        let skip_version_tip = if available.is_empty() {
            "Skip this version".to_string()
        } else {
            format!("Skip version {available}")
        };
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme::GAP_SM)
            .child(
                theme::button(
                    "preview-update",
                    if ready { "Update" } else { "Queue update" },
                    if ready {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Standard
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.update_one(pkg_action.clone(), cx);
                    cx.notify();
                })),
            )
            .child(toolbar_group(vec![
                icon_button("preview-copy-id", IconName::Copy, "Copy ID", true)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_to_clipboard(pkg_id.clone(), "ID", cx);
                    }))
                    .into_any_element(),
                icon_button(
                    "preview-skip-version",
                    AssetIconName::SkipForward,
                    skip_version_tip,
                    ready && !available.is_empty(),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.mode == Mode::Ready {
                        this.skip_package_version(&pkg_skip_version, &available);
                        cx.notify();
                    }
                }))
                .into_any_element(),
                icon_button(
                    "preview-skip-major",
                    AssetIconName::ChevronsUp,
                    "Skip major versions",
                    ready,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.mode == Mode::Ready {
                        this.skip_package_major(&pkg_skip_major);
                        cx.notify();
                    }
                }))
                .into_any_element(),
                icon_button("preview-options", IconName::Info, "Update options", true)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let pkg = pkg_options.clone();
                        this.open_package_options(
                            pkg.name.clone(),
                            pkg.source.clone(),
                            pkg.id.clone(),
                            window,
                            cx,
                        );
                    }))
                    .into_any_element(),
                icon_button("preview-hide", IconName::EyeOff, "Hide from updates", ready)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.mode == Mode::Ready {
                            this.hide_package(&pkg_hide);
                            cx.notify();
                        }
                    }))
                    .into_any_element(),
            ]));
        let subtitle = div()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .min_w_0()
            .child(source_icon(&pkg.source))
            .child(
                div()
                    .flex_none()
                    .text_size(theme::FS_12)
                    .text_color(dot)
                    .child(pkg.source.clone()),
            )
            .child(
                truncated_text("preview-id", pkg.id.clone())
                    .flex_1()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_subtle()),
            );
        let icon = self.icons.get(&icons::package_key(pkg));
        let header = div()
            .flex()
            .items_start()
            .gap(theme::GAP_MD)
            .child(icon_tile(icon, &pkg.source))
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
                            .child(pkg.name.clone()),
                    )
                    .child(subtitle),
            );
        let released = self.release_cell_text(pkg, true);
        let released_row = if pending {
            InfoRow::plain(IconName::Info, "Released", "Loading details…")
        } else if released == "—" {
            InfoRow::plain(IconName::Info, "Released", "—")
        } else {
            InfoRow::copy(IconName::Info, "Released", released)
        };
        let mut rows = vec![
            InfoRow::copy(IconName::Inbox, "Source", pkg.source.clone()),
            InfoRow::copy(IconName::FileText, "Package ID", pkg.id.clone()),
            raw_info_row(IconName::HardDrive, "Installed", &pkg.current, false),
            raw_info_row(IconName::ArrowUp, "Available", &pkg.available, false),
            released_row,
        ];
        if let Some(info) = info {
            if let Some(message) = info.deprecated.as_deref().and_then(non_empty) {
                rows.push(InfoRow::plain(
                    IconName::Info,
                    "Deprecated",
                    message.to_string(),
                ));
            } else if info.yanked {
                rows.push(InfoRow::plain(
                    IconName::Info,
                    "Yanked",
                    "This version was yanked by the registry",
                ));
            }
        }
        if let Some(summary) =
            saved_options_summary(self.config.package_options_for(&pkg.source, &pkg.id))
        {
            rows.push(InfoRow::plain(IconName::Info, "Options", summary));
        }
        if let Some(publisher) = info
            .and_then(|i| i.publisher.as_deref())
            .and_then(non_empty)
        {
            rows.push(InfoRow::copy(
                IconName::Info,
                "Publisher",
                publisher.to_string(),
            ));
        }
        if let Some(homepage) = info.and_then(|i| i.homepage.as_deref()).and_then(non_empty) {
            rows.push(InfoRow::copy(
                IconName::FolderOpen,
                "Website",
                homepage.to_string(),
            ));
        }
        let mut body = div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(header)
            .child(actions)
            .child(Self::info_block(rows, cx));
        if let Some(description) = info
            .and_then(|i| i.description.as_deref())
            .and_then(non_empty)
        {
            body = body.child(text_block("Description", description.to_string()));
        } else if pending {
            body = body.child(theme::type_caption(div()).child("Loading details…"));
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
