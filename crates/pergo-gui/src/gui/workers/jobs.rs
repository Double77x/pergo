//! Package upgrade, install, and uninstall workers.

use super::super::log_format::{
    action_verb, display_name, done_message, fail_message, installed_done_message, item_header,
};
use super::super::{JobKind, plural};
use super::send_output;
use pergo_core::base::cancel;
use pergo_core::base::elevate;
use pergo_core::base::model::{CleanupTarget, InstalledItem, Package};
use pergo_core::base::util;
use pergo_core::cleanup::leftover;
use pergo_core::managers;
use pergo_core::messages::{AppMsg, ItemState};
use pergo_core::sources::{cache, programs, store};
use std::path::PathBuf;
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

/// Drop a leading `<id>: ` from a batch failure line when present.
fn fail_detail<'a>(rest: &'a str, id: &str) -> &'a str {
    rest.strip_prefix(id)
        .and_then(|tail| tail.strip_prefix(": "))
        .unwrap_or(rest)
}

/// Uninstall the old version, then install the new version (the package
/// `available` version when set). When winget cannot uninstall the old
/// version (Microsoft Edge), fall back to the program's own (ARP)
/// uninstaller for `cleanup` first, like a plain uninstall does. Some
/// packages then still cannot be removed at all (Edge is sticky on
/// non-EEA systems: `NoRemove=1`, and both uninstallers exit 93), so
/// when every uninstaller refuses, install the new version over the
/// existing one instead of aborting. The install error says plainly
/// whether the old version is already gone, so the log never hides
/// that state. `uninstall_blocked` is set when removal was refused,
/// so the caller can auto-hide the package if the install-over fails
/// too.
fn reinstall_package(
    mgr: &dyn managers::PackageManager,
    pkg: &Package,
    cleanup: Option<&InstalledItem>,
    uninstall_blocked: &mut bool,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    let mut uninstalled = true;
    match mgr.uninstall(pkg, out) {
        Ok(()) => {}
        Err(e) if winget_uninstall_failed(&e) => {
            let refused = match cleanup {
                Some(item) => match arp_uninstall_fallback(item, out) {
                    Ok(()) => None,
                    Err(fallback) => Some(format!(
                        "uninstall failed: {e}; its own uninstaller also failed: {fallback}"
                    )),
                },
                None => Some(format!("uninstall failed: {e}")),
            };
            if let Some(refused) = refused {
                out(format!(
                    "{refused}. Trying to install the new version over the \
                     existing one instead."
                ));
                uninstalled = false;
                *uninstall_blocked = true;
            }
        }
        Err(e) => return Err(format!("uninstall failed: {e}")),
    }
    out("Installing the new version.".to_string());
    mgr.install(pkg, out).map_err(|e| {
        if uninstalled {
            format!(
                "install failed after the old version was uninstalled: {e}. Install {} again to finish the update.",
                pkg.id
            )
        } else {
            format!(
                "install failed (the old version could not be uninstalled first): {e}"
            )
        }
    })?;
    Ok(())
}

/// Run the program's own (ARP) uninstaller as a fallback when winget
/// cannot uninstall it (Microsoft Edge is the known case: winget's
/// installer path does not match Edge's setup.exe uninstaller).
fn arp_uninstall_fallback(item: &InstalledItem, out: &mut dyn FnMut(String)) -> Result<(), String> {
    out(format!(
        "Winget could not uninstall {}, trying the program's own uninstaller.",
        item.name
    ));
    programs::uninstall_program(&item.to_program(), out)
}

