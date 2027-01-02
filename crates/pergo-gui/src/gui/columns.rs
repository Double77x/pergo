//! Package table columns: resizable widths, optional metadata columns, and
//! the Columns popover.

use super::PergoApp;
use super::column_menu::{self, ColumnMenuEntry};
use super::table::{MAX_WIDTH, compare_text, fit_widths};
use crate::ui::icons;
use crate::ui::theme;
use crate::ui::widgets::{
    app_icon, column_label, flag_badge, queue_badge_slot, source_color, source_icon, truncated_text,
};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::model::Package;
use pergo_core::messages::ItemState;
use pergo_core::sources::release::{days_old, info_key};

/// A column in the package table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Column {
    Name,
    Id,
    Version,
    Available,
    Released,
    Source,
    Publisher,
    Homepage,
    Description,
}

/// An optional extra column, toggled from the Columns popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ExtraColumn {
    Publisher,
    Homepage,
}

impl ExtraColumn {
    pub(super) const ALL: [Self; 2] = [Self::Publisher, Self::Homepage];

    fn key(self) -> &'static str {
        match self {
            Self::Publisher => "publisher",
            Self::Homepage => "homepage",
        }
    }
}

impl Column {
    /// All Updates columns in default popover order. Optional columns listed
    /// here still need opt-in through `ExtraColumn`.
    const DEFAULT_ORDER: [Self; 9] = [
        Self::Name,
        Self::Id,
        Self::Description,
        Self::Publisher,
        Self::Version,
        Self::Available,
        Self::Released,
        Self::Source,
        Self::Homepage,
    ];

    fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "name" => Self::Name,
            "id" => Self::Id,
            "version" => Self::Version,
            "available" => Self::Available,
            "released" => Self::Released,
            "source" => Self::Source,
            "publisher" => Self::Publisher,
            "homepage" => Self::Homepage,
            "description" => Self::Description,
            _ => return None,
        })
    }

    fn key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Id => "id",
            Self::Version => "version",
            Self::Available => "available",
            Self::Released => "released",
            Self::Source => "source",
            Self::Publisher => "publisher",
            Self::Homepage => "homepage",
            Self::Description => "description",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Id => "ID",
            Self::Version => "Version",
            Self::Available => "Available",
            Self::Released => "Released",
            Self::Source => "Source",
            Self::Publisher => "Publisher",
            Self::Homepage => "Website",
            Self::Description => "Description",
        }
    }

    fn default_width(self) -> f32 {
        match self {
            Self::Name => 170.0,
            Self::Id | Self::Released | Self::Homepage => 190.0,
            Self::Version | Self::Available => 88.0,
            Self::Source => 64.0,
            Self::Publisher => 140.0,
            Self::Description => 220.0,
        }
    }

    fn min_width(self) -> f32 {
        match self {
            Self::Name | Self::Id => 80.0,
            Self::Version | Self::Available => 64.0,
            Self::Released => 110.0,
            Self::Source => 52.0,
            Self::Publisher => 72.0,
            Self::Homepage => 84.0,
            Self::Description => 96.0,
        }
    }
}

/// Start state of a column drag.
#[derive(Clone)]
pub(super) struct ResizeOrigin {
    pub(super) col: Column,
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
    /// Visible table columns for the Updates table, in saved order.
    pub(super) fn visible_columns(&self) -> Vec<Column> {
        let defaults: Vec<&'static str> =
            Column::DEFAULT_ORDER.iter().map(|col| col.key()).collect();
        let extras: Vec<&'static str> = ExtraColumn::ALL.iter().map(|col| col.key()).collect();
        self.config
            .visible_columns_for("updates", &defaults, &extras)
            .iter()
            .filter_map(|key| Column::from_key(key))
            .collect()
    }

    fn configured_column_width(&self, col: Column) -> f32 {
        self.config
            .column_width("updates", col.key())
            .filter(|w| w.is_finite())
            .unwrap_or_else(|| col.default_width())
            .clamp(col.min_width(), MAX_WIDTH)
    }

    pub(super) fn fitted_column_widths(&self, cols: &[Column]) -> Vec<f32> {
        let saved = cols
            .iter()
            .any(|&col| self.config.column_width("updates", col.key()).is_some());
        let preferred: Vec<f32> = cols
            .iter()
            .map(|&col| self.configured_column_width(col))
            .collect();
        if saved {
            return preferred;
        }
        let mins: Vec<f32> = cols.iter().map(|&col| col.min_width()).collect();
        fit_widths(&preferred, &mins, self.table_available(cols.len()))
    }

    fn set_column_width(&mut self, col: Column, width: f32) {
        let width = width.clamp(col.min_width(), MAX_WIDTH);
        self.config.set_column_width("updates", col.key(), width);
    }

