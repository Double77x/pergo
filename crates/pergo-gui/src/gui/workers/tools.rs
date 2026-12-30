//! Cleaner, free-space, unrecoverable delete, and Windows tool workers.

use super::send_output;
use pergo_core::base::model::{CleanItem, FreeSpaceTarget, UnrecoverableItem};
use pergo_core::cleanup::cleaner::{self, CleanKind};
use pergo_core::cleanup::{free_space, unrecoverable};
use pergo_core::messages::AppMsg;
use pergo_core::system::tools::{self, TOOLS};
use std::sync::mpsc::Sender;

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
    kind: CleanKind,
    items: Vec<CleanItem>,
) {
    std::thread::spawn(move || {
        let mut line = |text: String| send_output(&tx, &text);
        let (removed, errors) = cleaner::clean(&items, &mut line);
        let _ = tx.send(AppMsg::CleanDone {
            kind,
            removed,
            errors,
        });
        let _ = tx.send(AppMsg::UpdateFinished {
            ok: removed,
            fail: errors,
        });
    });
}

/// Run Zero Write and Trim on the selected drives on a background thread.
pub(in crate::gui) fn spawn_free_space(tx: Sender<AppMsg>, targets: Vec<FreeSpaceTarget>) {
    std::thread::spawn(move || {
        let mut line = |text: String| send_output(&tx, &text);
        let (bytes, errors) = free_space::run_targets(&targets, &mut line);
        let _ = tx.send(AppMsg::FreeSpaceDone { bytes, errors });
        let _ = tx.send(AppMsg::UpdateFinished {
            ok: targets.len().saturating_sub(errors),
            fail: errors,
        });
    });
}

/// Overwrite and delete files permanently on a background thread.
pub(in crate::gui) fn spawn_unrecoverable_delete(
    tx: Sender<AppMsg>,
    items: Vec<UnrecoverableItem>,
) {
    std::thread::spawn(move || {
        let mut index = 0usize;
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
            let _ = tx.send(AppMsg::UpdateProgress(text));
        };
        let (ok, fail) = unrecoverable::delete_forever(&items, &mut line);
        let _ = tx.send(AppMsg::UnrecoverableDone { ok, fail });
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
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
pub(in crate::gui) fn spawn_system_tool(tx: Sender<AppMsg>, index: usize) {
    std::thread::spawn(move || {
        let Some(tool) = TOOLS.get(index) else {
            return;
        };
        let name = tool.name.to_string();
        let mut line = |text: String| send_output(&tx, &text);
        let result = tools::run_in_app(tool, &mut line);
        let (ok, fail) = match result {
            Ok(()) => {
                let _ = tx.send(AppMsg::ToolDone {
                    name,
                    ok: true,
                    error: None,
                });
                (1, 0)
            }
            Err(error) => {
                let _ = tx.send(AppMsg::ToolDone {
                    name,
                    ok: false,
                    error: Some(error),
                });
                (0, 1)
            }
        };
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
    });
}