/// True when a manager uninstall failed with the winget uninstall-failed
/// refusal that the ARP fallback applies to.
fn winget_uninstall_failed(error: &str) -> bool {
    error.starts_with(managers::winget::WINGET_UNINSTALL_FAILED_MESSAGE)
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
        let uninstall_items: Vec<(String, String, InstalledItem)> =
            if matches!(kind, JobKind::Uninstall | JobKind::Reinstall) {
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
        let verb = kind.present_participle();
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
                    if let Some(rest) = line.strip_prefix("    ok: ") {
                        if let Some(item) = batch.get(current) {
                            let _ = tx.send(AppMsg::UpdateProgress(done_message(kind, item)));
                        } else {
                            let _ = tx.send(AppMsg::UpdateProgress(format!("Updated {rest}")));
                        }
                        current += 1;
                        if let Some(next) = batch.get(current) {
                            send_pkg_state(&tx, next, ItemState::Running(None));
                        }
                        return;
                    }
                    if let Some(rest) = line.strip_prefix("    FAIL ") {
                        let message = match batch.get(current) {
                            Some(item) => fail_message(
                                action_verb(kind),
                                &item.name,
                                &item.id,
                                fail_detail(rest, &item.id),
                            ),
                            None => format!("Failed: {rest}"),
                        };
                        let _ = tx.send(AppMsg::UpdateProgress(message));
                        current += 1;
                        if let Some(next) = batch.get(current) {
                            send_pkg_state(&tx, next, ItemState::Running(None));
                        }
                        return;
                    }
                    if let Some(frac) = managers::parse_progress(&line)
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
                        let _ = tx.send(AppMsg::UpdateProgress(format!(
                            "Failed to {} choco packages: {e}",
                            action_verb(kind)
                        )));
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
            let _ = tx.send(AppMsg::UpdateProgress(item_header(
                i + 1,
                total,
                verb,
                &pkg.name,
                &pkg.id,
                &pkg.source,
            )));
            send_pkg_state(&tx, pkg, ItemState::Running(None));
            let mgr = find_manager(&managers, &pkg.source);
            let mut reinstall_uninstall_blocked = false;
            let res = match mgr {
                Some(m) => {
                    let mut log = |line: String| {
                        if let Some(frac) = managers::parse_progress(&line) {
                            send_pkg_state(&tx, pkg, ItemState::Running(Some(frac)));
                        }
                        send_output(&tx, &line);
                    };
                    let mut res = match kind {
                        JobKind::Upgrade => m.upgrade(pkg, &mut log),
                        JobKind::Uninstall => m.uninstall(pkg, &mut log),
                        JobKind::Install => m.install(pkg, &mut log),
                        JobKind::Reinstall => {
                            let item = uninstall_items
                                .iter()
                                .find(|(s, id, _)| s == &pkg.source && id == &pkg.id)
                                .map(|(_, _, item)| item);
                            reinstall_package(
                                m,
                                pkg,
                                item,
                                &mut reinstall_uninstall_blocked,
                                &mut log,
                            )
                        }
                        _ => Err("this job kind does not take packages".to_string()),
                    };
                    if kind == JobKind::Uninstall
                        && res.as_ref().is_err_and(|e| winget_uninstall_failed(e))
                        && let Some((_, _, item)) = uninstall_items
                            .iter()
                            .find(|(s, id, _)| s == &pkg.source && id == &pkg.id)
                    {
                        res = arp_uninstall_fallback(item, &mut log);
                    }
                    res
                }
                None => Err(format!("no manager for source {}", pkg.source)),
            };
            match res {
                Ok(()) => {
                    ok += 1;
                    send_pkg_state(&tx, pkg, ItemState::Done);
                    let _ = tx.send(AppMsg::UpdateProgress(done_message(kind, pkg)));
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
                        let _ = tx.send(AppMsg::UpdateProgress(format!(
                            "Stopped at {}.",
                            display_name(&pkg.name, &pkg.id)
                        )));
                        break;
                    }
                    fail += 1;
                    send_pkg_state(&tx, pkg, ItemState::Failed);
                    let _ = tx.send(AppMsg::UpdateProgress(fail_message(
                        action_verb(kind),
                        &pkg.name,
                        &pkg.id,
                        &e,
                    )));
                    if kind == JobKind::Upgrade
                        && e == managers::winget::INSTALLER_TYPE_CHANGED_MESSAGE
                    {
                        let _ = tx.send(AppMsg::InstallerTypeChanged { pkg: pkg.clone() });
                    }
                    if kind == JobKind::Reinstall && reinstall_uninstall_blocked {
                        let _ = tx.send(AppMsg::AutoHidePackage { pkg: pkg.clone() });
                    }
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
                    if let Some(rest) = line.strip_prefix("    ok: ") {
                        if let Some(&k) = choco_idxs.get(current) {
                            let _ = tx
                                .send(AppMsg::UpdateProgress(installed_done_message(&targets[k])));
                        } else {
                            let _ = tx.send(AppMsg::UpdateProgress(format!("Uninstalled {rest}")));
                        }
                        current += 1;
                        if let Some(&k) = choco_idxs.get(current) {
                            send_item_state(
                                &tx,
                                &targets[k].source,
                                &targets[k].id,
                                ItemState::Running(None),
                            );
                        }
                        return;
                    }
                    if let Some(rest) = line.strip_prefix("    FAIL ") {
                        let message = match choco_idxs.get(current) {
                            Some(&k) => {
                                let item = &targets[k];
                                fail_message(
                                    "uninstall",
                                    &item.name,
                                    &item.id,
                                    fail_detail(rest, &item.id),
                                )
                            }
                            None => format!("Failed: {rest}"),
                        };
                        let _ = tx.send(AppMsg::UpdateProgress(message));
                        current += 1;
                        if let Some(&k) = choco_idxs.get(current) {
                            send_item_state(
                                &tx,
                                &targets[k].source,
                                &targets[k].id,
                                ItemState::Running(None),
                            );
                        }
                        return;
                    }
                    if let Some(frac) = managers::parse_progress(&line)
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
                        let _ = tx.send(AppMsg::UpdateProgress(format!(
                            "Failed to uninstall choco packages: {e}"
                        )));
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
            let _ = tx.send(AppMsg::UpdateProgress(item_header(
                i + 1,
                total,
                "Uninstalling",
                &item.name,
                &item.id,
                &item.source,
            )));
            send_item_state(&tx, &item.source, &item.id, ItemState::Running(None));
            let mut log = |line: String| {
                if let Some(frac) = managers::parse_progress(&line) {
                    send_item_state(&tx, &item.source, &item.id, ItemState::Running(Some(frac)));
                }
                send_output(&tx, &line);
            };
            let res = match item.source.as_str() {
                "programs" => programs::uninstall_program(&item.to_program(), &mut log),
                "ms_store" => store::uninstall(&item.to_program(), &mut log),
                src => match managers.iter().find(|m| m.name() == src) {
                    Some(m) => {
                        let res = m.uninstall(&installed_to_package(&item), &mut log);
                        match res {
                            Err(e) if winget_uninstall_failed(&e) => {
                                arp_uninstall_fallback(&item, &mut log)
                            }
                            other => other,
                        }
                    }
                    None => Err(format!("no manager for source {src}")),
                },
            };
            match res {
                Ok(()) => {
                    ok += 1;
                    send_item_state(&tx, &item.source, &item.id, ItemState::Done);
                    let _ = tx.send(AppMsg::UpdateProgress(installed_done_message(&item)));
                    succeeded.push(item.clone());
                    let _ = tx.send(AppMsg::Updated {
                        source: item.source.clone(),
                        id: item.id.clone(),
                    });
                }
                Err(e) => {
                    if cancel::is_cancelled() {
                        send_item_state(&tx, &item.source, &item.id, ItemState::Failed);
                        let _ = tx.send(AppMsg::UpdateProgress(format!(
                            "Stopped at {}.",
                            display_name(&item.name, &item.id)
                        )));
                        stopped = true;
                    } else {
                        fail += 1;
                        send_item_state(&tx, &item.source, &item.id, ItemState::Failed);
                        let _ = tx.send(AppMsg::UpdateProgress(fail_message(
                            "uninstall",
                            &item.name,
                            &item.id,
                            &e,
                        )));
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

/// True when `path` equals or sits under one of `roots`, comparing
/// normalised lowercase paths.
fn path_under_any(path: &str, roots: &[PathBuf]) -> bool {
    fn norm(text: &str) -> String {
        text.replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    }
    let path = norm(path);
    roots.iter().any(|root| {
        let root = norm(&root.to_string_lossy());
        path == root || path.starts_with(&format!("{root}\\"))
    })
}

/// Move one JS global install to another manager at the same version, then
/// scan for leftovers from the old copy. Install runs first, so a failed
/// target install leaves the original installed and no scan runs. No
/// uninstall-history record is written: the package stays installed, just
/// under the target manager. Scan results under the target's own install
/// paths are dropped, since the scanner matches by name and the new copy
/// has no registry entry to guard it. The Leftovers view opens only when
/// the scan finds something.
pub(in crate::gui) fn spawn_swap_manager(tx: Sender<AppMsg>, item: InstalledItem, target: String) {
    std::thread::spawn(move || {
        let cleanup = leftover::target_for(&item);
        let label = display_name(&item.name, &item.id).to_string();
        let source_pkg = installed_to_package(&item);
        let _ = tx.send(AppMsg::UpdateProgress(format!(
            "[1/1] Moving {label} from {} to {target}",
            item.source
        )));
        send_item_state(&tx, &item.source, &item.id, ItemState::Running(None));
        let tx_log = tx.clone();
        let (run_source, run_id) = (item.source.clone(), item.id.clone());
        let mut log = |line: String| {
            if let Some(frac) = managers::parse_progress(&line) {
                let _ = tx_log.send(AppMsg::UpdateItem {
                    source: run_source.clone(),
                    id: run_id.clone(),
                    state: ItemState::Running(Some(frac)),
                });
            }
            send_output(&tx_log, &line);
        };
        match managers::move_package(&source_pkg, &target, &mut log) {
            Ok(()) => {
                send_item_state(&tx, &item.source, &item.id, ItemState::Done);
                let _ = tx.send(AppMsg::UpdateProgress(format!(
                    "Moved {label} from {} to {target}",
                    item.source
                )));
                let _ = tx.send(AppMsg::Updated {
                    source: item.source.clone(),
                    id: item.id.clone(),
                });
                let _ = tx.send(AppMsg::Updated {
                    source: target.clone(),
                    id: item.id.clone(),
                });
                let _ = tx.send(AppMsg::UpdateProgress("PROGRESS 1/1".to_string()));
                let _ = tx.send(AppMsg::UpdateFinished { ok: 1, fail: 0 });
                let target_paths = leftover::source_paths(&target, &item.id);
                let mut found = leftover::scan_targets(&[cleanup]);
                found.retain(|found| !path_under_any(&found.path, &target_paths));
                if found.is_empty() {
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "No leftover items found for {label}."
                    )));
                } else {
                    let _ = tx.send(AppMsg::LeftoversStarted {
                        names: vec![item.name.clone()],
                    });
                    let _ = tx.send(AppMsg::LeftoversDone(found));
                }
            }
            Err(e) => {
                if cancel::is_cancelled() {
                    let _ = tx.send(AppMsg::UpdateProgress(format!("Stopped at {label}.")));
                } else {
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "Failed to move {label} from {} to {target}: {e}",
                        item.source
                    )));
                }
                send_item_state(&tx, &item.source, &item.id, ItemState::Failed);
                let _ = tx.send(AppMsg::UpdateProgress("PROGRESS 1/1".to_string()));
                let _ = tx.send(AppMsg::UpdateFinished { ok: 0, fail: 1 });
            }
        }
    });
}
