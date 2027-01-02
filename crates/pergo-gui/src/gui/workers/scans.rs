//! Background scans and lookups: leftovers, junk, broken entries, autorun,
//! cache stats, and themes.

use super::{finish_history, send_output};
use pergo_core::base::cancel;
use pergo_core::base::model::{
    AutorunEntry, BrokenEntry, CleanupTarget, InstalledItem, LeftoverItem,
};
use pergo_core::cleanup::{junk, leftover};
use pergo_core::managers;
use pergo_core::messages::AppMsg;
use pergo_core::system::history::{self, OperationItem, OperationKind};
use pergo_core::system::{autorun, backup, dead_registry, registry};
use std::collections::HashSet;
use std::sync::mpsc::Sender;

/// Scan for leftover items on a background thread.
pub(in crate::gui) fn spawn_leftover_scan(tx: Sender<AppMsg>, targets: Vec<CleanupTarget>) {
    std::thread::spawn(move || {
        let items = leftover::scan_targets(&targets);
        let _ = tx.send(AppMsg::LeftoversDone(items));
    });
}

/// Build cleanup targets from saved uninstall rows and scan them on a
/// background thread, so source-root lookups never block the UI.
pub(in crate::gui) fn spawn_leftover_scan_items(tx: Sender<AppMsg>, sources: Vec<InstalledItem>) {
    std::thread::spawn(move || {
        let targets: Vec<CleanupTarget> = sources.iter().map(leftover::target_for).collect();
        let items = leftover::scan_targets(&targets);
        let _ = tx.send(AppMsg::LeftoversDone(items));
    });
}

