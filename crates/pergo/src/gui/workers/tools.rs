//! Cleaner, evidence eraser, and unrecoverable delete workers.

use crate::base::model::{CleanItem, UnrecoverableItem};
use crate::base::util;
use crate::cleanup::cleaner::{self, CleanKind};
use crate::cleanup::{evidence, unrecoverable};
use crate::tui::app::AppMsg;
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
        let mut line = |text: String| {
            let _ = tx.send(AppMsg::UpdateProgress(format!("    {text}")));
        };
        let (removed, errors) = cleaner::clean(&items, &mut line);
        let _ = tx.send(AppMsg::UpdateProgress(format!(
            "    ok: {} removed, {} errors",
            util::format_count(removed),
            util::format_count(errors)
        )));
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

/// Erase free space on the selected drives on a background thread.
pub(in crate::gui) fn spawn_evidence_erase(tx: Sender<AppMsg>, roots: Vec<String>) {
    std::thread::spawn(move || {
        let mut line = |text: String| {
            let _ = tx.send(AppMsg::UpdateProgress(format!("    {text}")));
        };
        let (bytes, errors) = evidence::erase_free_space(&roots, &mut line);
        let _ = tx.send(AppMsg::EvidenceDone { bytes, errors });
        let _ = tx.send(AppMsg::UpdateFinished {
            ok: 0,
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
        let mut line = |text: String| {
            let _ = tx.send(AppMsg::UpdateProgress(format!("    {text}")));
        };
        let (ok, fail) = unrecoverable::delete_forever(&items, &mut line);
        let _ = tx.send(AppMsg::UnrecoverableDone { ok, fail });
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
    });
}