    pub(super) fn finish_resize(&mut self) {
        if self.resize_origin.take().is_some() {
            self.config.save();
        }
    }

    /// Size one Updates column to fit its sampled content (double-click on
    /// the column separator).
    fn auto_fit_updates_column(
        &mut self,
        col: Column,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let texts: Vec<String> = self
            .filtered_indices()
            .iter()
            .take(300)
            .filter_map(|&i| self.packages.get(i))
            .map(|p| match col {
                Column::Name => p.name.clone(),
                Column::Id => p.id.clone(),
                Column::Version => p.current.clone(),
                Column::Available => p.available.clone(),
                Column::Released => self.release_cell_text(p, true),
                Column::Source => p.source.clone(),
                Column::Publisher | Column::Homepage | Column::Description => {
                    let key = pergo_core::sources::release::info_key(&p.source, &p.id);
                    let info = self.package_info.get(&key);
                    match col {
                        Column::Publisher => {
                            info.and_then(|i| i.publisher.clone()).unwrap_or_default()
                        }
                        Column::Homepage => {
                            info.and_then(|i| i.homepage.clone()).unwrap_or_default()
                        }
                        _ => info.and_then(|i| i.description.clone()).unwrap_or_default(),
                    }
                }
            })
            .collect();
        if texts.is_empty() {
            return;
        }
        let width =
            super::table::measure_text_width(window, &texts).clamp(col.min_width(), MAX_WIDTH);
        self.set_column_width(col, width);
        self.resize_origin = None;
        self.config.save();
        cx.notify();
    }

    /// Cycle the sort of a column: ascending, descending, then default order.
    pub(super) fn toggle_column_sort(&mut self, col: Column) {
        self.sort = match self.sort {
            Some((c, true)) if c == col => Some((col, false)),
            Some((c, false)) if c == col => None,
            _ => Some((col, true)),
        };
    }

    /// Sort package row indices by the active sort column, if any.
    pub(super) fn sort_package_indices(&self, idxs: &mut [usize]) {
        let Some((col, asc)) = self.sort else {
            return;
        };
        let items = self.active();
        idxs.sort_by(|&a, &b| {
            let (Some(pa), Some(pb)) = (items.get(a), items.get(b)) else {
                return std::cmp::Ordering::Equal;
            };
            let ord = self.compare_packages(pa, pb, col);
            if asc { ord } else { ord.reverse() }
        });
    }

    fn compare_packages(&self, a: &Package, b: &Package, col: Column) -> std::cmp::Ordering {
        // Shared case-insensitive text order (empty values last). It avoids
        // two lowercase allocations per comparison in this sort.
        let text = compare_text;
        let field = |p: &Package| -> &str {
            let Some(info) = self.package_info.get(&info_key(&p.source, &p.id)) else {
                return "";
            };
            match col {
                Column::Released => info.release_date.as_deref(),
                Column::Publisher => info.publisher.as_deref(),
                Column::Homepage => info.homepage.as_deref(),
                Column::Description => info.description.as_deref(),
                _ => None,
            }
            .unwrap_or("")
        };
        match col {
            Column::Name => text(&a.name, &b.name),
            Column::Id => text(&a.id, &b.id),
            Column::Version => text(&a.current, &b.current),
            Column::Available => text(&a.available, &b.available),
            Column::Source => text(&a.source, &b.source),
            Column::Released | Column::Publisher | Column::Homepage | Column::Description => {
                text(field(a), field(b))
            }
        }
    }

    /// Total width of the Updates table from widths that are already fitted.
    pub(super) fn updates_table_width(cols: &[Column], widths: &[f32]) -> f32 {
        Self::table_chrome(cols.len()) + widths.iter().sum::<f32>()
    }

