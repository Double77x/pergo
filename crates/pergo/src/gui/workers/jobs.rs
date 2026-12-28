//! Package upgrade, install, and uninstall workers.

use super::super::{JobKind, plural};
use crate::base::cancel;
use crate::base::elevate;
use crate::base::model::{CleanupTarget, InstalledItem, Package};
use crate::base::util;
use crate::cleanup::leftover;
use crate::managers;
use crate::sources::{cache, programs, store};
use crate::tui::app::{AppMsg, ItemState};
use std::sync::mpsc::Sender;

fn find_manager<'a>(
    managers: &'a [Box<dyn managers::PackageManager>],
    source: &str,
) -> Option<&'a dyn managers::PackageManager> {
    managers
        .iter()
        .map(AsRef::as_ref)
        .find(|m| m.name() == source || (m.name() == "winget" && source == "msstore"))
}

/// Tell the window about the state or progress of one job item.
fn send_item_state(tx: &Sender<AppMsg>, source: &str, id: &str, state: ItemState) {
    let _ = tx.send(AppMsg::UpdateItem {
        source: source.to_string(),
        id: id.to_string(),
        state,
    });
}

fn send_pkg_state(tx: &Sender<AppMsg>, pkg: &Package, state: ItemState) {
    send_item_state(tx, &pkg.source, &pkg.id, state);
}

/// Convert an Installed row to the package shape the workers use.
fn installed_to_package(item: &InstalledItem) -> Package {
    Package {
        name: item.name.clone(),
        id: item.id.clone(),
        current: item.version.clone(),
        available: String::new(),
        source: item.source.clone(),
        selected: false,
    }
}

/// After a successful uninstall, save the history record, scan leftovers for
/// the captured items, and tell the window to open the Leftovers view.
fn finish_cleanup(tx: &Sender<AppMsg>, kind: JobKind, items: &[InstalledItem]) {
    if kind != JobKind::Uninstall || items.is_empty() {
        return;
    }
    cache::record_uninstalled(items);
    let targets: Vec<CleanupTarget> = items.iter().map(leftover::target_for).collect();
    let names: Vec<String> = items.iter().map(|item| item.name.clone()).collect();
    let _ = tx.send(AppMsg::LeftoversStarted { names });
    let found = leftover::scan_targets(&targets);
    let _ = tx.send(AppMsg::LeftoversDone(found));
}

