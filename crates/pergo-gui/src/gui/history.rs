//! Operation history view: finished jobs with outcome, items, and log.

use super::table::compare_text;
use super::{Modal, PergoApp, QueuedAction, QueuedKind, Tab, plural};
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
use pergo_core::system::history::{self, OperationKind, OperationRecord, OperationStatus};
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
                    row = row.child(self.render_history_detail(record, cx));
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

/// What rolling back one history record would run. Pure builder over the
/// record's captured from/to versions.
#[derive(Default)]
struct RollbackPlan {
    /// Packages to downgrade through the normal upgrade path.
    upgrade: Vec<pergo_core::base::model::Package>,
    /// Packages to downgrade through uninstall-then-install (dotnet,
    /// whose `tool update` refuses older versions).
    reinstall: Vec<pergo_core::base::model::Package>,
    /// Transient version pins for the packages above (never saved).
    options: Vec<pergo_core::base::package_options::PackageOptions>,
    /// Install-record rollback: remove these again.
    uninstalls: Vec<pergo_core::base::model::InstalledItem>,
    /// Item labels that cannot be rolled back, with the reason kind.
    unsupported: Vec<String>,
}

impl RollbackPlan {
    fn is_actionable(&self) -> bool {
        !self.upgrade.is_empty() || !self.reinstall.is_empty() || !self.uninstalls.is_empty()
    }
}

fn rollback_plan(
    record: &OperationRecord,
    saved: &[pergo_core::base::package_options::PackageOptions],
) -> RollbackPlan {
    use pergo_core::base::model::{InstalledItem, Package};
    let mut plan = RollbackPlan::default();
    let is_manager = |source: &str| pergo_core::managers::MANAGER_NAMES.contains(&source);
    match record.kind {
        OperationKind::Update
        | OperationKind::Reinstall
        | OperationKind::Retry
        | OperationKind::Install => {
            for item in record.items.iter().filter(|i| i.ok) {
                let label = if item.name.trim().is_empty() {
                    item.id.clone()
                } else {
                    item.name.clone()
                };
                if record.kind == OperationKind::Install {
                    if is_manager(&item.source) {
                        plan.uninstalls.push(InstalledItem {
                            source: item.source.clone(),
                            id: item.id.clone(),
                            name: label,
                            version: item.to_version.clone().unwrap_or_default(),
                            ..InstalledItem::default()
                        });
                    } else {
                        plan.unsupported.push(format!("{label} ({})", item.source));
                    }
                    continue;
                }
                let (Some(from), Some(to)) = (&item.from_version, &item.to_version) else {
                    continue;
                };
                if item.source == "scoop" || !is_manager(&item.source) {
                    plan.unsupported.push(format!("{label} ({})", item.source));
                    continue;
                }
                let pkg = Package {
                    name: label,
                    id: item.id.clone(),
                    current: to.clone(),
                    available: from.clone(),
                    source: item.source.clone(),
                    selected: false,
                };
                if item.source == "dotnet" {
                    plan.reinstall.push(pkg);
                } else {
                    plan.upgrade.push(pkg);
                }
                let mut options = saved
                    .iter()
                    .find(|o| o.source == item.source && o.id == item.id)
                    .cloned()
                    .unwrap_or_default();
                options.source.clone_from(&item.source);
                options.id.clone_from(&item.id);
                options.version = Some(from.clone());
                plan.options.push(options);
            }
        }
        _ => {}
    }
    plan
}

