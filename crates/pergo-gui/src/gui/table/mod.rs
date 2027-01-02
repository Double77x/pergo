//! Shared table engine for the Installed, Leftovers, Autorun, Services,
//! Caches, and Hidden tables: column definitions, width fitting, resize,
//! sort, header, and the Columns popover. Widths and optional columns are
//! scoped per view.
//!
//! Table bodies use one `TableScroll` handle per view. Small tables use
//! `table_scroll_area`; long lists use `v_virtual_list` with
//! `table_virtual_scroll_area` so only visible rows are built. The horizontal
//! viewport is locked to its axis. Scrollbar overlays are attached to the
//! non-scrolling frame around the viewport, so the thumb stays pinned to the
//! track while the content moves underneath it.

use super::PergoApp;
use super::preview::{preview_open, preview_width};
use crate::ui::theme;
use gpui_kit::base::{VirtualListScrollHandle, v_virtual_list};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::model::{AutorunEntry, AutorunKind};
use std::cmp::Ordering;
use std::rc::Rc;

/// Largest width a column can be dragged to.
pub(super) const MAX_WIDTH: f32 = 900.0;

/// Scroll handles for one table: vertical for the rows, horizontal for the
/// table viewport, and a virtual-list handle for tables with many rows.
#[derive(Clone)]
pub(super) struct TableScroll {
    pub(super) vertical: ScrollHandle,
    pub(super) horizontal: ScrollHandle,
    pub(super) virtual_vertical: VirtualListScrollHandle,
}

impl Default for TableScroll {
    fn default() -> Self {
        Self {
            vertical: ScrollHandle::new(),
            horizontal: ScrollHandle::new(),
            virtual_vertical: VirtualListScrollHandle::new(),
        }
    }
}

/// Wraps a table body in a horizontal viewport with pinned scrollbars. Both
/// scrollbar overlays sit on this non-scrolling frame, not inside the scrolled
/// content: an overlay inside the scroller moves with the content, so its
/// thumb drifts instead of tracking the drag. The horizontal area ignores
/// vertical wheel input, so reaching the end of the rows never scrolls
/// sideways.
pub(super) fn table_scroll_area(
    id: &'static str,
    scroll: &TableScroll,
    content: impl IntoElement,
) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            div()
                .id(id)
                .flex_1()
                .min_h_0()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .track_scroll(&scroll.horizontal)
                .child(content),
        )
        .child(
            div()
                .absolute()
                .top(theme::H_TABLE_HEAD)
                .right_0()
                .bottom_0()
                .w(px(12.))
                .vertical_scrollbar(&scroll.vertical),
        )
        .horizontal_scrollbar(&scroll.horizontal)
}

/// Like [`table_scroll_area`], but the pinned vertical scrollbar drives a
/// virtual list instead of a plain overflow container. Only the visible rows
/// are built, so large Installed lists stay responsive.
pub(super) fn table_virtual_scroll_area(
    id: &'static str,
    scroll: &TableScroll,
    content: impl IntoElement,
) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            div()
                .id(id)
                .flex_1()
                .min_h_0()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .track_scroll(&scroll.horizontal)
                .child(content),
        )
        .child(
            div()
                .absolute()
                .top(theme::H_TABLE_HEAD)
                .right_0()
                .bottom_0()
                .w(px(12.))
                .vertical_scrollbar(&scroll.virtual_vertical),
        )
        .horizontal_scrollbar(&scroll.horizontal)
}

/// Horizontal-scroll frame for a table header when there are no rows. The
/// scrollbar overlay is attached to the frame, not to the scrolled header, so
/// the thumb tracks the drag and does not slide away with the columns.
pub(super) fn table_head_scroll_area(id: &'static str, scroll: &TableScroll, header: Div) -> Div {
    div()
        .relative()
        .h(theme::H_TABLE_HEAD)
        .flex_none()
        .flex()
        .flex_col()
        .child(
            div()
                .id(id)
                .flex_1()
                .min_h_0()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .track_scroll(&scroll.horizontal)
                .child(header),
        )
        .horizontal_scrollbar(&scroll.horizontal)
}

