//! Tabs, refresh, config toggles, palette, clipboard, toasts, and log I/O.

use super::super::{LeftoverState, PergoApp, Tab, Toast, ToastAction, scan};
use crate::ui::backdrop;
use crate::ui::dialogs::{save_log_dialog, window_hwnd};
use crate::ui::theme;
use crate::ui::themes;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::config::AutoSelect;
use pergo_core::base::model::Package;
use pergo_core::messages::Mode;
use pergo_core::sources::inventory;
use std::sync::mpsc;
use std::time::Duration;

impl PergoApp {
    /// Remember the main window size after a resize. The write is delayed so
    /// a drag resize does not rewrite the config on every frame.
    pub(in crate::gui) fn on_window_resized(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bounds = window.window_bounds().get_bounds();
        let width = f32::from(bounds.size.width).round();
        let height = f32::from(bounds.size.height).round();
        if !width.is_finite()
            || !height.is_finite()
            || width < pergo_core::base::config::MIN_WINDOW_SIZE[0]
            || height < pergo_core::base::config::MIN_WINDOW_SIZE[1]
        {
            return;
        }
        let size = [width, height];
        let saved = self
            .config
            .saved_window_size()
            .map(|[w, h]| [w.round(), h.round()]);
        if saved == Some(size) && !self.window_size_dirty {
            return;
        }
        self.config.window_size = Some(size);
        self.window_size_dirty = true;
        self.window_size_seq = self.window_size_seq.wrapping_add(1);
        let seq = self.window_size_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |this, _| {
                if this.window_size_seq == seq {
                    this.flush_window_size();
                }
            });
        })
        .detach();
    }

    /// Write a changed window size to the config now.
    pub(in crate::gui) fn flush_window_size(&mut self) {
        if self.window_size_dirty {
            self.config.save();
            self.window_size_dirty = false;
        }
    }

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
        self.updates_extra = None;
        self.leftovers_open = false;
        self.leftovers = LeftoverState::default();
        self.sort = None;
        self.view_sort = None;
        self.history_sort = None;
        match tab {
            Tab::Installed => self.ensure_installed_scan(),
            Tab::Autorun => {
                if !self.autorun_loaded {
                    self.load_autorun();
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
            Tab::DiskUsage => {
                self.ensure_disk_scan();
                if self.disk_search_active() {
                    self.schedule_disk_search(cx);
                }
            }
            Tab::Runtimes => self.ensure_runtimes_scan(),
            Tab::History => {
                if !self.history_loaded || self.history_dirty {
                    self.reload_history();
                }
            }
            Tab::Updates | Tab::Install => {}
        }
        cx.notify();
    }

    pub(in crate::gui) fn refresh(&mut self, cx: &mut Context<Self>) {
        match self.tab {
            Tab::Updates => {
                if self.mode == Mode::Scanning {
                    return;
                }
                self.packages.clear();
                self.bump_packages_generation();
                self.package_info.clear();
                self.info_pending.clear();
                self.job_items.clear();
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
            Tab::DiskUsage => {
                self.disk.drives_loaded = false;
                self.refresh_drives();
                self.start_disk_scan(cx, true);
            }
            Tab::Runtimes => self.refresh_runtimes(),
            Tab::History => self.reload_history(),
        }
    }

    /// Refresh the active view from the Ctrl+R shortcut, like the sidebar
    /// Refresh button. Ignored while a dialog is open.
    pub(in crate::gui) fn refresh_shortcut(&mut self, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        self.refresh(cx);
        cx.notify();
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
            "logs" => self.config.auto_save_logs = !self.config.auto_save_logs,
            _ => {}
        }
        self.config.save();
        if key == "logs" {
            if self.config.auto_save_logs {
                self.start_auto_log();
            } else {
                self.auto_log_path = None;
            }
        }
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
        let previous = self.backdrop.applied_mode();
        let desired = backdrop::effective_mode(self.config.backdrop);
        let mode = self.backdrop.apply(window, self.config.backdrop, light);
        if Some(mode) != previous && desired.shows_backdrop() && !mode.shows_backdrop() {
            self.push_log(format!(
                "Glass backdrop unavailable on this system (Windows build {}), so panels are solid.",
                backdrop::os_build()
            ));
        }
        let (mut palette, name) = themes::effective_palette(&self.config);
        if !mode.shows_backdrop() {
            palette.card_alpha = 1.0;
            palette.frame_alpha = 1.0;
        }
        theme::set_palette(palette);
        theme::refresh(cx);
        theme::set_font_scale(window, cx, self.config.font_scale_percent);
        self.theme_name = name;
    }

    /// Open a website URL in the default browser. GPUI runs the shell call
    /// off the UI thread, so it cannot block or re-enter the window handler.
    pub(in crate::gui) fn open_website(&mut self, url: &str, cx: &mut Context<Self>) {
        let url = url.trim();
        if url.is_empty() {
            return;
        }
        self.push_log(format!("Opening {url}."));
        cx.open_url(url);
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

    /// Session log text for Copy log and Save log.
    fn export_log_text(&self) -> String {
        self.session_log
            .iter()
            .map(super::super::log_format::LogLine::export_text)
            .collect::<Vec<_>>()
            .join("\r\n")
    }

    pub(in crate::gui) fn copy_log(&mut self, cx: &mut Context<Self>) {
        if self.session_log.is_empty() {
            return;
        }
        let text = self.export_log_text();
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

    /// Run a blocking native dialog on a worker thread, then call `done` on
    /// the UI thread. Native dialogs pump their own Windows message loop, so
    /// they must not run on the GPUI thread.
    pub(in crate::gui) fn run_native_dialog<T, F, D>(
        window: &mut Window,
        cx: &mut Context<Self>,
        hwnd: isize,
        open: F,
        done: D,
    ) where
        T: Send + 'static,
        F: FnOnce(isize) -> T + Send + 'static,
        D: FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    {
        let (tx, rx) = mpsc::channel::<T>();
        std::thread::spawn(move || {
            let _ = tx.send(open(hwnd));
        });
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                let result = match rx.try_recv() {
                    Ok(result) => result,
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(mpsc::TryRecvError::Disconnected) => break,
                };
                let _ = this.update_in(cx, |this, window, cx| {
                    done(this, result, window, cx);
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    pub(in crate::gui) fn save_log(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.session_log.is_empty() {
            return;
        }
        let Some(hwnd) = window_hwnd(window) else {
            return;
        };
        let text = format!("{}\r\n", self.export_log_text());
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
                            this.push_log(format!("Saved log to {}.", path.display()));
                        }
                        Some(Err(e)) => this.push_log(format!("Failed to save log: {e}")),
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
