//! Cleaner, free-space, unrecoverable delete, and Windows tool workers.

use super::{finish_history, send_output};
use pergo_core::base::cancel;
use pergo_core::base::model::{CleanItem, FreeSpaceTarget, UnrecoverableItem};
use pergo_core::cleanup::cleaner::{self, CleanKind};
use pergo_core::cleanup::{free_space, unrecoverable};
use pergo_core::messages::AppMsg;
use pergo_core::system::history::{self, OperationItem, OperationKind};
use pergo_core::system::path_doctor::{self, Finding};
use pergo_core::system::tools::{self, TOOLS};
use std::sync::mpsc::Sender;

/// Scan the PATH for dead, duplicate, and shadowed entries.
pub(in crate::gui) fn spawn_path_scan(tx: Sender<AppMsg>) {
    std::thread::spawn(move || {
        let findings = path_doctor::scan();
        let _ = tx.send(AppMsg::PathDoctorLoaded(findings));
    });
}

/// Remove the selected PATH findings' entries on a background thread.
pub(in crate::gui) fn spawn_path_fix(
    tx: Sender<AppMsg>,
    job_id: u64,
    findings: Vec<Finding>,
    backup_enabled: bool,
) {
    std::thread::spawn(move || {
        let count = findings.len();
        let label = format!(
            "Remove {count} PATH {}",
            if count == 1 { "entry" } else { "entries" }
        );
        let mut capture = history::Capture::new();
        let mut items: Vec<OperationItem> = findings
            .iter()
            .map(|f| OperationItem {
                source: "path".to_string(),
                id: format!("{}:{}", f.hive.label(), f.index),
                name: f.entry.clone(),
                ok: false,
                error: None,
                from_version: None,
                to_version: None,
            })
            .collect();
        let mut line = |text: String| {
            capture.line(&text);
            send_output(&tx, &text);
        };
        let (mut ok, mut fail) = (0usize, 0usize);
        match path_doctor::remove_findings(&findings, backup_enabled, &mut line) {
            Ok(outcomes) => {
                for (idx, outcome) in outcomes.iter().enumerate() {
                    if outcome.removed {
                        ok += 1;
                        items[idx].ok = true;
                    } else {
                        fail += 1;
                        items[idx].error =
                            Some("PATH changed since the scan; entry left alone.".to_string());
                    }
                }
            }
            Err(e) => {
                fail = findings.len();
                line(format!("PATH fix failed: {e}"));
                for item in &mut items {
                    item.error = Some(e.clone());
                }
            }
        }
        drop(line);
        finish_history(
            &tx,
            capture.finish(
                OperationKind::PathFix,
                label,
                ok,
                fail,
                cancel::is_cancelled(),
                items,
            ),
        );
        let _ = tx.send(AppMsg::PathDoctorLoaded(path_doctor::scan()));
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}

/// Scan a cleaner on a background thread.
pub(in crate::gui) fn spawn_cleaner_scan(tx: Sender<AppMsg>, kind: CleanKind) {
    std::thread::spawn(move || {
        let items = cleaner::scan(kind);
        let _ = tx.send(AppMsg::CleanItems { kind, items });
    });
}

/// Clean the selected items of one cleaner on a background thread.
pub(in crate::gui) fn spawn_cleaner_clean(
    tx: Sender<AppMsg>,
    job_id: u64,
    kind: CleanKind,
    items: Vec<CleanItem>,
) {
    std::thread::spawn(move || {
        let label = format!("Clean {} data", crate::gui::cleaner_label(kind));
        let mut capture = history::Capture::new();
        let mut line = |text: String| {
            capture.line(&text);
            send_output(&tx, &text);
        };
        let (removed, errors) = cleaner::clean(&items, &mut line);
        drop(line);
        let _ = tx.send(AppMsg::CleanDone {
            kind,
            removed,
            errors,
        });
        finish_history(
            &tx,
            capture.finish(
                OperationKind::Cleaner,
                label,
                removed,
                errors,
                cancel::is_cancelled(),
                Vec::new(),
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished {
            job_id,
            ok: removed,
            fail: errors,
        });
    });
}

/// Run Zero Write and Trim on the selected drives on a background thread.
pub(in crate::gui) fn spawn_free_space(
    tx: Sender<AppMsg>,
    job_id: u64,
    targets: Vec<FreeSpaceTarget>,
) {
    std::thread::spawn(move || {
        let mut capture = history::Capture::new();
        let mut line = |text: String| {
            capture.line(&text);
            send_output(&tx, &text);
        };
        let (bytes, errors) = free_space::run_targets(&targets, &mut line);
        drop(line);
        let ok = targets.len().saturating_sub(errors);
        let _ = tx.send(AppMsg::FreeSpaceDone { bytes, errors });
        finish_history(
            &tx,
            capture.finish(
                OperationKind::FreeSpace,
                "Zero Write and Trim",
                ok,
                errors,
                cancel::is_cancelled(),
                Vec::new(),
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished {
            job_id,
            ok,
            fail: errors,
        });
    });
}

/// Overwrite and delete files permanently on a background thread.
pub(in crate::gui) fn spawn_unrecoverable_delete(
    tx: Sender<AppMsg>,
    job_id: u64,
    items: Vec<UnrecoverableItem>,
) {
    std::thread::spawn(move || {
        let mut index = 0usize;
        let mut capture = history::Capture::new();
        let mut line = |text: String| {
            let lead = text.trim();
            if lead == "ok" {
                if let Some(item) = items.get(index) {
                    let _ = tx.send(AppMsg::UpdateProgress(format!("Deleted {}", item.path)));
                }
                index += 1;
                return;
            }
            if let Some(rest) = lead.strip_prefix("FAIL ") {
                let path = items.get(index).map_or("item", |item| item.path.as_str());
                let _ = tx.send(AppMsg::UpdateProgress(format!(
                    "Failed to delete {path}: {rest}"
                )));
                index += 1;
                return;
            }
            capture.line(&text);
            let _ = tx.send(AppMsg::UpdateProgress(text));
        };
        let (ok, fail) = unrecoverable::delete_forever(&items, &mut line);
        drop(line);
        let _ = tx.send(AppMsg::UnrecoverableDone { ok, fail });
        finish_history(
            &tx,
            capture.finish(
                OperationKind::Unrecoverable,
                "Unrecoverable delete",
                ok,
                fail,
                cancel::is_cancelled(),
                Vec::new(),
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}

/// Re-probe one manager's `--version` availability and save its health.
pub(in crate::gui) fn spawn_manager_check(tx: Sender<AppMsg>, manager: String) {
    std::thread::spawn(move || {
        pergo_core::managers::refresh_availability(&manager);
        let available = pergo_core::managers::all_managers()
            .iter()
            .find(|m| m.name() == manager)
            .is_some_and(|m| pergo_core::managers::manager_available(&**m));
        pergo_core::system::manager_health::record_unavailable(&manager, !available);
        let _ = tx.send(AppMsg::ManagerChecked { manager, available });
    });
}

/// Run one manager maintenance action on a background thread, streaming its
/// output to the log, saving health, and recording history.
/// Load the available versions of one package for the options modal.
pub(in crate::gui) fn spawn_versions_lookup(tx: Sender<AppMsg>, source: String, id: String) {
    std::thread::spawn(move || {
        let result = pergo_core::sources::versions::list_versions(&source, &id);
        let _ = tx.send(AppMsg::PackageVersions { source, id, result });
    });
}

pub(in crate::gui) fn spawn_maintenance(
    tx: Sender<AppMsg>,
    action_id: String,
    label: String,
    manager: String,
) {
    std::thread::spawn(move || {
        let mut capture = history::Capture::new();
        let mut line = |text: String| {
            capture.line(&text);
            send_output(&tx, &text);
        };
        let result = pergo_core::system::maintenance::run(&action_id, &mut line);
        drop(line);
        pergo_core::system::manager_health::record_maintenance(&manager, &result);
        let ok = result.is_ok();
        let item = OperationItem {
            source: manager.clone(),
            id: action_id.clone(),
            name: label.clone(),
            ok,
            error: result.as_ref().err().cloned(),
            from_version: None,
            to_version: None,
        };
        finish_history(
            &tx,
            capture.finish(
                OperationKind::Maintenance,
                label.clone(),
                usize::from(ok),
                usize::from(!ok),
                cancel::is_cancelled(),
                vec![item],
            ),
        );
        let _ = tx.send(AppMsg::MaintenanceDone {
            action: action_id,
            label,
            manager,
            result,
        });
    });
}

/// Launch one GUI Windows tool on a background thread. `ShellExecuteW` can
/// pump Windows messages and re-enter the GPUI window handler, so it must not
/// run on the UI thread.
pub(in crate::gui) fn spawn_launch_tool(tx: Sender<AppMsg>, index: usize) {
    let Some(tool) = TOOLS.get(index) else {
        return;
    };
    let label = tool.name.to_string();
    std::thread::spawn(move || {
        let error = tools::launch(tool).err();
        let _ = tx.send(AppMsg::ShellOpened { label, error });
    });
}

/// Open a Windows shell target on a background thread and report its result to
/// the log with `label`.
pub(in crate::gui) fn spawn_shell_open(
    tx: Sender<AppMsg>,
    label: String,
    target: String,
    params: String,
) {
    std::thread::spawn(move || {
        let error = pergo_core::base::util::shell_open(&target, &params).err();
        let _ = tx.send(AppMsg::ShellOpened { label, error });
    });
}

/// Run one in-app Windows tool on a background thread and stream its output
/// to the log.
pub(in crate::gui) fn spawn_system_tool(tx: Sender<AppMsg>, job_id: u64, index: usize) {
    std::thread::spawn(move || {
        let Some(tool) = TOOLS.get(index) else {
            return;
        };
        let name = tool.name.to_string();
        let mut capture = history::Capture::new();
        let mut line = |text: String| {
            capture.line(&text);
            send_output(&tx, &text);
        };
        let result = tools::run_in_app(tool, &mut line);
        drop(line);
        let (ok, fail, item) = match result {
            Ok(()) => {
                let _ = tx.send(AppMsg::ToolDone {
                    name: name.clone(),
                    ok: true,
                    error: None,
                });
                (
                    1,
                    0,
                    OperationItem {
                        source: "tool".to_string(),
                        id: String::new(),
                        name: name.clone(),
                        ok: true,
                        error: None,
                        from_version: None,
                        to_version: None,
                    },
                )
            }
            Err(error) => {
                let _ = tx.send(AppMsg::ToolDone {
                    name: name.clone(),
                    ok: false,
                    error: Some(error.clone()),
                });
                (
                    0,
                    1,
                    OperationItem {
                        source: "tool".to_string(),
                        id: String::new(),
                        name: name.clone(),
                        ok: false,
                        error: Some(error),
                        from_version: None,
                        to_version: None,
                    },
                )
            }
        };
        finish_history(
            &tx,
            capture.finish(OperationKind::Tool, name, ok, fail, false, vec![item]),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}
