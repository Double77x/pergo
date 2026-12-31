//! Details pane beside the tables, in the shared preview style. It shows the
//! selected row's name, source, actions, info and description.
//!
//! Shared preview types and drawing helpers live here. The pane shell, toggle,
//! and pager are in `panel`; each tab's preview body is in `package`,
//! `installed`, `install`, and `caches`.

mod caches;
mod disk;
mod install;
mod installed;
mod package;
mod panel;

use crate::ui::theme;
use crate::ui::widgets::{app_icon, source_color, source_icon_sized};
use gpui::Rgba;
use gpui_kit::component::IconName;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use std::sync::Arc;

const PREVIEW_SHARE: f32 = 0.22;
const PREVIEW_MIN_W: f32 = 248.0;
const PREVIEW_MAX_W: f32 = 340.0;
/// The narrowest list card that still fits beside the preview pane.
const LIST_MIN_W: f32 = 440.0;

/// Width of the preview pane for a window width: 22% of the window, kept
/// between 248 and 340 px at 100% font size. Both bounds scale with the
/// interface font size, since the pane's text does.
pub(super) fn preview_width(viewport_width: f32) -> f32 {
    let scale = theme::font_scale();
    (viewport_width * PREVIEW_SHARE).clamp(PREVIEW_MIN_W * scale, PREVIEW_MAX_W * scale)
}

/// True when the preview pane is enabled and leaves the list enough room.
pub(super) fn preview_open(viewport_width: f32, enabled: bool) -> bool {
    if !enabled {
        return false;
    }
    let gap: f32 = theme::CARD_GAP.into();
    let sidebar: f32 = theme::SIDEBAR_W.into();
    let full = (viewport_width - gap * 3.0 - sidebar - 2.0).max(0.0);
    full - preview_width(viewport_width) - gap >= LIST_MIN_W * theme::font_scale()
}

/// Large app icon tile when the icon is loaded, else the source tile.
fn icon_tile(icon: Option<&Arc<Image>>, source: &str) -> Div {
    match icon {
        Some(image) => div()
            .size(px(56.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(14.))
            .bg(theme::wash())
            .border_1()
            .border_color(theme::line())
            .child(img(image.clone()).size(px(40.))),
        None => source_tile(source),
    }
}

/// Small source-colored tile with the package source icon.
fn source_tile(source: &str) -> Div {
    let color = source_color(source);
    let fill = Rgba { a: 0.16, ..color };
    let edge = Rgba { a: 0.28, ..color };
    div()
        .size(px(56.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(14.))
        .bg(fill)
        .border_1()
        .border_color(edge)
        .child(source_icon_sized(source, 28.0))
}

/// One label and value row in the Info block.
struct InfoRow {
    icon: IconName,
    label: &'static str,
    value: String,
    copy: Option<String>,
}

impl InfoRow {
    fn plain(icon: IconName, label: &'static str, value: impl Into<String>) -> Self {
        Self {
            icon,
            label,
            value: value.into(),
            copy: None,
        }
    }

    fn copy(icon: IconName, label: &'static str, value: String) -> Self {
        Self {
            icon,
            label,
            copy: Some(value.clone()),
            value,
        }
    }
}

/// One info field from a raw value, with a loading placeholder when pending.
fn raw_info_row(icon: IconName, label: &'static str, value: &str, pending: bool) -> InfoRow {
    let value = value.trim();
    if value.is_empty() {
        InfoRow::plain(icon, label, if pending { "Loading details…" } else { "—" })
    } else {
        InfoRow::copy(icon, label, value.to_string())
    }
}

/// A wrapped paragraph under a section label.
fn text_block(label: &'static str, text: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::GAP_XS)
        .child(theme::type_panel_label(div()).child(label))
        .child(
            div()
                .text_size(theme::FS_12)
                .line_height(rems(1.125))
                .text_color(theme::text_muted())
                .child(text),
        )
}

fn non_empty(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty()).then_some(text)
}

// The Installed preview also shows the app icon in the header.
#[allow(dead_code)]
fn app_icon_hint() -> Div {
    app_icon(None)
}
