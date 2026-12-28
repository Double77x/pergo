//! Tabs, refresh, config toggles, palette, clipboard, toasts, and log I/O.

use super::super::{LeftoverState, PergoApp, Tab, Toast, ToastAction, scan};
use crate::base::config::AutoSelect;
use crate::base::model::Package;
use crate::sources::inventory;
use crate::tui::app::Mode;
use crate::ui::dialogs::{save_log_dialog, window_hwnd};
use crate::ui::theme;
use crate::ui::themes;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use std::sync::mpsc;
use std::time::Duration;

impl PergoApp {
    /// Update rows shown in the Updates tab.
    pub(in crate::gui) fn active(&self) -> &Vec<Package> {
        &self.packages
    }

    pub(in crate::gui) fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab == tab && !self.leftovers_open {
            return;
        }
        self.tab = tab;
        self.log_fullscreen = false;
        self.source_filter = None;
        self.hidden_view = false;
        self.leftovers_open = false;
        self.leftovers = LeftoverState::default();
        self.sort = None;
        self.view_sort = None;
        match tab {
            Tab::Installed => self.ensure_installed_scan(),
            Tab::Autorun => {
                if !self.autorun_loaded {
                    self.refresh_autorun();
                }
            }
            Tab::Caches => {
                if !self.junk_scanned && self.busy.is_none() {
                    self.start_junk_scan();
                }
                if !self.cache_stats_loaded && self.cache_stats_in_flight == 0 {
                    self.start_cache_stats_scan();
                }
            }
            Tab::Tools => self.ensure_tool_page(self.tool_page),
            Tab::Updates | Tab::Install => {}
        }
        cx.notify();
    }

    pub(in crate::gui) fn refresh(&mut self) {
        match self.tab {
            Tab::Updates => {
                if self.mode == Mode::Scanning {
                    return;
                }
                self.packages.clear();
                self.package_info.clear();
                self.info_pending.clear();
                self.job_items.clear();
                self.log.clear();
                self.mode = Mode::Scanning;
                self.scan_progress = (0, 0);
                self.scanning_name.clear();
                self.status = "Refreshing...".to_string();
                let enabled = self.config.enabled_managers.clone();
                scan::spawn_scan_gui(self.tx.clone(), enabled);
            }
            Tab::Installed => {
                self.leftovers_open = false;
                self.leftovers = LeftoverState::default();
                self.refresh_installed();
            }
            Tab::Caches => {
                self.start_junk_scan();
                self.start_cache_stats_scan();
            }
            Tab::Install => {}
            Tab::Autorun => self.refresh_autorun(),
            Tab::Tools => self.refresh_tool_page(),
        }
    }

    /// Enable every Installed source, or disable them when all are enabled.
    pub(in crate::gui) fn toggle_all_sources(&mut self) {
        let all = inventory::SOURCES
            .iter()
            .all(|source| self.config.is_manager_enabled(source));
        if all {
            self.config
                .enabled_managers
                .retain(|name| !inventory::SOURCES.contains(&name.as_str()));
            self.source_filter = None;
        } else {
            for source in inventory::SOURCES {
                if !self.config.is_manager_enabled(source) {
                    self.config.enabled_managers.push((*source).to_string());
                }
            }
        }
        self.config.save();
    }

    pub(in crate::gui) fn toggle_manager(&mut self, name: &str) {
        if self.config.is_manager_enabled(name) {
            self.config.enabled_managers.retain(|x| x != name);
        } else {
            self.config.enabled_managers.push(name.to_string());
        }
        if self.source_filter.as_deref() == Some(name) && !self.config.is_manager_enabled(name) {
            self.source_filter = None;
        }
        self.config.save();
    }

    pub(in crate::gui) fn toggle_behavior(&mut self, key: &str) {
        match key {
            "auto" => {
                self.config.auto_select = if self.config.auto_select == AutoSelect::All {
                    AutoSelect::None
                } else {
                    AutoSelect::All
                };
            }
            "confirm" => self.config.confirm_before_update = !self.config.confirm_before_update,
            "stop" => self.config.stop_on_error = !self.config.stop_on_error,
            "admin" => self.config.run_as_admin = !self.config.run_as_admin,
            "confirm_uninstall" => {
                self.config.confirm_before_uninstall = !self.config.confirm_before_uninstall;
            }
            "backup" => self.config.backup_before_delete = !self.config.backup_before_delete,
            "system" => {
                self.config.show_system_components = !self.config.show_system_components;
            }
            _ => {}
        }
        self.config.save();
    }

    /// Apply the backdrop and palette for the config's effective light/dark
    /// variant. When no backdrop can be drawn, the card and frame alphas are
    /// forced opaque so the theme colours render cleanly.
    pub(in crate::gui) fn apply_effective_palette(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let light = themes::effective_is_light(&self.config);
        let mode = self.backdrop.apply(window, self.config.backdrop, light);
        let (mut palette, name) = themes::effective_palette(&self.config);
        if !mode.shows_backdrop() {
            palette.card_alpha = 1.0;
            palette.frame_alpha = 1.0;
        }
        theme::set_palette(palette);
        theme::refresh(cx);
        self.theme_name = name;
    }

    /// Copy text to the clipboard and show a short confirmation toast.
    pub(in crate::gui) fn copy_to_clipboard(
        &mut self,
        text: String,
        label: &'static str,
        cx: &mut Context<Self>,
    ) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let message = if label.is_empty() {
            "Copied".to_string()
        } else {
            format!("{label} copied")
        };
        self.show_toast(message, None, Duration::from_millis(1800), cx);
    }

    /// Show a bottom-right toast. `action` adds a button that opens a URL.
    pub(in crate::gui) fn show_toast(
        &mut self,
        text: String,
        action: Option<ToastAction>,
        duration: Duration,
        cx: &mut Context<Self>,
    ) {
        self.toast_seq = self.toast_seq.wrapping_add(1);
        let id = self.toast_seq;
        self.toast = Some(Toast {
            text,
            id,
            open: true,
            action,
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(duration).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(toast) = this.toast.as_mut()
                    && toast.id == id
                {
                    toast.open = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::gui) fn copy_log(&mut self, cx: &mut Context<Self>) {
        if self.log.is_empty() {
            return;
        }
        let text = self.log.join("\r\n");
        self.copy_to_clipboard(text, "Log", cx);
        self.log_copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.log_copied {
                    this.log_copied = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(in crate::gui) fn save_log(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.log.is_empty() {
            return;
        }
        let Some(hwnd) = window_hwnd(window) else {
            return;
        };
        let text = format!("{}\r\n", self.log.join("\r\n"));
        // The native dialog runs its own message loop, so open it on a worker
        // thread and poll for the result instead of blocking the GPUI loop.
        let (tx, rx) = mpsc::channel::<Option<Result<std::path::PathBuf, String>>>();
        std::thread::spawn(move || {
            let result = save_log_dialog(hwnd).map(|path| {
                std::fs::write(&path, text)
                    .map(|()| path)
                    .map_err(|e| e.to_string())
            });
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let result = match rx.try_recv() {
                    Ok(result) => result,
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(mpsc::TryRecvError::Disconnected) => break,
                };
                let _ = this.update(cx, |this, cx| {
                    match result {
                        Some(Ok(path)) => {
                            this.push_log(format!("[log] saved to {}", path.display()));
                        }
                        Some(Err(e)) => this.push_log(format!("ERR: could not save log: {e}")),
                        None => {}
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }
}
