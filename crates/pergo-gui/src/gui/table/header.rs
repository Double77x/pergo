//! Table header row, column resize handles, and Columns popover trigger.

use super::super::PergoApp;
use super::super::column_menu::{self, ColumnMenuEntry};
use super::{Column, ColumnDrag, MAX_WIDTH, ResizeOrigin, measure_text_width, resize_widths};
use crate::ui::theme;
use crate::ui::widgets::column_label;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

impl PergoApp {
    /// Table header row with drag handles on the right edge of each column.
    pub(in crate::gui) fn render_columns_header(
        &self,
        cols: &[Column],
        scope: &'static str,
        state: theme::CheckState,
        cx: &mut Context<Self>,
    ) -> Div {
        self.render_columns_header_with(cols, scope, Some(state), 0.0, cx)
    }

    /// Header for a table without row selection, with a fixed trailing width
    /// reserved for row actions (for example a Restore button).
    pub(in crate::gui) fn render_columns_header_plain(
        &self,
        cols: &[Column],
        scope: &'static str,
        trailing: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        self.render_columns_header_with(cols, scope, None, trailing, cx)
    }

    fn render_columns_header_with(
        &self,
        cols: &[Column],
        scope: &'static str,
        state: Option<theme::CheckState>,
        trailing: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let widths = self.fitted_widths_extra(cols, scope, trailing);
        let cols: Vec<Column> = cols.to_vec();
        let mut inner = div()
            .h_full()
            .w_full()
            .flex()
            .items_center()
            .gap(theme::COL_GAP)
            .pl(theme::ROW_PAD_L)
            .pr(theme::ROW_PAD_R);
        if let Some(state) = state {
            inner = inner.child(
                theme::checkbox_state("table-select-all", state)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_all_active();
                        cx.notify();
                    })),
            );
        }
        for (col, width) in cols.iter().copied().zip(widths) {
            let arrow = match self.view_sort {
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
                            .id(SharedString::from(format!("sort-{}", col.key())))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_view_sort(col);
                                cx.notify();
                            }))
                            .child(column_label(SharedString::from(format!(
                                "{}{arrow}",
                                col.label()
                            )))),
                    )
                    .child(self.column_resize_handle(col, cols.clone(), scope, cx)),
            );
        }
        if trailing > 0.0 {
            inner = inner.child(div().w(px(trailing)).flex_none());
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

    /// Cell texts sampled for double-click autofit of one column.
    fn column_texts(&self, scope: &str, col: Column) -> Vec<String> {
        const SAMPLE: usize = 300;
        match scope {
            "installed" => self
                .installed_indices()
                .iter()
                .take(SAMPLE)
                .filter_map(|&i| self.installed.get(i))
                .map(|item| crate::gui::installed::installed_column_text(item, col))
                .collect(),
            "autorun" | "services" => self
                .autorun_indices()
                .iter()
                .take(SAMPLE)
                .filter_map(|&i| self.autorun.get(i))
                .map(|entry| crate::gui::autorun_view::autorun_column_text(entry, col))
                .collect(),
            "leftovers" => self
                .leftovers_indices()
                .iter()
                .take(SAMPLE)
                .filter_map(|&i| self.leftovers.items.get(i))
                .map(|item| crate::gui::leftovers::leftover_column_text(item, col))
                .collect(),
            "caches" => self
                .cache_rows()
                .iter()
                .take(SAMPLE)
                .map(|row| self.cache_column_text(row, col))
                .collect(),
            "hidden" => self
                .config
                .hidden_packages
                .iter()
                .take(SAMPLE)
                .map(|pkg| self.hidden_column_text(pkg, col))
                .collect(),
            "search" => self.search_column_texts(col),
            _ => Vec::new(),
        }
    }

    /// Size one column to fit its sampled content (double-click on the
    /// column separator, like Excel autofit).
    fn auto_fit_table_column(
        &mut self,
        scope: &'static str,
        col: Column,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let texts = self.column_texts(scope, col);
        if texts.is_empty() {
            return;
        }
        let width = measure_text_width(window, &texts).clamp(col.min_width(), MAX_WIDTH);
        self.set_table_column_width(scope, col, width);
        self.view_resize = None;
        self.config.save();
        cx.notify();
    }

    fn column_resize_handle(
        &self,
        col: Column,
        cols: Vec<Column>,
        scope: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.view_resize.as_ref().is_some_and(|o| o.col == col);
        let drag_cols = cols.clone();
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
                    let Some(origin) = this.view_resize.clone() else {
                        return;
                    };
                    if origin.col != col {
                        return;
                    }
                    let Some(idx) = drag_cols.iter().position(|&c| c == col) else {
                        return;
                    };
                    let mins: Vec<f32> = drag_cols.iter().map(|&c| c.min_width()).collect();
                    let delta = f32::from(e.event.position.x) - origin.start_x;
                    let widths =
                        resize_widths(&origin.start_widths, &mins, idx, origin.start_width + delta);
                    for (col, width) in drag_cols.iter().zip(widths) {
                        this.set_table_column_width(origin.scope, *col, width);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    if e.click_count >= 2 {
                        cx.stop_propagation();
                        this.auto_fit_table_column(scope, col, window, cx);
                        return;
                    }
                    let widths = this.fitted_widths(&cols, scope);
                    let Some(idx) = cols.iter().position(|&c| c == col) else {
                        return;
                    };
                    this.view_resize = Some(ResizeOrigin {
                        col,
                        scope,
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
                    this.finish_view_resize();
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_view_resize();
                    cx.notify();
                }),
            )
    }

    /// Toolbar button that opens the Columns popover for one view. Every
    /// column is listed in saved order with visibility and reorder controls.
    pub(in crate::gui) fn render_table_columns_button(
        &self,
        defaults: &[Column],
        extras: &[Column],
        scope: &'static str,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let default_keys: Vec<&'static str> = defaults.iter().map(|col| col.key()).collect();
        let extra_keys: Vec<&'static str> = extras.iter().map(|col| col.key()).collect();
        let entries: Vec<ColumnMenuEntry> = self
            .config
            .column_order_for(scope, &default_keys, &extra_keys)
            .into_iter()
            .filter_map(|key| {
                let key = extra_keys
                    .iter()
                    .chain(default_keys.iter())
                    .find(|k| **k == key.as_str())
                    .copied()?;
                let extra = extra_keys.contains(&key);
                let col = Column::from_key(key)?;
                Some(ColumnMenuEntry {
                    key,
                    label: col.label(),
                    extra,
                    visible: self.config.is_column_visible(scope, key, extra),
                })
            })
            .collect();
        let (popover_id, trigger_id) = match scope {
            "installed" => ("installed-columns-popover", "installed-columns-btn"),
            "leftovers" => ("leftovers-columns-popover", "leftovers-columns-btn"),
            "autorun" => ("autorun-columns-popover", "autorun-columns-btn"),
            "services" => ("services-columns-popover", "services-columns-btn"),
            "caches" => ("caches-columns-popover", "caches-columns-btn"),
            "hidden" => ("hidden-columns-popover", "hidden-columns-btn"),
            "search" => ("search-columns-popover", "search-columns-btn"),
            _ => ("columns-popover", "columns-btn"),
        };
        column_menu::render_columns_popover(
            column_menu::ColumnMenuSpec {
                popover_id,
                trigger_id,
                scope,
                defaults: default_keys,
                extras: extra_keys,
            },
            entries,
            !compact,
            cx.entity().downgrade(),
        )
    }
}
