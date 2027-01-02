//! Package upgrade, install, and uninstall workers.

use super::super::log_format::{
    action_verb, display_name, done_message, fail_message, installed_done_message, item_header,
};
use super::super::{JobKind, plural};
use super::{finish_history, send_output};
use pergo_core::base::cancel;
use pergo_core::base::elevate;
use pergo_core::base::model::{CleanupTarget, InstalledItem, Package};
use pergo_core::base::package_options::PackageOptions;
use pergo_core::base::util;
use pergo_core::cleanup::leftover;
use pergo_core::managers;
use pergo_core::messages::{AppMsg, ItemState};
use pergo_core::sources::{cache, programs, store};
use pergo_core::system::history::{self, OperationItem, OperationKind};
use pergo_core::system::reboot::{self, RetryAction};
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
fn send_item_state(tx: &Sender<AppMsg>, job_id: u64, source: &str, id: &str, state: ItemState) {
    let _ = tx.send(AppMsg::UpdateItem {
        job_id,
        source: source.to_string(),
        id: id.to_string(),
        state,
    });
}

fn send_pkg_state(tx: &Sender<AppMsg>, job_id: u64, pkg: &Package, state: ItemState) {
    send_item_state(tx, job_id, &pkg.source, &pkg.id, state);
}

/// History label for a package job.
fn job_history_label(kind: JobKind, pkgs: &[Package]) -> String {
    let one = pkgs.len() == 1;
    let name = pkgs.first().map_or("package", |p| p.name.as_str());
    let count = pkgs.len();
    match kind {
        JobKind::Upgrade if one => format!("Update {name}"),
        JobKind::Upgrade => format!("Update {count} packages"),
        JobKind::Install if one => format!("Install {name}"),
        JobKind::Install => format!("Install {count} packages"),
        JobKind::Uninstall if one => format!("Uninstall {name}"),
        JobKind::Uninstall => format!("Uninstall {count} packages"),
        JobKind::Reinstall => format!("Reinstall {name}"),
        _ => format!("{kind:?}"),
    }
}

/// Map a package job kind to its history kind.
fn job_history_kind(kind: JobKind) -> OperationKind {
    match kind {
        JobKind::Install => OperationKind::Install,
        JobKind::Uninstall => OperationKind::Uninstall,
        JobKind::Reinstall => OperationKind::Reinstall,
        _ => OperationKind::Update,
    }
}

fn retry_action_for(kind: JobKind) -> Option<RetryAction> {
    match kind {
        JobKind::Upgrade | JobKind::Reinstall | JobKind::ReinstallPnpm => Some(RetryAction::Update),
        JobKind::Install => Some(RetryAction::Install),
        JobKind::Uninstall => Some(RetryAction::Uninstall),
        _ => None,
    }
}

/// Save a retry entry when a failed operation asked for a restart.
fn save_retry(
    tx: &Sender<AppMsg>,
    kind: JobKind,
    pkg: &Package,
    error: &str,
    lines: &[String],
) -> bool {
    let Some(action) = retry_action_for(kind) else {
        return false;
    };
    if !reboot::record_failure(action, pkg, error, lines) {
        return false;
    }
    let name = display_name(&pkg.name, &pkg.id);
    let _ = tx.send(AppMsg::UpdateProgress(format!(
        "Saved {name} to retry after restart."
    )));
    let _ = tx.send(AppMsg::RetryQueued {
        label: name.to_string(),
    });
    true
}

/// A retried or completed package leaves the retry store.
fn clear_retry(kind: JobKind, pkg: &Package) {
    if let Some(action) = retry_action_for(kind) {
        reboot::remove_entry(action, &pkg.source, &pkg.id);
    }
}

