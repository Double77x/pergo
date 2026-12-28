//! Backups modal: saved registry keys that can be restored or deleted.

use super::modals::{modal_panel, modal_text};
use super::{Modal, PergoApp, plural};
use crate::base::config::MAX_BACKUP_RETENTION_DAYS;
use crate::base::util;
use crate::system::backup;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::truncated_text;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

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
            Err(e) => self.push_log(format!("    FAIL restore {}: {e}", entry.name)),
        }
    }

    fn delete_backup(&mut self, idx: usize) {
        let Some(entry) = self.backups.get(idx).cloned() else {
            return;
        };
        match backup::remove(&entry) {
            Ok(()) => self.push_log(format!("Deleted backup: {}", entry.name)),
            Err(e) => self.push_log(format!("    FAIL delete {}: {e}", entry.name)),
        }
        self.backups = backup::list();
    }

    fn adjust_backup_retention(&mut self, delta: i32, cx: &mut Context<Self>) {
        let current = self.config.backup_retention_days;
        let next = if delta < 0 {
            current.saturating_sub(delta.unsigned_abs())
        } else {
            current
                .saturating_add(delta.unsigned_abs())
                .min(MAX_BACKUP_RETENTION_DAYS)
        };
        if next == current {
            return;
        }
        self.config.backup_retention_days = next;
        self.config.save();
        if next > 0 {
            let removed = backup::prune_older_than_days(next);
            if removed > 0 {
                self.push_log(format!(
                    "Removed {} expired {}.",
                    util::format_count(removed),
                    plural(removed, "backup", "backups")
                ));
                self.backups = backup::list();
            }
        }
        cx.notify();
    }

    /// Settings row with the backup cleanup day stepper.
    pub(super) fn render_backup_retention_row(&self, divider: bool, cx: &mut Context<Self>) -> Div {
        let days = self.config.backup_retention_days;
        let value = match days {
            0 => "Off".to_string(),
            1 => "1 day".to_string(),
            n => format!("{n} days"),
        };
        let dec_kind = if days > 0 {
            ButtonKind::Standard
        } else {
            ButtonKind::Disabled
        };
        let inc_kind = if days < MAX_BACKUP_RETENTION_DAYS {
            ButtonKind::Standard
        } else {
            ButtonKind::Disabled
        };
        div()
            .h(theme::H_ROW_TALL)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::LIST_ROW_PAD)
            .py(theme::GAP_SM)
            .when(divider, |s| s.border_b_1().border_color(theme::line()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme::GAP_XS)
                    .child(
                        div()
                            .line_height(px(18.))
                            .text_size(px(13.))
                            .text_color(theme::text())
                            .child("Backup cleanup"),
                    )
                    .child(
                        truncated_text(
                            "set-backup-retention-hint",
                            "Delete backups older than this. Off keeps all backups.",
                        )
                        .line_height(px(18.))
                        .text_size(px(12.))
                        .text_color(theme::text_subtle()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::GAP_XS)
                    .child(
                        theme::button("set-backup-retention-dec", "-", dec_kind).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.adjust_backup_retention(-1, cx);
                            }),
                        ),
                    )
                    .child(
                        div()
                            .w(px(56.))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .text_size(px(13.))
                            .text_color(if days == 0 {
                                theme::text_muted()
                            } else {
                                theme::text()
                            })
                            .child(value),
                    )
                    .child(
                        theme::button("set-backup-retention-inc", "+", inc_kind).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.adjust_backup_retention(1, cx);
                            }),
                        ),
                    ),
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
                    .text_size(px(13.))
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
                            .text_size(px(13.))
                            .text_color(theme::text()),
                    )
                    .child(
                        truncated_text(
                            ("backup-date", idx),
                            util::epoch_date_label(entry.created_at),
                        )
                        .w(px(120.))
                        .flex_none()
                        .text_size(px(12.))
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
                    .h(theme::MODAL_LIST_H)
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
