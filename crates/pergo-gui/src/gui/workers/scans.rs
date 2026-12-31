//! Background scans and lookups: leftovers, junk, broken entries, autorun,
//! cache stats, and themes.

use super::send_output;
use pergo_core::base::cancel;
use pergo_core::base::model::{
    AutorunEntry, BrokenEntry, CleanupTarget, InstalledItem, LeftoverItem,
};
use pergo_core::cleanup::{junk, leftover};
use pergo_core::managers;
use pergo_core::messages::AppMsg;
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
    items: Vec<LeftoverItem>,
    backup_enabled: bool,
) {
    std::thread::spawn(move || {
        let mut ok = 0usize;
        let mut fail = 0usize;
        for item in &items {
            if cancel::is_cancelled() {
                break;
            }
            let _ = tx.send(AppMsg::UpdateProgress(format!("Deleting {}", item.path)));
            let mut line = |text: String| send_output(&tx, &text);
            match leftover::delete_item(item, backup_enabled, &mut line) {
                Ok(()) => {
                    ok += 1;
                    let _ = tx.send(AppMsg::UpdateProgress(format!("Deleted {}", item.path)));
                    let _ = tx.send(AppMsg::LeftoverDeleted {
                        path: item.path.clone(),
                        ok: true,
                    });
                }
                Err(e) => {
                    fail += 1;
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "Failed to delete {}: {e}",
                        item.path
                    )));
                }
            }
        }
        let _ = tx.send(AppMsg::LeftoversDeleteDone { ok, fail });
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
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
    entries: Vec<BrokenEntry>,
    backup_enabled: bool,
) {
    std::thread::spawn(move || {
        let mut removed_keys: HashSet<String> = HashSet::new();
        let (mut ok, mut fail) = (0usize, 0usize);
        for entry in &entries {
            if cancel::is_cancelled() {
                break;
            }
            let Some(reg) = &entry.registry else {
                fail += 1;
                continue;
            };
            if backup_enabled {
                match backup::create_registry_backup(&entry.registry_key, &entry.name) {
                    Ok(saved) => {
                        let _ = tx.send(AppMsg::UpdateProgress(format!("Backup: {}", saved.file)));
                    }
                    Err(e) => {
                        let _ = tx.send(AppMsg::UpdateProgress(format!(
                            "Failed to back up {}: {e}. Entry not removed.",
                            entry.name
                        )));
                        fail += 1;
                        continue;
                    }
                }
            }
            match registry::delete_key(reg.root, &reg.key_path, reg.view) {
                Ok(()) => {
                    ok += 1;
                    let _ = tx.send(AppMsg::UpdateProgress(format!("Removed {}", entry.name)));
                    removed_keys.insert(entry.registry_key.to_ascii_lowercase());
                }
                Err(e) => {
                    fail += 1;
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "Failed to remove {}: {e}",
                        entry.name
                    )));
                }
            }
        }
        let removed_keys: Vec<String> = removed_keys.into_iter().collect();
        let _ = tx.send(AppMsg::BrokenEntriesDeleted {
            removed_keys,
            ok,
            fail,
        });
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
    });
}

/// Run autorun entries now on a background thread.
pub(in crate::gui) fn spawn_autorun_run(tx: Sender<AppMsg>, entries: Vec<AutorunEntry>) {
    std::thread::spawn(move || {
        let (mut ok, mut fail) = (0usize, 0usize);
        for entry in &entries {
            if cancel::is_cancelled() {
                break;
            }
            let mut line = |text: String| send_output(&tx, &text);
            match autorun::run_entry(entry, &mut line) {
                Ok(()) => ok += 1,
                Err(e) => {
                    fail += 1;
                    let _ = tx.send(AppMsg::UpdateProgress(format!("FAIL {}: {e}", entry.name)));
                }
            }
        }
        let _ = tx.send(AppMsg::AutorunActionDone {
            refresh: false,
            ok,
            fail,
        });
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
    });
}

/// Remove autorun entries on a background thread.
pub(in crate::gui) fn spawn_autorun_remove(
    tx: Sender<AppMsg>,
    entries: Vec<AutorunEntry>,
    backup_enabled: bool,
) {
    std::thread::spawn(move || {
        let (mut ok, mut fail) = (0usize, 0usize);
        for entry in &entries {
            if cancel::is_cancelled() {
                break;
            }
            let mut line = |text: String| send_output(&tx, &text);
            match autorun::remove_entry(entry, backup_enabled, &mut line) {
                Ok(()) => {
                    ok += 1;
                    let _ = tx.send(AppMsg::UpdateProgress(format!("Removed {}", entry.name)));
                }
                Err(e) => {
                    fail += 1;
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "Failed to remove {}: {e}",
                        entry.name
                    )));
                }
            }
        }
        let _ = tx.send(AppMsg::AutorunActionDone {
            refresh: true,
            ok,
            fail,
        });
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
    });
}

/// Enable or disable services on a background thread.
pub(in crate::gui) fn spawn_autorun_service(
    tx: Sender<AppMsg>,
    entries: Vec<AutorunEntry>,
    enable: bool,
) {
    std::thread::spawn(move || {
        let (mut ok, mut fail) = (0usize, 0usize);
        for entry in &entries {
            if cancel::is_cancelled() {
                break;
            }
            let mut line = |text: String| send_output(&tx, &text);
            match autorun::set_service_enabled(entry, enable, &mut line) {
                Ok(()) => ok += 1,
                Err(e) => {
                    fail += 1;
                    let _ = tx.send(AppMsg::UpdateProgress(format!("FAIL {}: {e}", entry.name)));
                }
            }
        }
        let _ = tx.send(AppMsg::AutorunActionDone {
            refresh: true,
            ok,
            fail,
        });
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
    });
}

/// Scan autorun items on a background thread.
pub(in crate::gui) fn spawn_autorun_scan(tx: Sender<AppMsg>) {
    std::thread::spawn(move || {
        let entries = autorun::scan();
        let _ = tx.send(AppMsg::AutorunLoaded(entries));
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
