//! Backups modal: saved registry keys that can be restored or deleted.

use super::modals::{modal_list_height, modal_panel, modal_text};
use super::settings::{DayStepper, day_stepper_row, step_days};
use super::{Modal, PergoApp, plural};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::truncated_text;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::config::MAX_BACKUP_RETENTION_DAYS;
use pergo_core::base::util;
use pergo_core::system::backup;

impl PergoApp {
    /// Refresh the backup list and open the Backups modal.
    pub(super) fn open_backups(&mut self) {
        self.backups = backup::list();
        self.modal = Some(Modal::Backups);
    }

    fn restore_backup(&mut self, idx: usize) {
        let Some(entry) = self.backups.get(idx).cloned() else {
            return;
        };
        match backup::restore(&entry) {
            Ok(()) => {
                self.push_log(format!("Restored backup: {}", entry.name));
                self.refresh_installed();
            }
            Err(e) => self.log_error(format!("restore {}: {e}", entry.name)),
        }
    }

    fn delete_backup(&mut self, idx: usize) {
        let Some(entry) = self.backups.get(idx).cloned() else {
            return;
        };
        match backup::remove(&entry) {
            Ok(()) => self.push_log(format!("Deleted backup: {}", entry.name)),
            Err(e) => self.log_error(format!("delete {}: {e}", entry.name)),
        }
        self.backups = backup::list();
    }

    fn adjust_backup_retention(&mut self, delta: i32, cx: &mut Context<Self>) {
        let current = self.config.backup_retention_days;
        let next = step_days(current, delta, MAX_BACKUP_RETENTION_DAYS);
        if next == current {
            return;
        }
        self.config.backup_retention_days = next;
        self.config.save();
        let removed = backup::prune_older_than_days(next);
        if removed > 0 {
            self.push_log(format!(
                "Removed {} expired {}.",
                util::format_count(removed),
                plural(removed, "backup", "backups")
            ));
            self.backups = backup::list();
        }
        cx.notify();
    }

    /// Settings row with the backup cleanup day stepper.
    pub(super) fn render_backup_retention_row(&self, divider: bool, cx: &mut Context<Self>) -> Div {
        day_stepper_row(
            DayStepper {
                title: "Backup cleanup",
                hint_id: "set-backup-retention-hint",
                hint: "Delete backups older than this. Off keeps all backups.",
                dec_id: "set-backup-retention-dec",
                inc_id: "set-backup-retention-inc",
            },
            self.config.backup_retention_days,
            MAX_BACKUP_RETENTION_DAYS,
            divider,
            cx,
            Self::adjust_backup_retention,
        )
    }

    pub(super) fn render_backups(&self, cx: &mut Context<Self>) -> Div {
        let retention = match self.config.backup_retention_days {
            0 => "Backups are kept until you delete them.".to_string(),
            1 => "Backups older than 1 day are deleted automatically.".to_string(),
            n => format!("Backups older than {n} days are deleted automatically."),
        };
        let mut list = div()
            .id("backup-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .py(theme::LIST_INSET);
        if self.backups.is_empty() {
            list = list.child(
                div()
                    .px(theme::LIST_ROW_PAD)
                    .py(theme::GAP_MD)
                    .text_size(rems(0.8125))
                    .text_color(theme::text_subtle())
                    .child("No backups yet. Registry keys are saved here before deletion."),
            );
        }
        for (idx, entry) in self.backups.iter().enumerate() {
            list = list.child(
                div()
                    .id(("backup-row", idx))
                    .h(theme::H_ROW)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .mx(theme::LIST_INSET)
                    .px(theme::LIST_ROW_PAD)
                    .rounded(theme::R_8)
                    .child(
                        truncated_text(("backup-name", idx), entry.name.clone())
                            .flex_1()
                            .text_size(rems(0.8125))
                            .text_color(theme::text()),
                    )
                    .child(
                        truncated_text(
                            ("backup-date", idx),
                            util::epoch_date_label(entry.created_at),
                        )
                        .w(px(120.))
                        .flex_none()
                        .text_size(rems(0.75))
                        .text_color(theme::text_subtle()),
                    )
                    .child(
                        theme::button(("backup-restore", idx), "Restore", ButtonKind::Standard)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.restore_backup(idx);
                                cx.notify();
                            })),
                    )
                    .child(
                        theme::button(("backup-delete", idx), "Delete", ButtonKind::Standard)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.delete_backup(idx);
                                cx.notify();
                            })),
                    ),
            );
        }
        modal_panel("Backups")
            .child(modal_text("Registry keys saved before deletion."))
            .child(modal_text(retention))
            .child(
                div()
                    // Panel padding, gaps, title, two text lines, the
                    // retention row and the footer take about 244 px.
                    .h(modal_list_height(self.viewport_height, 244.0))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .rounded(theme::R_8)
                    .border_1()
                    .border_color(theme::line())
                    .child(list),
            )
            .child(self.render_backup_retention_row(false, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("backup-folder", "Open folder", ButtonKind::Standard)
                            .on_click(cx.listener(|this, _, _, cx| {
                                backup::open_backup_folder();
                                this.push_log("Opened the backup folder.".to_string());
                                cx.notify();
                            })),
                    )
                    .child(
                        theme::button("backup-done", "Done", ButtonKind::Primary).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    ),
            )
    }
}
