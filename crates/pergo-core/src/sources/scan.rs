//! Run enabled package managers at the same time for update and installed scans.

use crate::base::cancel;
use crate::base::model::{InstalledItem, Package};
use crate::managers::{self, PackageManager};
use crate::messages::AppMsg;
use crate::sources::inventory;
use crate::system::manager_health::{self, Listing};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Instant;

/// Managers that are enabled and answer `--version`, checked in parallel and
/// returned in manager order. Each probe result updates the saved manager
/// health in one write.
fn available_managers(enabled: &[String]) -> Vec<Box<dyn PackageManager>> {
    let managers: Vec<Box<dyn PackageManager>> = managers::all_managers()
        .into_iter()
        .filter(|m| enabled.iter().any(|e| e == m.name()))
        .collect();
    let checked: Vec<(Box<dyn PackageManager>, bool)> = thread::scope(|scope| {
        let handles: Vec<_> = managers
            .into_iter()
            .map(|m| {
                scope.spawn(move || {
                    if cancel::is_cancelled() {
                        return None;
                    }
                    let available = managers::manager_available(m.as_ref());
                    Some((m, available))
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok().flatten())
            .collect()
    });
    if !cancel::is_cancelled() && !checked.is_empty() {
        let mut health = manager_health::load();
        for (manager, available) in &checked {
            manager_health::apply_unavailable(&mut health, manager.name(), !available);
        }
        manager_health::save(&health);
    }
    checked
        .into_iter()
        .filter_map(|(manager, available)| available.then_some(manager))
        .collect()
}

/// Pure mapping of one update listing result: the count for the health
/// store and, for a failure, the structured `ScanError` message to send.
fn update_scan_outcome(
    source: &str,
    result: &Result<Vec<Package>, String>,
) -> (Result<usize, String>, Option<AppMsg>) {
    match result {
        Ok(packages) => (Ok(packages.len()), None),
        Err(error) => (
            Err(error.clone()),
            Some(AppMsg::ScanError {
                source: source.to_string(),
                error: error.clone(),
            }),
        ),
    }
}

fn save_listings(outcomes: &[(String, Result<usize, String>, u64)], listing: Listing) {
    if outcomes.is_empty() {
        return;
    }
    let mut health = manager_health::load();
    for (source, result, duration_ms) in outcomes {
        manager_health::apply_listing(&mut health, source, listing, result, *duration_ms);
    }
    manager_health::save(&health);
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
        let mut outcomes: Vec<(String, Result<usize, String>, u64)> = Vec::new();
        thread::scope(|scope| {
            let (done_tx, done_rx) = mpsc::channel::<(String, Result<Vec<Package>, String>, u64)>();
            for m in managers {
                let done_tx = done_tx.clone();
                scope.spawn(move || {
                    let name = m.name().to_string();
                    let started = Instant::now();
                    let result = if cancel::is_cancelled() {
                        Ok(Vec::new())
                    } else {
                        m.list_upgrades()
                    };
                    let duration_ms = started.elapsed().as_millis() as u64;
                    let _ = done_tx.send((name, result, duration_ms));
                });
            }
            drop(done_tx);
            for (finished, (name, result, duration_ms)) in done_rx.into_iter().enumerate() {
                if cancel::is_cancelled() {
                    break;
                }
                let (health_result, error_msg) = update_scan_outcome(&name, &result);
                outcomes.push((name.clone(), health_result, duration_ms));
                let _ = tx.send(AppMsg::Scanning {
                    name,
                    index: finished + 1,
                    total,
                });
                match result {
                    Ok(pkgs) => {
                        if !pkgs.is_empty() {
                            let _ = tx.send(AppMsg::Packages(pkgs));
                        }
                    }
                    Err(_) => {
                        if let Some(msg) = error_msg {
                            let _ = tx.send(msg);
                        }
                    }
                }
            }
        });
        if !cancel::is_cancelled() {
            save_listings(&outcomes, Listing::Updates);
        }
        let _ = tx.send(AppMsg::ScanDone);
    });
}

/// List installed items from every enabled source. Each source runs on its own
/// thread, so a slow source does not hold up the others. `InstalledSource` is
/// sent as soon as that source finishes; the GUI dedupes the rows.
pub fn spawn_installed_scan(tx: Sender<AppMsg>, sources: Vec<String>, show_system: bool) {
    thread::spawn(move || {
        let total = sources.len();
        let mut outcomes: Vec<(String, Result<usize, String>, u64)> = Vec::new();
        thread::scope(|scope| {
            let (done_tx, done_rx) =
                mpsc::channel::<(String, Result<Vec<InstalledItem>, String>, u64)>();
            for source in sources {
                let done_tx = done_tx.clone();
                scope.spawn(move || {
                    let started = Instant::now();
                    let result = if cancel::is_cancelled() {
                        Ok(Vec::new())
                    } else {
                        inventory::scan_source(&source, show_system)
                    };
                    let duration_ms = started.elapsed().as_millis() as u64;
                    let _ = done_tx.send((source, result, duration_ms));
                });
            }
            drop(done_tx);
            for (finished, (source, result, duration_ms)) in done_rx.into_iter().enumerate() {
                if cancel::is_cancelled() {
                    break;
                }
                if managers::MANAGER_NAMES.contains(&source.as_str()) {
                    let count_result = match &result {
                        Ok(items) => Ok(items.len()),
                        Err(error) => Err(error.clone()),
                    };
                    outcomes.push((source.clone(), count_result, duration_ms));
                }
                let _ = tx.send(AppMsg::InstalledScanning {
                    name: source.clone(),
                    index: finished + 1,
                    total,
                });
                let _ = tx.send(AppMsg::InstalledSource { source, result });
            }
        });
        if !cancel::is_cancelled() {
            save_listings(&outcomes, Listing::Installed);
        }
        let _ = tx.send(AppMsg::InstalledScanDone);
    });
}

#[cfg(test)]
mod tests {
    use super::update_scan_outcome;
    use crate::base::model::Package;
    use crate::messages::AppMsg;

    fn pkg() -> Package {
        Package {
            name: "Git".to_string(),
            id: "Git.Git".to_string(),
            current: "2.40.0".to_string(),
            available: "2.41.0".to_string(),
            source: "winget".to_string(),
            selected: false,
        }
    }

    #[test]
    fn scan_errors_carry_source_and_error() {
        let (health, msg) = update_scan_outcome("winget", &Ok(vec![pkg()]));
        assert_eq!(health, Ok(1));
        assert!(msg.is_none());
        let (health, msg) = update_scan_outcome("scoop", &Err("timed out after 180 s".to_string()));
        assert_eq!(health, Err("timed out after 180 s".to_string()));
        match msg {
            Some(AppMsg::ScanError { source, error }) => {
                assert_eq!(source, "scoop");
                assert_eq!(error, "timed out after 180 s");
            }
            other => panic!("expected ScanError, got {other:?}"),
        }
    }
}
