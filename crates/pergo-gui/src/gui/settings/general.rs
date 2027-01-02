//! Settings General and Sources pages.

use super::super::plural;
use super::{
    DayStepper, Modal, NumberStepper, PergoApp, day_stepper_row, number_stepper_row, row_text,
    section, step_days, toggle_row,
};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::truncated_text;
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::tooltip::Tooltip;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::config::{
    AutoSelect, Config, MAX_LOG_RETENTION_DAYS, MAX_PARALLEL_OPERATIONS,
};
use pergo_core::base::storage;
use pergo_core::base::util;
use std::time::Duration;

impl PergoApp {
    pub(super) fn render_settings_sources(&self, cx: &mut Context<Self>) -> Div {
        const MANAGERS: [(&str, &str, &str); 16] = [
            ("winget", "Winget", "Windows"),
            ("scoop", "Scoop", "Windows"),
            ("choco", "Chocolatey", "Windows"),
            ("npm", "npm", "Node.js"),
            ("pnpm", "pnpm", "Node.js"),
            ("yarn", "Yarn", "Node.js"),
            ("bun", "Bun", "JavaScript"),
            ("pip", "pip", "Python"),
            ("uv", "uv", "Python"),
            ("pipx", "pipx", "Python"),
            ("uvtool", "uv tool", "Python"),
            ("dotnet", ".NET tools", ".NET"),
            ("cargo", "Cargo", "Rust"),
            ("vscode", "VS Code extensions", "Editor"),
            ("programs", "EXE installs", "Windows"),
            ("ms_store", "MS Store", "Windows"),
        ];
        let mut manager_rows = Vec::new();
        for (idx, (key, label, runtime)) in MANAGERS.into_iter().enumerate() {
            let checked = self.config.is_manager_enabled(key);
            manager_rows.push(
                toggle_row(
                    ("mgr", idx),
                    ("mgr-cb", idx),
                    label,
                    runtime,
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
                    .text_size(rems(0.8125))
                    .text_color(theme::text_muted())
                    .child(
                        "Enabled sources are scanned for updates and the Installed list. Changes apply on the next scan.",
                    ),
            )
            .child(section("Managers", manager_rows))
            .child(self.supply_chain_section(cx))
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
                "Show Windows system components",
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
            let row = toggle_row(("beh", idx), ("beh-cb", idx), label, "", checked, divider)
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
        update_rows.push(self.render_parallel_operations_row(cx).into_any_element());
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
                    self.render_data_folder_row(cx).into_any_element(),
                    Self::render_cache_settings_row(cx).into_any_element(),
                ],
            ))
            .child(section(
                "Bundles",
                vec![
                    Self::render_bundle_export_row(cx).into_any_element(),
                    Self::render_bundle_import_row(cx).into_any_element(),
                ],
            ))
    }

    /// Settings row for the data folder: where settings, backups, themes,
    /// and cache live, with buttons to open it and move it to another folder.
    fn render_data_folder_row(&self, cx: &mut Context<Self>) -> Div {
        let folder = Config::dir();
        let source = storage::dir_source();
        let overridden = storage::override_active();
        let button_kind = if self.data_moving || overridden {
            ButtonKind::Disabled
        } else {
            ButtonKind::Standard
        };
        let folder_text = if source == storage::DirSource::Default {
            folder.to_string_lossy().into_owned()
        } else {
            format!("{} (via {})", folder.display(), source.label())
        };
        // While `--data-dir`/PERGO_DATA_DIR fixes the folder, moving it from
        // Settings cannot take effect until a run without the override.
        let override_tip = overridden.then(|| {
            format!(
                "The data folder is set by {} for this run. Restart without it to change folders here.",
                source.label()
            )
        });
        let mut change_button = theme::button("set-data-change", "Change folder", button_kind)
            .on_click(cx.listener(|this, _, window, cx| {
                this.choose_data_folder(window, cx);
            }));
        if let Some(tip) = &override_tip {
            let tip = tip.clone();
            change_button = change_button
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
        }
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
                    .line_height(rems(1.125))
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle()),
            ))
            .child(
                theme::button_with_icon(
                    "set-data-open",
                    AssetIconName::FolderOpen,
                    "Open folder",
                    button_kind,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = std::fs::create_dir_all(&folder);
                    match pergo_core::base::util::open_folder(&folder) {
                        Ok(()) => this.push_log(format!(
                            "Opened the Pergo data folder: {}",
                            folder.display()
                        )),
                        Err(e) => this.log_error(e),
                    }
                    cx.notify();
                })),
            )
            .child(change_button);
        if storage::is_custom() {
            let mut default_button = theme::button("set-data-default", "Use default", button_kind)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.use_default_data_folder(window, cx);
                }));
            if let Some(tip) = &override_tip {
                let tip = tip.clone();
                default_button = default_button
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
            }
            row.child(default_button)
        } else {
            row
        }
    }

    /// Settings row to export every installed package as a bundle file.
    fn render_bundle_export_row(cx: &mut Context<Self>) -> Div {
        div()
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
                "Export bundle",
                div()
                    .line_height(rems(1.125))
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child("Save installed packages and saved options as one portable JSON file."),
            ))
            .child(
                theme::button_with_icon(
                    "set-bundle-export",
                    AssetIconName::Download,
                    "Export…",
                    ButtonKind::Standard,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    let items = this.installed.clone();
                    this.export_bundle(items, window, cx);
                })),
            )
    }

    /// Settings row to import a bundle file.
    fn render_bundle_import_row(cx: &mut Context<Self>) -> Div {
        div()
            .h(theme::H_ROW_TALL)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::LIST_ROW_PAD)
            .py(theme::GAP_SM)
            .child(row_text(
                "Import bundle",
                div()
                    .line_height(rems(1.125))
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child("Install every missing package from a Pergo bundle file."),
            ))
            .child(
                theme::button_with_icon(
                    "set-bundle-import",
                    AssetIconName::FolderOpen,
                    "Import…",
                    ButtonKind::Standard,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.import_bundle(window, cx);
                })),
            )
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
                    .line_height(rems(1.125))
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child(
                        "Installed list, release info, icons, startup entries, and disk snapshots.",
                    ),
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

    fn adjust_parallel_operations(&mut self, delta: i32, cx: &mut Context<Self>) {
        let current = self.config.max_parallel_operations.max(1);
        let next = step_days(current, delta, MAX_PARALLEL_OPERATIONS);
        if next == current || next == 0 {
            return;
        }
        self.config.max_parallel_operations = next;
        self.config.save();
        if next > current {
            self.maybe_start_next_queued(cx);
        }
        cx.notify();
    }

    /// Settings row with the parallel operations stepper.
    fn render_parallel_operations_row(&self, cx: &mut Context<Self>) -> Div {
        let current = self.config.max_parallel_operations.max(1);
        number_stepper_row(
            NumberStepper {
                title: "Parallel operations",
                hint_id: "set-parallel-hint",
                hint: "How many queued actions can run at once. 1 runs them one at a time.",
                dec_id: "set-parallel-dec",
                inc_id: "set-parallel-inc",
            },
            current.to_string(),
            current > 1,
            current < MAX_PARALLEL_OPERATIONS,
            true,
            cx,
            Self::adjust_parallel_operations,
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
        let removed = pergo_core::system::logs::prune_older_than_days(next);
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
        if self.data_moving || storage::override_active() {
            return;
        }
        let old = Config::dir();
        if storage::same_path(&old, target) {
            return;
        }
        // Write the current settings first so the moved config is up to date.
        self.config.save();
        // Copying the whole data folder on the UI thread can block for
        // seconds on a large cache; run it on a worker and poll for the
        // result, like the native-dialog helper does.
        self.data_moving = true;
        let (tx, rx) = std::sync::mpsc::channel();
        let target_buf = target.to_path_buf();
        let thread_target = target_buf.clone();
        std::thread::spawn(move || {
            let _ = tx.send(storage::move_to(&thread_target));
        });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let result = match rx.try_recv() {
                    Ok(result) => result,
                    Err(std::sync::mpsc::TryRecvError::Empty) => continue,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                };
                let _ = this.update_in(cx, |this, window, cx| {
                    this.data_moving = false;
                    match result {
                        Ok(true) => {
                            this.config.relocate_theme_paths(
                                &old.join("themes"),
                                &target_buf.join("themes"),
                            );
                            this.config.save();
                            // Imported theme entries carry old paths; reload them on next open.
                            this.themes.clear();
                            this.themes_loaded = false;
                            this.backups = pergo_core::system::backup::list();
                            if this.config.auto_save_logs {
                                this.start_auto_log();
                            }
                            this.apply_effective_palette(window, cx);
                            this.push_log(format!("Moved Pergo data to {}", target_buf.display()));
                            this.show_toast(
                                "Data folder moved".to_string(),
                                None,
                                Duration::from_millis(2400),
                                cx,
                            );
                        }
                        Ok(false) => {}
                        Err(e) => {
                            this.log_error(&e);
                            this.show_toast(e, None, Duration::from_millis(3600), cx);
                        }
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }
}