/// Height of one virtual row slot: the row plus the gap below it.
fn row_pitch() -> Pixels {
    px(f32::from(theme::H_ROW) + f32::from(theme::ROW_GAP))
}

/// Shared row shell for table rows: fixed height, rounded selection and
/// hover states, and full-row hit target. Views add their click handler and
/// [`table_cells`] content.
pub(super) fn table_row(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .h(theme::H_ROW)
        .flex_none()
        .flex()
        .items_center()
        .cursor_pointer()
        .rounded(theme::R_8)
        .when(selected, |s| s.bg(theme::list_selection()))
        .hover(move |s| {
            s.bg(if selected {
                theme::list_selection()
            } else {
                theme::wash()
            })
        })
}

/// Shared row cells: the selection checkbox, then one width-fitted cell per
/// visible column. Every table view builds its row content through this.
pub(super) fn table_cells(
    checkbox_id: impl Into<ElementId>,
    selected: bool,
    cols: &[Column],
    widths: &[f32],
    mut cell: impl FnMut(Column, f32) -> AnyElement,
) -> Div {
    let mut cells = div()
        .flex()
        .items_center()
        .gap(theme::COL_GAP)
        .w_full()
        .pl(theme::ROW_PAD_L)
        .pr(theme::ROW_PAD_R)
        .child(theme::checkbox(checkbox_id, selected));
    for (col, width) in cols.iter().copied().zip(widths.iter().copied()) {
        cells = cells.child(
            div()
                .w(px(width))
                .flex_none()
                .min_w_0()
                .child(cell(col, width)),
        );
    }
    cells
}

/// Shared row cells without a selection checkbox: one width-fitted cell
/// per visible column, matching [`PergoApp::render_columns_header_plain`].
pub(super) fn table_cells_plain(
    cols: &[Column],
    widths: &[f32],
    mut cell: impl FnMut(Column, f32) -> AnyElement,
) -> Div {
    let mut cells = div()
        .flex()
        .items_center()
        .gap(theme::COL_GAP)
        .w_full()
        .pl(theme::ROW_PAD_L)
        .pr(theme::ROW_PAD_R);
    for (col, width) in cols.iter().copied().zip(widths.iter().copied()) {
        cells = cells.child(
            div()
                .w(px(width))
                .flex_none()
                .min_w_0()
                .child(cell(col, width)),
        );
    }
    cells
}

/// Wraps a row in the fixed `H_ROW` + `ROW_GAP` slot used by virtual lists.
fn virtual_table_row(row: impl IntoElement) -> AnyElement {
    div()
        .w_full()
        .h(row_pitch())
        .flex_none()
        .flex()
        .flex_col()
        .pb(theme::ROW_GAP)
        .child(row)
        .into_any_element()
}

/// Shared virtualized table body: only visible rows are built. `idxs` maps
/// virtual row positions to indices in the view's data.
pub(super) fn virtual_table_body(
    cx: &mut Context<PergoApp>,
    id: &'static str,
    scroll: &TableScroll,
    row_width: f32,
    idxs: Vec<usize>,
    render_row: impl Fn(&PergoApp, usize, &mut Context<PergoApp>) -> AnyElement + 'static,
) -> Div {
    let row_sizes = Rc::new(vec![size(px(row_width), row_pitch()); idxs.len()]);
    let idxs = Rc::new(idxs);
    let rows = v_virtual_list(
        cx.entity(),
        id,
        row_sizes,
        move |app, range, _window, cx| {
            range
                .filter_map(|pos| {
                    let &i = idxs.get(pos)?;
                    Some(virtual_table_row(render_row(app, i, cx)))
                })
                .collect()
        },
    )
    .track_scroll(&scroll.virtual_vertical)
    .flex_1()
    .min_h_0()
    .w_full();
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(8.))
        .py(theme::GAP_XS)
        .flex()
        .flex_col()
        .child(rows)
}

