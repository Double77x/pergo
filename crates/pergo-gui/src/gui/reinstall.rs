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
        self.mode = Mode::Updating;
        self.job = JobKind::ReinstallPnpm;
        self.progress = (0, 1);
        self.status = format!("Reinstalling {} with pnpm...", pkg.name);
        let mut pkgs = self.begin_job(vec![pkg]);
        if let Some(pkg) = pkgs.pop() {
            self.push_log_run(format!(
                "Reinstalling {} with pnpm",
                display_name(&pkg.name, &pkg.id)
            ));
            spawn_reinstall_pnpm(self.tx.clone(), pkg);
        }
    }
}

fn spawn_reinstall_pnpm(tx: Sender<AppMsg>, pkg: Package) {
    std::thread::spawn(move || {
        let _ = tx.send(AppMsg::UpdateProgress(format!(
            "[1/1] Reinstalling {} with pnpm",
            display_name(&pkg.name, &pkg.id)
        )));
        let _ = tx.send(AppMsg::UpdateItem {
            source: pkg.source.clone(),
            id: pkg.id.clone(),
            state: ItemState::Running(None),
        });
        let mut log = |line: String| {
            if let Some(frac) = managers::parse_progress(&line) {
                let _ = tx.send(AppMsg::UpdateItem {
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
                    source: pkg.source.clone(),
                    id: pkg.id.clone(),
                    state: ItemState::Done,
                });
                let _ = tx.send(AppMsg::Updated {
                    source: "npm".to_string(),
                    id: pkg.id.clone(),
                });
                let _ = tx.send(AppMsg::Updated {
                    source: "pnpm".to_string(),
                    id: pkg.id.clone(),
                });
                let _ = tx.send(AppMsg::UpdateProgress("PROGRESS 1/1".to_string()));
                let _ = tx.send(AppMsg::UpdateFinished { ok: 1, fail: 0 });
            }
            Err(e) => {
                let _ = tx.send(AppMsg::UpdateProgress(fail_message(
                    "reinstall",
                    &pkg.name,
                    &pkg.id,
                    &e,
                )));
                let _ = tx.send(AppMsg::UpdateItem {
                    source: pkg.source.clone(),
                    id: pkg.id.clone(),
                    state: ItemState::Failed,
                });
                let _ = tx.send(AppMsg::UpdateProgress("PROGRESS 1/1".to_string()));
                let _ = tx.send(AppMsg::UpdateFinished { ok: 0, fail: 1 });
            }
        }
    });
}
