//! Operation history view: finished jobs with outcome, items, and log.

use super::table::compare_text;
use super::{Modal, PergoApp, Tab, plural};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{column_label, rail_row, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::system::history::{self, OperationRecord, OperationStatus};
use std::cmp::Ordering;

/// Sortable History table columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistoryColumn {
    Time,
    Action,
    Kind,
    Result,
    Counts,
    Duration,
}

impl HistoryColumn {
    fn key(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Action => "action",
            Self::Kind => "kind",
            Self::Result => "result",
            Self::Counts => "counts",
            Self::Duration => "duration",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Time => "Time",
            Self::Action => "Action",
            Self::Kind => "Kind",
            Self::Result => "Result",
            Self::Counts => "Ok / Failed",
            Self::Duration => "Duration",
        }
    }
}

impl PergoApp {
    pub(in crate::gui) fn reload_history(&mut self) {
        self.history_records = history::load();
        self.history_loaded = true;
        self.history_dirty = false;
    }

    /// Reload the History rows when a job finished and the view is open.
    pub(super) fn reload_history_if_open(&mut self) {
        if self.tab == Tab::History {
            self.reload_history();
        }
    }

    /// Open the History view from the sidebar footer.
    pub(super) fn open_history(&mut self, cx: &mut Context<Self>) {
        self.set_tab(Tab::History, cx);
    }

    fn toggle_history_sort(&mut self, col: HistoryColumn) {
        self.history_sort = match self.history_sort {
            Some((c, true)) if c == col => Some((col, false)),
            Some((c, false)) if c == col => None,
            _ => Some((col, true)),
        };
    }

    fn clear_history(&mut self) {
        history::clear();
        self.history_records.clear();
        self.history_expanded.clear();
        self.history_loaded = true;
        self.history_dirty = false;
        self.modal = None;
    }

    fn filtered_history(&self) -> Vec<&OperationRecord> {
        let mut entries: Vec<&OperationRecord> = self
            .history_records
            .iter()
            .filter(|record| record_matches(record, &self.filter_text))
            .collect();
        if let Some((col, asc)) = self.history_sort {
            entries.sort_by(|a, b| {
                let ord = compare_history(a, b, col);
                if asc { ord } else { ord.reverse() }
            });
        }
        entries
    }

    fn toggle_history_row(&mut self, id: u64) {
        if !self.history_expanded.remove(&id) {
            self.history_expanded.insert(id);
        }
    }

