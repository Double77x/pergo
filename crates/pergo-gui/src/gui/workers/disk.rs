//! Disk usage workers: the folder scan and the marked-items delete job.

use super::finish_history;
use pergo_core::base::{cancel, util};
use pergo_core::cleanup::disk_usage::{
    ScanOptions, ScanProgress,
    guard::{delete_permanent, validate_at_delete},
    scan_outcome,
};
use pergo_core::messages::AppMsg;
use pergo_core::system::history::{self, OperationItem, OperationKind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;

/// One disk scan job. Each job runs on its own thread in parallel
/// with other roots' scans: switching away never cancels a scan, it
/// finishes and caches its tree in the background.
pub(in crate::gui) struct DiskScanJob {
    pub scan_id: u64,
    pub root: PathBuf,
    pub options: ScanOptions,
    pub progress: Arc<ScanProgress>,
}

/// Run one scan on a new thread. Progress counters live in the job's
/// shared `progress` handle; the finished tree, its aggregates and
/// change token (or stop/error) come back as one `DiskScanDone`
/// message, so the UI thread never walks the tree after a scan.
pub(in crate::gui) fn spawn_disk_scan(tx: Sender<AppMsg>, job: DiskScanJob) {
    std::thread::spawn(move || {
        let result = scan_outcome(&job.root, &job.options, &job.progress);
        let _ = tx.send(AppMsg::DiskScanDone {
            scan_id: job.scan_id,
            root: job.root,
            result,
        });
    });
}

/// Remove marked items one by one. Each path is re-validated against
/// the scan root immediately before it is acted on. Recycling never
/// falls back to permanent delete (see `util::recycle_only`); the
/// permanent mode confirms with the user first and never crosses a
/// link, junction or mounted folder (see `guard::delete_permanent`).
pub(in crate::gui) fn spawn_disk_delete(
    tx: Sender<AppMsg>,
    job_id: u64,
    root: PathBuf,
    targets: Vec<(PathBuf, u64)>,
    permanent: bool,
) {
    std::thread::spawn(move || {
        let total = targets.len();
        let label = if permanent {
            format!("Delete {total} items permanently")
        } else if total == 1 {
            format!("Recycle {}", targets[0].0.display())
        } else {
            format!("Recycle {total} items")
        };
        let mut capture = history::Capture::new();
        let mut history_items: Vec<OperationItem> = targets
            .iter()
            .map(|(path, _)| OperationItem {
                source: "disk".to_string(),
                id: path.display().to_string(),
                name: path.display().to_string(),
                ok: false,
                error: None,
                from_version: None,
                to_version: None,
            })
            .collect();
        let mut ok = 0usize;
        let mut fail = 0usize;
        let mut bytes = 0u64;
        let mut stopped = false;
        for (idx, (path, size)) in targets.iter().enumerate() {
            if cancel::is_cancelled() {
                stopped = true;
                break;
            }
            let mut log = |line: String| {
                capture.line(&line);
                let _ = tx.send(AppMsg::UpdateProgress(line));
            };
            match validate_at_delete(path, &root) {
                Err(reason) => {
                    fail += 1;
                    history_items[idx].error = Some(reason.clone());
                    log(format!("Left alone {}: {reason}", path.display()));
                }
                Ok(validated) => {
                    let result = if permanent {
                        delete_permanent(&validated)
                    } else {
                        util::recycle_only(&validated)
                    };
                    match result {
                        Ok(()) => {
                            ok += 1;
                            bytes += *size;
                            history_items[idx].ok = true;
                            let action = if permanent { "Deleted" } else { "Recycled" };
                            let suffix = if permanent { " permanently" } else { "" };
                            log(format!(
                                "{action} {} ({}){suffix}",
                                path.display(),
                                util::format_bytes(*size)
                            ));
                        }
                        Err(error) => {
                            fail += 1;
                            history_items[idx].error = Some(error.clone());
                            let action = if permanent {
                                "Failed to delete"
                            } else {
                                "Failed to recycle"
                            };
                            log(format!("{action} {}: {error}", path.display()));
                        }
                    }
                }
            }
        }
        if stopped {
            fail += targets.len().saturating_sub(ok + fail);
            let mut log = |line: String| {
                capture.line(&line);
                let _ = tx.send(AppMsg::UpdateProgress(line));
            };
            log("Disk delete stopped. Remaining items were left alone.".to_string());
        }
        let _ = tx.send(AppMsg::DiskDeleteDone {
            ok,
            fail,
            bytes,
            permanent,
        });
        finish_history(
            &tx,
            capture.finish(
                OperationKind::DiskDelete,
                label,
                ok,
                fail,
                stopped || cancel::is_cancelled(),
                history_items,
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}
