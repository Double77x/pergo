//! Shared small GPUI widgets and helpers used by the GUI.

use crate::ui::theme::{self, ButtonKind};
use gpui::{Image, ImageFormat, Pixels, Rgba};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::input::{Input, InputState};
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

/// A horizontal toolbar group: buttons joined in one bordered pill with a
/// 1 px divider between neighbors and no gap. Quiet buttons serve the view
/// tools (group, columns, details); `Joined*` kinds serve the header action
/// buttons, keeping their own fills inside the shared outline.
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

/// Round the leading corners of a [`toolbar_group`] first segment. The
/// group's overflow clip is rectangular in GPUI, so a filled end segment
/// (a `JoinedDanger`/`JoinedPrimary` fill, or a hover wash) would paint
/// square over the group's rounded corner without this.
pub fn group_segment_start<E: Styled>(el: E) -> E {
    el.rounded_tl(theme::R_8).rounded_bl(theme::R_8)
}

/// Round the trailing corners of a [`toolbar_group`] last segment; see
/// [`group_segment_start`].
pub fn group_segment_end<E: Styled>(el: E) -> E {
    el.rounded_tr(theme::R_8).rounded_br(theme::R_8)
}

/// Circular clear button for a search box, shown while the box has text
/// (`has_text` is the caller's synced copy of the input value). Clicking it
/// cleans the input state, which emits the same `Change` event the input
/// library's own clear button produces, then refocuses the input. The
/// library button is a bare ghost icon with no hover affordance, so the
/// standard box renders its own, like a web search field: a plain × that
/// gains a circular `wash_strong` hover background, matching our buttons.
fn search_clear_button(input: &Entity<InputState>) -> Stateful<Div> {
    let input = input.clone();
    div()
        .id(("search-clear", input.entity_id()))
        .size(px(18.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(999.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::wash_strong()))
        .tooltip(|window, cx| Tooltip::new("Clear search").build(window, cx))
        .on_click(move |_, window, cx| {
            input.update(cx, |state, cx| {
                state.clean(window, cx);
                state.focus(window, cx);
            });
        })
        .child(
            Icon::new(IconName::Close)
                .size(px(12.))
                .flex_none()
                .text_color(theme::text_muted()),
        )
}

/// The standard submit pill for live-filter search boxes. Filtering already
/// applies on every keystroke, so there is nothing to submit: clicking the
/// pill focuses the input, like the search button of a web search field.
/// Enabled while the box has text, following the clear button's rule.
fn search_submit_pill(
    input: &Entity<InputState>,
    has_text: bool,
    show_label: bool,
) -> Stateful<Div> {
    let input = input.clone();
    search_pill_button(
        ("search-submit", input.entity_id()),
        "Search",
        has_text,
        show_label,
    )
    .when(has_text, |el| {
        el.on_click(move |_, window, cx| {
            input.update(cx, |state, cx| state.focus(window, cx));
        })
    })
}

/// Shared search box shell: a leading search icon, the input, its circular
/// clear button while `has_text`, and a pill submit button kept inside the
/// box at its right end. A caller with a real submit action (the Install
/// tab) passes it as `trailing`; otherwise the standard focus pill is used.
fn search_shell(
    input: &Entity<InputState>,
    height: Pixels,
    min_w: Option<f32>,
    has_text: bool,
    show_label: bool,
    trailing: Option<AnyElement>,
) -> Div {
    let mut el = div()
        .h(height)
        .px(theme::GAP_MD)
        .flex()
        .items_center()
        .gap(theme::GAP_SM)
        .rounded(theme::R_8)
        .bg(theme::wash())
        .border_1()
        .border_color(theme::line())
        .child(
            Icon::new(IconName::Search)
                .size(px(14.))
                .flex_none()
                .text_color(theme::text_subtle()),
        )
        .child(
            Input::new(input)
                .appearance(false)
                .bordered(false)
                .h_full()
                .px(px(0.))
                .text_size(rems(0.8125)),
        );
    if let Some(min_w) = min_w {
        el = el.flex_1().min_w(px(min_w));
    } else {
        el = el.w_full();
    }
    if has_text {
        el = el.child(search_clear_button(input));
    }
    match trailing {
        Some(trailing) => el = el.child(trailing),
        None => el = el.child(search_submit_pill(input, has_text, show_label)),
    }
    el
}

/// Toolbar search box: grows to fill the free space in the toolbar, at least
/// `min_w` wide, at the small control height. `has_text` shows the circular
/// clear button and enables the submit pill. Live list filters pass `None`
/// for `trailing` and get the standard focus pill; a real submit action
/// (the Install tab's search) passes itself so it stays inside the box at
/// the right end, after the clear button. The standard pill shows its label
/// at full toolbar widths (`min_w >= 120`) and collapses to an icon in
/// compact toolbars (`min_w` 64), like the adaptive toolbar buttons.
pub fn search_field(
    input: &Entity<InputState>,
    min_w: f32,
    has_text: bool,
    trailing: Option<AnyElement>,
) -> Div {
    let show_label = min_w >= 120.0;
    search_shell(
        input,
        theme::H_CTL_SM,
        Some(min_w),
        has_text,
        show_label,
        trailing,
    )
}

/// Full-width search box for modals and settings pages, at the standard
/// control height. `has_text` shows the circular clear button and enables
/// the standard submit pill.
pub fn search_box(input: &Entity<InputState>, has_text: bool) -> Div {
    search_shell(input, theme::H_CTL, None, has_text, true, None)
}

/// Pill submit button for the trailing end of a search box: an 18 px fully
/// rounded surface pill, outlined like a standard button (`wash` fill,
/// `line_strong` border, hover `wash_strong`) rather than in the accent
/// color, so it reads as part of the box. The border is present in both
/// states, so enabling and disabling never shifts the layout; only the
/// text and icon mute. Collapses to a magnifier icon with a tooltip when
/// `show_label` is false. Attach the click handler at the call site, only
/// while enabled.
pub fn search_pill_button(
    id: impl Into<ElementId>,
    label: &'static str,
    enabled: bool,
    show_label: bool,
) -> Stateful<Div> {
    let fg = if enabled {
        theme::text()
    } else {
        theme::text_disabled()
    };
    let mut el = div()
        .id(id)
        .h(px(18.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(theme::GAP_XS)
        .px(if show_label { theme::GAP_SM } else { px(4.) })
        .rounded(px(999.))
        .border_1()
        .border_color(theme::line_strong())
        .bg(theme::wash())
        .text_color(fg)
        .child(
            Icon::new(IconName::Search)
                .size(px(12.))
                .flex_none()
                .text_color(fg),
        );
    if show_label {
        el = el.child(
            div()
                .text_size(theme::FS_12)
                .font_weight(FontWeight::MEDIUM)
                .child(label),
        );
    } else {
        el = el.tooltip(move |window, cx| Tooltip::new(label).build(window, cx));
    }
    if enabled {
        el = el
            .cursor_pointer()
            .hover(|s| s.bg(theme::wash_strong()))
            .active(|s| s.bg(theme::wash_strong()));
    }
    el
}

fn state_shell(icon: impl IntoElement, title: &'static str, hint: impl Into<SharedString>) -> Div {
    let hint: SharedString = hint.into();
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

/// Like [`empty_state`], with a formatted hint of any length.
pub fn empty_state_owned(icon: impl Into<Icon>, title: &'static str, hint: String) -> Div {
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
                    .h(px(18.) * theme::font_scale())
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
                            .text_size(rems(0.75))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if paused {
                                theme::text_muted()
                            } else {
                                theme::on_signal()
                            })
                            .child(pergo_core::base::util::format_count(position.unwrap_or(0))),
                    ),
            )
        })
}