/// One row of a grouped virtual list: a source group header or an item.
/// `indices` are the item indices belonging to the group (for its checkbox
/// state and toggle), in display order.
#[derive(Clone)]
pub(super) enum GroupedRow {
    Header { source: String, indices: Vec<usize> },
    Item(usize),
}

/// Total slot height of a group header row (header height plus gaps above/below).
fn group_header_height() -> Pixels {
    px(f32::from(theme::H_CARD_HEAD) + f32::from(theme::ROW_GAP) * 2.)
}

/// Shared virtualized grouped table body: like [`virtual_table_body`], but
/// rows may be source group headers (taller slots) interleaved with items.
pub(super) fn virtual_grouped_body(
    cx: &mut Context<PergoApp>,
    id: &'static str,
    scroll: &TableScroll,
    row_width: f32,
    rows: Vec<GroupedRow>,
    render_item: impl Fn(&PergoApp, usize, &mut Context<PergoApp>) -> AnyElement + 'static,
    render_header: impl Fn(&PergoApp, &GroupedRow, &mut Context<PergoApp>) -> AnyElement + 'static,
) -> Div {
    let row_sizes = Rc::new(
        rows.iter()
            .map(|row| {
                size(
                    px(row_width),
                    match row {
                        GroupedRow::Item(_) => row_pitch(),
                        GroupedRow::Header { .. } => group_header_height(),
                    },
                )
            })
            .collect::<Vec<_>>(),
    );
    let rows = Rc::new(rows);
    let list = v_virtual_list(
        cx.entity(),
        id,
        row_sizes,
        move |app, range, _window, cx| {
            range
                .filter_map(|pos| {
                    let row = rows.get(pos)?;
                    Some(match row {
                        GroupedRow::Item(i) => virtual_table_row(render_item(app, *i, cx)),
                        GroupedRow::Header { .. } => div()
                            .w_full()
                            .h(group_header_height())
                            .flex_none()
                            .flex()
                            .flex_col()
                            .child(div().mt(theme::ROW_GAP).child(render_header(app, row, cx)))
                            .into_any_element(),
                    })
                })
                .collect()
        },
    )
    .track_scroll(&scroll.virtual_vertical)
    .flex_1()
    .min_h_0()
    .w_full();
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(8.))
        .py(theme::GAP_XS)
        .flex()
        .flex_col()
        .child(list)
}

/// Widest laid-out width of `texts` at cell font size, plus cell padding
/// slack. Used by double-click column autofit. The size follows the
/// interface font scale, so autofit stays right at 80% and 130% too.
pub(super) fn measure_text_width(window: &mut Window, texts: &[String]) -> f32 {
    let font = gpui::Font::default();
    let mut max = 0.0f32;
    for text in texts {
        let layout = window.text_system().layout_line(
            text.as_str(),
            px(13.) * theme::font_scale(),
            &[gpui::TextRun {
                len: text.len(),
                font: font.clone(),
                color: gpui::black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        );
        max = max.max(f32::from(layout.width));
    }
    max + 36.0
}

/// Group header for grouped lists: optional group checkbox, group icon and
/// label, count pill, and a collapse chevron. `key` namespaces element ids
/// and collapse state; `label` is the displayed name. Clicking the row
/// toggles collapse; the checkbox (when present) toggles group selection.
#[allow(clippy::too_many_arguments)]
pub(super) fn source_group_header(
    key: &str,
    label: &str,
    icon: AnyElement,
    count_label: String,
    collapsed: bool,
    check: Option<theme::CheckState>,
    on_collapse: impl Fn(&mut PergoApp, &mut Context<PergoApp>) + 'static,
    on_select: impl Fn(&mut PergoApp, &mut Context<PergoApp>) + 'static,
    cx: &mut Context<PergoApp>,
) -> Stateful<Div> {
    let mut row = div()
        .id(SharedString::from(format!("group-{key}")))
        .h(theme::H_CARD_HEAD)
        .w_full()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .pl(theme::ROW_PAD_L)
        .pr(theme::ROW_PAD_R)
        .rounded(theme::R_8)
        .bg(theme::wash())
        .cursor_pointer()
        .hover(|s| s.bg(theme::wash_strong()))
        .on_click(cx.listener(move |this, _, _, cx| {
            on_collapse(this, cx);
        }));
    if let Some(state) = check {
        row = row.child(
            theme::checkbox_state(SharedString::from(format!("group-cb-{key}")), state)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    on_select(this, cx);
                })),
        );
    }
    row.child(icon)
        .child(
            div()
                .text_size(rems(0.8125))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(label.to_string()),
        )
        .child(
            div()
                .px(theme::GAP_XS)
                .rounded(px(999.))
                .bg(theme::wash_strong())
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(rems(0.75))
                        .text_color(theme::text_muted())
                        .child(count_label),
                ),
        )
        .child(div().flex_1())
        .child(
            div()
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(if collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .size(px(14.))
                    .text_color(theme::text_muted()),
                ),
        )
}

