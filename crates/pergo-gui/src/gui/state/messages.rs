//! Worker message handling for `PergoApp::drain`.

use super::super::{JobKind, Modal, PergoApp, Tab, ToastAction, cleaner_label, plural};
use crate::ui::{icons, themes};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::cancel;
use pergo_core::base::config::AutoSelect;
use pergo_core::base::util;
use pergo_core::messages::{AppMsg, ItemState, Mode};
use pergo_core::sources::{release, update};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Messages one drain tick may process before yielding to the poll loop.
/// Bounds the work a verbose job (a cargo build can emit thousands of
/// lines in a burst) can pile onto one UI tick; anything past the budget
/// stays queued for the next tick a few milliseconds later, in order.
const DRAIN_BATCH: usize = 500;

impl PergoApp {
    /// Handle messages from background workers. Returns true when any message
    /// arrived.
    pub(super) fn drain(&mut self, cx: &mut Context<Self>) -> bool {
        let mut any = false;
        let mut release_info_seen = false;
        let mut processed = 0usize;
        while let Ok(m) = self.rx.try_recv() {
            any = true;
            match m {
                AppMsg::Managers(v) => self.managers_found = v,
                AppMsg::Scanning { name, index, total } => {
                    if self.upd_scan_started.is_none() {
                        self.upd_scan_started = Some(Instant::now());
                    }
                    if let Some(started) = self.upd_step_started.take() {
                        self.record_duration("scan-updates", started.elapsed().as_millis() as u64);
                    }
                    self.upd_step_started = Some(Instant::now());
                    self.scanning_name = name;
                    self.scan_progress = (index, total);
                    self.status = format!(
                        "Scanned {} ({}/{})...",
                        self.scanning_name,
                        util::format_count(index),
                        util::format_count(total)
                    );
                }
                AppMsg::Packages(pkgs) => {
                    let mut lookup = Vec::new();
                    for pkg in pkgs {
                        if !pkg.available.trim().is_empty() {
                            let key = release::info_key(&pkg.source, &pkg.id);
                            if !self.package_info.contains_key(&key)
                                && self.info_pending.insert(key)
                            {
                                lookup.push(pkg.clone());
                            }
                        }
                        self.packages.push(pkg);
                    }
                    self.bump_packages_generation();
                    if !lookup.is_empty() {
                        release::spawn_lookup(self.tx.clone(), lookup);
                    }
                    self.mark_installed_candidates();
                    self.load_missing_icons();
                }
                AppMsg::ScanError(e) => {
                    self.push_log(format!("ERR: {e}"));
                }
                AppMsg::ScanDone => {
                    let stopped = std::mem::take(&mut self.stop_requested);
                    if !stopped && let Some(started) = self.upd_step_started.take() {
                        self.record_duration("scan-updates", started.elapsed().as_millis() as u64);
                    }
                    self.upd_scan_started = None;
                    if stopped {
                        cancel::reset();
                        self.mode = Mode::Ready;
                        self.set_status_and_log("Scan stopped.".to_string());
                    } else {
                        if self.config.auto_select == AutoSelect::All {
                            for i in 0..self.packages.len() {
                                if self.is_upgrade_allowed(&self.packages[i]) {
                                    self.packages[i].selected = true;
                                }
                            }
                        }
                        self.mode = Mode::Ready;
                        let mut missing = Vec::new();
                        for p in &self.packages {
                            if p.available.trim().is_empty() {
                                continue;
                            }
                            let key = release::info_key(&p.source, &p.id);
                            if !self.package_info.contains_key(&key)
                                && self.info_pending.insert(key)
                            {
                                missing.push(p.clone());
                            }
                        }
                        if !missing.is_empty() {
                            release::spawn_lookup(self.tx.clone(), missing);
                        }
                        self.refresh_upgrade_status();
                    }
                }
                AppMsg::ReleaseInfo { source, id, info } => {
                    release_info_seen = true;
                    self.on_release_info(&source, &id, info);
                }
                AppMsg::InstallSearchChunk {
                    search_id,
                    source,
                    results,
                    errors,
                } => {
                    self.on_install_search_chunk(search_id, &source, results, errors);
                }
                AppMsg::InstallSearchDone {
                    search_id,
                    timed_out,
                } => {
                    self.on_install_search_done(search_id, &timed_out);
                }
                AppMsg::InstallDetails { source, id, info } => {
                    self.on_install_details(&source, &id, &info);
                }
                AppMsg::InstalledScanning { name, index, total } => {
                    if self.inst_scan_started.is_none() {
                        self.inst_scan_started = Some(Instant::now());
                    }
                    if let Some(started) = self.inst_step_started.take() {
                        self.record_duration(
                            "scan-installed",
                            started.elapsed().as_millis() as u64,
                        );
                    }
                    self.inst_step_started = Some(Instant::now());
                    self.installed_scanning_name = name;
                    self.installed_progress = (index, total);
                }
                AppMsg::InstalledSource { source, result } => {
                    self.on_installed_source(&source, result);
                    self.mark_installed_candidates();
                }
                AppMsg::InstalledScanDone => self.on_installed_scan_done(),
                AppMsg::LeftoversStarted { names } => self.on_leftovers_started(&names),
                AppMsg::LeftoversDone(items) => self.on_leftovers_done(items),
                AppMsg::LeftoverDeleted { path, ok } => {
                    if ok {
                        self.leftovers.items.retain(|it| it.path != path);
                    }
                }
                AppMsg::LeftoversDeleteDone { ok, fail } => {
                    let summary = format!(
                        "Leftover cleanup finished: {} removed, {} failed.",
                        util::format_count(ok),
                        util::format_count(fail)
                    );
                    self.set_status_and_log(summary);
                }
                AppMsg::CacheStat {
                    name,
                    bytes,
                    files,
                    dirs,
                } => {
                    self.cache_stats.insert(name.clone(), (bytes, files));
                    self.cache_dirs.insert(name, dirs);
                    self.cache_stats_in_flight = self.cache_stats_in_flight.saturating_sub(1);
                    if self.cache_stats_in_flight == 0 {
                        self.cache_stats_loaded = true;
                        if self.cache_stats_rescan {
                            self.cache_stats_rescan = false;
                            self.start_cache_stats_scan();
                        }
                    }
                }
                AppMsg::Themes(list) => {
                    let mut list = list;
                    for imported in &self.themes {
                        if imported.detail == "Imported"
                            && !list.iter().any(|e| e.path == imported.path)
                        {
                            list.push(imported.clone());
                        }
                    }
                    themes::sort_theme_entries(&mut list);
                    self.themes = list;
                    self.themes_loading = false;
                    self.themes_loaded = true;
                }
                AppMsg::Fonts(list) => {
                    self.fonts = list;
                    self.fonts_loading = false;
                }
                AppMsg::SupplyChainProbed(statuses) => {
                    *self.supply_chain_cache.borrow_mut() = Some(statuses);
                    self.supply_chain_probing = false;
                }
                AppMsg::SupplyChainApplied {
                    manager,
                    result,
                    status,
                } => {
                    self.supply_chain_busy = false;
                    self.supply_chain_rechecking = None;
                    // Swap only the row that changed; every other row keeps
                    // its probed state instead of the whole list reloading.
                    if let Some(status) = status
                        && let Some(cache) = self.supply_chain_cache.borrow_mut().as_mut()
                        && let Some(row) = cache.iter_mut().find(|row| row.def.manager == manager)
                    {
                        *row = status;
                    }
                    match result {
                        Ok(message) => {
                            self.persist_supply_chain_days();
                            self.push_log(message.clone());
                            self.show_toast(message, None, Duration::from_millis(3000), cx);
                        }
                        Err(error) => {
                            self.log_error(&error);
                            self.show_toast(error, None, Duration::from_millis(3600), cx);
                        }
                    }
                }
                AppMsg::AutorunActionDone { refresh, .. } => {
                    if refresh {
                        self.refresh_autorun();
                    }
                }
                AppMsg::BrokenEntriesDeleted {
                    removed_keys,
                    ok,
                    fail,
                } => {
                    if !removed_keys.is_empty() {
                        self.broken_entries.retain(|entry| {
                            !removed_keys.contains(&entry.registry_key.to_ascii_lowercase())
                        });
                        self.installed.retain(|item| {
                            !removed_keys.contains(&item.registry_key.to_ascii_lowercase())
                        });
                        self.installed_raw.retain(|item| {
                            !removed_keys.contains(&item.registry_key.to_ascii_lowercase())
                        });
                        self.bump_installed_generation();
                        self.save_cache();
                    }
                    self.broken_scanned = true;
                    let summary = format!(
                        "Removed {} broken {}, {} failed.",
                        util::format_count(ok),
                        plural(ok, "entry", "entries"),
                        util::format_count(fail)
                    );
                    self.set_status_and_log(summary);
                }
                AppMsg::RuntimeToolLoaded { tool, state } => {
                    match state {
                        Some(new_state) => {
                            if let Some(existing) =
                                self.runtimes.iter_mut().find(|t| t.tool == tool)
                            {
                                *existing = new_state;
                            } else {
                                self.runtimes.push(new_state);
                            }
                        }
                        None => self.runtimes.retain(|t| t.tool != tool),
                    }
                    let order = pergo_core::sources::runtimes::TOOL_IDS;
                    self.runtimes.sort_by_key(|t| {
                        order
                            .iter()
                            .position(|id| *id == t.tool)
                            .unwrap_or(usize::MAX)
                    });
                    if !self.runtimes.iter().any(|t| t.tool == self.runtime_tool) {
                        self.runtime_tool = self
                            .runtimes
                            .first()
                            .map_or_else(String::new, |t| t.tool.to_string());
                    }
                    self.runtimes_pending = self.runtimes_pending.saturating_sub(1);
                    if self.runtimes_pending == 0 {
                        self.runtimes_loading = false;
                        self.runtimes_loaded = true;
                        self.push_log("Runtimes scan finished.".to_string());
                    }
                }
                AppMsg::RuntimeAvailable { tool, sections } => {
                    if matches!(&self.modal, Some(Modal::RuntimeInstall(t)) if *t == tool) {
                        self.runtime_available = sections;
                    }
                    self.runtime_available_loading = false;
                }
                AppMsg::RuntimeActionDone { label, result } => {
                    self.runtime_running = None;
                    if self.job == JobKind::Runtime {
                        self.mode = Mode::Ready;
                    }
                    let stopped = std::mem::take(&mut self.stop_requested);
                    cancel::reset();
                    if stopped {
                        self.set_status_and_log(format!("{label} stopped."));
                    } else {
                        match result {
                            Ok(()) => {
                                self.push_log(format!("{label} finished."));
                                self.status = format!("{label} finished.");
                            }
                            Err(e) => {
                                self.log_error(format!("{label} failed: {e}"));
                                self.status = format!("{label} failed.");
                            }
                        }
                    }
                    self.runtimes_loading = true;
                    self.runtimes_pending = pergo_core::sources::runtimes::TOOL_IDS.len();
                    super::super::workers::spawn_runtime_scan(&self.tx);
                }
                AppMsg::JunkGroups(groups) => {
                    self.busy = None;
                    self.busy_started = None;
                    let mut groups = groups;
                    for g in &mut groups {
                        g.selected = false;
                    }
                    self.junk = groups;
                    self.junk_scanned = true;
                    let files: usize = self.junk.iter().map(|g| g.files).sum();
                    let bytes: u64 = self.junk.iter().map(|g| g.size).sum();
                    let summary = format!(
                        "Junk scan finished: {} files, {}.",
                        util::format_count(files),
                        util::format_bytes(bytes)
                    );
                    self.set_status_and_log(summary);
                    self.load_missing_icons();
                }
                AppMsg::BrokenEntries(entries) => {
                    self.busy = None;
                    self.busy_started = None;
                    let count = entries.len();
                    self.broken_entries = entries;
                    self.broken_scanning = false;
                    self.broken_scanned = true;
                    let summary = format!(
                        "{} broken {} found.",
                        util::format_count(count),
                        plural(count, "entry", "entries")
                    );
                    self.set_status_and_log(summary);
                }
                AppMsg::AutorunLoaded(entries) => {
                    let count = entries.len();
                    self.autorun = entries;
                    self.autorun_loaded = true;
                    let summary = format!("{} autorun items.", util::format_count(count));
                    self.set_status_and_log(summary);
                    self.load_missing_icons();
                }
                AppMsg::InstalledSizes(sizes) => {
                    let by_key: HashMap<(&str, &str), u64> = sizes
                        .iter()
                        .map(|((source, id), size_kb)| ((source.as_str(), id.as_str()), *size_kb))
                        .collect();
                    for item in &mut self.installed {
                        if let Some(size_kb) = by_key.get(&(item.source.as_str(), item.id.as_str()))
                        {
                            item.size_kb = *size_kb;
                        }
                    }
                    for item in &mut self.installed_raw {
                        if let Some(size_kb) = by_key.get(&(item.source.as_str(), item.id.as_str()))
                        {
                            item.size_kb = *size_kb;
                        }
                    }
                    for (key, _) in &sizes {
                        self.size_in_flight.remove(key);
                    }
                    if self.size_in_flight.is_empty() {
                        self.save_cache();
                    }
                }
                AppMsg::CleanItems { kind, items } => {
                    self.busy = None;
                    self.busy_started = None;
                    let count = items.len();
                    let label = cleaner_label(kind);
                    match kind {
                        pergo_core::cleanup::cleaner::CleanKind::Browsers => {
                            self.browser_items = items;
                            self.browser_scanned = true;
                        }
                        pergo_core::cleanup::cleaner::CleanKind::Office => {
                            self.office_items = items;
                            self.office_scanned = true;
                        }
                        pergo_core::cleanup::cleaner::CleanKind::Windows => {
                            self.windows_items = items;
                            self.windows_scanned = true;
                        }
                    }
                    let summary =
                        format!("{label} cleaner found {} items.", util::format_count(count));
                    self.set_status_and_log(summary);
                }
                AppMsg::CleanDone {
                    kind,
                    removed,
                    errors,
                } => {
                    let label = cleaner_label(kind);
                    let summary = if errors == 0 {
                        format!(
                            "Cleaned {label}: {} items removed.",
                            util::format_count(removed)
                        )
                    } else {
                        format!(
                            "Cleaned {label}: {} items removed, {} errors.",
                            util::format_count(removed),
                            util::format_count(errors)
                        )
                    };
                    self.set_status_and_log(summary);
                }
                AppMsg::FreeSpaceDone { bytes, errors } => {
                    let summary = if errors == 0 && bytes > 0 {
                        format!("Zero wrote {} of free space.", util::format_bytes(bytes))
                    } else if errors == 0 {
                        "Trim finished.".to_string()
                    } else {
                        format!(
                            "Zero Write and Trim finished, {} errors.",
                            util::format_count(errors)
                        )
                    };
                    self.set_status_and_log(summary);
                    self.free_space_drives = pergo_core::cleanup::free_space::drives();
                    self.free_space_scanned = true;
                }
                AppMsg::UnrecoverableDone { ok, fail } => {
                    let summary = if fail == 0 {
                        format!(
                            "Deleted {} {} permanently.",
                            util::format_count(ok),
                            plural(ok, "item", "items")
                        )
                    } else {
                        format!(
                            "Deleted {} {} permanently, {} failed.",
                            util::format_count(ok),
                            plural(ok, "item", "items"),
                            util::format_count(fail)
                        )
                    };
                    self.set_status_and_log(summary);
                    self.unrecoverable.clear();
                }
                AppMsg::DiskScanDone {
                    scan_id,
                    root,
                    result,
                } => {
                    self.apply_disk_scan_done(scan_id, &root, result, cx);
                }
                AppMsg::DiskCacheLoaded { key, root, outcome } => {
                    self.apply_disk_cache_loaded(&key, &root, outcome, cx);
                }
                AppMsg::DiskDeleteDone {
                    ok,
                    fail,
                    bytes,
                    permanent,
                } => {
                    let verb = if permanent { "Deleted" } else { "Recycled" };
                    let suffix = if permanent { "permanently" } else { "" };
                    let summary = if fail == 0 {
                        format!(
                            "{verb} {} {} {suffix} · {} freed.",
                            util::format_count(ok),
                            plural(ok, "item", "items"),
                            util::format_bytes(bytes)
                        )
                    } else {
                        format!(
                            "{verb} {} {} {suffix} · {} freed, {} left alone.",
                            util::format_count(ok),
                            plural(ok, "item", "items"),
                            util::format_bytes(bytes),
                            util::format_count(fail)
                        )
                    };
                    self.set_status_and_log(summary);
                    let before = self.disk.free_before.take();
                    self.disk.drives_loaded = false;
                    self.refresh_drives();
                    if ok > 0
                        && let (Some(before), Some((label, _, free))) = (before, &self.disk.meter)
                    {
                        self.push_log(format!(
                            "{} free space {} -> {}",
                            label,
                            util::format_bytes(before),
                            util::format_bytes(*free)
                        ));
                    }
                    // The rescan starts from the UpdateFinished arm,
                    // after the cancel flag reset there.
                }
                AppMsg::ToolDone { name, ok, error } => {
                    if !self.stop_requested {
                        if ok {
                            self.set_status_and_log(format!("{name} finished."));
                        } else {
                            let detail = error.unwrap_or_else(|| "the command failed".to_string());
                            self.log_error(format!("{name}: {detail}"));
                            self.status = format!("{name} failed.");
                        }
                    }
                }
                AppMsg::ShellOpened { label, error } => match error {
                    None => self.push_log(format!("Opened {label}.")),
                    Some(error) => self.log_error(format!("{label}: {error}")),
                },
                AppMsg::ProgramIcons(batch) => {
                    for (key, bytes) in batch {
                        let format = if icons::is_svg(&bytes) {
                            ImageFormat::Svg
                        } else {
                            ImageFormat::Png
                        };
                        let image = Image::from_bytes(format, bytes);
                        self.icons.insert(key, Arc::new(image));
                    }
                }
                AppMsg::AppUpdate(result) => {
                    self.app_update_checking = false;
                    match result {
                        Ok(release) => {
                            self.app_update_error = None;
                            if update::is_newer(update::CURRENT_VERSION, &release.version)
                                && self.app_notified_version.as_deref()
                                    != Some(release.version.as_str())
                            {
                                self.app_notified_version = Some(release.version.clone());
                                let text = format!("Pergo {} is available.", release.version);
                                self.push_log(text.clone());
                                self.show_toast(
                                    text,
                                    Some(ToastAction {
                                        label: "Get update",
                                    }),
                                    Duration::from_secs(12),
                                    cx,
                                );
                            }
                            self.app_latest = Some(release);
                        }
                        Err(e) => {
                            self.app_update_error = Some(e);
                        }
                    }
                }
                AppMsg::AppUpdateInstalled(result) => {
                    self.app_update_installing = false;
                    match result {
                        Ok(()) => {
                            let text = match &self.app_latest {
                                Some(release) => format!(
                                    "Pergo {} downloaded. Restarting to finish the update.",
                                    release.version
                                ),
                                None => "Update downloaded. Restarting to finish the update."
                                    .to_string(),
                            };
                            self.push_log(text);
                            cx.quit();
                        }
                        Err(e) => {
                            self.log_error(&e);
                            self.show_toast(e, None, Duration::from_secs(6), cx);
                        }
                    }
                }
                AppMsg::UpdateProgress(line) => {
                    if let Some(rest) = line.strip_prefix("PROGRESS ")
                        && let Some((a, b)) = rest.split_once('/')
                        && let (Ok(x), Ok(y)) = (a.parse::<usize>(), b.parse::<usize>())
                    {
                        if (x, y) != self.progress
                            && let Some(started) = self.step_started.take()
                        {
                            let key = self.step_key();
                            self.record_duration(&key, started.elapsed().as_millis() as u64);
                        }
                        self.progress = (x, y);
                        self.step_started = Some(Instant::now());
                    }
                    if !line.starts_with("PROGRESS ") {
                        self.push_log(line);
                    }
                }
                AppMsg::UpdateItem { source, id, state } => {
                    if let Some(i) = self
                        .job_items
                        .iter()
                        .position(|it| it.source == source && it.id == id)
                    {
                        match state {
                            ItemState::Running(_) => {
                                let key = (source.clone(), id.clone());
                                if self.item_key.as_ref() != Some(&key) {
                                    self.item_key = Some(key);
                                    self.item_started = Some(Instant::now());
                                }
                            }
                            ItemState::Done | ItemState::Failed => {
                                if self
                                    .item_key
                                    .as_ref()
                                    .is_some_and(|(s, i)| s == &source && i == &id)
                                    && let Some(started) = self.item_started.take()
                                {
                                    self.item_key = None;
                                    let key = format!("item:{:?}:{}", self.job, source);
                                    self.record_duration(
                                        &key,
                                        started.elapsed().as_millis() as u64,
                                    );
                                }
                            }
                            ItemState::Pending => {}
                        }
                        self.job_items[i].state = state;
                        if matches!(state, ItemState::Running(None)) {
                            let verb = self.job.present_participle();
                            self.status = format!(
                                "{verb} {} ({}/{})...",
                                self.job_items[i].name,
                                i + 1,
                                self.job_items.len()
                            );
                        }
                    }
                }
                AppMsg::InstallerTypeChanged { pkg } => {
                    self.note_installer_type_changed(pkg);
                }
                AppMsg::AutoHidePackage { pkg } => {
                    let label = if pkg.name.trim().is_empty() {
                        pkg.id.clone()
                    } else {
                        pkg.name.clone()
                    };
                    self.hide_package(&pkg);
                    self.push_log(format!(
                        "Hidden {label} from updates: its old version cannot be \
                         uninstalled, so Pergo cannot update it this way. \
                         Restore it from Hidden anytime."
                    ));
                }
                AppMsg::Updated { source, id } => {
                    self.packages
                        .retain(|p| !(p.source == source && p.id == id));
                    self.installed_raw
                        .retain(|p| !(p.source == source && p.id == id));
                    self.installed
                        .retain(|p| !(p.source == source && p.id == id));
                    self.bump_installed_generation();
                    self.bump_packages_generation();
                    // The row was just dropped from the lists above, so
                    // record its new state on any matching search result
                    // directly: installed after install/upgrade, and
                    // installable again after uninstall.
                    let installed_now = !matches!(self.job, JobKind::Uninstall);
                    self.mark_candidate_installed(&source, &id, installed_now);
                    if matches!(
                        self.job,
                        JobKind::Upgrade
                            | JobKind::ReinstallPnpm
                            | JobKind::Reinstall
                            | JobKind::Install
                            | JobKind::Swap
                    ) {
                        self.installed_loaded = false;
                    }
                }
                AppMsg::UpdateFinished { ok, fail } => {
                    self.mode = Mode::Ready;
                    let stopped = std::mem::take(&mut self.stop_requested);
                    cancel::reset();
                    let verb = match self.job {
                        JobKind::Upgrade => "Update",
                        JobKind::Uninstall => "Uninstall",
                        JobKind::Cache => "Cache clear",
                        JobKind::ReinstallPnpm | JobKind::Reinstall => "Reinstall",
                        JobKind::Swap => "Move",
                        JobKind::Install => "Install",
                        JobKind::LeftoverDelete => "Leftover cleanup",
                        JobKind::Cleaner => "Cleaner",
                        JobKind::FreeSpace => "Zero Write and Trim",
                        JobKind::Unrecoverable => "Unrecoverable delete",
                        JobKind::Tool => "Windows tool",
                        JobKind::Runtime => "Runtime action",
                        JobKind::Autorun => "Autorun action",
                        JobKind::BrokenDelete => "Broken entry delete",
                        JobKind::DiskDelete => "Disk recycle",
                        JobKind::DiskDeletePermanent => "Disk permanent delete",
                    };
                    if self.job == JobKind::Tool {
                        if stopped {
                            self.set_status_and_log("Windows tool stopped.".to_string());
                        }
                    } else if stopped {
                        self.set_status_and_log(format!("{verb} stopped."));
                    } else {
                        let summary = format!(
                            "{verb} finished: {} succeeded, {} failed.",
                            util::format_count(ok),
                            util::format_count(fail)
                        );
                        if matches!(
                            self.job,
                            JobKind::Upgrade
                                | JobKind::Uninstall
                                | JobKind::Install
                                | JobKind::ReinstallPnpm
                                | JobKind::Reinstall
                                | JobKind::Swap
                        ) {
                            self.set_status_and_log(summary);
                        } else {
                            self.status = summary;
                        }
                    }
                    self.job_items.retain(|it| it.state == ItemState::Failed);
                    if self.job == JobKind::Cache {
                        self.cache_selected.clear();
                        for g in &mut self.junk {
                            g.selected = false;
                        }
                        self.junk_scanned = false;
                        self.start_junk_scan();
                        self.start_cache_stats_scan();
                    }
                    if self.job == JobKind::Cleaner
                        && let Some(kind) = self.cleaner_job.take()
                    {
                        self.set_cleaner_scanned(kind, false);
                        self.start_cleaner_scan(kind);
                    }
                    // A manager installed through winget from the Runtimes
                    // sidebar should appear without a restart or manual
                    // refresh.
                    if self.tab == Tab::Runtimes {
                        self.runtimes_loading = true;
                        self.runtimes_pending = pergo_core::sources::runtimes::TOOL_IDS.len();
                        super::super::workers::spawn_runtime_scan(&self.tx);
                    }
                    // A finished recycle leaves the tree stale: rescan
                    // the same root so sizes match the disk again. The
                    // cancel flag was reset above, so the fresh scan
                    // does not stop at its first directory.
                    if matches!(self.job, JobKind::DiskDelete | JobKind::DiskDeletePermanent)
                        && !stopped
                    {
                        self.start_disk_scan(cx, true);
                    }
                }
            }
            processed += 1;
            if processed >= DRAIN_BATCH {
                break;
            }
        }
        // The poll loop calls drain on every tick, so a prompt deferred
        // behind another modal or a running job appears as soon as the
        // way is clear, even with no new messages.
        if self.durations_dirty && !self.progress_active() {
            self.save_durations();
        }
        if release_info_seen {
            self.refresh_upgrade_status();
        }
        self.flush_auto_log();
        // Runs every poll tick, so scrolling the log (wheel or scrollbar)
        // pauses/resumes follow and an idle-paused log resumes by itself,
        // even with no new messages.
        let follow_changed = self.sync_log_follow();
        self.show_next_installer_prompt();
        if any {
            self.maybe_start_next_queued(cx);
        }
        any || follow_changed
    }
}
