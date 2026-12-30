//! Install results table columns, width fitting, sorting, and resize.

use super::super::column_menu::{self, ColumnMenuEntry};
use super::super::table::{GroupedRow, MAX_WIDTH, compare_text, fit_widths, main_card_inner_width};
use super::{COL_ACTION, PergoApp, TABLE_GAP};
use crate::ui::theme;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::sources::catalog::{self, InstallCandidate};

/// One column of the Install results table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InstallColumn {
    Name,
    Id,
    Version,
    Source,
    Released,
    Created,
    Downloads,
    Website,
    Publisher,
    Description,
}

/// Optional extra columns, toggled from the Columns popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InstallExtra {
    Publisher,
    Description,
}

impl InstallExtra {
    const ALL: [Self; 2] = [Self::Publisher, Self::Description];

    fn key(self) -> &'static str {
        match self {
            Self::Publisher => "publisher",
            Self::Description => "description",
        }
    }
}

impl InstallColumn {
    const BASE: [Self; 8] = [
        Self::Name,
        Self::Id,
        Self::Version,
        Self::Source,
        Self::Downloads,
        Self::Released,
        Self::Created,
        Self::Website,
    ];

    fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "name" => Self::Name,
            "id" => Self::Id,
            "version" => Self::Version,
            "source" => Self::Source,
            "released" => Self::Released,
            "created" => Self::Created,
            "downloads" => Self::Downloads,
            "website" => Self::Website,
            "publisher" => Self::Publisher,
            "description" => Self::Description,
            _ => return None,
        })
    }

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Id => "id",
            Self::Version => "version",
            Self::Source => "source",
            Self::Released => "released",
            Self::Created => "created",
            Self::Downloads => "downloads",
            Self::Website => "website",
            Self::Publisher => "publisher",
            Self::Description => "description",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Id => "ID",
            Self::Version => "Version",
            Self::Source => "Source",
            Self::Released => "Released",
            Self::Created => "Created",
            Self::Downloads => "Downloads",
            Self::Website => "Website",
            Self::Publisher => "Publisher",
            Self::Description => "Description",
        }
    }

    fn default_width(self) -> f32 {
        match self {
            Self::Name => 108.0,
            Self::Id | Self::Website => 130.0,
            Self::Version => 56.0,
            Self::Source => 52.0,
            Self::Released | Self::Created => 76.0,
            Self::Downloads => 78.0,
            Self::Publisher => 110.0,
            Self::Description => 160.0,
        }
    }

    fn min_width(self) -> f32 {
        match self {
            Self::Name | Self::Publisher => 64.0,
            Self::Id | Self::Website => 72.0,
            Self::Version | Self::Source => 48.0,
            Self::Released | Self::Created => 60.0,
            Self::Downloads => 58.0,
            Self::Description => 96.0,
        }
    }
}

/// Start state of an Install column drag.
#[derive(Clone)]
pub(super) struct InstallResizeOrigin {
    col: InstallColumn,
    start_x: f32,
    start_width: f32,
    start_widths: Vec<f32>,
}

/// Payload carried by GPUI while an Install column handle is dragged.
#[derive(Clone)]
struct InstallDrag {
    col: InstallColumn,
}

impl Render for InstallDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl PergoApp {
    pub(super) fn visible_install_columns(&self) -> Vec<InstallColumn> {
        let defaults: Vec<&'static str> = InstallColumn::BASE.iter().map(|col| col.key()).collect();
        let extras: Vec<&'static str> = InstallExtra::ALL.iter().map(|col| col.key()).collect();
        self.config
            .visible_columns_for("install", &defaults, &extras)
            .iter()
            .filter_map(|key| InstallColumn::from_key(key))
            .collect()
    }

    fn configured_install_column_width(&self, col: InstallColumn) -> f32 {
        self.config
            .column_widths
            .get(&format!("install.{}", col.key()))
            .copied()
            .filter(|w| w.is_finite())
            .unwrap_or_else(|| col.default_width())
            .clamp(col.min_width(), MAX_WIDTH)
    }

    fn install_table_chrome(cols: &[InstallColumn]) -> f32 {
        let pad_l: f32 = theme::ROW_PAD_L.into();
        let pad_r: f32 = theme::ROW_PAD_R.into();
        16.0 + pad_l + pad_r + TABLE_GAP * cols.len() as f32 + COL_ACTION
    }

    pub(super) fn fitted_install_widths(&self, cols: &[InstallColumn]) -> Vec<f32> {
        let saved = cols
            .iter()
            .any(|&col| self.config.column_width("install", col.key()).is_some());
        let preferred: Vec<f32> = cols
            .iter()
            .map(|&col| self.configured_install_column_width(col))
            .collect();
        if saved {
            return preferred;
        }
        let mins: Vec<f32> = cols.iter().map(|&col| col.min_width()).collect();
        let available = (main_card_inner_width(self.viewport_width, self.details_layout_enabled())
            - Self::install_table_chrome(cols))
        .max(0.0);
        fit_widths(&preferred, &mins, available)
    }