/// Run a package upgrade, install, uninstall, or reinstall job.
pub(in crate::gui) fn spawn_job_gui(
    selected: Vec<Package>,
    kind: JobKind,
    tx: Sender<AppMsg>,
    stop_on_error: bool,
    cleanup_source: Option<InstalledItem>,
) {
    std::thread::spawn(move || {
        let managers = managers::all_managers();
        let uninstall_items: Vec<(String, String, InstalledItem)> = if kind == JobKind::Uninstall {
            selected
                .iter()
                .map(|p| {
                    let item = if selected.len() == 1
                        && let Some(item) = cleanup_source.clone()
                    {
                        item
                    } else {
                        InstalledItem::from_package(p)
                    };
                    (p.source.clone(), p.id.clone(), item)
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut succeeded: Vec<InstalledItem> = Vec::new();
        let mut ok = 0usize;
        let mut fail = 0usize;
        let total = selected.len();
        let verb = match kind {
            JobKind::Upgrade => "Updating",
            JobKind::Uninstall => "Uninstalling",
            JobKind::Cache | JobKind::Cleaner => "Cleaning",
            JobKind::ReinstallPnpm => "Reinstalling",
            JobKind::Install => "Installing",
            JobKind::LeftoverDelete | JobKind::Unrecoverable => "Deleting",
            JobKind::Evidence => "Erasing",
        };
        // choco needs administrator rights. When Pergo is not elevated, run all
        // choco packages of this job in one elevated helper (one UAC prompt).
        let elevated = elevate::is_elevated();
        let needs_admin = |p: &Package| {
            !elevated
                && matches!(
                    kind,
                    JobKind::Upgrade | JobKind::Uninstall | JobKind::Install
                )
                && p.source == "choco"
        };
        let mut admin_done = false;
        let mut stopped = false;
        for (i, pkg) in selected.iter().enumerate() {
            if cancel::is_cancelled() {
                break;
            }
            if needs_admin(pkg) {
                if admin_done {
                    continue;
                }
                admin_done = true;
                let batch: Vec<Package> = selected[i..]
                    .iter()
                    .filter(|p| needs_admin(p))
                    .cloned()
                    .collect();
                let count = batch.len();
                let _ = tx.send(AppMsg::UpdateProgress(format!(
                    "[{}/{}] {verb} {} choco {} with administrator rights",
                    util::format_count(i + 1),
                    util::format_count(total),
                    util::format_count(count),
                    plural(count, "package", "packages")
                )));
                let _ = tx.send(AppMsg::UpdateProgress(
                    "    If Windows asks for permission, choose Yes.".to_string(),
                ));
                if let Some(first) = batch.first() {
                    send_pkg_state(&tx, first, ItemState::Running(None));
                }
                let mut current = 0usize;
                let mut log = |line: String| {
                    if line.starts_with("    ok: ") || line.starts_with("    FAIL ") {
                        current += 1;
                        if let Some(next) = batch.get(current) {
                            send_pkg_state(&tx, next, ItemState::Running(None));
                        }
                    } else if let Some(frac) = managers::parse_progress(&line)
                        && let Some(item) = batch.get(current)
                    {
                        send_pkg_state(&tx, item, ItemState::Running(Some(frac)));
                    }
                    let _ = tx.send(AppMsg::UpdateProgress(line));
                };
                let kind_name = match kind {
                    JobKind::Uninstall => "uninstall",
                    JobKind::Install => "install",
                    _ => "upgrade",
                };
                match elevate::run_batch(&selected, i, kind_name, stop_on_error, &mut log) {
                    Ok(results) => {
                        if results.len() < count {
                            stopped = true;
                        }
                        for r in &results {
                            if let Some(p) =
                                batch.iter().find(|p| p.source == r.source && p.id == r.id)
                            {
                                send_pkg_state(
                                    &tx,
                                    p,
                                    if r.ok {
                                        ItemState::Done
                                    } else {
                                        ItemState::Failed
                                    },
                                );
                            }
                            if r.ok {
                                ok += 1;
                                if kind == JobKind::Uninstall
                                    && let Some((_, _, item)) = uninstall_items
                                        .iter()
                                        .find(|(s, id, _)| s == &r.source && id == &r.id)
                                {
                                    succeeded.push(item.clone());
                                }
                                let _ = tx.send(AppMsg::Updated {
                                    source: r.source.clone(),
                                    id: r.id.clone(),
                                });
                            } else {
                                fail += 1;
                            }
                        }
                    }
                    Err(e) => {
                        for p in &batch {
                            send_pkg_state(&tx, p, ItemState::Failed);
                        }
                        let _ = tx.send(AppMsg::UpdateProgress(format!("    FAIL choco: {e}")));
                        fail += count;
                    }
                }
                if let Some(last) = (i..total).filter(|&k| needs_admin(&selected[k])).max() {
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "PROGRESS {}/{total}",
                        last + 1
                    )));
                }
                if stopped {
                    break;
                }
                continue;
            }
            let _ = tx.send(AppMsg::UpdateProgress(format!(
                "[{}/{}] {verb} {} ({}) via {}",
                i + 1,
                total,
                pkg.name,
                pkg.id,
                pkg.source
            )));
            send_pkg_state(&tx, pkg, ItemState::Running(None));
            let mgr = find_manager(&managers, &pkg.source);
            let res = match mgr {
                Some(m) => {
                    let mut log = |line: String| {
                        if let Some(frac) = managers::parse_progress(&line) {
                            send_pkg_state(&tx, pkg, ItemState::Running(Some(frac)));
                        }
                        let _ = tx.send(AppMsg::UpdateProgress(format!("    {line}")));
                    };
                    match kind {
                        JobKind::Upgrade => m.upgrade(pkg, &mut log),
                        JobKind::Uninstall => m.uninstall(pkg, &mut log),
                        JobKind::Install => m.install(pkg, &mut log),
                        _ => Err("this job kind does not take packages".to_string()),
                    }
                }
                None => Err(format!("no manager for source {}", pkg.source)),
            };
            match res {
                Ok(()) => {
                    ok += 1;
                    send_pkg_state(&tx, pkg, ItemState::Done);
                    let _ = tx.send(AppMsg::UpdateProgress(format!("    ok: {}", pkg.id)));
                    if kind == JobKind::Uninstall
                        && let Some((_, _, item)) = uninstall_items
                            .iter()
                            .find(|(s, id, _)| s == &pkg.source && id == &pkg.id)
                    {
                        succeeded.push(item.clone());
                    }
                    let _ = tx.send(AppMsg::Updated {
                        source: pkg.source.clone(),
                        id: pkg.id.clone(),
                    });
                }
                Err(e) => {
                    if cancel::is_cancelled() {
                        send_pkg_state(&tx, pkg, ItemState::Failed);
                        let _ = tx.send(AppMsg::UpdateProgress(format!("    stopped: {}", pkg.id)));
                        break;
                    }
                    fail += 1;
                    send_pkg_state(&tx, pkg, ItemState::Failed);
                    let _ = tx.send(AppMsg::UpdateProgress(format!("    FAIL {}: {e}", pkg.id)));
                    if stop_on_error {
                        break;
                    }
                }
            }
            if cancel::is_cancelled() {
                break;
            }
            let _ = tx.send(AppMsg::UpdateProgress(format!(
                "PROGRESS {}/{total}",
                i + 1
            )));
        }
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
        finish_cleanup(&tx, kind, &succeeded);
    });
}

