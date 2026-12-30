//! Shared small GPUI widgets and helpers used by the GUI.

use crate::base::config::Config;
use crate::managers;
use crate::ui::theme::{self, ButtonKind};
use gpui::{Image, ImageFormat, Rgba};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, IconNamed, Sizable};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use std::sync::{Arc, LazyLock};

/// A quiet 26 px icon button beside content, with a tooltip.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: impl Into<Icon>,
    tip: impl Into<SharedString>,
    enabled: bool,
) -> Stateful<Div> {
    let tip: SharedString = tip.into();
    let el = div()
        .id(id)
        .size(px(26.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::R_8)
        .child(Icon::new(icon).size(px(16.)).text_color(if enabled {
            theme::text_muted()
        } else {
            theme::text_disabled()
        }));
    if enabled {
        el.cursor_pointer()
            .hover(|s| s.bg(theme::wash()))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
    } else {
        el
    }
}

/// A context menu row with the shared icon style: a 14 px icon moved down
/// 1 px to sit on the text's optical centre instead of the top of its line box.
pub fn menu_item(icon: impl Into<Icon>, label: impl Into<SharedString>) -> PopupMenuItem {
    PopupMenuItem::new(label).icon(Icon::new(icon).size(px(14.)).relative().top(px(1.)))
}

/// A toolbar button that keeps its label when there is room and collapses to
/// an icon-only button with a full-name tooltip when space is short.
pub fn adaptive_button(
    id: &'static str,
    icon: AssetIconName,
    label: &'static str,
    kind: ButtonKind,
    show_label: bool,
) -> Stateful<Div> {
    if show_label {
        theme::button_with_icon(id, icon, label, kind)
    } else {
        theme::button_icon(id, icon, kind)
            .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
    }
}

/// A horizontal toolbar group: quiet buttons joined in one bordered pill with
/// a 1 px divider between neighbors.
pub fn toolbar_group(children: Vec<AnyElement>) -> Div {
    let mut group = div()
        .h(theme::H_CTL_SM)
        .flex_none()
        .flex()
        .items_center()
        .rounded(theme::R_8)
        .border_1()
        .border_color(theme::line_strong())
        .bg(theme::wash())
        .overflow_hidden();
    for (i, child) in children.into_iter().enumerate() {
        if i > 0 {
            group = group.child(
                div()
                    .w(px(1.))
                    .h_full()
                    .flex_none()
                    .bg(theme::line_strong()),
            );
        }
        group = group.child(child);
    }
    group
}

fn state_shell(icon: impl IntoElement, title: &'static str, hint: &'static str) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(theme::GAP_SM)
        .px(theme::CARD_PAD)
        .child(
            div()
                .size(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon),
        )
        .child(
            div()
                .text_size(theme::FS_15)
                .text_color(theme::text_muted())
                .child(title),
        )
        .child(
            div()
                .text_size(theme::FS_12)
                .text_color(theme::text_subtle())
                .text_center()
                .child(hint),
        )
}

/// Centered empty state: a large quiet icon, a short title and one hint.
pub fn empty_state(icon: impl Into<Icon>, title: &'static str, hint: &'static str) -> Div {
    state_shell(
        Icon::new(icon)
            .size(px(32.))
            .text_color(theme::text_subtle()),
        title,
        hint,
    )
}

/// Shared animated spinner: the refresh glyph in the accent colour.
pub fn loading_spinner(size: f32) -> Spinner {
    Spinner::new()
        .icon(IconName::RefreshCw)
        .color(theme::signal().into())
        .ease(|delta| delta)
        .with_size(px(size))
}

/// Centered loading state: an animated spinner, a short title and one hint.
pub fn loading_state(title: &'static str, hint: &'static str) -> Div {
    state_shell(loading_spinner(32.0), title, hint)
}