    fn set_install_column_width(&mut self, col: InstallColumn, width: f32) {
        let width = width.clamp(col.min_width(), MAX_WIDTH);
        self.config.column_widths.insert(
            format!("install.{}", col.key()),
            (width * 10.0).round() / 10.0,
        );
    }

    fn finish_install_resize(&mut self) {
        if self.install.resize_origin.take().is_some() {
            self.config.save();
        }
    }

    /// Size one Install column to fit its sampled content (double-click on
    /// the column separator).
    fn auto_fit_install_column(
        &mut self,
        col: InstallColumn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let texts: Vec<String> = self
            .install
            .results
            .iter()
            .take(300)
            .map(|c| match col {
                InstallColumn::Name => c.name.clone(),
                InstallColumn::Id => c.id.clone(),
                InstallColumn::Version => c.version.clone(),
                InstallColumn::Source => c.source.clone(),
                InstallColumn::Released => c.release_date.clone(),
                InstallColumn::Created => c.created.clone(),
                InstallColumn::Downloads => c.downloads.clone(),
                InstallColumn::Website => c.homepage.clone(),
                InstallColumn::Publisher => c.publisher.clone(),
                InstallColumn::Description => c.description.clone(),
            })
            .collect();
        if texts.is_empty() {
            return;
        }
        let width = super::super::table::measure_text_width(window, &texts)
            .clamp(col.min_width(), MAX_WIDTH);
        self.set_install_column_width(col, width);
        self.install.resize_origin = None;
        self.config.save();
        cx.notify();
    }

    pub(super) fn toggle_install_sort(&mut self, col: InstallColumn) {
        self.install.sort = match self.install.sort {
            Some((c, true)) if c == col => Some((col, false)),
            Some((c, false)) if c == col => None,
            _ => Some((col, true)),
        };
    }

    pub(super) fn install_table_width(&self, cols: &[InstallColumn]) -> f32 {
        let widths: f32 = self.fitted_install_widths(cols).iter().sum();
        Self::install_table_chrome(cols) + widths
    }

    /// Flatten sorted results into source-grouped virtual rows, in search
    /// source order (unknown sources keep first-seen order). Collapsed
    /// groups contribute only their header.
    pub(super) fn grouped_install_rows(&self, visible: &[usize]) -> Vec<GroupedRow> {
        let mut order = catalog::search_sources(&self.config.enabled_managers);
        for &idx in visible {
            if let Some(candidate) = self.install.results.get(idx)
                && !order.iter().any(|s| s == &candidate.source)
            {
                order.push(candidate.source.clone());
            }
        }
        let mut rows = Vec::new();
        for source in &order {
            let indices: Vec<usize> = visible
                .iter()
                .copied()
                .filter(|&idx| {
                    self.install
                        .results
                        .get(idx)
                        .is_some_and(|c| &c.source == source)
                })
                .collect();
            if indices.is_empty() {
                continue;
            }
            rows.push(GroupedRow::Header {
                source: source.clone(),
                indices: indices.clone(),
            });
            if !self.collapsed.contains(source) {
                rows.extend(indices.into_iter().map(GroupedRow::Item));
            }
        }
        rows
    }

    pub(super) fn sort_install_rows(&self, visible: &mut [usize]) {
        let Some((col, asc)) = self.install.sort else {
            return;
        };
        let results = &self.install.results;
        visible.sort_by(|&a, &b| {
            let (Some(ca), Some(cb)) = (results.get(a), results.get(b)) else {
                return std::cmp::Ordering::Equal;
            };
            let ord = compare_install(ca, cb, col);
            if asc { ord } else { ord.reverse() }
        });
    }