impl PergoApp {
    /// Inline detail under an expanded row: item outcomes and captured log lines.
    fn render_history_detail(&self, record: &OperationRecord, cx: &mut Context<Self>) -> Div {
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
        let plan = rollback_plan(record, &self.config.package_options);
        if plan.is_actionable() {
            let record = record.clone();
            detail = detail.child(div().flex().gap(theme::GAP_SM).child(
                theme::button("history-rollback", "Roll back", ButtonKind::Standard).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.modal = Some(Modal::RollbackConfirm(Box::new(record.clone())));
                        cx.notify();
                    }),
                ),
            ));
        }
        detail
    }

    /// Start a rollback batch through the shared queue. Upgrade and
    /// reinstall (dotnet) packages queue as separate actions; an install
    /// record rolls back by uninstalling what it installed.
    pub(in crate::gui) fn start_rollback(
        &mut self,
        record: &OperationRecord,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        let plan = rollback_plan(record, &self.config.package_options);
        if !plan.unsupported.is_empty() {
            self.push_log(format!(
                "Rollback cannot restore: {}.",
                plan.unsupported.join(", ")
            ));
        }
        if !plan.upgrade.is_empty() {
            let count = plan.upgrade.len();
            self.queue_or_run(
                QueuedAction {
                    label: format!("Roll back {count} {}", plural(count, "package", "packages")),
                    kind: QueuedKind::Rollback {
                        packages: plan.upgrade.clone(),
                        options: plan.options.clone(),
                        reinstall: false,
                    },
                },
                cx,
            );
        }
        if !plan.reinstall.is_empty() {
            let count = plan.reinstall.len();
            self.queue_or_run(
                QueuedAction {
                    label: format!("Roll back {count} {}", plural(count, "package", "packages")),
                    kind: QueuedKind::Rollback {
                        packages: plan.reinstall.clone(),
                        options: plan.options.clone(),
                        reinstall: true,
                    },
                },
                cx,
            );
        }
        if !plan.uninstalls.is_empty() {
            let count = plan.uninstalls.len();
            self.queue_or_run(
                QueuedAction {
                    label: format!(
                        "Remove {count} {} (rollback)",
                        plural(count, "package", "packages")
                    ),
                    kind: QueuedKind::UninstallInstalled(plan.uninstalls.clone()),
                },
                cx,
            );
        }
        cx.notify();
    }

    /// Dispatch target for a queued rollback batch.
    pub(in crate::gui) fn start_rollback_packages(
        &mut self,
        packages: Vec<pergo_core::base::model::Package>,
        options: Vec<pergo_core::base::package_options::PackageOptions>,
        reinstall: bool,
        cx: &mut Context<Self>,
    ) {
        let kind = if reinstall {
            super::JobKind::Reinstall
        } else {
            super::JobKind::Upgrade
        };
        let count = packages.len();
        let items = Self::package_job_items(&packages);
        let label = format!("Roll back {count} {}", plural(count, "package", "packages"));
        self.status = format!("{label}...");
        let job_id = self.begin_running_job(kind, label.clone(), items, count);
        self.push_log_run(label);
        super::workers::spawn_job_gui(
            packages,
            kind,
            self.tx.clone(),
            self.config.stop_on_error,
            None,
            options,
            job_id,
        );
        cx.notify();
    }

    /// Rollback confirmation: per-item from → to lines plus anything that
    /// cannot be rolled back.
    pub(super) fn render_rollback_confirm(
        &self,
        record: &OperationRecord,
        cx: &mut Context<Self>,
    ) -> Div {
        use super::modals::{modal_panel, modal_text};
        let plan = rollback_plan(record, &self.config.package_options);
        let mut lines: Vec<String> = Vec::new();
        for pkg in plan.upgrade.iter().chain(plan.reinstall.iter()) {
            lines.push(format!("{}: {} → {}", pkg.name, pkg.current, pkg.available));
        }
        for item in &plan.uninstalls {
            lines.push(format!("Remove {}", item.name));
        }
        let mut body = div().flex().flex_col().gap(theme::GAP_SM);
        body = body.child(modal_text(
            "Roll back this operation? Affected packages return to the versions below, then the result is verified against each manager.",
        ));
        for line in &lines {
            body = body.child(
                div()
                    .text_size(rems(0.8125))
                    .text_color(theme::text())
                    .child(line.clone()),
            );
        }
        if !plan.unsupported.is_empty() {
            body = body.child(modal_text(format!(
                "Cannot be rolled back: {}.",
                plan.unsupported.join(", ")
            )));
        }
        let record = record.clone();
        modal_panel("Roll back operation").child(body).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    theme::button("rollback-cancel", "Cancel", ButtonKind::Standard).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    theme::button("rollback-ok", "Roll back", ButtonKind::Standard).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.start_rollback(&record, cx);
                        }),
                    ),
                ),
        )
    }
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
    use super::{HistoryColumn, compare_history, format_duration, record_matches, rollback_plan};
    use pergo_core::base::package_options::PackageOptions;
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
                    from_version: Some("22.0.0".to_string()),
                    to_version: Some("24.0.0".to_string()),
                },
                OperationItem {
                    source: "scoop".to_string(),
                    id: "ripgrep".to_string(),
                    name: "ripgrep".to_string(),
                    ok: false,
                    error: Some("download failed".to_string()),
                    from_version: Some("14.0.0".to_string()),
                    to_version: Some("15.0.0".to_string()),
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
    fn rollback_plan_downgrades_succeeded_items_with_transient_pin() {
        let saved = vec![PackageOptions {
            source: "winget".to_string(),
            id: "OpenJS.NodeJS".to_string(),
            version: Some("26.0.0".to_string()),
            install_args: vec!["/S".to_string()],
            ..PackageOptions::default()
        }];
        let plan = rollback_plan(&record(), &saved);
        assert_eq!(plan.upgrade.len(), 1);
        assert_eq!(plan.upgrade[0].current, "24.0.0");
        assert_eq!(plan.upgrade[0].available, "22.0.0");
        // Transient pin overrides the saved version, keeps other saved fields.
        assert_eq!(plan.options.len(), 1);
        assert_eq!(plan.options[0].version, Some("22.0.0".to_string()));
        assert_eq!(plan.options[0].install_args, vec!["/S".to_string()]);
        // The failed scoop item is not rolled back (and not unsupported:
        // it simply did not change).
        assert_eq!(plan.unsupported.len(), 0);
        assert!(plan.is_actionable());
    }

    #[test]
    fn rollback_plan_routes_dotnet_to_reinstall_and_scoop_to_unsupported() {
        let mut r = record();
        r.items = vec![
            OperationItem {
                source: "dotnet".to_string(),
                id: "tool".to_string(),
                name: "Tool".to_string(),
                ok: true,
                error: None,
                from_version: Some("1.0.0".to_string()),
                to_version: Some("2.0.0".to_string()),
            },
            OperationItem {
                source: "scoop".to_string(),
                id: "ripgrep".to_string(),
                name: "ripgrep".to_string(),
                ok: true,
                error: None,
                from_version: Some("14.0.0".to_string()),
                to_version: Some("15.0.0".to_string()),
            },
        ];
        let plan = rollback_plan(&r, &[]);
        assert!(plan.upgrade.is_empty());
        assert_eq!(plan.reinstall.len(), 1);
        assert_eq!(plan.unsupported.len(), 1);
        assert!(plan.unsupported[0].contains("ripgrep"));
    }

    #[test]
    fn rollback_plan_for_install_record_uninstalls_and_skips_old_records() {
        let mut r = record();
        r.kind = OperationKind::Install;
        let plan = rollback_plan(&r, &[]);
        assert_eq!(plan.uninstalls.len(), 1);
        assert_eq!(plan.uninstalls[0].id, "OpenJS.NodeJS");
        assert_eq!(plan.uninstalls[0].version, "24.0.0");

        // Uninstall records and version-less (old) records offer nothing.
        let mut u = record();
        u.kind = OperationKind::Uninstall;
        assert!(!rollback_plan(&u, &[]).is_actionable());
        let mut old = record();
        old.items[0].from_version = None;
        old.items[0].to_version = None;
        assert!(!rollback_plan(&old, &[]).is_actionable());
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