/// Inner width of the list card, from the window width. When the details
/// pane is shown, its width and the gap before it come off the list card.
pub(super) fn main_card_inner_width(viewport_width: f32, show_preview: bool) -> f32 {
    let gap: f32 = theme::CARD_GAP.into();
    let sidebar: f32 = theme::SIDEBAR_W.into();
    let full = (viewport_width - gap * 3.0 - sidebar - 2.0).max(0.0);
    if preview_open(viewport_width, show_preview) {
        (full - preview_width(viewport_width) - gap).max(0.0)
    } else {
        full
    }
}

mod columns;
mod header;
mod sort;
mod widths;

pub(super) use columns::Column;
pub(super) use widths::fit_widths;
pub(super) use widths::resize_widths;

pub(super) fn compare_text(a: &str, b: &str) -> Ordering {
    let a = a.trim();
    let b = b.trim();
    match (a.is_empty(), b.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) if a.is_ascii() && b.is_ascii() => a
            .bytes()
            .map(|c| c.to_ascii_lowercase())
            .cmp(b.bytes().map(|c| c.to_ascii_lowercase())),
        (false, false) => a
            .chars()
            .flat_map(char::to_lowercase)
            .cmp(b.chars().flat_map(char::to_lowercase)),
    }
}

/// Start state of a column drag.
#[derive(Clone)]
pub(super) struct ResizeOrigin {
    pub(super) col: Column,
    scope: &'static str,
    start_x: f32,
    start_width: f32,
    start_widths: Vec<f32>,
}

/// Payload carried by GPUI while a column handle is dragged.
#[derive(Clone)]
struct ColumnDrag {
    col: Column,
}

impl Render for ColumnDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl PergoApp {
    fn table_column_width(&self, scope: &'static str, col: Column) -> f32 {
        self.config
            .column_width(scope, col.key())
            .filter(|w| w.is_finite())
            .unwrap_or_else(|| col.default_width())
            .clamp(col.min_width(), MAX_WIDTH)
    }

    fn set_table_column_width(&mut self, scope: &'static str, col: Column, width: f32) {
        let width = width.clamp(col.min_width(), MAX_WIDTH);
        self.config.set_column_width(scope, col.key(), width);
    }

    pub(super) fn table_chrome(count: usize) -> f32 {
        let gap: f32 = theme::COL_GAP.into();
        let pad_l: f32 = theme::ROW_PAD_L.into();
        let pad_r: f32 = theme::ROW_PAD_R.into();
        16.0 + pad_l + pad_r + 16.0 + gap * count as f32
    }

    pub(super) fn table_available(&self, count: usize) -> f32 {
        (main_card_inner_width(self.viewport_width, self.details_layout_enabled())
            - Self::table_chrome(count))
        .max(0.0)
    }