/// Uninstall Installed rows from any source, then scan leftovers.
pub(in crate::gui) fn spawn_uninstall_installed(
    tx: Sender<AppMsg>,
    targets: Vec<InstalledItem>,
    stop_on_error: bool,
) {
    std::thread::spawn(move || {
        let managers = managers::all_managers();
        let elevated = elevate::is_elevated();
        let total = targets.len();
        let mut ok = 0usize;
        let mut fail = 0usize;
        let mut succeeded: Vec<InstalledItem> = Vec::new();
        let mut choco_done = vec![false; total];
        let mut stopped = false;
        if !elevated {
            let choco_idxs: Vec<usize> = (0..total)
                .filter(|&k| targets[k].source == "choco")
                .collect();
            if !choco_idxs.is_empty() {
                let pkgs: Vec<Package> = choco_idxs
                    .iter()
                    .map(|&k| installed_to_package(&targets[k]))
                    .collect();
                let count = pkgs.len();
                let _ = tx.send(AppMsg::UpdateProgress(format!(
                    "[1/{}] Uninstalling {} choco {} with administrator rights",
                    util::format_count(total),
                    util::format_count(count),
                    plural(count, "package", "packages")
                )));
                let _ = tx.send(AppMsg::UpdateProgress(
                    "    If Windows asks for permission, choose Yes.".to_string(),
                ));
                if let Some(&first) = choco_idxs.first() {
                    send_item_state(
                        &tx,
                        &targets[first].source,
                        &targets[first].id,
                        ItemState::Running(None),
                    );
                }
                let mut current = 0usize;
                let mut log = |line: String| {
                    if line.starts_with("    ok: ") || line.starts_with("    FAIL ") {
                        current += 1;
                        if let Some(&k) = choco_idxs.get(current) {
                            send_item_state(
                                &tx,
                                &targets[k].source,
                                &targets[k].id,
                                ItemState::Running(None),
                            );
                        }
                    } else if let Some(frac) = managers::parse_progress(&line)
                        && let Some(&k) = choco_idxs.get(current)
                    {
                        send_item_state(
                            &tx,
                            &targets[k].source,
                            &targets[k].id,
                            ItemState::Running(Some(frac)),
                        );
                    }
                    let _ = tx.send(AppMsg::UpdateProgress(line));
                };
                match elevate::run_batch(&pkgs, 0, "uninstall", stop_on_error, &mut log) {
                    Ok(results) => {
                        for r in &results {
                            if let Some(pos) =
                                choco_idxs.iter().position(|&k| targets[k].id == r.id)
                            {
                                let k = choco_idxs[pos];
                                choco_done[k] = true;
                                send_item_state(
                                    &tx,
                                    &targets[k].source,
                                    &targets[k].id,
                                    if r.ok {
                                        ItemState::Done
                                    } else {
                                        ItemState::Failed
                                    },
                                );
                                if r.ok {
                                    ok += 1;
                                    succeeded.push(targets[k].clone());
                                    let _ = tx.send(AppMsg::Updated {
                                        source: targets[k].source.clone(),
                                        id: targets[k].id.clone(),
                                    });
                                } else {
                                    fail += 1;
                                }
                            }
                        }
                        if results.len() < count {
                            stopped = true;
                        }
                    }
                    Err(e) => {
                        for &k in &choco_idxs {
                            choco_done[k] = true;
                            send_item_state(
                                &tx,
                                &targets[k].source,
                                &targets[k].id,
                                ItemState::Failed,
                            );
                        }
                        let _ = tx.send(AppMsg::UpdateProgress(format!("    FAIL choco: {e}")));
                        fail += count;
                    }
                }
            }
        }
        for i in 0..total {
            if stopped || cancel::is_cancelled() {
                break;
            }
            if choco_done[i] {
                continue;
            }
            let item = targets[i].clone();
            let _ = tx.send(AppMsg::UpdateProgress(format!(
                "[{}/{}] Uninstalling {} ({}) via {}",
                i + 1,
                total,
                item.name,
                item.id,
                item.source
            )));
            send_item_state(&tx, &item.source, &item.id, ItemState::Running(None));
            let mut log = |line: String| {
                if let Some(frac) = managers::parse_progress(&line) {
                    send_item_state(&tx, &item.source, &item.id, ItemState::Running(Some(frac)));
                }
                let _ = tx.send(AppMsg::UpdateProgress(format!("    {line}")));
            };
            let res = match item.source.as_str() {
                "programs" => programs::uninstall_program(&item.to_program(), &mut log),
                "ms_store" => store::uninstall(&item.to_program(), &mut log),
                src => match managers.iter().find(|m| m.name() == src) {
                    Some(m) => m.uninstall(&installed_to_package(&item), &mut log),
                    None => Err(format!("no manager for source {src}")),
                },
            };
            match res {
                Ok(()) => {
                    ok += 1;
                    send_item_state(&tx, &item.source, &item.id, ItemState::Done);
                    let _ = tx.send(AppMsg::UpdateProgress(format!("    ok: {}", item.id)));
                    succeeded.push(item.clone());
                    let _ = tx.send(AppMsg::Updated {
                        source: item.source.clone(),
                        id: item.id.clone(),
                    });
                }
                Err(e) => {
                    if cancel::is_cancelled() {
                        send_item_state(&tx, &item.source, &item.id, ItemState::Failed);
                        let _ =
                            tx.send(AppMsg::UpdateProgress(format!("    stopped: {}", item.id)));
                        stopped = true;
                    } else {
                        fail += 1;
                        send_item_state(&tx, &item.source, &item.id, ItemState::Failed);
                        let _ =
                            tx.send(AppMsg::UpdateProgress(format!("    FAIL {}: {e}", item.id)));
                        if stop_on_error {
                            stopped = true;
                        }
                    }
                }
            }
            if cancel::is_cancelled() {
                break;
            }
            let _ = tx.send(AppMsg::UpdateProgress(format!(
                "PROGRESS {}/{total}",
                i + 1
            )));
        }
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
        finish_cleanup(&tx, JobKind::Uninstall, &succeeded);
    });
}