/// A sidebar action row (icon + label).
pub fn sidebar_action(
    id: &'static str,
    icon: impl IconNamed,
    label: &'static str,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.))
        .flex_none()
        .flex()
        .items_center()
        .gap(theme::GAP_SM)
        .px(px(8.))
        .rounded(theme::R_8)
        .cursor_pointer()
        .hover(|s| s.bg(theme::wash()))
        .child(
            Icon::new(icon)
                .size(px(16.))
                .text_color(theme::text_subtle()),
        )
        .child(
            div()
                .text_size(theme::FS_13)
                .text_color(theme::text_muted())
                .child(label),
        )
}

/// Icon-only sidebar rail row: centred icon, selection wash when active,
/// and a hover tooltip naming the row (and its count or state).
pub fn rail_row(
    id: impl Into<ElementId>,
    tooltip: String,
    active: bool,
    icon: AnyElement,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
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
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .child(icon)
}

/// A sidebar action row, or its icon-only rail form when `rail` is set.
pub fn sidebar_row_action(
    id: &'static str,
    icon: impl IconNamed,
    label: &'static str,
    rail: bool,
) -> Stateful<Div> {
    if rail {
        rail_row(
            id,
            label.to_string(),
            false,
            Icon::new(icon)
                .size(px(16.))
                .text_color(theme::text_subtle())
                .into_any_element(),
        )
    } else {
        sidebar_action(id, icon, label)
    }
}

/// Full-text tooltip for truncated labels: wraps at 360 px instead of
/// running off the window as one long line, and puts joined paths (comma
/// separated) on their own lines.
fn full_text_tooltip(tip: &str, window: &mut gpui::Window, cx: &mut gpui::App) -> gpui::AnyView {
    let text = if tip.contains(":\\") {
        tip.replace(", ", "\n")
    } else {
        tip.to_string()
    };
    Tooltip::new(text).max_w(px(360.)).build(window, cx)
}

/// A truncated label with a themed tooltip that shows the full text.
pub fn truncated_text(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Stateful<Div> {
    let text: SharedString = text.into();
    let tip = text.clone();
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .tooltip(move |window, cx| full_text_tooltip(&tip, window, cx))
        .child(text)
}

/// Table column header label with the same full-text tooltip standard.
pub fn column_label(text: impl Into<SharedString>) -> Stateful<Div> {
    let text: SharedString = text.into();
    let tip = text.clone();
    div()
        .id(SharedString::from(format!("col-{text}")))
        .min_w_0()
        .truncate()
        .tooltip(move |window, cx| full_text_tooltip(&tip, window, cx))
        .text_size(theme::FS_12)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_subtle())
        .child(text)
}

/// Selection count pill for list card toolbars: a rounded chip with a check
/// glyph, tinted while anything is selected, so the count reads as part of
/// the header instead of loose text. `label` is the full "N selected" text.
pub fn selected_pill(label: String, active: bool) -> Div {
    div()
        .h(theme::H_CTL_SM)
        .flex_none()
        .flex()
        .items_center()
        .gap(theme::GAP_XS)
        .px(theme::GAP_SM)
        .rounded(px(999.))
        .bg(if active {
            theme::list_selection()
        } else {
            theme::wash()
        })
        .child(
            Icon::new(IconName::Check)
                .size(px(12.))
                .flex_none()
                .text_color(if active {
                    theme::signal()
                } else {
                    theme::text_disabled()
                }),
        )
        .child(
            div()
                .text_size(theme::FS_12)
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active {
                    theme::text()
                } else {
                    theme::text_subtle()
                })
                .child(label),
        )
}