    /// Widths of the visible columns. Saved widths are used as they are; only
    /// views without saved widths are scaled to fill the card.
    pub(super) fn fitted_widths(&self, cols: &[Column], scope: &'static str) -> Vec<f32> {
        self.fitted_widths_extra(cols, scope, 0.0)
    }

    /// Like [`Self::fitted_widths`], reserving `extra` pixels for fixed
    /// columns outside the configurable set (for example row actions).
    pub(super) fn fitted_widths_extra(
        &self,
        cols: &[Column],
        scope: &'static str,
        extra: f32,
    ) -> Vec<f32> {
        let saved = cols
            .iter()
            .any(|&c| self.config.column_width(scope, c.key()).is_some());
        let base: Vec<f32> = cols
            .iter()
            .map(|&c| self.table_column_width(scope, c))
            .collect();
        if saved {
            return base;
        }
        let mins: Vec<f32> = cols.iter().map(|&c| c.min_width()).collect();
        let available = (self.table_available(cols.len()) - extra).max(0.0);
        fit_widths(&base, &mins, available)
    }

    /// Total width of the table, including row padding and the checkbox.
    pub(super) fn table_width_for(&self, cols: &[Column], widths: &[f32]) -> f32 {
        self.table_width_for_extra(cols, widths, 0.0)
    }

    /// Like [`Self::table_width_for`], adding `extra` pixels for fixed
    /// columns outside the configurable set.
    pub(super) fn table_width_for_extra(&self, cols: &[Column], widths: &[f32], extra: f32) -> f32 {
        let needed = Self::table_chrome(cols.len()) + widths.iter().sum::<f32>() + extra;
        let card_inner = main_card_inner_width(self.viewport_width, self.details_layout_enabled());
        needed.max(card_inner)
    }

    pub(super) fn finish_view_resize(&mut self) {
        if self.view_resize.take().is_some() {
            self.config.save();
        }
    }
}

/// Case-insensitive substring test for list filters, without allocating:
/// `needle` must already be lowercased. ASCII text (the common case)
/// compares in place; non-ASCII falls back to a lowercased copy.
pub(super) fn contains_ci(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle.is_ascii() {
        haystack
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
    } else {
        haystack.to_lowercase().contains(needle)
    }
}

/// True when an autorun entry matches a sidebar filter.
pub(super) fn autorun_matches_kind(entry: &AutorunEntry, filter: super::AutorunFilter) -> bool {
    use super::AutorunFilter;
    match filter {
        AutorunFilter::All => true,
        AutorunFilter::Registry => matches!(entry.kind, AutorunKind::Run | AutorunKind::RunOnce),
        AutorunFilter::Startup => entry.kind == AutorunKind::StartupFile,
        AutorunFilter::Services => entry.kind == AutorunKind::Service,
        AutorunFilter::Tasks => entry.kind == AutorunKind::ScheduledTask,
    }
}

#[cfg(test)]
mod tests {
    use super::{compare_text, contains_ci};
    use std::cmp::Ordering;

    #[test]
    fn contains_ci_matches_case_insensitively() {
        assert!(contains_ci("Microsoft Edge", "edge"));
        assert!(contains_ci(
            "Microsoft Edge",
            "MICROSOFT".to_lowercase().as_str()
        ));
        assert!(!contains_ci("Microsoft Edge", "firefox"));
        assert!(contains_ci("anything", ""));
        assert!(!contains_ci("short", "longer-needle"));
        // Non-ASCII falls back to full lowercasing.
        assert!(contains_ci("Äpfel Kuchen", "äpfel"));
        assert!(!contains_ci("Äpfel Kuchen", "birne"));
    }

    #[test]
    fn compare_text_is_case_insensitive_and_puts_empty_last() {
        assert_eq!(compare_text("alpha", "Beta"), Ordering::Less);
        assert_eq!(compare_text("  ", "alpha"), Ordering::Greater);
        assert_eq!(compare_text("Äpfel", "äpfel"), Ordering::Equal);
    }
}