fn non_empty_version(version: &str) -> Option<String> {
    let trimmed = version.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// The version a package job will install: transient pin first (rollback),
/// then the saved option, then the package's available version.
fn resolved_version(
    pkg: &Package,
    transient: &[PackageOptions],
    saved: &[PackageOptions],
) -> Option<String> {
    transient
        .iter()
        .find(|o| o.source == pkg.source && o.id == pkg.id)
        .and_then(|o| o.version.clone())
        .or_else(|| {
            saved
                .iter()
                .find(|o| o.source == pkg.source && o.id == pkg.id)
                .and_then(|o| o.version.clone())
        })
        .or_else(|| non_empty_version(&pkg.available))
}

/// History items for the packages of a job, all not-yet-succeeded. Carries
/// the from/to versions a later History rollback needs (file stays v1;
/// older records simply have no versions and offer no rollback).
fn package_items(
    pkgs: &[Package],
    kind: JobKind,
    transient: &[PackageOptions],
    saved: &[PackageOptions],
) -> Vec<OperationItem> {
    pkgs.iter()
        .map(|p| OperationItem {
            source: p.source.clone(),
            id: p.id.clone(),
            name: p.name.clone(),
            ok: false,
            error: None,
            from_version: non_empty_version(&p.current),
            to_version: match kind {
                JobKind::Uninstall => None,
                _ => resolved_version(p, transient, saved),
            },
        })
        .collect()
}

/// Record the outcome of one item in the history item list.
fn mark_item(items: &mut [OperationItem], source: &str, id: &str, ok: bool, error: Option<&str>) {
    if let Some(item) = items
        .iter_mut()
        .find(|it| it.source == source && it.id == id)
    {
        item.ok = ok;
        item.error = error.map(str::to_string);
    }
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
    opts: &PackageOptions,
    cleanup: Option<&InstalledItem>,
    uninstall_blocked: &mut bool,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    let mut uninstalled = true;
    match mgr.uninstall_with(pkg, opts, out) {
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
    mgr.install_with(pkg, opts, out).map_err(|e| {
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
    transient_options: Vec<PackageOptions>,
    job_id: u64,
) {
    std::thread::spawn(move || {
        let managers = managers::all_managers();
        let saved_options = pergo_core::base::config::Config::load().package_options;
        let retry_attempt = selected.len() == 1
            && retry_action_for(kind).is_some_and(|action| {
                reboot::was_attempted(action, &selected[0].source, &selected[0].id)
            });
        let label = job_history_label(kind, &selected);
        let mut capture = history::Capture::new();
        let mut items = package_items(&selected, kind, &transient_options, &saved_options);
        // Phase 8: snapshot autorun state so the log (and History detail)
        // can show what the installer changed. Per job, not per package.
        let autorun_before = pergo_core::system::autorun::scan_light();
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
                    send_pkg_state(&tx, job_id, first, ItemState::Running(None));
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
                            send_pkg_state(&tx, job_id, next, ItemState::Running(None));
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
                            send_pkg_state(&tx, job_id, next, ItemState::Running(None));
                        }
                        return;
                    }
                    if let Some(frac) = managers::parse_progress(&line)
                        && let Some(item) = batch.get(current)
                    {
                        send_pkg_state(&tx, job_id, item, ItemState::Running(Some(frac)));
                    }
                    capture.line(&line);
                    let _ = tx.send(AppMsg::UpdateProgress(line));
                };
                let kind_name = match kind {
                    JobKind::Uninstall => "uninstall",
                    JobKind::Install => "install",
                    _ => "upgrade",
                };
                let batch_result = elevate::run_batch(
                    &selected,
                    i,
                    kind_name,
                    stop_on_error,
                    &transient_options,
                    &mut log,
                );
                drop(log);
                match batch_result {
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
                                    job_id,
                                    p,
                                    if r.ok {
                                        ItemState::Done
                                    } else {
                                        ItemState::Failed
                                    },
                                );
                            }
                            mark_item(
                                &mut items,
                                &r.source,
                                &r.id,
                                r.ok,
                                if r.ok { None } else { r.error.as_deref() },
                            );
                            if r.ok {
                                if let Some(p) =
                                    batch.iter().find(|p| p.source == r.source && p.id == r.id)
                                {
                                    clear_retry(kind, p);
                                }
                                ok += 1;
                                if kind == JobKind::Uninstall
                                    && let Some((_, _, item)) = uninstall_items
                                        .iter()
                                        .find(|(s, id, _)| s == &r.source && id == &r.id)
                                {
                                    succeeded.push(item.clone());
                                }
                                let _ = tx.send(AppMsg::Updated {
                                    job_id,
                                    source: r.source.clone(),
                                    id: r.id.clone(),
                                });
                            } else {
                                fail += 1;
                                if let Some(p) =
                                    batch.iter().find(|p| p.source == r.source && p.id == r.id)
                                {
                                    let error = r.error.as_deref().unwrap_or("");
                                    if !save_retry(&tx, kind, p, error, capture.lines()) {
                                        clear_retry(kind, p);
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => {
                        for p in &batch {
                            send_pkg_state(&tx, job_id, p, ItemState::Failed);
                            mark_item(&mut items, &p.source, &p.id, false, Some(e.as_str()));
                            if !save_retry(&tx, kind, p, &e, capture.lines()) {
                                clear_retry(kind, p);
                            }
                        }
                        let _ = tx.send(AppMsg::UpdateProgress(format!(
                            "Failed to {} choco packages: {e}",
                            action_verb(kind)
                        )));
                        fail += count;
                    }
                }
                if let Some(last) = (i..total).filter(|&k| needs_admin(&selected[k])).max() {
                    let _ = tx.send(AppMsg::JobProgress {
                        job_id,
                        done: last + 1,
                        total,
                    });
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
            send_pkg_state(&tx, job_id, pkg, ItemState::Running(None));
            let mgr = find_manager(&managers, &pkg.source);
            let mut reinstall_uninstall_blocked = false;
            let res = match mgr {
                Some(m) => {
                    let mut log = |line: String| {
                        if let Some(frac) = managers::parse_progress(&line) {
                            send_pkg_state(&tx, job_id, pkg, ItemState::Running(Some(frac)));
                        }
                        capture.line(&line);
                        send_output(&tx, &line);
                    };
                    let package_opts = transient_options
                        .iter()
                        .find(|o| o.source == pkg.source && o.id == pkg.id)
                        .cloned()
                        .or_else(|| {
                            saved_options
                                .iter()
                                .find(|o| o.source == pkg.source && o.id == pkg.id)
                                .cloned()
                        })
                        .unwrap_or_default();
                    let mut res = match kind {
                        JobKind::Upgrade => m.upgrade_with(pkg, &package_opts, &mut log),
                        JobKind::Uninstall => m.uninstall_with(pkg, &package_opts, &mut log),
                        JobKind::Install => m.install_with(pkg, &package_opts, &mut log),
                        JobKind::Reinstall => {
                            let item = uninstall_items
                                .iter()
                                .find(|(s, id, _)| s == &pkg.source && id == &pkg.id)
                                .map(|(_, _, item)| item);
                            reinstall_package(
                                m,
                                pkg,
                                &package_opts,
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
                    clear_retry(kind, pkg);
                    ok += 1;
                    mark_item(&mut items, &pkg.source, &pkg.id, true, None);
                    send_pkg_state(&tx, job_id, pkg, ItemState::Done);
                    let _ = tx.send(AppMsg::UpdateProgress(done_message(kind, pkg)));
                    if kind == JobKind::Uninstall
                        && let Some((_, _, item)) = uninstall_items
                            .iter()
                            .find(|(s, id, _)| s == &pkg.source && id == &pkg.id)
                    {
                        succeeded.push(item.clone());
                    }
                    let _ = tx.send(AppMsg::Updated {
                        job_id,
                        source: pkg.source.clone(),
                        id: pkg.id.clone(),
                    });
                }
                Err(e) => {
                    if cancel::is_cancelled() {
                        send_pkg_state(&tx, job_id, pkg, ItemState::Failed);
                        let _ = tx.send(AppMsg::UpdateProgress(format!(
                            "Stopped at {}.",
                            display_name(&pkg.name, &pkg.id)
                        )));
                        break;
                    }
                    fail += 1;
                    mark_item(&mut items, &pkg.source, &pkg.id, false, Some(e.as_str()));
                    send_pkg_state(&tx, job_id, pkg, ItemState::Failed);
                    let _ = tx.send(AppMsg::UpdateProgress(fail_message(
                        action_verb(kind),
                        &pkg.name,
                        &pkg.id,
                        &e,
                    )));
                    if !save_retry(&tx, kind, pkg, &e, capture.lines()) {
                        clear_retry(kind, pkg);
                    }
                    if kind == JobKind::Upgrade
                        && e == managers::winget::INSTALLER_TYPE_CHANGED_MESSAGE
                    {
                        let _ = tx.send(AppMsg::InstallerTypeChanged {
                            job_id,
                            pkg: pkg.clone(),
                        });
                    }
                    if kind == JobKind::Reinstall && reinstall_uninstall_blocked {
                        let _ = tx.send(AppMsg::AutoHidePackage {
                            job_id,
                            pkg: pkg.clone(),
                        });
                    }
                    if stop_on_error {
                        break;
                    }
                }
            }
            if cancel::is_cancelled() {
                break;
            }
            let _ = tx.send(AppMsg::JobProgress {
                job_id,
                done: i + 1,
                total,
            });
        }
        if ok > 0 && matches!(kind, JobKind::Install | JobKind::Upgrade) {
            // A package operation can install a manager (for example Rustup
            // or PyManager). Drop cached probes so the next scan sees it.
            managers::refresh_all_availability();
        }
        // Report what this job's installers changed in the autorun set.
        // Skipped when stopped: the snapshot would be a half-applied diff.
        if !cancel::is_cancelled() {
            let autorun_after = pergo_core::system::autorun::scan_light();
            for line in pergo_core::system::autorun::diff_snapshots(&autorun_before, &autorun_after)
            {
                capture.line(&line);
                send_output(&tx, &line);
            }
        }
        // Rollback verification: a transient-pinned job (History rollback)
        // re-reads each manager's installed list and flips any item whose
        // version did not actually land (for example winget masking a
        // refused downgrade as already-installed).
        if !transient_options.is_empty() && !cancel::is_cancelled() {
            for item in items.iter_mut().filter(|it| it.ok) {
                let Some(from) = item.from_version.clone() else {
                    continue;
                };
                let found = managers
                    .iter()
                    .find(|m| m.name() == item.source)
                    .and_then(|m| m.list_installed().ok())
                    .and_then(|list| {
                        list.iter()
                            .find(|p| p.id.eq_ignore_ascii_case(&item.id))
                            .map(|p| p.current.clone())
                    });
                let landed = found
                    .as_deref()
                    .is_some_and(|v| v.eq_ignore_ascii_case(&from));
                if landed {
                    let line = format!("Rollback verified {} ({from}).", item.id);
                    capture.line(&line);
                    send_output(&tx, &line);
                } else {
                    let error = format!(
                        "rollback verification failed: expected {from}, found {}",
                        found
                            .filter(|v| !v.is_empty())
                            .unwrap_or_else(|| "nothing installed".to_string())
                    );
                    capture.line(&error);
                    send_output(&tx, &error);
                    item.ok = false;
                    item.error = Some(error);
                    ok = ok.saturating_sub(1);
                    fail += 1;
                }
            }
        }
        let (history_kind, history_label) = if retry_attempt {
            (OperationKind::Retry, format!("Retry: {label}"))
        } else {
            (job_history_kind(kind), label)
        };
        finish_history(
            &tx,
            capture.finish(
                history_kind,
                history_label,
                ok,
                fail,
                cancel::is_cancelled(),
                items,
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
        finish_cleanup(&tx, kind, &succeeded);
    });
}

/// Repair Windows Installer programs from Installed rows through
/// `msiexec /f`, one after another. No leftover scan: repair keeps the
/// program installed.
pub(in crate::gui) fn spawn_repair_installed(
    tx: Sender<AppMsg>,
    targets: Vec<InstalledItem>,
    job_id: u64,
) {
    std::thread::spawn(move || {
        let total = targets.len();
        let label = if total == 1 {
            format!("Repair {}", targets[0].name)
        } else {
            format!("Repair {total} programs")
        };
        let mut capture = history::Capture::new();
        let mut items: Vec<OperationItem> = targets
            .iter()
            .map(|it| OperationItem {
                source: it.source.clone(),
                id: it.id.clone(),
                name: it.name.clone(),
                ok: false,
                error: None,
                from_version: non_empty_version(&it.version),
                to_version: non_empty_version(&it.version),
            })
            .collect();
        let mut log = |line: String| {
            capture.line(&line);
            send_output(&tx, &line);
        };
        let (mut ok, mut fail) = (0usize, 0usize);
        for (idx, target) in targets.iter().enumerate() {
            if cancel::is_cancelled() {
                break;
            }
            send_item_state(
                &tx,
                job_id,
                &target.source,
                &target.id,
                ItemState::Running(None),
            );
            match programs::repair_program(&target.to_program(), &mut log) {
                Ok(()) => {
                    ok += 1;
                    items[idx].ok = true;
                    send_item_state(&tx, job_id, &target.source, &target.id, ItemState::Done);
                    log(format!("Repaired {}", target.name));
                }
                Err(e) => {
                    fail += 1;
                    items[idx].error = Some(e.clone());
                    send_item_state(&tx, job_id, &target.source, &target.id, ItemState::Failed);
                    log(format!("Failed to repair {}: {e}", target.name));
                }
            }
        }
        drop(log);
        finish_history(
            &tx,
            capture.finish(
                OperationKind::Repair,
                label,
                ok,
                fail,
                cancel::is_cancelled(),
                items,
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}

/// Uninstall Installed rows from any source, then scan leftovers.
pub(in crate::gui) fn spawn_uninstall_installed(
    tx: Sender<AppMsg>,
    targets: Vec<InstalledItem>,
    stop_on_error: bool,
    job_id: u64,
) {
    std::thread::spawn(move || {
        let managers = managers::all_managers();
        let saved_options = pergo_core::base::config::Config::load().package_options;
        let retry_attempt = targets.len() == 1
            && reboot::was_attempted(RetryAction::Uninstall, &targets[0].source, &targets[0].id);
        let elevated = elevate::is_elevated();
        let total = targets.len();
        let label = if total == 1 {
            format!("Uninstall {}", targets[0].name)
        } else {
            format!("Uninstall {total} programs")
        };
        let mut capture = history::Capture::new();
        let mut items: Vec<OperationItem> = targets
            .iter()
            .map(|it| OperationItem {
                source: it.source.clone(),
                id: it.id.clone(),
                name: it.name.clone(),
                ok: false,
                error: None,
                from_version: non_empty_version(&it.version),
                to_version: None,
            })
            .collect();
        // Installer-change snapshot, like spawn_job_gui (per job).
        let autorun_before = pergo_core::system::autorun::scan_light();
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
                        job_id,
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
                                job_id,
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
                                job_id,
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
                            job_id,
                            &targets[k].source,
                            &targets[k].id,
                            ItemState::Running(Some(frac)),
                        );
                    }
                    capture.line(&line);
                    let _ = tx.send(AppMsg::UpdateProgress(line));
                };
                match elevate::run_batch(&pkgs, 0, "uninstall", stop_on_error, &[], &mut log) {
                    Ok(results) => {
                        for r in &results {
                            if let Some(pos) =
                                choco_idxs.iter().position(|&k| targets[k].id == r.id)
                            {
                                let k = choco_idxs[pos];
                                choco_done[k] = true;
                                send_item_state(
                                    &tx,
                                    job_id,
                                    &targets[k].source,
                                    &targets[k].id,
                                    if r.ok {
                                        ItemState::Done
                                    } else {
                                        ItemState::Failed
                                    },
                                );
                                mark_item(
                                    &mut items,
                                    &targets[k].source,
                                    &targets[k].id,
                                    r.ok,
                                    if r.ok { None } else { r.error.as_deref() },
                                );
                                if r.ok {
                                    clear_retry(
                                        JobKind::Uninstall,
                                        &installed_to_package(&targets[k]),
                                    );
                                    ok += 1;
                                    succeeded.push(targets[k].clone());
                                    let _ = tx.send(AppMsg::Updated {
                                        job_id,
                                        source: targets[k].source.clone(),
                                        id: targets[k].id.clone(),
                                    });
                                } else {
                                    fail += 1;
                                    let pkg = installed_to_package(&targets[k]);
                                    let error = r.error.as_deref().unwrap_or("");
                                    if !save_retry(
                                        &tx,
                                        JobKind::Uninstall,
                                        &pkg,
                                        error,
                                        capture.lines(),
                                    ) {
                                        clear_retry(JobKind::Uninstall, &pkg);
                                    }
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
                                job_id,
                                &targets[k].source,
                                &targets[k].id,
                                ItemState::Failed,
                            );
                            mark_item(
                                &mut items,
                                &targets[k].source,
                                &targets[k].id,
                                false,
                                Some(e.as_str()),
                            );
                            let pkg = installed_to_package(&targets[k]);
                            if !save_retry(&tx, JobKind::Uninstall, &pkg, &e, capture.lines()) {
                                clear_retry(JobKind::Uninstall, &pkg);
                            }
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
            send_item_state(
                &tx,
                job_id,
                &item.source,
                &item.id,
                ItemState::Running(None),
            );
            let mut log = |line: String| {
                if let Some(frac) = managers::parse_progress(&line) {
                    send_item_state(
                        &tx,
                        job_id,
                        &item.source,
                        &item.id,
                        ItemState::Running(Some(frac)),
                    );
                }
                capture.line(&line);
                send_output(&tx, &line);
            };
            let res = match item.source.as_str() {
                "programs" => programs::uninstall_program(&item.to_program(), &mut log),
                "ms_store" => store::uninstall(&item.to_program(), &mut log),
                src => match managers.iter().find(|m| m.name() == src) {
                    Some(m) => {
                        let pkg = installed_to_package(&item);
                        let opts = saved_options
                            .iter()
                            .find(|o| o.source == pkg.source && o.id == pkg.id)
                            .cloned()
                            .unwrap_or_default();
                        let res = m.uninstall_with(&pkg, &opts, &mut log);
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
                    clear_retry(JobKind::Uninstall, &installed_to_package(&item));
                    ok += 1;
                    mark_item(&mut items, &item.source, &item.id, true, None);
                    send_item_state(&tx, job_id, &item.source, &item.id, ItemState::Done);
                    let _ = tx.send(AppMsg::UpdateProgress(installed_done_message(&item)));
                    succeeded.push(item.clone());
                    let _ = tx.send(AppMsg::Updated {
                        job_id,
                        source: item.source.clone(),
                        id: item.id.clone(),
                    });
                }
                Err(e) => {
                    if cancel::is_cancelled() {
                        send_item_state(&tx, job_id, &item.source, &item.id, ItemState::Failed);
                        let _ = tx.send(AppMsg::UpdateProgress(format!(
                            "Stopped at {}.",
                            display_name(&item.name, &item.id)
                        )));
                        stopped = true;
                    } else {
                        fail += 1;
                        mark_item(&mut items, &item.source, &item.id, false, Some(e.as_str()));
                        send_item_state(&tx, job_id, &item.source, &item.id, ItemState::Failed);
                        let _ = tx.send(AppMsg::UpdateProgress(fail_message(
                            "uninstall",
                            &item.name,
                            &item.id,
                            &e,
                        )));
                        let pkg = installed_to_package(&item);
                        if !save_retry(&tx, JobKind::Uninstall, &pkg, &e, capture.lines()) {
                            clear_retry(JobKind::Uninstall, &pkg);
                        }
                        if stop_on_error {
                            stopped = true;
                        }
                    }
                }
            }
            if cancel::is_cancelled() {
                break;
            }
            let _ = tx.send(AppMsg::JobProgress {
                job_id,
                done: i + 1,
                total,
            });
        }
        if !cancel::is_cancelled() {
            let autorun_after = pergo_core::system::autorun::scan_light();
            for line in pergo_core::system::autorun::diff_snapshots(&autorun_before, &autorun_after)
            {
                capture.line(&line);
                send_output(&tx, &line);
            }
        }
        let (history_kind, history_label) = if retry_attempt {
            (OperationKind::Retry, format!("Retry: {label}"))
        } else {
            (OperationKind::Uninstall, label)
        };
        finish_history(
            &tx,
            capture.finish(
                history_kind,
                history_label,
                ok,
                fail,
                cancel::is_cancelled(),
                items,
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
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
pub(in crate::gui) fn spawn_swap_manager(
    tx: Sender<AppMsg>,
    item: InstalledItem,
    target: String,
    job_id: u64,
) {
    std::thread::spawn(move || {
        let cleanup = leftover::target_for(&item);
        let label = display_name(&item.name, &item.id).to_string();
        let source_pkg = installed_to_package(&item);
        let _ = tx.send(AppMsg::UpdateProgress(format!(
            "[1/1] Moving {label} from {} to {target}",
            item.source
        )));
        send_item_state(
            &tx,
            job_id,
            &item.source,
            &item.id,
            ItemState::Running(None),
        );
        let tx_log = tx.clone();
        let (run_source, run_id) = (item.source.clone(), item.id.clone());
        let mut capture = history::Capture::new();
        let mut items = vec![OperationItem {
            source: item.source.clone(),
            id: item.id.clone(),
            name: label.clone(),
            ok: false,
            error: None,
            from_version: non_empty_version(&item.version),
            to_version: None,
        }];
        let mut log = |line: String| {
            if let Some(frac) = managers::parse_progress(&line) {
                let _ = tx_log.send(AppMsg::UpdateItem {
                    job_id,
                    source: run_source.clone(),
                    id: run_id.clone(),
                    state: ItemState::Running(Some(frac)),
                });
            }
            capture.line(&line);
            send_output(&tx_log, &line);
        };
        let moved = managers::move_package(&source_pkg, &target, &mut log);
        drop(log);
        match moved {
            Ok(()) => {
                items[0].ok = true;
                send_item_state(&tx, job_id, &item.source, &item.id, ItemState::Done);
                let _ = tx.send(AppMsg::UpdateProgress(format!(
                    "Moved {label} from {} to {target}",
                    item.source
                )));
                let _ = tx.send(AppMsg::Updated {
                    job_id,
                    source: item.source.clone(),
                    id: item.id.clone(),
                });
                let _ = tx.send(AppMsg::Updated {
                    job_id,
                    source: target.clone(),
                    id: item.id.clone(),
                });
                let _ = tx.send(AppMsg::JobProgress {
                    job_id,
                    done: 1,
                    total: 1,
                });
                finish_history(
                    &tx,
                    capture.finish(
                        OperationKind::Swap,
                        format!("Move {label} to {target}"),
                        1,
                        0,
                        false,
                        items,
                    ),
                );
                let _ = tx.send(AppMsg::UpdateFinished {
                    job_id,
                    ok: 1,
                    fail: 0,
                });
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
                let stopped = cancel::is_cancelled();
                if stopped {
                    let _ = tx.send(AppMsg::UpdateProgress(format!("Stopped at {label}.")));
                } else {
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "Failed to move {label} from {} to {target}: {e}",
                        item.source
                    )));
                    items[0].error = Some(e);
                }
                send_item_state(&tx, job_id, &item.source, &item.id, ItemState::Failed);
                let _ = tx.send(AppMsg::JobProgress {
                    job_id,
                    done: 1,
                    total: 1,
                });
                finish_history(
                    &tx,
                    capture.finish(
                        OperationKind::Swap,
                        format!("Move {label} to {target}"),
                        0,
                        1,
                        stopped,
                        items,
                    ),
                );
                let _ = tx.send(AppMsg::UpdateFinished {
                    job_id,
                    ok: 0,
                    fail: 1,
                });
            }
        }
    });
}
