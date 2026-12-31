//! Caches preview pane: package manager cache rows and junk groups.

use super::super::PergoApp;
use super::super::caches::CacheRowKey;
use super::{InfoRow, icon_tile, non_empty, source_tile, text_block};
use crate::ui::icons;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{icon_button, source_color, source_icon, toolbar_group, truncated_text};
use gpui_kit::component::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::managers;
use std::path::PathBuf;

/// Display data shared by package cache and junk preview bodies.
struct CachePreview {
    source: String,
    name: String,
    kind: String,
    detail: String,
    rows: Vec<InfoRow>,
    description: Option<(&'static str, String)>,
    command: Option<String>,
    open_path: Option<PathBuf>,
    copy_path: Option<String>,
    clear_label: &'static str,
}

impl PergoApp {
    pub(super) fn render_cache_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let shell = self.preview_shell();
        let selected = self.selected_cache_rows();
        let count = selected.len();
        if count == 0 {
            return shell.into_any_element();
        }
        let pos = self.preview_index.min(count - 1);
        let Some(key) = selected.get(pos) else {
            return shell.into_any_element();
        };
        if count > 1 {
            return shell
                .child(self.cache_preview_body(key, cx))
                .child(Self::preview_pager(pos, count, cx))
                .into_any_element();
        }
        shell
            .child(self.cache_preview_body(key, cx))
            .into_any_element()
    }

