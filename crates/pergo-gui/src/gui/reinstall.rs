//! Re-install an npm global package with pnpm.

use super::log_format::{display_name, done_message, fail_message};
use super::workers::send_output;
use super::{JobKind, PergoApp};
use pergo_core::base::model::Package;
use pergo_core::managers;
use pergo_core::messages::{AppMsg, ItemState, Mode};
use std::sync::mpsc::Sender;

impl PergoApp {
    /// Re-install an npm package with pnpm: add it with pnpm, then remove
    /// the npm copy. Runs as a one-package job.
    pub(super) fn reinstall_with_pnpm(&mut self, pkg: Package) {
        if matches!(self.mode, Mode::Scanning | Mode::Updating) || pkg.source != "npm" {
            return;
        }
        let name = display_name(&pkg.name, &pkg.id).to_string();
        self.status = format!("Reinstalling {name} with pnpm...");
        let items = Self::package_job_items(std::slice::from_ref(&pkg));
        let job_id = self.begin_running_job(
            JobKind::ReinstallPnpm,
            format!("Reinstalling {name} with pnpm"),
            items,
            1,
        );
        self.push_log_run(format!("Reinstalling {name} with pnpm"));
        spawn_reinstall_pnpm(self.tx.clone(), pkg, job_id);
    }
}

fn spawn_reinstall_pnpm(tx: Sender<AppMsg>, pkg: Package, job_id: u64) {
    std::thread::spawn(move || {
        let _ = tx.send(AppMsg::UpdateProgress(format!(
            "[1/1] Reinstalling {} with pnpm",
            display_name(&pkg.name, &pkg.id)
        )));
        let _ = tx.send(AppMsg::UpdateItem {
            job_id,
            source: pkg.source.clone(),
            id: pkg.id.clone(),
            state: ItemState::Running(None),
        });
        let mut log = |line: String| {
            if let Some(frac) = managers::parse_progress(&line) {
                let _ = tx.send(AppMsg::UpdateItem {
                    job_id,
                    source: pkg.source.clone(),
                    id: pkg.id.clone(),
                    state: ItemState::Running(Some(frac)),
                });
            }
            send_output(&tx, &line);
        };
        match managers::reinstall_with_pnpm(&pkg, &mut log) {
            Ok(()) => {
                let _ = tx.send(AppMsg::UpdateProgress(done_message(
                    JobKind::ReinstallPnpm,
                    &pkg,
                )));
                let _ = tx.send(AppMsg::UpdateItem {
                    job_id,
                    source: pkg.source.clone(),
                    id: pkg.id.clone(),
                    state: ItemState::Done,
                });
                let _ = tx.send(AppMsg::Updated {
                    job_id,
                    source: "npm".to_string(),
                    id: pkg.id.clone(),
                });
                let _ = tx.send(AppMsg::Updated {
                    job_id,
                    source: "pnpm".to_string(),
                    id: pkg.id.clone(),
                });
                let _ = tx.send(AppMsg::JobProgress {
                    job_id,
                    done: 1,
                    total: 1,
                });
                let _ = tx.send(AppMsg::UpdateFinished {
                    job_id,
                    ok: 1,
                    fail: 0,
                });
            }
            Err(e) => {
                let _ = tx.send(AppMsg::UpdateProgress(fail_message(
                    "reinstall",
                    &pkg.name,
                    &pkg.id,
                    &e,
                )));
                let _ = tx.send(AppMsg::UpdateItem {
                    job_id,
                    source: pkg.source.clone(),
                    id: pkg.id.clone(),
                    state: ItemState::Failed,
                });
                let _ = tx.send(AppMsg::JobProgress {
                    job_id,
                    done: 1,
                    total: 1,
                });
                let _ = tx.send(AppMsg::UpdateFinished {
                    job_id,
                    ok: 0,
                    fail: 1,
                });
            }
        }
    });
}
