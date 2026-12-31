//! Disk usage workers: the folder scan and the marked-items delete job.

use pergo_core::base::{cancel, util};
use pergo_core::cleanup::disk_usage::{
    ScanOptions, ScanProgress,
    guard::{delete_permanent, validate_at_delete},
    scan_outcome,
};
use pergo_core::messages::AppMsg;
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
    root: PathBuf,
    targets: Vec<(PathBuf, u64)>,
    permanent: bool,
) {
    std::thread::spawn(move || {
        let mut ok = 0usize;
        let mut fail = 0usize;
        let mut bytes = 0u64;
        let mut stopped = false;
        for (path, size) in &targets {
            if cancel::is_cancelled() {
                stopped = true;
                break;
            }
            match validate_at_delete(path, &root) {
                Err(reason) => {
                    fail += 1;
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "Left alone {}: {reason}",
                        path.display()
                    )));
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
                            let action = if permanent { "Deleted" } else { "Recycled" };
                            let suffix = if permanent { " permanently" } else { "" };
                            let _ = tx.send(AppMsg::UpdateProgress(format!(
                                "{action} {} ({}){suffix}",
                                path.display(),
                                util::format_bytes(*size)
                            )));
                        }
                        Err(error) => {
                            fail += 1;
                            let action = if permanent {
                                "Failed to delete"
                            } else {
                                "Failed to recycle"
                            };
                            let _ = tx.send(AppMsg::UpdateProgress(format!(
                                "{action} {}: {error}",
                                path.display()
                            )));
                        }
                    }
                }
            }
        }
        if stopped {
            fail += targets.len().saturating_sub(ok + fail);
            let _ = tx.send(AppMsg::UpdateProgress(
                "Disk delete stopped. Remaining items were left alone.".to_string(),
            ));
        }
        let _ = tx.send(AppMsg::DiskDeleteDone {
            ok,
            fail,
            bytes,
            permanent,
        });
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
    });
}