    /// Sidebar footer row above Settings that opens the app-wide History view.
    pub(in crate::gui) fn render_history_sidebar_row(
        &self,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.tab == Tab::History;
        let count = self.history_records.len();
        let title = if self.history_loaded {
            format!("History · {}", util::format_count(count))
        } else {
            "History".to_string()
        };
        let icon_color = if active {
            theme::signal()
        } else {
            theme::text_subtle()
        };
        if rail {
            return rail_row(
                "side-history",
                title,
                active,
                Icon::new(AssetIconName::ListClock)
                    .size(px(16.))
                    .text_color(icon_color)
                    .into_any_element(),
            )
            .on_click(cx.listener(|this, _, _, cx| this.open_history(cx)))
            .into_any_element();
        }
        let mut row = div()
            .id("side-history")
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(px(8.))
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
            .on_click(cx.listener(|this, _, _, cx| this.open_history(cx)))
            .child(
                Icon::new(AssetIconName::ListClock)
                    .size(px(16.))
                    .text_color(icon_color),
            )
            .child(
                truncated_text("side-history-label", "History")
                    .flex_1()
                    .text_size(theme::FS_13)
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::text_muted()
                    }),
            );
        if self.history_loaded {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child(util::format_count(count)),
            );
        }
        row.into_any_element()
    }

    /// Sidebar card for the History tab: header, spacer, and shared footer.
    pub(in crate::gui) fn render_history_sidebar(
        &self,
        width: f32,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .w(px(width))
            .flex_none()
            .flex()
            .flex_col()
            .rounded(theme::R_CARD)
            .bg(theme::card())
            .border_1()
            .border_color(theme::card_border())
            .overflow_hidden()
            .child(Self::sidebar_header("History", rail, cx))
            .child(div().flex_1().min_h_0())
            .child(self.render_sidebar_footer(Vec::new(), true, rail, cx))
    }

    /// Main card shown while the History view is active.
    pub(super) fn render_history_card(&self, cx: &mut Context<Self>) -> Div {
        let entries = self.filtered_history();
        let total = self.history_records.len();
        let status = if total == 0 {
            "No operations recorded yet.".to_string()
        } else if self.filter_text.is_empty() {
            format!(
                "{total} recorded {}, newest first.",
                plural(total, "operation", "operations")
            )
        } else {
            format!(
                "{} of {total} recorded {} match the filter.",
                entries.len(),
                plural(total, "operation", "operations")
            )
        };
        let kind = if total > 0 {
            ButtonKind::Standard
        } else {
            ButtonKind::Disabled
        };
        let toolbar = div()
            .h(theme::H_CARD_HEAD)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_MD)
            .px(theme::CARD_PAD)
            .border_b_1()
            .border_color(theme::divider())
            .child(theme::type_card_heading(div()).flex_none().child("History"))
            .child(self.filter_box())
            .child(
                truncated_text("history-status", status)
                    .flex_1()
                    .min_w_0()
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle()),
            )
            .child(
                theme::button_with_icon(
                    "history-clear",
                    AssetIconName::Trash,
                    "Clear history",
                    kind,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.history_records.is_empty() {
                        this.modal = Some(Modal::ConfirmClearHistory);
                        cx.notify();
                    }
                })),
            );
        let header = div()
            .h(theme::H_TABLE_HEAD)
            .flex_none()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(theme::line())
            .px(px(8.))
            .child(
                div()
                    .h_full()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(theme::COL_GAP)
                    .pl(theme::ROW_PAD_L)
                    .pr(theme::ROW_PAD_R)
                    .child(div().w(px(16.)).flex_none())
                    .child(self.history_header_cell(HistoryColumn::Time, Some(132.0), cx))
                    .child(self.history_header_cell(HistoryColumn::Action, None, cx))
                    .child(self.history_header_cell(HistoryColumn::Kind, Some(112.0), cx))
                    .child(self.history_header_cell(HistoryColumn::Result, Some(72.0), cx))
                    .child(self.history_header_cell(HistoryColumn::Counts, Some(88.0), cx))
                    .child(self.history_header_cell(HistoryColumn::Duration, Some(76.0), cx)),
            );
        let banner = self.render_retry_banner(cx);
        let mut list = div()
            .id("history-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px(px(8.))
            .py(theme::GAP_XS)
            .flex()
            .flex_col()
            .gap(theme::ROW_GAP);
        if entries.is_empty() {
            if total == 0 {
                list = list.child(crate::ui::widgets::empty_state(
                    IconName::Info,
                    "No operations recorded yet",
                    "Finished updates, installs, cleanups, and other jobs appear here with their output.",
                ));
            } else {
                list = list.child(crate::ui::widgets::empty_state(
                    IconName::Search,
                    "No operations match the filter",
                    "Change the filter to see the other recorded operations.",
                ));
            }
        } else {
            for (idx, record) in entries.iter().enumerate() {
                let id = record.id;
                let expanded = self.history_expanded.contains(&id);
                let chevron = if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                };
                let mut row = div()
                    .id(("history-row", idx))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .rounded(theme::R_8)
                    .hover(|s| s.bg(theme::wash()))
                    .child(
                        div()
                            .id(("history-head", idx))
                            .h(theme::H_ROW)
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(theme::COL_GAP)
                            .pl(theme::ROW_PAD_L)
                            .pr(theme::ROW_PAD_R)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_history_row(id);
                                cx.notify();
                            }))
                            .child(
                                Icon::new(chevron)
                                    .size(px(14.))
                                    .text_color(theme::text_subtle()),
                            )
                            .child(
                                truncated_text(
                                    ("history-time", idx),
                                    util::timestamp_label(record.started_at),
                                )
                                .w(px(132.))
                                .flex_none()
                                .text_size(rems(0.8125))
                                .text_color(theme::text_muted()),
                            )
                            .child(
                                truncated_text(("history-label", idx), record.label.clone())
                                    .flex_1()
                                    .text_size(rems(0.8125))
                                    .text_color(theme::text()),
                            )
                            .child(
                                truncated_text(("history-kind", idx), record.kind.label())
                                    .w(px(112.))
                                    .flex_none()
                                    .text_size(rems(0.8125))
                                    .text_color(theme::text_muted()),
                            )
                            .child(
                                div()
                                    .w(px(72.))
                                    .flex_none()
                                    .text_size(rems(0.8125))
                                    .text_color(status_color(record.status))
                                    .child(record.status.label()),
                            )
                            .child(
                                div()
                                    .w(px(88.))
                                    .flex_none()
                                    .text_size(rems(0.8125))
                                    .text_color(theme::text_muted())
                                    .child(format!(
                                        "{} / {}",
                                        util::format_count(record.ok),
                                        util::format_count(record.fail)
                                    )),
                            )
                            .child(
                                div()
                                    .w(px(76.))
                                    .flex_none()
                                    .text_size(rems(0.8125))
                                    .text_color(theme::text_subtle())
                                    .child(format_duration(
                                        record.finished_at.saturating_sub(record.started_at),
                                    )),
                            ),
                    );
                if expanded {
                    row = row.child(render_history_detail(record));
                }
                list = list.child(row);
            }
        }
        let mut card = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(theme::R_CARD)
            .bg(theme::card())
            .border_1()
            .border_color(theme::card_border())
            .overflow_hidden()
            .child(toolbar);
        if let Some(banner) = banner {
            card = card.child(banner);
        }
        card.child(header).child(list)
    }

    /// Confirmation modal before clearing every saved record.
    pub(super) fn render_clear_history_confirm(cx: &mut Context<Self>) -> Div {
        super::modals::modal_panel("Clear history")
            .child(super::modals::modal_text(
                "Remove all recorded operations and their logs? This cannot be undone.",
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(theme::GAP_SM)
                    .child(
                        theme::button("history-clear-cancel", "Cancel", ButtonKind::Standard)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        theme::button("history-clear-confirm", "Clear history", ButtonKind::Danger)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.clear_history();
                                this.push_log("Cleared the operation history.".to_string());
                                cx.notify();
                            })),
                    ),
            )
    }
}

