//! Cache clearing worker for package manager caches and junk groups.

use super::{finish_history, send_output};
use pergo_core::base::cancel;
use pergo_core::base::model::JunkGroup;
use pergo_core::base::util;
use pergo_core::cleanup::junk;
use pergo_core::managers;
use pergo_core::messages::AppMsg;
use pergo_core::system::history::{self, OperationKind};
use std::sync::mpsc::Sender;

/// Clear the selected package manager caches and clean the selected junk
/// groups in one job.
pub(in crate::gui) fn spawn_clean_gui(
    tx: Sender<AppMsg>,
    job_id: u64,
    cache_names: Vec<String>,
    junk_groups: Vec<JunkGroup>,
) {
    std::thread::spawn(move || {
        let label = if junk_groups.is_empty() {
            if cache_names.len() == 1 {
                format!("Clear {} cache", cache_names[0])
            } else {
                "Clear package caches".to_string()
            }
        } else if cache_names.is_empty() {
            "Clean junk files".to_string()
        } else {
            "Clear caches and junk files".to_string()
        };
        let mut capture = history::Capture::new();
        let total = cache_names.len() + usize::from(!junk_groups.is_empty());
        let mut clear = |name: &str, log: &mut dyn FnMut(String)| managers::clear_cache(name, log);
        let (mut ok, mut fail) =
            clear_cache_entries(&tx, job_id, &cache_names, total, &mut capture, &mut clear);
        if !junk_groups.is_empty() && !cancel::is_cancelled() {
            let _ = tx.send(AppMsg::UpdateProgress(format!(
                "[{total}/{total}] Cleaning junk files"
            )));
            let mut log = |line: String| {
                capture.line(&line);
                send_output(&tx, &line);
            };
            // Cleaned files count as successes and per-file errors as
            // failures, like the browser cleaner. A clear with a few locked
            // files is Partial, not Failed.
            let (files, bytes, errors) = junk::clean(&junk_groups, &mut log);
            ok += files;
            fail += errors;
            let _ = tx.send(AppMsg::UpdateProgress(format!(
                "Cleaned {} files ({}), {} errors.",
                util::format_count(files),
                util::format_bytes(bytes),
                util::format_count(errors)
            )));
            let _ = tx.send(AppMsg::JobProgress {
                job_id,
                done: total,
                total,
            });
        }
        finish_history(
            &tx,
            capture.finish(
                OperationKind::Cache,
                label,
                ok,
                fail,
                cancel::is_cancelled(),
                Vec::new(),
            ),
        );
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
    });
}

/// Callback that clears one package manager cache and streams its output.
type CacheClear<'a> = dyn FnMut(&str, &mut dyn FnMut(String)) -> Result<bool, String> + 'a;

/// Run cache clears in order and emit one progress step after each one, so
/// the GUI reaches the final step when the last manager returns.
fn clear_cache_entries(
    tx: &Sender<AppMsg>,
    job_id: u64,
    cache_names: &[String],
    total: usize,
    capture: &mut history::Capture,
    clear: &mut CacheClear<'_>,
) -> (usize, usize) {
    let mut ok = 0usize;
    let mut fail = 0usize;
    for (i, name) in cache_names.iter().enumerate() {
        if cancel::is_cancelled() {
            break;
        }
        let _ = tx.send(AppMsg::UpdateProgress(format!(
            "[{}/{}] Clearing cache: {name}",
            i + 1,
            total
        )));
        let mut log = |line: String| {
            capture.line(&line);
            send_output(tx, &line);
        };
        match clear(name, &mut log) {
            Ok(true) => {
                ok += 1;
                let _ = tx.send(AppMsg::UpdateProgress(format!("Cleared {name} cache.")));
            }
            Ok(false) => {
                let _ = tx.send(AppMsg::UpdateProgress(format!(
                    "{name} has no cache command, skipped."
                )));
            }
            Err(e) => {
                if cancel::is_cancelled() {
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "Stopped before clearing {name} cache."
                    )));
                    break;
                }
                fail += 1;
                let _ = tx.send(AppMsg::UpdateProgress(format!(
                    "Failed to clear {name} cache: {e}"
                )));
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
    (ok, fail)
}

#[cfg(test)]
mod tests {
    use super::clear_cache_entries;
    use pergo_core::base::cancel::{self, TEST_LOCK};
    use pergo_core::messages::AppMsg;
    use std::sync::mpsc;

    #[test]
    fn cache_clear_progress_reaches_the_last_steps() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cancel::reset();
        let (tx, rx) = mpsc::channel();
        let names: Vec<String> = ["scoop", "choco", "npm", "pnpm", "pip", "uv"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let mut clear = |name: &str, log: &mut dyn FnMut(String)| {
            log(format!("clearing {name}"));
            Ok(true)
        };
        let mut capture = pergo_core::system::history::Capture::new();
        let (ok, fail) = clear_cache_entries(&tx, 7, &names, names.len(), &mut capture, &mut clear);
        assert_eq!((ok, fail), (6, 0));
        let messages: Vec<AppMsg> = rx.try_iter().collect();
        let progress: Vec<(u64, usize, usize)> = messages
            .iter()
            .filter_map(|msg| match msg {
                AppMsg::JobProgress {
                    job_id,
                    done,
                    total,
                } => Some((*job_id, *done, *total)),
                _ => None,
            })
            .collect();
        assert!(progress.contains(&(7, 4, 6)));
        assert!(progress.contains(&(7, 5, 6)));
        assert!(progress.contains(&(7, 6, 6)));
        let lines: Vec<&str> = messages
            .iter()
            .filter_map(|msg| match msg {
                AppMsg::UpdateProgress(line) => Some(line.as_str()),
                _ => None,
            })
            .collect();
        assert!(lines.contains(&"[5/6] Clearing cache: pip"));
        assert!(lines.contains(&"Cleared pnpm cache."));
    }
}
