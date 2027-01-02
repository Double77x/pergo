//! Background workers for package jobs, uninstall cleanup, junk, icons, and
//! the cleanup tools. Every child process runs hidden.
//!
//! Package jobs live in `jobs`, cache clearing in `caches`, scans and icon
//! work in `scans` and `icons`, and cleanup tool jobs in `tools`.

mod caches;
mod disk;
mod icons;
mod jobs;
mod runtimes;
mod scans;
mod tools;

use pergo_core::messages::AppMsg;
use pergo_core::system::history::{self, OperationRecord};
use std::sync::mpsc::Sender;

/// Forward one command output line to the GUI log, indented under its action.
pub(super) fn send_output(tx: &Sender<AppMsg>, line: &str) {
    let _ = tx.send(AppMsg::UpdateProgress(format!("    {line}")));
}

/// Save a finished operation to the history store and tell the GUI to refresh.
pub(super) fn finish_history(tx: &Sender<AppMsg>, record: OperationRecord) {
    history::record(record);
    let _ = tx.send(AppMsg::HistoryRecorded);
}

pub(super) use caches::spawn_clean_gui;
pub(super) use disk::{DiskScanJob, spawn_disk_delete, spawn_disk_scan};
pub(super) use icons::{spawn_icons, spawn_size_fill};
pub(super) use jobs::{
    spawn_job_gui, spawn_repair_installed, spawn_swap_manager, spawn_uninstall_installed,
};
pub(super) use runtimes::{spawn_runtime_action, spawn_runtime_available, spawn_runtime_scan};
pub(super) use scans::{
    spawn_autorun_load, spawn_autorun_remove, spawn_autorun_run, spawn_autorun_scan,
    spawn_autorun_service, spawn_autorun_task, spawn_broken_delete, spawn_broken_scan,
    spawn_cache_stats, spawn_font_scan, spawn_junk_scan, spawn_leftover_delete,
    spawn_leftover_scan, spawn_leftover_scan_items, spawn_supply_probe, spawn_theme_scan,
};
pub(super) use tools::{
    spawn_cleaner_clean, spawn_cleaner_scan, spawn_free_space, spawn_launch_tool,
    spawn_maintenance, spawn_manager_check, spawn_path_fix, spawn_path_scan, spawn_shell_open,
    spawn_system_tool, spawn_unrecoverable_delete, spawn_versions_lookup,
};
