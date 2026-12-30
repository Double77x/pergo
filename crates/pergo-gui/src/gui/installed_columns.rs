//! Installed table columns and row cells, shared by every source.

use super::PergoApp;
use super::installed::source_label;
use super::table::Column;
use crate::ui::theme;
use crate::ui::widgets::{app_icon, queue_badge_slot, source_color, source_icon, truncated_text};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::model::InstalledItem;
use pergo_core::base::util;

/// Optional columns, toggled from the Columns popover.
pub(super) fn extras() -> [Column; 3] {
    [Column::Scope, Column::Arch, Column::Location]
}

/// Default columns of the Installed table, before optional extras. ID is a
/// base column immediately after Name.
pub(super) fn defaults() -> [Column; 12] {
    [
        Column::Name,
        Column::Id,
        Column::Source,
        Column::Publisher,
        Column::Version,
        Column::Size,
        Column::Installed,
        Column::Website,
        Column::Comment,
        Column::Installer,
        Column::Uninstall,
        Column::RegistryKey,
    ]
}

/// Visible table columns for the Installed table, in saved order.
pub(super) fn visible(app: &PergoApp) -> Vec<Column> {
    let defaults: Vec<&'static str> = defaults().iter().map(|col| col.key()).collect();
    let extras: Vec<&'static str> = extras().iter().map(|col| col.key()).collect();
    app.config
        .visible_columns_for("installed", &defaults, &extras)
        .iter()
        .filter_map(|key| Column::from_key(key))
        .collect()
}

fn non_empty(text: &str) -> String {
    if text.trim().is_empty() {
        "—".to_string()
    } else {
        text.to_string()
    }
}

fn cell_text(
    id: (&'static str, usize),
    text: String,
    size: gpui::Rems,
    color: gpui::Rgba,
) -> AnyElement {
    truncated_text(id, text)
        .text_size(size)
        .text_color(color)
        .into_any_element()
}

/// One Installed row cell for a column.
pub(super) fn render_cell(
    app: &PergoApp,
    i: usize,
    item: &InstalledItem,
    col: Column,
) -> AnyElement {
    match col {
        Column::Name => {
            let key = if item.icon_key.is_empty() {
                format!("{}|{}", item.source, item.id)
            } else {
                item.icon_key.clone()
            };
            let icon = app.icons.get(&key);
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .w_full()
                .min_w_0()
                .child(app_icon(icon))
                .child(queue_badge_slot(
                    app.queue_position_installed(&item.source, &item.id),
                    app.queue_paused,
                ))
                .child(
                    truncated_text(("inst-name", i), item.name.clone())
                        .flex_1()
                        .text_size(theme::FS_13)
                        .text_color(theme::text()),
                )
                .into_any_element()
        }
        Column::Id => cell_text(
            ("inst-id", i),
            non_empty(&item.id),
            theme::FS_13,
            theme::text_muted(),
        ),
        Column::Source => {
            let dot = source_color(&item.source);
            div()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .child(source_icon(&item.source))
                .child(
                    truncated_text(("inst-source", i), source_label(&item.source))
                        .flex_1()
                        .text_size(rems(0.8125))
                        .text_color(dot),
                )
                .into_any_element()
        }
        Column::Publisher => cell_text(
            ("inst-pub", i),
            non_empty(&item.publisher),
            theme::FS_13,
            theme::text_muted(),
        ),
        Column::Version => cell_text(
            ("inst-ver", i),
            non_empty(&item.version),
            theme::FS_13,
            theme::text_muted(),
        ),
        Column::Size => {
            let text = if item.size_kb > 0 {
                util::format_bytes(item.size_kb * 1024)
            } else if app
                .size_in_flight
                .contains(&(item.source.clone(), item.id.clone()))
            {
                "…".to_string()
            } else {
                "—".to_string()
            };
            cell_text(("inst-size", i), text, theme::FS_13, theme::text_muted())
        }
        Column::Installed => cell_text(
            ("inst-date", i),
            non_empty(&util::date_label(&item.install_date)),
            theme::FS_13,
            theme::text_muted(),
        ),
        Column::Website => cell_text(
            ("inst-web", i),
            non_empty(&item.website),
            theme::FS_12,
            theme::text_subtle(),
        ),
        Column::Comment => cell_text(
            ("inst-comment", i),
            non_empty(&item.comment),
            theme::FS_13,
            theme::text_muted(),
        ),
        Column::Installer => cell_text(
            ("inst-installer", i),
            non_empty(&item.installer),
            theme::FS_13,
            theme::text_subtle(),
        ),
        Column::Scope => cell_text(
            ("inst-scope", i),
            non_empty(&item.scope),
            theme::FS_13,
            theme::text_muted(),
        ),
        Column::Arch => cell_text(
            ("inst-arch", i),
            non_empty(&item.arch),
            theme::FS_13,
            theme::text_subtle(),
        ),
        Column::Location => cell_text(
            ("inst-loc", i),
            non_empty(&item.install_location),
            theme::FS_13,
            theme::text_subtle(),
        ),
        Column::Uninstall => cell_text(
            ("inst-uninst", i),
            non_empty(&item.uninstall_command),
            theme::FS_13,
            theme::text_subtle(),
        ),
        Column::RegistryKey => cell_text(
            ("inst-key", i),
            non_empty(&item.registry_key),
            theme::FS_12,
            theme::text_subtle(),
        ),
        _ => Empty.into_any_element(),
    }
}