/// Fixed 14 px slot for the active-row check mark, so rows do not shift.
pub fn check_slot(active: bool) -> Div {
    div()
        .size(px(14.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when(active, |s| {
            s.child(
                Icon::new(IconName::Check)
                    .size(px(14.))
                    .text_color(theme::signal()),
            )
        })
}

/// Fixed-width slot next to a row icon for its queue-position badge, so
/// rows do not shift when an action joins or leaves the queue. `position`
/// is the 1-based place in the waiting queue. The pill matches the queue
/// count badge on the app logo, muted while the queue is paused.
pub fn queue_badge_slot(position: Option<usize>, paused: bool) -> Div {
    div()
        .w(px(28.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when(position.is_some(), |s| {
            s.child(
                div()
                    .min_w(px(18.))
                    .h(px(18.))
                    .px(px(4.))
                    .rounded(px(999.))
                    .bg(if paused {
                        theme::wash_strong()
                    } else {
                        theme::signal()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if paused {
                                theme::text_muted()
                            } else {
                                theme::on_signal()
                            })
                            .child(crate::base::util::format_count(position.unwrap_or(0))),
                    ),
            )
        })
}

/// Small 20 px app icon tile for program, Store, autorun, and leftover rows.
pub fn app_icon(icon: Option<&std::sync::Arc<Image>>) -> Div {
    div()
        .size(px(20.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(match icon {
            Some(image) => img(image.clone()).size(px(20.)).into_any_element(),
            None => Icon::new(AssetIconName::Boxes)
                .size(px(14.))
                .text_color(theme::text_subtle())
                .into_any_element(),
        })
}

/// Small muted section label inside modals.
pub fn section_label(text: &'static str) -> Div {
    theme::type_panel_label(div()).child(text)
}

fn source_svg(bytes: &'static [u8]) -> Arc<Image> {
    Arc::new(Image::from_bytes(ImageFormat::Svg, bytes.to_vec()))
}

static SOURCE_WINGET: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/winget.svg")));
static SOURCE_SCOOP: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/scoop.svg")));
static SOURCE_CHOCO: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/choco.svg")));
static SOURCE_NPM: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/npm.svg")));
static SOURCE_PNPM: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/pnpm.svg")));
static SOURCE_PIP: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/pip.svg")));
static SOURCE_UV: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/uv.svg")));
static SOURCE_CARGO: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/cargo.svg")));
static SOURCE_PROGRAMS: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/programs.svg")));
static SOURCE_STORE: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/store.svg")));

/// Source icon at `size` px: the package manager or install source favicon.
/// Unknown sources and junk rows fall back to the shared Lucide icons.
pub fn source_icon_sized(src: &str, size: f32) -> AnyElement {
    let image = match src {
        "winget" => Some(&*SOURCE_WINGET),
        "scoop" => Some(&*SOURCE_SCOOP),
        "choco" => Some(&*SOURCE_CHOCO),
        "npm" => Some(&*SOURCE_NPM),
        "pnpm" => Some(&*SOURCE_PNPM),
        "pip" => Some(&*SOURCE_PIP),
        "uv" => Some(&*SOURCE_UV),
        "cargo" => Some(&*SOURCE_CARGO),
        "programs" => Some(&*SOURCE_PROGRAMS),
        "ms_store" => Some(&*SOURCE_STORE),
        _ => None,
    };
    if let Some(image) = image {
        return gpui::img(image.clone())
            .size(px(size))
            .flex_none()
            .into_any_element();
    }
    let icon = if src == "junk" {
        AssetIconName::Broom
    } else {
        AssetIconName::Boxes
    };
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(icon)
                .size(px(size - 1.0))
                .text_color(if src == "junk" {
                    source_color(src)
                } else {
                    theme::text_subtle()
                }),
        )
        .into_any_element()
}

/// Standard 14 px source icon for sidebar rows, table cells, and subtitles.
pub fn source_icon(src: &str) -> AnyElement {
    source_icon_sized(src, 14.0)
}

/// Accent color for a package source, readable on the active theme.
pub fn source_color(src: &str) -> Rgba {
    let base = match src {
        "winget" => 0x0060_cdff,
        "scoop" => 0x006c_cb5f,
        "choco" => 0x00d1_6cdb,
        "uv" | "pip" => 0x00f2_c661,
        "npm" => 0x00f0_7a8c,
        "pnpm" => 0x009a_a0ff,
        "programs" => 0x0094_a3b8,
        "ms_store" => 0x0050_c8ff,
        "junk" => 0x00c9_a227,
        _ => return theme::text(),
    };
    theme::source_color(base)
}

/// Open the Pergo data folder in Explorer.
pub fn open_config_folder() {
    let dir = Config::dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = managers::command("explorer").arg(&dir).spawn();
}
