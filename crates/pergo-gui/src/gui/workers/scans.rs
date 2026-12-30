//! Background scans and lookups: leftovers, junk, broken entries, autorun,
//! cache stats, and themes.

use super::send_output;
use pergo_core::base::cancel;
use pergo_core::base::model::{CleanupTarget, InstalledItem, LeftoverItem};
use pergo_core::cleanup::{junk, leftover};
use pergo_core::managers;
use pergo_core::messages::AppMsg;
use pergo_core::system::{autorun, dead_registry};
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
            let (bytes, files) = managers::cache_stats(name);
            let _ = tx.send(AppMsg::CacheStat {
                name: name.to_string(),
                bytes,
                files,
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