    /// Table header row with drag handles on the right edge of each column.
    pub(super) fn render_table_header(
        &self,
        idxs: &[usize],
        cols: &[Column],
        widths: &[f32],
        cx: &mut Context<Self>,
    ) -> Div {
        let state = self.selection_state(idxs);
        let mut inner = div()
            .h_full()
            .w_full()
            .flex()
            .items_center()
            .gap(theme::COL_GAP)
            .pl(theme::ROW_PAD_L)
            .pr(theme::ROW_PAD_R)
            .child(
                theme::checkbox_state("select-all", state)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_all_filtered();
                        cx.notify();
                    })),
            );
        for (&col, &width) in cols.iter().zip(widths) {
            let arrow = match self.sort {
                Some((c, true)) if c == col => " ↑",
                Some((c, false)) if c == col => " ↓",
                _ => "",
            };
            inner = inner.child(
                div()
                    .relative()
                    .h_full()
                    .w(px(width))
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id(SharedString::from(format!("pkg-sort-{}", col.key())))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_column_sort(col);
                                cx.notify();
                            }))
                            .child(column_label(SharedString::from(format!(
                                "{}{arrow}",
                                col.label()
                            )))),
                    )
                    .child(self.resize_handle(col, cx)),
            );
        }
        div()
            .h(theme::H_TABLE_HEAD)
            .flex_none()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(theme::line())
            .px(px(8.))
            .child(inner)
    }

    fn resize_handle(&self, col: Column, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.resize_origin.as_ref().is_some_and(|o| o.col == col);
        div()
            .id(SharedString::from(format!("col-resize-{}", col.key())))
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-6.))
            .w(px(12.))
            .flex()
            .justify_center()
            .occlude()
            .cursor(CursorStyle::ResizeColumn)
            .hover(|s| s.bg(theme::wash()))
            .child(div().w(px(2.)).h_full().rounded(px(1.)).bg(if active {
                theme::signal()
            } else {
                theme::divider()
            }))
            .on_drag(ColumnDrag { col }, |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| drag.clone())
            })
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<ColumnDrag>, _, cx| {
                    let ColumnDrag { col } = *e.drag(cx);
                    let Some(origin) = this.resize_origin.clone() else {
                        return;
                    };
                    if origin.col != col {
                        return;
                    }
                    let cols = this.visible_columns();
                    let Some(idx) = cols.iter().position(|&c| c == col) else {
                        return;
                    };
                    let delta = f32::from(e.event.position.x) - origin.start_x;
                    let mut widths = origin.start_widths.clone();
                    if let Some(width) = widths.get_mut(idx) {
                        *width = (origin.start_width + delta).clamp(col.min_width(), MAX_WIDTH);
                    }
                    for (col, width) in cols.iter().zip(widths) {
                        this.set_column_width(*col, width);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    if e.click_count >= 2 {
                        cx.stop_propagation();
                        this.auto_fit_updates_column(col, window, cx);
                        return;
                    }
                    let cols = this.visible_columns();
                    let widths = this.fitted_column_widths(&cols);
                    let idx = cols.iter().position(|&c| c == col).unwrap_or(0);
                    this.resize_origin = Some(ResizeOrigin {
                        col,
                        start_x: f32::from(e.position.x),
                        start_width: widths.get(idx).copied().unwrap_or(0.0),
                        start_widths: widths,
                    });
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_resize();
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_resize();
                    cx.notify();
                }),
            )
    }

    /// Cells after the row checkbox, in the same order and widths as the header.
    pub(super) fn render_row_cells(
        &self,
        i: usize,
        p: &Package,
        job_state: Option<ItemState>,
        is_updates: bool,
        cols: &[Column],
        widths: &[f32],
    ) -> Vec<AnyElement> {
        cols.iter()
            .copied()
            .zip(widths.iter().copied())
            .map(|(col, width)| {
                let inner: AnyElement = match col {
                    Column::Name => {
                        let icon = self.icons.get(&icons::package_key(p));
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .w_full()
                            .min_w_0()
                            .child(app_icon(icon))
                            .child(queue_badge_slot(
                                self.queue_position_package(&p.source, &p.id),
                                self.queue_paused,
                            ))
                            .child(
                                truncated_text(("pkg-name", i), p.name.clone())
                                    .flex_1()
                                    .text_size(theme::FS_13)
                                    .text_color(theme::text()),
                            )
                            .child(flag_badge(
                                self.package_info.get(&info_key(&p.source, &p.id)).and_then(
                                    pergo_core::sources::release::ReleaseInfo::flag_label,
                                ),
                            ))
                            .into_any_element()
                    }
                    Column::Id => truncated_text(("pkg-id", i), p.id.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Version => match (is_updates, job_state) {
                        (false, Some(state)) => {
                            self.job_cell(state, &p.source, &p.id).into_any_element()
                        }
                        _ => truncated_text(("pkg-current", i), p.current.clone())
                            .text_size(rems(0.8125))
                            .text_color(theme::text_muted())
                            .into_any_element(),
                    },
                    Column::Available => match job_state {
                        Some(state) => self.job_cell(state, &p.source, &p.id).into_any_element(),
                        None => truncated_text(("pkg-available", i), p.available.clone())
                            .text_size(rems(0.8125))
                            .text_color(theme::text())
                            .into_any_element(),
                    },
                    Column::Released => {
                        let text = self.release_cell_text(p, is_updates);
                        truncated_text(("pkg-released", i), text)
                            .text_size(rems(0.8125))
                            .text_color(theme::text_muted())
                            .into_any_element()
                    }
                    Column::Source => div()
                        .flex()
                        .items_center()
                        .gap(theme::GAP_SM)
                        .min_w_0()
                        .child(source_icon(&p.source))
                        .child(
                            truncated_text(("pkg-source", i), p.source.clone())
                                .flex_1()
                                .text_size(rems(0.8125))
                                .text_color(source_color(&p.source)),
                        )
                        .into_any_element(),
                    Column::Publisher | Column::Homepage | Column::Description => {
                        let (text, dim) = self.extra_cell_text(p, col);
                        let id = SharedString::from(format!("pkg-{}-{i}", col.key()));
                        truncated_text(id, text)
                            .text_size(rems(0.8125))
                            .text_color(if dim {
                                theme::text_subtle()
                            } else {
                                theme::text_muted()
                            })
                            .into_any_element()
                    }
                };
                div()
                    .w(px(width))
                    .flex_none()
                    .min_w_0()
                    .child(inner)
                    .into_any_element()
            })
            .collect()
    }

    pub(super) fn release_cell_text(&self, p: &Package, is_updates: bool) -> String {
        if !is_updates {
            return "—".to_string();
        }
        let key = info_key(&p.source, &p.id);
        if self.info_pending.contains(&key) {
            return "…".to_string();
        }
        let Some(date) = self
            .package_info
            .get(&key)
            .and_then(|info| info.release_date.as_deref())
        else {
            return "—".to_string();
        };
        match days_old(date) {
            Some(0) => format!("{date} · today"),
            Some(1) => format!("{date} · 1 day"),
            Some(days) => format!("{date} · {days} days"),
            None => date.to_string(),
        }
    }

    /// Text and dimmed flag for an optional metadata cell.
    fn extra_cell_text(&self, p: &Package, col: Column) -> (String, bool) {
        let key = info_key(&p.source, &p.id);
        if self.info_pending.contains(&key) {
            return ("…".to_string(), true);
        }
        let info = self.package_info.get(&key);
        let value = match col {
            Column::Publisher => info.and_then(|i| i.publisher.as_deref()),
            Column::Homepage => info.and_then(|i| i.homepage.as_deref()),
            Column::Description => info.and_then(|i| i.description.as_deref()),
            _ => None,
        };
        match value {
            Some(text) => (text.to_string(), false),
            None => ("—".to_string(), true),
        }
    }

    /// Toolbar button that opens the Columns popover for the Updates table.
    pub(super) fn render_columns_button(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let defaults: Vec<&'static str> =
            Column::DEFAULT_ORDER.iter().map(|col| col.key()).collect();
        let extras: Vec<&'static str> = ExtraColumn::ALL.iter().map(|col| col.key()).collect();
        let entries: Vec<ColumnMenuEntry> = self
            .config
            .column_order_for("updates", &defaults, &extras)
            .into_iter()
            .filter_map(|key| {
                let key = extras
                    .iter()
                    .chain(defaults.iter())
                    .find(|k| **k == key.as_str())
                    .copied()?;
                let extra = extras.contains(&key);
                let col = Column::from_key(key)?;
                Some(ColumnMenuEntry {
                    key,
                    label: col.label(),
                    extra,
                    visible: self.config.is_column_visible("updates", key, extra),
                })
            })
            .collect();
        column_menu::render_columns_popover(
            column_menu::ColumnMenuSpec {
                popover_id: "updates-columns-popover",
                trigger_id: "updates-columns-btn",
                scope: "updates",
                defaults,
                extras,
            },
            entries,
            !compact,
            cx.entity().downgrade(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Column, ExtraColumn};
    use pergo_core::base::config::Config;

    #[test]
    fn default_columns_match_requested_layout() {
        let order: Vec<&str> = Column::DEFAULT_ORDER.iter().map(|col| col.key()).collect();
        assert_eq!(
            order,
            vec![
                "name",
                "id",
                "description",
                "publisher",
                "version",
                "available",
                "released",
                "source",
                "homepage"
            ]
        );
        let extras: Vec<&str> = ExtraColumn::ALL.iter().map(|col| col.key()).collect();
        let mut config = Config::default();
        assert_eq!(
            config.visible_columns_for("updates", &order, &extras),
            vec![
                "name",
                "id",
                "description",
                "version",
                "available",
                "released",
                "source"
            ]
        );
        config.toggle_all_columns("updates", &order, &extras, true);
        assert_eq!(
            config.visible_columns_for("updates", &order, &extras).len(),
            9
        );
        assert_eq!(
            config
                .extra_columns
                .iter()
                .filter(|key| key.as_str() == "updates.publisher")
                .count(),
            1
        );
    }
}