    fn cache_preview_body(&self, key: &CacheRowKey, cx: &mut Context<Self>) -> AnyElement {
        let image = match key {
            CacheRowKey::Junk(i) => self
                .junk
                .get(*i)
                .and_then(|g| self.icons.get(&icons::junk_key(g))),
            CacheRowKey::Manager(_) => None,
        };
        let Some(data) = self.cache_preview_data(key) else {
            return Empty.into_any_element();
        };
        let ready = !self.is_busy();
        let clear_target = key.clone();
        let name_text = data.name.clone();
        let mut icon_actions: Vec<AnyElement> = Vec::new();
        icon_actions.push(
            theme::button_with_icon(
                "preview-copy-name",
                IconName::Copy,
                "Name",
                ButtonKind::Quiet,
            )
            .tooltip(|window, cx| Tooltip::new("Copy name").build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.copy_to_clipboard(name_text.clone(), "Name", cx);
            }))
            .into_any_element(),
        );
        if let Some(command) = data.command.clone() {
            icon_actions.push(
                theme::button_with_icon(
                    "preview-copy-command",
                    IconName::Copy,
                    "Command",
                    ButtonKind::Quiet,
                )
                .tooltip(|window, cx| Tooltip::new("Copy command").build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_to_clipboard(command.clone(), "Command", cx);
                }))
                .into_any_element(),
            );
        }
        if let Some(path) = data.open_path.clone() {
            icon_actions.push(
                icon_button(
                    "preview-open-location",
                    IconName::FolderOpen,
                    "Open location",
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_cache_location(&path);
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        if let Some(paths) = data.copy_path.clone() {
            icon_actions.push(
                theme::button_with_icon(
                    "preview-copy-path",
                    IconName::Copy,
                    "Path",
                    ButtonKind::Quiet,
                )
                .tooltip(|window, cx| Tooltip::new("Copy path").build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_to_clipboard(paths.clone(), "Path", cx);
                }))
                .into_any_element(),
            );
        }
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme::GAP_SM)
            .child(
                theme::button(
                    "preview-clear",
                    data.clear_label,
                    // Queues behind a running job, like the toolbar button.
                    if ready {
                        ButtonKind::Danger
                    } else {
                        ButtonKind::Standard
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.request_clear_cache_row(&clear_target, cx);
                    cx.notify();
                })),
            )
            .child(toolbar_group(icon_actions));
        let dot = source_color(&data.source);
        let subtitle = div()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .min_w_0()
            .child(source_icon(&data.source))
            .child(
                div()
                    .flex_none()
                    .text_size(theme::FS_12)
                    .text_color(dot)
                    .child(data.kind.clone()),
            )
            .child(
                truncated_text("preview-id", data.detail.clone())
                    .flex_1()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_subtle()),
            );
        let header = div()
            .flex()
            .items_start()
            .gap(theme::GAP_MD)
            .child(if data.source == "junk" {
                icon_tile(image, "junk")
            } else {
                source_tile(&data.source)
            })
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
                            .child(data.name.clone()),
                    )
                    .child(subtitle),
            );
        let mut body = div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(header)
            .child(actions)
            .child(Self::info_block(data.rows, cx));
        if let Some((label, text)) = data.description
            && let Some(text) = non_empty(&text)
        {
            body = body.child(text_block(label, text.to_string()));
        }
        div()
            .id("preview-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(div().p(theme::CARD_PAD).child(body))
            .into_any_element()
    }

    fn cache_preview_data(&self, key: &CacheRowKey) -> Option<CachePreview> {
        match key {
            CacheRowKey::Manager(name) => {
                let (label, cmd) = managers::cache_info(name).unwrap_or(("", ""));
                let (size, files) = self.cache_stats.get(name).copied().unwrap_or((0, 0));
                let mut rows = vec![
                    InfoRow::plain(IconName::Inbox, "Type", "Package cache"),
                    InfoRow::copy(IconName::FileText, "Cache", label.to_string()),
                ];
                if !cmd.is_empty() {
                    rows.push(InfoRow::copy(
                        IconName::FileText,
                        "Command",
                        cmd.to_string(),
                    ));
                }
                rows.push(if size > 0 {
                    InfoRow::copy(IconName::HardDrive, "Size", util::format_bytes(size))
                } else {
                    InfoRow::plain(IconName::HardDrive, "Size", "—")
                });
                rows.push(if files > 0 {
                    InfoRow::copy(IconName::FileText, "Files", util::format_count(files))
                } else {
                    InfoRow::plain(IconName::FileText, "Files", "—")
                });
                let open_path = self.cache_location(name);
                if let Some(location) = &open_path {
                    rows.push(InfoRow::copy(
                        IconName::FolderOpen,
                        "Location",
                        location.display().to_string(),
                    ));
                }
                let copy_path = self
                    .cache_dirs
                    .get(name)
                    .filter(|dirs| !dirs.is_empty())
                    .map(|dirs| {
                        dirs.iter()
                            .map(|p| p.display().to_string())
                            .collect::<Vec<_>>()
                            .join("\n")
                    });
                Some(CachePreview {
                    source: name.clone(),
                    name: name.clone(),
                    kind: "Package cache".to_string(),
                    detail: label.to_string(),
                    rows,
                    description: None,
                    command: (!cmd.is_empty()).then(|| cmd.to_string()),
                    open_path,
                    copy_path,
                    clear_label: "Clear cache",
                })
            }
            CacheRowKey::Junk(i) => {
                let group = self.junk.get(*i)?;
                let mut rows = vec![
                    InfoRow::plain(IconName::Inbox, "Category", group.category.label()),
                    if group.size > 0 {
                        InfoRow::copy(IconName::HardDrive, "Size", util::format_bytes(group.size))
                    } else {
                        InfoRow::plain(IconName::HardDrive, "Size", "—")
                    },
                    if group.files > 0 {
                        InfoRow::copy(IconName::FileText, "Files", util::format_count(group.files))
                    } else {
                        InfoRow::plain(IconName::FileText, "Files", "—")
                    },
                ];
                if let Some(first) = group.paths.first() {
                    rows.push(InfoRow::copy(
                        IconName::FolderOpen,
                        "Location",
                        first.display().to_string(),
                    ));
                }
                let (description, copy_path) = if group.recycle {
                    (Some(("Details", group.detail.clone())), None)
                } else if group.paths.len() > 1 {
                    let text = group
                        .paths
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    let copy = group
                        .paths
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\r\n");
                    (Some(("Locations", text)), Some(copy))
                } else if let Some(first) = group.paths.first() {
                    (None, Some(first.display().to_string()))
                } else {
                    (None, None)
                };
                Some(CachePreview {
                    source: "junk".to_string(),
                    name: group.name.clone(),
                    kind: group.category.label().to_string(),
                    detail: group.detail.clone(),
                    rows,
                    description,
                    command: None,
                    open_path: group.paths.first().cloned(),
                    copy_path,
                    clear_label: "Clear",
                })
            }
        }
    }
}
