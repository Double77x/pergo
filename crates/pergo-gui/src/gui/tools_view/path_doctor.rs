//! Tools > PATH Doctor: dead, duplicate, and shadowed `PATH` entries
//! with removal through the shared queue. Removal matches entries by
//! scan-time index and text, backs the Environment key up first, and
//! preserves the value's registry type (see `system::path_doctor`).

use super::super::modals::{modal_list_height, modal_panel, modal_text};
use super::super::{JobKind, Modal, PergoApp, QueuedAction, QueuedKind, plural, workers};
use super::{card, toolbar};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{
    empty_state, group_segment_end, group_segment_start, loading_state, toolbar_group,
    truncated_text,
};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::system::path_doctor::{Finding, FindingKind, PathHive};

fn badge_color(kind: &FindingKind) -> gpui::Rgba {
    match kind {
        FindingKind::Missing | FindingKind::NotDirectory => theme::danger(),
        FindingKind::Duplicate { .. } => theme::signal(),
        FindingKind::Shadowed { .. } => theme::synced(),
        FindingKind::Empty => theme::text_subtle(),
    }
}

impl PergoApp {
    pub(super) fn start_path_scan(&mut self) {
        self.path_loaded = false;
        workers::spawn_path_scan(self.tx.clone());
    }

    fn selected_path_findings(&self) -> Vec<Finding> {
        self.path_findings
            .iter()
            .filter(|f| self.path_selected.contains(f))
            .cloned()
            .collect()
    }

