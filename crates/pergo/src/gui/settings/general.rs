//! Settings General and Sources pages.

use super::super::plural;
use super::{
    DayStepper, Modal, PergoApp, day_stepper_row, row_text, section, step_days, toggle_row,
};
use crate::base::config::{AutoSelect, Config, MAX_LOG_RETENTION_DAYS};
use crate::base::storage;
use crate::base::util;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::truncated_text;
use gpui_kit::assets::IconName as AssetIconName;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use std::time::Duration;

impl PergoApp {
    pub(super) fn render_settings_sources(&self, cx: &mut Context<Self>) -> Div {
        const MANAGERS: [(&str, &str); 10] = [
            ("winget", "Winget"),
            ("scoop", "Scoop"),
            ("choco", "Chocolatey"),
            ("npm", "npm"),
            ("pnpm", "pnpm"),
            ("pip", "pip"),
            ("uv", "uv"),
            ("cargo", "Cargo"),
            ("programs", "EXE installs"),
            ("ms_store", "MS Store"),
        ];
        let mut manager_rows = Vec::new();
        for (idx, (key, label)) in MANAGERS.into_iter().enumerate() {
            let checked = self.config.is_manager_enabled(key);
            manager_rows.push(
                toggle_row(
                    ("mgr", idx),
                    ("mgr-cb", idx),
                    label,
                    checked,
                    idx + 1 < MANAGERS.len(),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_manager(key);
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme::text_muted())
                    .child(
                        "Enabled sources are scanned for updates and the Installed list. Cargo covers the Caches tab only. Changes apply on the next scan.",
                    ),
            )
            .child(section("Managers", manager_rows))
    }

    pub(super) fn render_settings_general(&self, cx: &mut Context<Self>) -> Div {
        let mut update_rows = Vec::new();
        let mut safety_rows = Vec::new();
        let mut log_rows = Vec::new();
        let behaviors = [
            (
                "auto",
                "Auto select all on scan",
                self.config.auto_select == AutoSelect::All,
            ),
            (
                "confirm",
                "Confirm before update",
                self.config.confirm_before_update,
            ),
            ("stop", "Stop on first error", self.config.stop_on_error),
            (
                "confirm_uninstall",
                "Confirm before uninstall and delete",
                self.config.confirm_before_uninstall,
            ),
            (
                "backup",
                "Back up registry keys before delete",
                self.config.backup_before_delete,
            ),
            ("logs", "Auto-save logs", self.config.auto_save_logs),
            (
                "system",
                "Show system components",
                self.config.show_system_components,
            ),
            (
                "admin",
                "Run as administrator at startup",
                self.config.run_as_admin,
            ),
        ];
        for (idx, (key, label, checked)) in behaviors.into_iter().enumerate() {
            // The last row of the Safety and Logs sections takes no divider.
            let divider = !matches!(key, "admin" | "system");
            let row = toggle_row(("beh", idx), ("beh-cb", idx), label, checked, divider)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_behavior(key);
                    cx.notify();
                }))
                .into_any_element();
            match key {
                "auto" | "confirm" | "stop" => update_rows.push(row),
                "logs" | "system" => log_rows.push(row),
                _ => safety_rows.push(row),
            }
            if key == "backup" {
                safety_rows.push(
                    self.render_backup_retention_row(true, cx)
                        .into_any_element(),
                );
            }
            if key == "logs" {
                log_rows.push(self.render_log_retention_row(true, cx).into_any_element());
            }
        }
        update_rows.push(self.render_age_policy_row(cx).into_any_element());
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(section("Updates", update_rows))
            .child(section("Safety", safety_rows))
            .child(section("Logs and lists", log_rows))
            .child(section(
                "Storage",
                vec![
                    Self::render_data_folder_row(cx).into_any_element(),
                    Self::render_cache_settings_row(cx).into_any_element(),
                ],
            ))
    }

    /// Settings row for the data folder: where settings, backups, themes,
    /// and cache live, with buttons to open it and move it to another folder.
    fn render_data_folder_row(cx: &mut Context<Self>) -> Div {
        let folder = Config::dir();
        let folder_text = folder.to_string_lossy().into_owned();
        let row = div()
            .h(theme::H_ROW_TALL)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::LIST_ROW_PAD)
            .py(theme::GAP_SM)
            .border_b_1()
            .border_color(theme::line())
            .child(row_text(
                "Pergo data",
                theme::type_mono(truncated_text("set-data-path", folder_text))
                    .line_height(px(18.))
                    .text_size(px(12.))
                    .text_color(theme::text_subtle()),
            ))
            .child(
                theme::button_with_icon(
                    "set-data-open",
                    AssetIconName::FolderOpen,
                    "Open folder",
                    ButtonKind::Standard,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = std::fs::create_dir_all(&folder);
                    match crate::base::util::open_folder(&folder) {
                        Ok(()) => this.push_log(format!(
                            "Opened the Pergo data folder: {}",
                            folder.display()
                        )),
                        Err(e) => this.log_error(e),
                    }
                    cx.notify();
                })),
            )
            .child(
                theme::button("set-data-change", "Change folder", ButtonKind::Standard).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.choose_data_folder(window, cx);
                    }),
                ),
            );
        if storage::is_custom() {
            row.child(
                theme::button("set-data-default", "Use default", ButtonKind::Standard).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.use_default_data_folder(window, cx);
                    }),
                ),
            )
        } else {
            row
        }
    }

    /// Settings row for Pergo's own caches, with a button to clear them.
    fn render_cache_settings_row(cx: &mut Context<Self>) -> Div {
        div()
            .h(theme::H_ROW_TALL)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::LIST_ROW_PAD)
            .py(theme::GAP_SM)
            .child(row_text(
                "Pergo cache",
                div()
                    .line_height(px(18.))
                    .text_size(px(12.))
                    .text_color(theme::text_subtle())
                    .child("Installed list, release info, and cached icons."),
            ))
            .child(
                theme::button_with_icon(
                    "set-cache-clear",
                    AssetIconName::Trash,
                    "Clear cache",
                    ButtonKind::Danger,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.modal = Some(Modal::ClearAppCache);
                    cx.notify();
                })),
            )
    }

    fn adjust_log_retention(&mut self, delta: i32, cx: &mut Context<Self>) {
        let current = self.config.log_retention_days;
        let next = step_days(current, delta, MAX_LOG_RETENTION_DAYS);
        if next == current {
            return;
        }
        self.config.log_retention_days = next;
        self.config.save();
        let removed = crate::system::logs::prune_older_than_days(next);
        if removed > 0 {
            self.push_log(format!(
                "Removed {} old {}.",
                util::format_count(removed),
                plural(removed, "log file", "log files")
            ));
        }
        cx.notify();
    }

    /// Settings row with the saved-log cleanup day stepper.
    fn render_log_retention_row(&self, divider: bool, cx: &mut Context<Self>) -> Div {
        day_stepper_row(
            DayStepper {
                title: "Log cleanup",
                hint_id: "set-log-retention-hint",
                hint: "Delete saved logs older than this. Off keeps all logs.",
                dec_id: "set-log-retention-dec",
                inc_id: "set-log-retention-inc",
            },
            self.config.log_retention_days,
            MAX_LOG_RETENTION_DAYS,
            divider,
            cx,
            Self::adjust_log_retention,
        )
    }

    /// Pick a folder for all Pergo data and move the files there.
    fn choose_data_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hwnd) = crate::ui::dialogs::window_hwnd(window) else {
            self.show_toast(
                "Could not open the folder dialog.".to_string(),
                None,
                Duration::from_millis(2400),
                cx,
            );
            return;
        };
        Self::run_native_dialog(
            window,
            cx,
            hwnd,
            crate::ui::dialogs::open_folder_dialog,
            |this, target, window, cx| {
                if let Some(target) = target {
                    this.move_data_folder(&target, window, cx);
                }
            },
        );
    }

    /// Move all Pergo data back to the default folder.
    fn use_default_data_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.move_data_folder(&storage::default_dir(), window, cx);
    }

    fn move_data_folder(
        &mut self,
        target: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old = Config::dir();
        if storage::same_path(&old, target) {
            return;
        }
        // Write the current settings first so the moved config is up to date.
        self.config.save();
        match storage::move_to(target) {
            Ok(true) => {
                self.config
                    .relocate_theme_paths(&old.join("themes"), &target.join("themes"));
                self.config.save();
                // Imported theme entries carry old paths; reload them on next open.
                self.themes.clear();
                self.themes_loaded = false;
                self.backups = crate::system::backup::list();
                if self.config.auto_save_logs {
                    self.start_auto_log();
                }
                self.apply_effective_palette(window, cx);
                self.push_log(format!("Moved Pergo data to {}", target.display()));
                self.show_toast(
                    "Data folder moved".to_string(),
                    None,
                    Duration::from_millis(2400),
                    cx,
                );
                cx.notify();
            }
            Ok(false) => {}
            Err(e) => {
                self.log_error(&e);
                self.show_toast(e, None, Duration::from_millis(3600), cx);
                cx.notify();
            }
        }
    }
}
