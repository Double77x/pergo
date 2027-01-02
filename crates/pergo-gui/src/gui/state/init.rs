//! App startup: initial config, channels, inputs, and the worker poll loop.

use super::super::log_format::LogLine;
use super::super::{
    AutorunFilter, CacheView, HunterState, JobKind, LeftoverState, PergoApp, SystemDoctorSection,
    Tab, ToolPage, install, plural, scan, settings, table::TableScroll,
};
use crate::ui::backdrop;
use crate::ui::{theme, themes};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::slider::{SliderEvent, SliderState};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::config::{Config, DEFAULT_WINDOW_SIZE};
use pergo_core::base::elevate;
use pergo_core::base::util;
use pergo_core::messages::Mode;
use pergo_core::sources::{cache, update};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc;
use std::time::{Duration, Instant};

impl PergoApp {
    pub(in crate::gui) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = mpsc::channel();
        let (mut config, config_notice) = Config::load_with_notice();
        // Migrate the legacy single theme into its light/dark slot.
        if let Some(path) = config.theme.clone() {
            if config.theme_light.is_none()
                && config.theme_dark.is_none()
                && let Ok(loaded) = themes::load_theme(std::path::Path::new(&path))
            {
                if loaded.palette.is_light() {
                    config.theme_light = Some(path.clone());
                } else {
                    config.theme_dark = Some(path.clone());
                }
            }
            config.theme = None;
            config.save();
        }
        let pruned_backups =
            pergo_core::system::backup::prune_older_than_days(config.backup_retention_days);
        let pruned_logs =
            pergo_core::system::logs::prune_older_than_days(config.log_retention_days);
        let enabled = config.enabled_managers.clone();
        let mut app_update_checking = false;
        if config.check_updates_on_start {
            app_update_checking = true;
            update::spawn_check(tx.clone());
        }
        let cache = cache::load();
        let uninstalled = pergo_core::sources::cache::load_uninstalled();
        let retry_store = pergo_core::system::reboot::load();
        let retry_prompt_pending = !retry_store
            .eligible_for_prompt(pergo_core::system::reboot::boot_time())
            .is_empty();
        let retry_entries = retry_store.entries;
        let cached_installed = cache.as_ref().is_some_and(|c| !c.installed.is_empty());
        scan::spawn_scan_gui(tx.clone(), enabled);
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search..."));
        let sub = cx.subscribe_in(
            &filter,
            window,
            |this: &mut Self, state, event, window, cx| match event {
                InputEvent::Change => {
                    this.filter_text = state.read(cx).value().to_string();
                    if this.filter_text.trim().is_empty() {
                        this.disk.match_only = false;
                    }
                    if this.tab == Tab::DiskUsage {
                        this.schedule_disk_search(cx);
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } if this.tab == Tab::DiskUsage => {
                    this.search_open_first(window, cx);
                }
                _ => {}
            },
        );
        let install_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search enabled package managers to install")
        });
        let install_sub = cx.subscribe_in(
            &install_input,
            window,
            |this: &mut Self, state, event, _, cx| match event {
                InputEvent::Change => {
                    let text = state.read(cx).value().to_string();
                    this.on_install_text_changed(&text, cx);
                }
                InputEvent::PressEnter { .. } => this.run_install_search(cx),
                _ => {}
            },
        );
        let font_filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search fonts"));
        let font_sub = cx.subscribe_in(
            &font_filter,
            window,
            |this: &mut Self, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.font_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let palette_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Type a command or package…"));
        let palette_sub = cx.subscribe_in(
            &palette_input,
            window,
            |this: &mut Self, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.palette_query = state.read(cx).value().to_string();
                    this.palette_index = 0;
                    cx.notify();
                }
            },
        );
        let font_size_slider = cx.new(|_| {
            SliderState::new()
                .min(80.)
                .max(130.)
                .step(10.)
                .default_value(config.font_scale_percent as f32)
        });
        let font_slider_sub = cx.subscribe_in(
            &font_size_slider,
            window,
            |this: &mut Self, _state, event, window, cx| {
                let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                let percent = value.start().round().clamp(80., 130.) as u32;
                if percent != this.config.font_scale_percent {
                    this.config.font_scale_percent = percent;
                    this.config.save();
                    theme::set_font_scale(window, cx, percent);
                    this.sync_font_scale_input(window, cx);
                    cx.notify();
                }
            },
        );
        let runtime_install_filter = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Version, e.g. 3.13, latest, or lts")
        });
        let runtime_install_sub = cx.subscribe_in(
            &runtime_install_filter,
            window,
            |this: &mut Self, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.runtime_install_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let glass_input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(
                themes::glass_opacity_percent(&config).to_string(),
                window,
                cx,
            );
            state
        });
        let glass_sub = cx.subscribe_in(
            &glass_input,
            window,
            |this: &mut Self, state, event, window, cx| {
                let text = state.read(cx).value().to_string();
                match event {
                    InputEvent::Change => this.on_glass_text_changed(&text, false, window, cx),
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        this.on_glass_text_changed(&text, true, window, cx);
                    }
                    InputEvent::Focus => {}
                }
            },
        );
        let font_scale_input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(config.font_scale_percent.to_string(), window, cx);
            state
        });
        let font_scale_sub = cx.subscribe_in(
            &font_scale_input,
            window,
            |this: &mut Self, state, event, window, cx| {
                let text = state.read(cx).value().to_string();
                match event {
                    InputEvent::Change => this.on_font_scale_text_changed(&text, false, window, cx),
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        this.on_font_scale_text_changed(&text, true, window, cx);
                    }
                    InputEvent::Focus => {}
                }
            },
        );
        let theme_filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search themes"));
        let theme_sub = cx.subscribe_in(
            &theme_filter,
            window,
            |this: &mut Self, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.theme_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let help_filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search help"));
        let help_sub = cx.subscribe_in(
            &help_filter,
            window,
            |this: &mut Self, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.help_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let uninstalled_filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search uninstalled programs"));
        let uninstalled_sub = cx.subscribe_in(
            &uninstalled_filter,
            window,
            |this: &mut Self, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.uninstalled_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );
        let window_bounds_sub = cx.observe_window_bounds(window, |this, window, cx| {
            this.on_window_resized(window, cx);
        });
        let quit_sub = cx.on_app_quit(|this, _| {
            this.flush_window_size();
            async {}
        });
        let theme_name = themes::effective_palette(&config).1;
        let mut initial_log: Vec<LogLine> = Vec::new();
        if let Some(notice) = config_notice {
            initial_log.push(LogLine::parse(notice));
        }
        if config.run_as_admin && !elevate::is_elevated() {
            initial_log.push(LogLine::parse(
                "Running without administrator rights. Some updates may fail or ask for permission."
                    .to_string(),
            ));
        }
        // Per-manager supply-chain day inputs, seeded from the last-set
        // per-manager values when saved, otherwise from the global
        // minimum release age; typing updates the parallel days vector.
        let initial_age_days = config.min_release_age_days;
        let saved_supply_chain_days = config.supply_chain_days.clone();
        let mut supply_chain_inputs = Vec::new();
        let mut supply_chain_subs = Vec::new();
        let mut supply_chain_days_vec = Vec::new();
        for (idx, _) in pergo_core::sources::supply_chain::POLICIES
            .iter()
            .enumerate()
        {
            let seeded_days = saved_supply_chain_days
                .get(idx)
                .copied()
                .unwrap_or(initial_age_days);
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder("0");
                state.set_value(seeded_days.to_string(), window, cx);
                state
            });
            let sub = cx.subscribe_in(
                &input,
                window,
                move |this: &mut Self, state, event, _, cx| match event {
                    InputEvent::Change => {
                        let text = state.read(cx).value().to_string();
                        let days = text
                            .trim()
                            .parse::<u32>()
                            .unwrap_or(0)
                            .min(pergo_core::base::config::MAX_RELEASE_AGE_DAYS);
                        if let Some(slot) = this.supply_chain_days.get_mut(idx) {
                            *slot = days;
                        }
                        cx.notify();
                    }
                    InputEvent::Blur | InputEvent::PressEnter { .. } => {
                        let text = state.read(cx).value().to_string();
                        let days = text
                            .trim()
                            .parse::<u32>()
                            .unwrap_or(0)
                            .min(pergo_core::base::config::MAX_RELEASE_AGE_DAYS);
                        if let Some(slot) = this.supply_chain_days.get_mut(idx) {
                            *slot = days;
                        }
                        this.persist_supply_chain_days();
                    }
                    InputEvent::Focus => {}
                },
            );
            supply_chain_inputs.push(input);
            supply_chain_subs.push(sub);
            supply_chain_days_vec.push(seeded_days);
        }
        let disk_state = super::super::disk_view::DiskUsageState::new(&config);
        let mut app = Self {
            packages: Vec::new(),
            packages_generation: 0,
            filtered_packages_cache: std::cell::RefCell::new(None),
            tab: Tab::Updates,
            installed: cache.as_ref().map_or_default(|c| c.installed.clone()),
            installed_raw: Vec::new(),
            installed_duplicates_only: false,
            installed_duplicate_keys: std::collections::HashSet::new(),
            installed_cached: cached_installed,
            installed_loaded: cached_installed,
            installed_scanning: false,
            installed_rescan: false,
            installed_progress: (0, 0),
            installed_scanning_name: String::new(),
            installed_generation: 0,
            installed_indices_cache: std::cell::RefCell::new(None),
            status: "Detecting package managers and scanning for updates...".to_string(),
            mode: Mode::Scanning,
            log: initial_log.clone(),
            session_log: initial_log,
            auto_log_path: None,
            auto_log_file: None,
            last_dedupe: None,
            filter,
            filter_text: String::new(),
            managers_found: Vec::new(),
            rx,
            tx,
            config,
            viewport_width: DEFAULT_WINDOW_SIZE[0],
            viewport_height: DEFAULT_WINDOW_SIZE[1],
            scan_progress: (0, 0),
            scanning_name: String::new(),
            progress: (0, 0),
            job_items: Vec::new(),
            running_jobs: Vec::new(),
            next_job_id: 0,
            dispatch_resources: None,
            collapsed: HashSet::new(),
            column_drag_over: None,
            updates_grouped: true,
            installed_grouped: true,
            install_grouped: true,
            caches_grouped: true,
            autorun_grouped: true,
            cache_selected: HashSet::new(),
            cache_view: CacheView::default(),
            source_filter: None,
            junk: Vec::new(),
            junk_scanned: false,
            cache_stats: HashMap::new(),
            cache_dirs: HashMap::new(),
            cache_stats_in_flight: 0,
            cache_stats_loaded: false,
            cache_stats_rescan: false,
            updates_extra: None,
            history_loaded: false,
            history_records: Vec::new(),
            history_dirty: false,
            retry_entries,
            retry_prompt_pending,
            history_expanded: HashSet::new(),
            history_sort: None,
            uninstalled,
            log_scroll: ScrollHandle::new(),
            log_follow: true,
            updates_scroll: TableScroll::default(),
            installed_scroll: TableScroll::default(),
            leftovers_scroll: TableScroll::default(),
            hidden_scroll: TableScroll::default(),
            autorun_scroll: TableScroll::default(),
            runtimes_scroll: TableScroll::default(),
            caches_scroll: TableScroll::default(),
            install_scroll: TableScroll::default(),
            log_focus: cx.focus_handle(),
            log_copied: false,
            log_expanded: false,
            log_fullscreen: false,
            toast: None,
            toast_seq: 0,
            app_latest: None,
            app_update_checking,
            app_update_error: None,
            app_update_installing: false,
            app_notified_version: None,
            job: JobKind::Upgrade,
            modal: None,
            settings_page: settings::SettingsPage::default(),
            fonts: Vec::new(),
            fonts_loading: false,
            font_filter,
            font_query: String::new(),
            palette_input,
            palette_query: String::new(),
            palette_index: 0,
            font_expanded: false,
            font_size_slider,
            font_scale_input,
            themes: Vec::new(),
            themes_loading: false,
            themes_loaded: false,
            theme_name,
            theme_error: None,
            glass_input,
            backdrop: backdrop::BackdropState::new(),
            theme_filter,
            theme_query: String::new(),
            help_filter,
            help_query: String::new(),
            uninstalled_filter,
            uninstalled_query: String::new(),
            package_info: HashMap::new(),
            supply_chain_cache: std::cell::RefCell::new(None),
            supply_chain_inputs,
            supply_chain_days: supply_chain_days_vec,
            supply_chain_probing: false,
            supply_chain_busy: false,
            supply_chain_rechecking: None,
            data_moving: false,
            info_pending: HashSet::new(),
            resize_origin: None,
            sort: None,
            view_resize: None,
            view_sort: None,
            install: install::InstallState::new(install_input),
            icons: HashMap::new(),
            icons_requested: HashSet::new(),
            size_in_flight: HashSet::new(),
            size_attempted: HashSet::new(),
            queue: Vec::new(),
            queue_paused: false,
            installer_type_changed: Vec::new(),
            installer_auto_paused: false,
            durations_dirty: false,
            step_started: None,
            item_started: None,
            item_key: None,
            upd_scan_started: None,
            upd_step_started: None,
            inst_scan_started: None,
            inst_step_started: None,
            leftovers_open: false,
            leftovers: LeftoverState::default(),
            hunter: HunterState::default(),
            backups: Vec::new(),
            autorun: Vec::new(),
            autorun_filter: AutorunFilter::All,
            autorun_loaded: false,
            runtimes: Vec::new(),
            runtimes_loaded: false,
            runtimes_loading: false,
            runtimes_pending: 0,
            runtime_tool: String::new(),
            runtime_install_filter,
            runtime_install_query: String::new(),
            runtime_available: Vec::new(),
            runtime_available_loading: false,
            runtime_running: None,
            tool_page: ToolPage::WindowsTools,
            system_section: SystemDoctorSection::default(),
            browser_items: Vec::new(),
            browser_scanned: false,
            office_items: Vec::new(),
            office_scanned: false,
            windows_items: Vec::new(),
            windows_scanned: false,
            free_space_drives: Vec::new(),
            free_space_scanned: false,
            free_space_passes: pergo_core::cleanup::free_space::DEFAULT_PASSES,
            unrecoverable: Vec::new(),
            broken_entries: Vec::new(),
            broken_scanned: false,
            path_findings: Vec::new(),
            path_selected: std::collections::HashSet::new(),
            path_loaded: false,
            broken_scanning: false,
            manager_health: pergo_core::system::manager_health::ManagerHealth::default(),
            manager_health_loaded: false,
            maintenance_running: None,
            cleaner_job: None,
            disk: disk_state,
            disk_focus: cx.focus_handle(),
            preview_index: 0,
            stop_requested: false,
            busy: None,
            busy_started: None,
            window_size_seq: 0,
            window_size_dirty: false,
            _subscriptions: {
                let mut subs = vec![
                    sub,
                    font_sub,
                    palette_sub,
                    font_slider_sub,
                    font_scale_sub,
                    runtime_install_sub,
                    install_sub,
                    theme_sub,
                    help_sub,
                    glass_sub,
                    uninstalled_sub,
                    window_bounds_sub,
                    quit_sub,
                ];
                subs.extend(supply_chain_subs);
                subs
            },
        };
        if app.config.auto_save_logs {
            app.start_auto_log();
        }
        if pruned_backups > 0 {
            app.push_log(format!(
                "Removed {} expired {}.",
                util::format_count(pruned_backups),
                plural(pruned_backups, "backup", "backups")
            ));
        }
        if pruned_logs > 0 {
            app.push_log(format!(
                "Removed {} old {}.",
                util::format_count(pruned_logs),
                plural(pruned_logs, "log file", "log files")
            ));
        }
        // Prefetch the Installed tab list while the updates scan runs.
        app.ensure_installed_scan();
        app.apply_effective_palette(window, cx);
        // Poll the worker channel; GPUI has no cross-thread wakeup here.
        // While a job or scan runs, also notify about eight times a second
        // with no messages pending, so time-estimated progress bars advance
        // through long silent stretches (for example a cache clear). When
        // idle, poll slower so the loop does not wake the UI 62 times a
        // second for nothing.
        cx.spawn(async move |this, cx| {
            let mut last_tick = Instant::now();
            let mut sleep = Duration::from_millis(16);
            loop {
                cx.background_executor().timer(sleep).await;
                let active = this.update(cx, |this, cx| {
                    let mut notify = this.drain(cx);
                    let active = this.progress_active();
                    if !notify && active && last_tick.elapsed() >= Duration::from_millis(120) {
                        notify = true;
                    }
                    if notify {
                        last_tick = Instant::now();
                        cx.notify();
                    }
                    notify || active
                });
                let Ok(active) = active else {
                    break;
                };
                sleep = if active {
                    Duration::from_millis(16)
                } else {
                    Duration::from_millis(100)
                };
            }
        })
        .detach();
        app
    }
}