/// Delete leftover items on a background thread.
pub(in crate::gui) fn spawn_leftover_delete(
    tx: Sender<AppMsg>,
    job_id: u64,
    items: Vec<LeftoverItem>,
    backup_enabled: bool,
) {
    std::thread::spawn(move || {
        let label = if items.len() == 1 {
            format!("Delete leftover {}", items[0].path)
        } else {
            format!("Delete {} leftover items", items.len())
        };
        let mut capture = history::Capture::new();
        let mut history_items: Vec<OperationItem> = items
            .iter()
            .map(|item| OperationItem {
                source: "leftovers".to_string(),
                id: item.path.clone(),
                name: item.path.clone(),
                ok: false,
                error: None,
                from_version: None,
                to_version: None,
            })
            .collect();
        let mut ok = 0usize;
        let mut fail = 0usize;
        for (idx, item) in items.iter().enumerate() {
            if cancel::is_cancelled() {
                break;
            }
            let _ = tx.send(AppMsg::UpdateProgress(format!("Deleting {}", item.path)));
            let mut line = |text: String| {
                capture.line(&text);
                send_output(&tx, &text);
            };
            match leftover::delete_item(item, backup_enabled, &mut line) {
                Ok(()) => {
                    ok += 1;
                    history_items[idx].ok = true;
                    let _ = tx.send(AppMsg::UpdateProgress(format!("Deleted {}", item.path)));
                    let _ = tx.send(AppMsg::LeftoverDeleted {
                        path: item.path.clone(),
                        ok: true,
                    });
                }
                Err(e) => {
                    fail += 1;
                    history_items[idx].error = Some(e.clone());
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "Failed to delete {}: {e}",
                        item.path
                    )));
                }
            }
        }
        let _ = tx.send(AppMsg::LeftoversDeleteDone { ok, fail });
        finish_history(
            &tx,
            capture.finish(
                OperationKind::Leftovers,
                label,
                ok,
                fail,
                cancel::is_cancelled(),
                history_items,
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}

/// Scan junk files on a background thread.
pub(in crate::gui) fn spawn_junk_scan(tx: Sender<AppMsg>) {
    std::thread::spawn(move || {
        let groups = junk::scan();
        let _ = tx.send(AppMsg::JunkGroups(groups));
    });
}

/// Scan for broken registry entries on a background thread.
pub(in crate::gui) fn spawn_broken_scan(tx: Sender<AppMsg>) {
    std::thread::spawn(move || {
        let entries = dead_registry::scan();
        let _ = tx.send(AppMsg::BrokenEntries(entries));
    });
}

/// Back up and delete broken registry entries on a background thread.
/// A failed backup blocks that entry's delete, like the old inline path.
pub(in crate::gui) fn spawn_broken_delete(
    tx: Sender<AppMsg>,
    job_id: u64,
    entries: Vec<BrokenEntry>,
    backup_enabled: bool,
) {
    std::thread::spawn(move || {
        let label = format!("Delete {} broken registry entries", entries.len());
        let mut capture = history::Capture::new();
        let mut history_items: Vec<OperationItem> = entries
            .iter()
            .map(|entry| OperationItem {
                source: "registry".to_string(),
                id: entry.registry_key.clone(),
                name: entry.name.clone(),
                ok: false,
                error: None,
                from_version: None,
                to_version: None,
            })
            .collect();
        let mut removed_keys: HashSet<String> = HashSet::new();
        let (mut ok, mut fail) = (0usize, 0usize);
        let mut log = |line: String| {
            capture.line(&line);
            let _ = tx.send(AppMsg::UpdateProgress(line));
        };
        for (idx, entry) in entries.iter().enumerate() {
            if cancel::is_cancelled() {
                break;
            }
            let Some(reg) = &entry.registry else {
                fail += 1;
                history_items[idx].error = Some("no registry data".to_string());
                continue;
            };
            if backup_enabled {
                match backup::create_registry_backup(&entry.registry_key, &entry.name) {
                    Ok(saved) => {
                        log(format!("Backup: {}", saved.file));
                    }
                    Err(e) => {
                        log(format!(
                            "Failed to back up {}: {e}. Entry not removed.",
                            entry.name
                        ));
                        history_items[idx].error = Some(format!("backup failed: {e}"));
                        fail += 1;
                        continue;
                    }
                }
            }
            match registry::delete_key(reg.root, &reg.key_path, reg.view) {
                Ok(()) => {
                    ok += 1;
                    history_items[idx].ok = true;
                    log(format!("Removed {}", entry.name));
                    removed_keys.insert(entry.registry_key.to_ascii_lowercase());
                }
                Err(e) => {
                    fail += 1;
                    history_items[idx].error = Some(e.clone());
                    log(format!("Failed to remove {}: {e}", entry.name));
                }
            }
        }
        drop(log);
        let removed_keys: Vec<String> = removed_keys.into_iter().collect();
        let _ = tx.send(AppMsg::BrokenEntriesDeleted {
            removed_keys,
            ok,
            fail,
        });
        finish_history(
            &tx,
            capture.finish(
                OperationKind::BrokenDelete,
                label,
                ok,
                fail,
                cancel::is_cancelled(),
                history_items,
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}

/// Run autorun entries now on a background thread.
pub(in crate::gui) fn spawn_autorun_run(
    tx: Sender<AppMsg>,
    job_id: u64,
    entries: Vec<AutorunEntry>,
) {
    std::thread::spawn(move || {
        let label = if entries.len() == 1 {
            format!("Run {}", entries[0].name)
        } else {
            format!("Run {} startup entries", entries.len())
        };
        let mut capture = history::Capture::new();
        let mut history_items: Vec<OperationItem> = entries
            .iter()
            .map(|entry| OperationItem {
                source: "autorun".to_string(),
                id: entry.id.clone(),
                name: entry.name.clone(),
                ok: false,
                error: None,
                from_version: None,
                to_version: None,
            })
            .collect();
        let mut log = |line: String| {
            capture.line(&line);
            send_output(&tx, &line);
        };
        let (mut ok, mut fail) = (0usize, 0usize);
        for (idx, entry) in entries.iter().enumerate() {
            if cancel::is_cancelled() {
                break;
            }
            match autorun::run_entry(entry, &mut log) {
                Ok(()) => {
                    ok += 1;
                    history_items[idx].ok = true;
                }
                Err(e) => {
                    fail += 1;
                    history_items[idx].error = Some(e.clone());
                    log(format!("FAIL {}: {e}", entry.name));
                }
            }
        }
        drop(log);
        let _ = tx.send(AppMsg::AutorunActionDone {
            refresh: false,
            ok,
            fail,
        });
        finish_history(
            &tx,
            capture.finish(
                OperationKind::Autorun,
                label,
                ok,
                fail,
                cancel::is_cancelled(),
                history_items,
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}

/// Remove autorun entries on a background thread.
pub(in crate::gui) fn spawn_autorun_remove(
    tx: Sender<AppMsg>,
    job_id: u64,
    entries: Vec<AutorunEntry>,
    backup_enabled: bool,
) {
    std::thread::spawn(move || {
        let label = if entries.len() == 1 {
            format!("Remove {}", entries[0].name)
        } else {
            format!("Remove {} startup entries", entries.len())
        };
        let mut capture = history::Capture::new();
        let mut history_items: Vec<OperationItem> = entries
            .iter()
            .map(|entry| OperationItem {
                source: "autorun".to_string(),
                id: entry.id.clone(),
                name: entry.name.clone(),
                ok: false,
                error: None,
                from_version: None,
                to_version: None,
            })
            .collect();
        let mut log = |line: String| {
            capture.line(&line);
            send_output(&tx, &line);
        };
        let (mut ok, mut fail) = (0usize, 0usize);
        for (idx, entry) in entries.iter().enumerate() {
            if cancel::is_cancelled() {
                break;
            }
            match autorun::remove_entry(entry, backup_enabled, &mut log) {
                Ok(()) => {
                    ok += 1;
                    history_items[idx].ok = true;
                    log(format!("Removed {}", entry.name));
                }
                Err(e) => {
                    fail += 1;
                    history_items[idx].error = Some(e.clone());
                    log(format!("Failed to remove {}: {e}", entry.name));
                }
            }
        }
        drop(log);
        let _ = tx.send(AppMsg::AutorunActionDone {
            refresh: true,
            ok,
            fail,
        });
        finish_history(
            &tx,
            capture.finish(
                OperationKind::Autorun,
                label,
                ok,
                fail,
                cancel::is_cancelled(),
                history_items,
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}

/// Enable or disable services on a background thread.
pub(in crate::gui) fn spawn_autorun_service(
    tx: Sender<AppMsg>,
    job_id: u64,
    entries: Vec<AutorunEntry>,
    enable: bool,
) {
    std::thread::spawn(move || {
        let verb = if enable { "Enable" } else { "Disable" };
        let label = if entries.len() == 1 {
            format!("{verb} {}", entries[0].name)
        } else {
            format!("{verb} {} services", entries.len())
        };
        let mut capture = history::Capture::new();
        let mut history_items: Vec<OperationItem> = entries
            .iter()
            .map(|entry| OperationItem {
                source: "autorun".to_string(),
                id: entry.id.clone(),
                name: entry.name.clone(),
                ok: false,
                error: None,
                from_version: None,
                to_version: None,
            })
            .collect();
        let mut log = |line: String| {
            capture.line(&line);
            send_output(&tx, &line);
        };
        let (mut ok, mut fail) = (0usize, 0usize);
        for (idx, entry) in entries.iter().enumerate() {
            if cancel::is_cancelled() {
                break;
            }
            match autorun::set_service_enabled(entry, enable, &mut log) {
                Ok(()) => {
                    ok += 1;
                    history_items[idx].ok = true;
                }
                Err(e) => {
                    fail += 1;
                    history_items[idx].error = Some(e.clone());
                    log(format!("FAIL {}: {e}", entry.name));
                }
            }
        }
        drop(log);
        let _ = tx.send(AppMsg::AutorunActionDone {
            refresh: true,
            ok,
            fail,
        });
        finish_history(
            &tx,
            capture.finish(
                OperationKind::Autorun,
                label,
                ok,
                fail,
                cancel::is_cancelled(),
                history_items,
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}

/// Enable or disable scheduled tasks on a background thread.
pub(in crate::gui) fn spawn_autorun_task(
    tx: Sender<AppMsg>,
    job_id: u64,
    entries: Vec<AutorunEntry>,
    enable: bool,
) {
    std::thread::spawn(move || {
        let verb = if enable { "Enable" } else { "Disable" };
        let label = if entries.len() == 1 {
            format!("{verb} {}", entries[0].name)
        } else {
            format!("{verb} {} tasks", entries.len())
        };
        let mut capture = history::Capture::new();
        let mut history_items: Vec<OperationItem> = entries
            .iter()
            .map(|entry| OperationItem {
                source: "autorun".to_string(),
                id: entry.id.clone(),
                name: entry.name.clone(),
                ok: false,
                error: None,
                from_version: None,
                to_version: None,
            })
            .collect();
        let mut log = |line: String| {
            capture.line(&line);
            send_output(&tx, &line);
        };
        let (mut ok, mut fail) = (0usize, 0usize);
        for (idx, entry) in entries.iter().enumerate() {
            if cancel::is_cancelled() {
                break;
            }
            match autorun::set_task_enabled(entry, enable, &mut log) {
                Ok(()) => {
                    ok += 1;
                    history_items[idx].ok = true;
                }
                Err(e) => {
                    fail += 1;
                    history_items[idx].error = Some(e.clone());
                    log(format!("FAIL {}: {e}", entry.name));
                }
            }
        }
        drop(log);
        let _ = tx.send(AppMsg::AutorunActionDone {
            refresh: true,
            ok,
            fail,
        });
        finish_history(
            &tx,
            capture.finish(
                OperationKind::Autorun,
                label,
                ok,
                fail,
                cancel::is_cancelled(),
                history_items,
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}

/// Scan every autorun item on a background thread (explicit refresh).
pub(in crate::gui) fn spawn_autorun_scan(tx: Sender<AppMsg>) {
    std::thread::spawn(move || {
        let snapshot = autorun::scan_snapshot(None, true);
        let _ = pergo_core::system::autorun_cache::save(&snapshot);
        let _ = tx.send(AppMsg::AutorunLoaded(snapshot.entries));
    });
}

/// Load cached autorun rows at once when present, then validate services
/// and tasks per record on a background thread and replace the list.
pub(in crate::gui) fn spawn_autorun_load(tx: Sender<AppMsg>) {
    std::thread::spawn(move || {
        let cached = pergo_core::system::autorun_cache::load();
        if let Some(cached) = &cached
            && !cached.entries.is_empty()
        {
            let _ = tx.send(AppMsg::AutorunCached(cached.entries.clone()));
        }
        let snapshot = autorun::scan_snapshot(cached.as_ref(), false);
        let _ = pergo_core::system::autorun_cache::save(&snapshot);
        let _ = tx.send(AppMsg::AutorunLoaded(snapshot.entries));
    });
}

/// Calculate the size and file count of each package manager cache in its own
/// background thread, so big caches do not hold up the other rows.
pub(in crate::gui) fn spawn_cache_stats(tx: &Sender<AppMsg>, names: &[&'static str]) {
    for &name in names {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let usage = managers::cache_usage(name);
            let _ = tx.send(AppMsg::CacheStat {
                name: name.to_string(),
                bytes: usage.bytes,
                files: usage.files,
                dirs: usage.dirs,
            });
        });
    }
}

/// List installed font families on a background thread.
pub(in crate::gui) fn spawn_font_scan(tx: Sender<AppMsg>) {
    std::thread::spawn(move || {
        let fonts = crate::ui::fonts::system_fonts();
        let _ = tx.send(AppMsg::Fonts(fonts));
    });
}

/// Probe the managers' global cooldown settings on a background thread.
/// The probe spawns each manager's `--version`, which must never run on
/// the UI thread.
pub(in crate::gui) fn spawn_supply_probe(tx: Sender<AppMsg>) {
    std::thread::spawn(move || {
        let statuses = pergo_core::sources::supply_chain::probe();
        let _ = tx.send(AppMsg::SupplyChainProbed(statuses));
    });
}

/// List imported and VS Code themes on a background thread.
pub(in crate::gui) fn spawn_theme_scan(tx: Sender<AppMsg>) {
    std::thread::spawn(move || {
        let themes = crate::ui::themes::all_themes();
        let _ = tx.send(AppMsg::Themes(themes));
    });
}
