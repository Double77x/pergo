//! Run enabled package managers at the same time for update and installed scans.

use crate::base::cancel;
use crate::base::model::{InstalledItem, Package};
use crate::managers::{self, PackageManager};
use crate::messages::AppMsg;
use crate::sources::inventory;
use std::sync::mpsc::{self, Sender};
use std::thread;

/// Managers that are enabled and answer `--version`, checked in parallel and
/// returned in manager order.
fn available_managers(enabled: &[String]) -> Vec<Box<dyn PackageManager>> {
    let managers: Vec<Box<dyn PackageManager>> = managers::all_managers()
        .into_iter()
        .filter(|m| enabled.iter().any(|e| e == m.name()))
        .collect();
    thread::scope(|scope| {
        let handles: Vec<_> = managers
            .into_iter()
            .map(|m| {
                scope.spawn(move || {
                    if cancel::is_cancelled() || !managers::manager_available(m.as_ref()) {
                        return None;
                    }
                    Some(m)
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok().flatten())
            .collect()
    })
}

/// Scan enabled managers for available upgrades. Each manager runs on its own
/// thread, so a slow manager does not hold up the others. `Packages` or
/// `ScanError` is sent as soon as that manager finishes.
pub fn spawn_update_scan(tx: Sender<AppMsg>, enabled: Vec<String>) {
    thread::spawn(move || {
        let managers = available_managers(&enabled);
        let found: Vec<String> = managers.iter().map(|m| m.name().to_string()).collect();
        let _ = tx.send(AppMsg::Managers(found));
        let total = managers.len();
        thread::scope(|scope| {
            let (done_tx, done_rx) = mpsc::channel::<(String, Result<Vec<Package>, String>)>();
            for m in managers {
                let done_tx = done_tx.clone();
                scope.spawn(move || {
                    let name = m.name().to_string();
                    let result = if cancel::is_cancelled() {
                        Ok(Vec::new())
                    } else {
                        m.list_upgrades()
                    };
                    let _ = done_tx.send((name, result));
                });
            }
            drop(done_tx);
            for (finished, (name, result)) in done_rx.into_iter().enumerate() {
                if cancel::is_cancelled() {
                    break;
                }
                let _ = tx.send(AppMsg::Scanning {
                    name: name.clone(),
                    index: finished + 1,
                    total,
                });
                match result {
                    Ok(pkgs) => {
                        if !pkgs.is_empty() {
                            let _ = tx.send(AppMsg::Packages(pkgs));
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(AppMsg::ScanError(format!("{name}: {e}")));
                    }
                }
            }
        });
        let _ = tx.send(AppMsg::ScanDone);
    });
}

/// List installed items from every enabled source. Each source runs on its own
/// thread, so a slow source does not hold up the others. `InstalledSource` is
/// sent as soon as that source finishes; the GUI dedupes the rows.
pub fn spawn_installed_scan(tx: Sender<AppMsg>, sources: Vec<String>, show_system: bool) {
    thread::spawn(move || {
        let total = sources.len();
        thread::scope(|scope| {
            let (done_tx, done_rx) =
                mpsc::channel::<(String, Result<Vec<InstalledItem>, String>)>();
            for source in sources {
                let done_tx = done_tx.clone();
                scope.spawn(move || {
                    let result = if cancel::is_cancelled() {
                        Ok(Vec::new())
                    } else {
                        inventory::scan_source(&source, show_system)
                    };
                    let _ = done_tx.send((source, result));
                });
            }
            drop(done_tx);
            for (finished, (source, result)) in done_rx.into_iter().enumerate() {
                if cancel::is_cancelled() {
                    break;
                }
                let _ = tx.send(AppMsg::InstalledScanning {
                    name: source.clone(),
                    index: finished + 1,
                    total,
                });
                let _ = tx.send(AppMsg::InstalledSource { source, result });
            }
        });
        let _ = tx.send(AppMsg::InstalledScanDone);
    });
}