/// Small pill beside a package name when its available version is
/// deprecated or yanked (`label` from `ReleaseInfo::flag_label`). Renders
/// nothing when `label` is `None`, so unflagged rows are unchanged.
pub fn flag_badge(label: Option<&'static str>) -> Div {
    div().flex_none().when(label.is_some(), |s| {
        s.child(
            div()
                .h(px(18.) * theme::font_scale())
                .px(px(6.))
                .rounded(px(999.))
                .bg(theme::wash_strong())
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(rems(0.75))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::danger())
                        .child(label.unwrap_or_default()),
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
static SOURCE_YARN: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/yarn.svg")));
static SOURCE_BUN: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/bun.svg")));
static SOURCE_DOTNET: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/dotnet.svg")));
static SOURCE_PYTHON: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/python.svg")));
static SOURCE_NVM: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/nvm.svg")));
// The Rust gear ships black in simple-icons; ours is recoloured to the
// Rust orange so it stays visible on dark themes.
static SOURCE_RUST: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/rust.svg")));
static SOURCE_NODEJS: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/nodejs.svg")));
static SOURCE_VSCODE: LazyLock<Arc<Image>> =
    LazyLock::new(|| source_svg(include_bytes!("../../assets/sources/vscode.svg")));

/// Source icon at `size` px: the package manager or install source favicon.
/// Unknown sources and junk rows fall back to the shared Lucide icons.
pub fn source_icon_sized(src: &str, size: f32) -> AnyElement {
    let image = match src {
        "winget" => Some(&*SOURCE_WINGET),
        "scoop" => Some(&*SOURCE_SCOOP),
        "choco" => Some(&*SOURCE_CHOCO),
        // npx exec cache runs through the npm binary, so it shares npm's mark.
        "npm" | "npx" => Some(&*SOURCE_NPM),
        "pnpm" => Some(&*SOURCE_PNPM),
        // pipx installs Python applications and uv tool runs through the
        // uv binary, so both share their parent manager's mark.
        "pip" | "pipx" => Some(&*SOURCE_PIP),
        "uv" | "uvtool" | "uvpython" => Some(&*SOURCE_UV),
        "pymanager" | "pyenv" => Some(&*SOURCE_PYTHON),
        "nvm" => Some(&*SOURCE_NVM),
        // rustup manages the Rust runtime itself, and fnm has no brand
        // asset of its own, so both carry their runtime's mark.
        "rustup" => Some(&*SOURCE_RUST),
        "fnm" => Some(&*SOURCE_NODEJS),
        "yarn" => Some(&*SOURCE_YARN),
        "bun" => Some(&*SOURCE_BUN),
        "dotnet" => Some(&*SOURCE_DOTNET),
        "cargo" => Some(&*SOURCE_CARGO),
        "vscode" => Some(&*SOURCE_VSCODE),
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
        "uv" | "pip" | "pipx" | "uvtool" | "uvpython" => 0x00f2_c661,
        "pymanager" | "pyenv" => 0x0037_76ab,
        "nvm" => 0x00f4_dd4b,
        "fnm" => 0x005f_a04e,
        "npm" => 0x00f0_7a8c,
        "pnpm" => 0x009a_a0ff,
        "yarn" => 0x002c_8ebb,
        "bun" => 0x00fb_f0df,
        "dotnet" => 0x0051_2bd4,
        "cargo" | "rustup" => 0x00f7_4c00,
        "vscode" => 0x0000_7acc,
        "programs" => 0x0094_a3b8,
        "ms_store" => 0x0050_c8ff,
        "junk" => 0x00c9_a227,
        _ => return theme::text(),
    };
    theme::source_color(base)
}