impl PergoApp {
    /// One sortable History table header cell; `None` width takes the flex space.
    fn history_header_cell(
        &self,
        col: HistoryColumn,
        width: Option<f32>,
        cx: &mut Context<Self>,
    ) -> Div {
        let arrow = match self.history_sort {
            Some((c, true)) if c == col => " ↑",
            Some((c, false)) if c == col => " ↓",
            _ => "",
        };
        let cell = match width {
            Some(w) => div().w(px(w)).flex_none(),
            None => div().flex_1().min_w_0(),
        };
        cell.h_full().flex().items_center().child(
            div()
                .id(SharedString::from(format!("history-sort-{}", col.key())))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_history_sort(col);
                    cx.notify();
                }))
                .child(column_label(SharedString::from(format!(
                    "{}{arrow}",
                    col.label()
                )))),
        )
    }
}

/// Sort two History records by one column.
fn compare_history(a: &OperationRecord, b: &OperationRecord, col: HistoryColumn) -> Ordering {
    match col {
        HistoryColumn::Time => a.started_at.cmp(&b.started_at),
        HistoryColumn::Action => compare_text(&a.label, &b.label),
        HistoryColumn::Kind => compare_text(a.kind.label(), b.kind.label()),
        HistoryColumn::Result => compare_text(a.status.label(), b.status.label()),
        HistoryColumn::Counts => a.ok.cmp(&b.ok).then(a.fail.cmp(&b.fail)),
        HistoryColumn::Duration => a
            .finished_at
            .saturating_sub(a.started_at)
            .cmp(&b.finished_at.saturating_sub(b.started_at)),
    }
}

fn status_color(status: OperationStatus) -> Rgba {
    match status {
        OperationStatus::Ok => theme::synced(),
        OperationStatus::Failed => theme::danger(),
        OperationStatus::Partial => theme::signal(),
        OperationStatus::Stopped => theme::text_muted(),
    }
}

/// Inline detail under an expanded row: item outcomes and captured log lines.
fn render_history_detail(record: &OperationRecord) -> Div {
    let mut detail = div()
        .pl(px(40.))
        .pr(theme::ROW_PAD_R)
        .pb(theme::GAP_SM)
        .flex()
        .flex_col()
        .gap(theme::GAP_XS);
    if !record.items.is_empty() {
        let mut items = div().flex().flex_col().gap(theme::GAP_XS);
        for item in &record.items {
            let name = if item.name.trim().is_empty() {
                item.id.as_str()
            } else {
                item.name.as_str()
            };
            let mut text = if item.ok {
                format!("{name} · ok")
            } else if let Some(error) = item.error.as_deref().filter(|e| !e.trim().is_empty()) {
                format!("{name} · failed: {error}")
            } else {
                format!("{name} · failed")
            };
            if !item.source.trim().is_empty() {
                text = format!("{text} ({})", item.source);
            }
            items = items.child(
                div()
                    .text_size(rems(0.75))
                    .text_color(if item.ok {
                        theme::text_muted()
                    } else {
                        theme::danger()
                    })
                    .child(text),
            );
        }
        detail = detail.child(items);
    }
    if record.log.is_empty() {
        detail = detail.child(
            div()
                .text_size(rems(0.75))
                .text_color(theme::text_subtle())
                .child("No output lines recorded."),
        );
    } else {
        let mut log = theme::type_mono(div())
            .flex()
            .flex_col()
            .max_h(px(180.))
            .overflow_y_scrollbar()
            .rounded(theme::R_8)
            .bg(theme::wash())
            .px(theme::GAP_SM)
            .py(theme::GAP_XS);
        for line in &record.log {
            log = log.child(line.clone());
        }
        detail = detail.child(log);
    }
    detail
}