    fn request_path_fix(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_path_findings();
        if selected.is_empty() {
            self.push_log("Select a PATH entry to remove first.".to_string());
            cx.notify();
            return;
        }
        if self.progress_active() {
            self.queue_path_fix(selected, cx);
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::PathFixConfirm(selected));
            cx.notify();
        } else {
            self.queue_path_fix(selected, cx);
        }
    }

    fn queue_path_fix(&mut self, findings: Vec<Finding>, cx: &mut Context<Self>) {
        let count = findings.len();
        self.queue_or_run(
            QueuedAction {
                label: format!("Remove {count} PATH {}", plural(count, "entry", "entries")),
                kind: QueuedKind::PathFix(findings),
            },
            cx,
        );
    }

    /// Dispatch target for a queued PATH fix.
    pub(in crate::gui) fn start_path_fix_items(
        &mut self,
        findings: Vec<Finding>,
        cx: &mut Context<Self>,
    ) {
        if findings.is_empty() {
            return;
        }
        self.modal = None;
        let count = findings.len();
        let label = format!("Remove {count} PATH {}", plural(count, "entry", "entries"));
        self.status = "Removing PATH entries...".to_string();
        let job_id = self.begin_running_job(JobKind::PathFix, label.clone(), Vec::new(), count);
        self.push_log_run(label);
        workers::spawn_path_fix(
            self.tx.clone(),
            job_id,
            findings,
            self.config.backup_before_delete,
        );
        cx.notify();
    }

    pub(super) fn render_path_doctor(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.queue_busy();
        let selected_count = self.selected_path_findings().len();
        let filter = self.filter_text.trim().to_lowercase();
        let visible: Vec<&Finding> = self
            .path_findings
            .iter()
            .filter(|f| {
                filter.is_empty()
                    || f.entry.to_lowercase().contains(&filter)
                    || f.detail().to_lowercase().contains(&filter)
                    || f.hive.label().to_lowercase().contains(&filter)
            })
            .collect();

        let toolbar = toolbar("PATH Doctor")
            .child(self.filter_box())
            .child(
                div()
                    .flex_none()
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child(format!(
                        "{} {}",
                        util::format_count(self.path_findings.len()),
                        plural(self.path_findings.len(), "finding", "findings")
                    )),
            )
            .child(toolbar_group(vec![
                group_segment_start(
                    theme::button_with_icon(
                        "path-scan",
                        AssetIconName::ScanSearch,
                        "Scan",
                        ButtonKind::JoinedStandard,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_path_scan();
                        cx.notify();
                    })),
                )
                .into_any_element(),
                group_segment_end(
                    theme::button_with_icon(
                        "path-remove",
                        if busy {
                            AssetIconName::ListPlus
                        } else {
                            AssetIconName::Trash
                        },
                        if busy {
                            "Queue remove"
                        } else {
                            "Remove selected"
                        },
                        if selected_count == 0 {
                            ButtonKind::JoinedDisabled
                        } else if busy {
                            ButtonKind::JoinedStandard
                        } else {
                            ButtonKind::JoinedDanger
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.request_path_fix(cx);
                    })),
                )
                .into_any_element(),
            ]));

        let mut list = div()
            .id("path-doctor-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .p(theme::CARD_PAD);

        if !self.path_loaded {
            list = list.child(loading_state(
                "Scanning PATH",
                "Checking both PATH hives for dead, duplicate, and shadowed entries.",
            ));
        } else if self.path_findings.is_empty() {
            list = list.child(empty_state(
                AssetIconName::CircleCheck,
                "PATH looks healthy",
                "No dead, duplicate, or shadowed entries were found.",
            ));
        } else if visible.is_empty() {
            list = list.child(empty_state(
                gpui_kit::component::IconName::Search,
                "No matching findings",
                "Change the filter to see more findings.",
            ));
        } else {
            let mut last_hive: Option<PathHive> = None;
            for finding in &visible {
                if last_hive != Some(finding.hive) {
                    last_hive = Some(finding.hive);
                    list = list.child(
                        div()
                            .flex_none()
                            .pt(theme::GAP_SM)
                            .pb(theme::GAP_XS)
                            .text_size(rems(0.75))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text_subtle())
                            .child(finding.hive.label()),
                    );
                }
                let checked = self.path_selected.contains(finding);
                let finding_row = (*finding).clone();
                let badge = finding.label().to_string();
                let color = badge_color(&finding.kind);
                let entry_text = finding.entry.clone();
                let detail = finding.detail();
                list = list.child(
                    div()
                        .id(SharedString::from(format!(
                            "path-row-{}-{}",
                            finding.hive.label(),
                            finding.index
                        )))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(theme::GAP_SM)
                        .px(theme::LIST_ROW_PAD)
                        .py(theme::GAP_XS)
                        .rounded(theme::R_8)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::wash()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.path_selected.remove(&finding_row) {
                                this.path_selected.insert(finding_row.clone());
                            }
                            cx.notify();
                        }))
                        .child(theme::checkbox(
                            SharedString::from(format!(
                                "path-cb-{}-{}",
                                finding.hive.label(),
                                finding.index
                            )),
                            checked,
                        ))
                        .child(
                            // Content-sized badge: a fixed width wraps
                            // "Duplicate" mid-word at larger font scales.
                            div()
                                .flex_none()
                                .px(px(8.))
                                .py(px(2.))
                                .rounded(theme::R_8)
                                .border_1()
                                .border_color(theme::line())
                                .child(
                                    div()
                                        .whitespace_nowrap()
                                        .text_size(rems(0.75))
                                        .text_color(color)
                                        .child(badge),
                                ),
                        )
                        .child(
                            truncated_text(
                                SharedString::from(format!(
                                    "path-entry-{}-{}",
                                    finding.hive.label(),
                                    finding.index
                                )),
                                entry_text,
                            )
                            .flex_1()
                            .text_size(rems(0.8125))
                            .text_color(theme::text()),
                        )
                        .child(
                            div().w(px(280.)).flex_none().child(
                                truncated_text(
                                    SharedString::from(format!(
                                        "path-detail-{}-{}",
                                        finding.hive.label(),
                                        finding.index
                                    )),
                                    detail,
                                )
                                .text_size(rems(0.75))
                                .text_color(theme::text_subtle()),
                            ),
                        ),
                );
            }
        }
        card(toolbar, list)
    }

    pub(in crate::gui) fn render_path_fix_confirm(
        &self,
        findings: &[Finding],
        cx: &mut Context<Self>,
    ) -> Div {
        let count = findings.len();
        let title = format!("Remove {count} PATH {}", plural(count, "entry", "entries"));
        let mut list = div()
            .id("path-fix-list")
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .overflow_y_scrollbar()
            .h(modal_list_height(self.viewport_height, 244.0));
        for finding in findings {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(theme::LIST_ROW_PAD)
                    .child(
                        truncated_text(
                            SharedString::from(format!(
                                "path-fix-{}-{}",
                                finding.hive.label(),
                                finding.index
                            )),
                            finding.entry.clone(),
                        )
                        .flex_1()
                        .text_size(rems(0.8125))
                        .text_color(theme::text()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(rems(0.75))
                            .text_color(theme::text_subtle())
                            .child(finding.hive.label()),
                    ),
            );
        }
        let findings = findings.to_vec();
        modal_panel(title)
            .child(modal_text(
                "These entries are removed from PATH. The Environment key is backed up first when backups are on.",
            ))
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("path-fix-cancel", "Cancel", ButtonKind::Standard)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        theme::button("path-fix-ok", "Remove", ButtonKind::Danger).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.queue_path_fix(findings.clone(), cx);
                                this.modal = None;
                            }),
                        ),
                    ),
            )
    }
}
