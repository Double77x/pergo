//! Cache clearing worker for package manager caches and junk groups.

use crate::base::cancel;
use crate::base::model::JunkGroup;
use crate::base::util;
use crate::cleanup::junk;
use crate::managers;
use crate::tui::app::AppMsg;
use std::sync::mpsc::Sender;

/// Clear the selected package manager caches and clean the selected junk
/// groups in one job.
pub(in crate::gui) fn spawn_clean_gui(
    tx: Sender<AppMsg>,
    cache_names: Vec<String>,
    junk_groups: Vec<JunkGroup>,
) {
    std::thread::spawn(move || {
        let total = cache_names.len() + usize::from(!junk_groups.is_empty());
        let mut clear = |name: &str, log: &mut dyn FnMut(String)| managers::clear_cache(name, log);
        let (mut ok, mut fail) = clear_cache_entries(&tx, &cache_names, total, &mut clear);
        if !junk_groups.is_empty() && !cancel::is_cancelled() {
            let _ = tx.send(AppMsg::UpdateProgress(format!(
                "[{total}/{total}] Cleaning junk files"
            )));
            let mut log = |line: String| {
                let _ = tx.send(AppMsg::UpdateProgress(format!("    {line}")));
            };
            let (files, bytes, errors) = junk::clean(&junk_groups, &mut log);
            if errors == 0 {
                ok += 1;
            } else {
                fail += 1;
            }
            let _ = tx.send(AppMsg::UpdateProgress(format!(
                "    ok: cleaned {} files ({}), {} errors",
                util::format_count(files),
                util::format_bytes(bytes),
                util::format_count(errors)
            )));
            let _ = tx.send(AppMsg::UpdateProgress(format!("PROGRESS {total}/{total}")));
        }
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
    });
}

/// Callback that clears one package manager cache and streams its output.
type CacheClear<'a> = dyn FnMut(&str, &mut dyn FnMut(String)) -> Result<bool, String> + 'a;

/// Run cache clears in order and emit one progress step after each one, so
/// the GUI reaches the final step when the last manager returns.
fn clear_cache_entries(
    tx: &Sender<AppMsg>,
    cache_names: &[String],
    total: usize,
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
            let _ = tx.send(AppMsg::UpdateProgress(format!("    {line}")));
        };
        match clear(name, &mut log) {
            Ok(true) => {
                ok += 1;
                let _ = tx.send(AppMsg::UpdateProgress(format!(
                    "    ok: {name} cache cleared"
                )));
            }
            Ok(false) => {
                let _ = tx.send(AppMsg::UpdateProgress(format!(
                    "    {name} has no cache command, skipped"
                )));
            }
            Err(e) => {
                if cancel::is_cancelled() {
                    let _ = tx.send(AppMsg::UpdateProgress(format!("    stopped: {name}")));
                    break;
                }
                fail += 1;
                let _ = tx.send(AppMsg::UpdateProgress(format!("    FAIL {name}: {e}")));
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
    (ok, fail)
}

#[cfg(test)]
mod tests {
    use super::clear_cache_entries;
    use crate::base::cancel::{self, TEST_LOCK};
    use crate::tui::app::AppMsg;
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
        let (ok, fail) = clear_cache_entries(&tx, &names, names.len(), &mut clear);
        assert_eq!((ok, fail), (6, 0));
        let lines: Vec<String> = rx
            .try_iter()
            .filter_map(|msg| match msg {
                AppMsg::UpdateProgress(line) => Some(line),
                _ => None,
            })
            .collect();
        assert!(lines.iter().any(|line| line == "PROGRESS 4/6"));
        assert!(lines.iter().any(|line| line == "PROGRESS 5/6"));
        assert!(lines.iter().any(|line| line == "PROGRESS 6/6"));
        assert!(lines.iter().any(|line| line == "[5/6] Clearing cache: pip"));
        assert!(
            lines
                .iter()
                .any(|line| line == "    ok: pnpm cache cleared")
        );
    }
}