/// True when the filter text matches the record's label, kind, result, or
/// one of its items.
fn record_matches(record: &OperationRecord, needle: &str) -> bool {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return true;
    }
    if record.label.to_lowercase().contains(&needle)
        || record.kind.label().to_lowercase().contains(&needle)
        || record.status.label().to_lowercase().contains(&needle)
    {
        return true;
    }
    record.items.iter().any(|item| {
        item.name.to_lowercase().contains(&needle)
            || item.id.to_lowercase().contains(&needle)
            || item.source.to_lowercase().contains(&needle)
            || item
                .error
                .as_deref()
                .is_some_and(|error| error.to_lowercase().contains(&needle))
    })
}

/// Short duration text: `12s`, `3m 5s`, `2h 4m`.
fn format_duration(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m {}s", seconds / 60, seconds % 60)
    } else {
        format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::{HistoryColumn, compare_history, format_duration, record_matches};
    use pergo_core::system::history::{
        OperationItem, OperationKind, OperationRecord, OperationStatus,
    };
    use std::cmp::Ordering;

    fn record() -> OperationRecord {
        OperationRecord {
            id: 1,
            kind: OperationKind::Update,
            label: "Update Node.js".to_string(),
            started_at: 100,
            finished_at: 112,
            status: OperationStatus::Partial,
            ok: 1,
            fail: 1,
            items: vec![
                OperationItem {
                    source: "winget".to_string(),
                    id: "OpenJS.NodeJS".to_string(),
                    name: "Node.js".to_string(),
                    ok: true,
                    error: None,
                },
                OperationItem {
                    source: "scoop".to_string(),
                    id: "ripgrep".to_string(),
                    name: "ripgrep".to_string(),
                    ok: false,
                    error: Some("download failed".to_string()),
                },
            ],
            log: vec!["done".to_string()],
        }
    }

    #[test]
    fn filter_matches_label_kind_status_and_items() {
        let r = record();
        assert!(record_matches(&r, ""));
        assert!(record_matches(&r, "node"));
        assert!(record_matches(&r, "update"));
        assert!(record_matches(&r, "partial"));
        assert!(record_matches(&r, "scoop"));
        assert!(record_matches(&r, "OpenJS"));
        assert!(record_matches(&r, "download failed"));
        assert!(!record_matches(&r, "firefox"));
    }

    #[test]
    fn history_columns_sort_records() {
        let mut a = record();
        let mut b = record();
        a.id = 1;
        a.label = "Alpha".to_string();
        a.started_at = 100;
        a.finished_at = 110;
        a.ok = 1;
        a.fail = 4;
        b.id = 2;
        b.label = "Beta".to_string();
        b.started_at = 200;
        b.finished_at = 240;
        b.ok = 5;
        b.fail = 0;
        assert_eq!(compare_history(&a, &b, HistoryColumn::Time), Ordering::Less);
        assert_eq!(
            compare_history(&a, &b, HistoryColumn::Action),
            Ordering::Less
        );
        assert_eq!(
            compare_history(&a, &b, HistoryColumn::Duration),
            Ordering::Less
        );
        assert_eq!(
            compare_history(&a, &b, HistoryColumn::Counts),
            Ordering::Less
        );
        assert_eq!(
            compare_history(&b, &a, HistoryColumn::Counts),
            Ordering::Greater
        );
        assert_eq!(
            compare_history(&b, &b, HistoryColumn::Result),
            Ordering::Equal
        );
    }

    #[test]
    fn duration_formats_seconds_minutes_and_hours() {
        assert_eq!(format_duration(0), "0s");
        assert_eq!(format_duration(59), "59s");
        assert_eq!(format_duration(60), "1m 0s");
        assert_eq!(format_duration(185), "3m 5s");
        assert_eq!(format_duration(3600), "1h 0m");
        assert_eq!(format_duration(7500), "2h 5m");
    }
}