    pub(super) fn install_resize_handle(
        &self,
        col: InstallColumn,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self
            .install
            .resize_origin
            .as_ref()
            .is_some_and(|o| o.col == col);
        div()
            .id(SharedString::from(format!(
                "install-col-resize-{}",
                col.key()
            )))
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
            .on_drag(InstallDrag { col }, |drag, _, _, cx| {
                cx.stop_propagation();
                cx.new(|_| drag.clone())
            })
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<InstallDrag>, _, cx| {
                    let InstallDrag { col } = *e.drag(cx);
                    let Some(origin) = this.install.resize_origin.clone() else {
                        return;
                    };
                    if origin.col != col {
                        return;
                    }
                    let cols = this.visible_install_columns();
                    let Some(idx) = cols.iter().position(|&c| c == col) else {
                        return;
                    };
                    let delta = f32::from(e.event.position.x) - origin.start_x;
                    let mut widths = origin.start_widths.clone();
                    if let Some(width) = widths.get_mut(idx) {
                        *width = (origin.start_width + delta).clamp(col.min_width(), MAX_WIDTH);
                    }
                    for (col, width) in cols.iter().zip(widths) {
                        this.set_install_column_width(*col, width);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if e.click_count >= 2 {
                        this.auto_fit_install_column(col, window, cx);
                        return;
                    }
                    let cols = this.visible_install_columns();
                    let widths = this.fitted_install_widths(&cols);
                    let idx = cols.iter().position(|&c| c == col).unwrap_or(0);
                    this.install.resize_origin = Some(InstallResizeOrigin {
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
                    this.finish_install_resize();
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_install_resize();
                    cx.notify();
                }),
            )
    }

    /// Toolbar button that opens the Install Columns popover.
    pub(super) fn render_install_columns_button(
        &self,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let defaults: Vec<&'static str> = InstallColumn::BASE.iter().map(|col| col.key()).collect();
        let extras: Vec<&'static str> = InstallExtra::ALL.iter().map(|col| col.key()).collect();
        let entries: Vec<ColumnMenuEntry> = self
            .config
            .column_order_for("install", &defaults, &extras)
            .into_iter()
            .filter_map(|key| {
                let key = extras
                    .iter()
                    .chain(defaults.iter())
                    .find(|k| **k == key.as_str())
                    .copied()?;
                let extra = extras.contains(&key);
                let col = InstallColumn::from_key(key)?;
                Some(ColumnMenuEntry {
                    key,
                    label: col.label(),
                    extra,
                    visible: self.config.is_column_visible("install", key, extra),
                })
            })
            .collect();
        column_menu::render_columns_popover(
            column_menu::ColumnMenuSpec {
                popover_id: "install-columns-popover",
                trigger_id: "install-columns-btn",
                scope: "install",
                defaults,
                extras,
            },
            entries,
            !compact,
            cx.entity().downgrade(),
        )
    }
}

fn compare_install(
    a: &InstallCandidate,
    b: &InstallCandidate,
    col: InstallColumn,
) -> std::cmp::Ordering {
    match col {
        InstallColumn::Name => compare_text(&a.name, &b.name),
        InstallColumn::Id => compare_text(&a.id, &b.id),
        InstallColumn::Version => compare_text(&a.version, &b.version),
        InstallColumn::Source => compare_text(&a.source, &b.source),
        InstallColumn::Released => compare_text(&a.release_date, &b.release_date),
        InstallColumn::Created => compare_text(&a.created, &b.created),
        InstallColumn::Downloads => compare_downloads(&a.downloads, &b.downloads),
        InstallColumn::Website => compare_text(&a.homepage, &b.homepage),
        InstallColumn::Publisher => compare_text(&a.publisher, &b.publisher),
        InstallColumn::Description => compare_text(&a.description, &b.description),
    }
}

/// Rough download count from text like `1.2B/mo` or `10.7K total`.
/// Missing values return -1 so they sort first in ascending order.
fn download_amount(text: &str) -> f64 {
    let t = text.trim();
    let num: String = t
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if num.is_empty() {
        return -1.0;
    }
    let base: f64 = num.parse().unwrap_or(0.0);
    let mult = match t.chars().nth(num.len()) {
        Some('B') => 1_000_000_000.0,
        Some('M') => 1_000_000.0,
        Some('K') => 1_000.0,
        _ => 1.0,
    };
    base * mult
}

fn compare_downloads(x: &str, y: &str) -> std::cmp::Ordering {
    download_amount(x)
        .partial_cmp(&download_amount(y))
        .unwrap_or(std::cmp::Ordering::Equal)
}

#[cfg(test)]
mod tests {
    use super::{InstallCandidate, InstallColumn, compare_install, download_amount};
    use std::cmp::Ordering;

    fn candidate(name: &str, downloads: &str) -> InstallCandidate {
        InstallCandidate {
            name: name.to_string(),
            downloads: downloads.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn install_column_keys_roundtrip() {
        for col in InstallColumn::BASE
            .into_iter()
            .chain([InstallColumn::Publisher, InstallColumn::Description])
        {
            assert_eq!(InstallColumn::from_key(col.key()), Some(col));
        }
        assert_eq!(InstallColumn::from_key("unknown"), None);
    }

    #[test]
    fn parses_download_text() {
        assert_eq!(download_amount(""), -1.0);
        assert_eq!(download_amount("—"), -1.0);
        assert_eq!(download_amount("999"), 999.0);
        assert_eq!(download_amount("10.7K total"), 10_700.0);
        assert_eq!(download_amount("753.7M/mo"), 753_700_000.0);
        assert_eq!(download_amount("1.2B/mo"), 1_200_000_000.0);
    }

    #[test]
    fn sorts_install_rows_by_name_and_downloads() {
        let zeta = candidate("Zeta", "2.0K/mo");
        let alpha = candidate("alpha", "1.0M/mo");
        let missing = candidate("mid", "");
        assert_eq!(
            compare_install(&alpha, &zeta, InstallColumn::Name),
            Ordering::Less
        );
        assert_eq!(
            compare_install(&zeta, &alpha, InstallColumn::Downloads),
            Ordering::Less
        );
        assert_eq!(
            compare_install(&missing, &zeta, InstallColumn::Downloads),
            Ordering::Less
        );
        assert_eq!(
            compare_install(&zeta, &missing, InstallColumn::Released),
            Ordering::Equal
        );
    }
}
