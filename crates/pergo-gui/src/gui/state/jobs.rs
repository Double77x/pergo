//! Job item setup, start/stop actions, and update/uninstall starts.

use super::super::{JobItem, JobKind, Modal, PergoApp, QueuedAction, QueuedKind, workers};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
use pergo_core::base::cancel;
use pergo_core::base::model::{InstalledItem, Package};
use pergo_core::base::util;
use pergo_core::messages::{ItemState, Mode};
use std::time::Instant;

fn pending_job_item(source: &str, id: &str, name: &str) -> JobItem {
    JobItem {
        source: source.to_string(),
        id: id.to_string(),
        name: name.to_string(),
        state: ItemState::Pending,
    }
}

/// Choose the real Installed row for an Updates-tab uninstall. Prefers the
/// same source and id, then the same id, then the same name (ignoring case).
fn resolve_uninstall_target<'a>(
    pkg: &Package,
    installed: &'a [InstalledItem],
    raw: &'a [InstalledItem],
) -> Option<&'a InstalledItem> {
    let mut same_id = None;
    let mut same_name = None;
    for item in installed.iter().chain(raw.iter()) {
        if item.source == pkg.source && item.id == pkg.id {
            return Some(item);
        }
        if same_id.is_none() && item.id == pkg.id {
            same_id = Some(item);
        }
        if same_name.is_none() && item.name.eq_ignore_ascii_case(&pkg.name) {
            same_name = Some(item);
        }
    }
    same_id.or(same_name)
}

impl PergoApp {
    /// Build the per-package job list for a new update or uninstall job.
    fn start_job_items(&mut self, selected: &[Package]) {
        self.log_expanded = true;
        self.job_items = selected
            .iter()
            .map(|p| pending_job_item(&p.source, &p.id, &p.name))
            .collect();
    }

    /// Build the per-item job list for a new Installed uninstall job.
    pub(in crate::gui) fn start_installed_job_items(&mut self, selected: &[InstalledItem]) {
        self.log_expanded = true;
        self.job_items = selected
            .iter()
            .map(|p| pending_job_item(&p.source, &p.id, &p.name))
            .collect();
    }

    /// State of a package in the running or last job, if it is part of it.
    pub(in crate::gui) fn job_item_state(&self, source: &str, id: &str) -> Option<ItemState> {
        self.job_items
            .iter()
            .find(|it| it.source == source && it.id == id)
            .map(|it| it.state)
    }

    /// The package the job is working on now.
    pub(in crate::gui) fn current_job_item(&self) -> Option<&JobItem> {
        self.job_items
            .iter()
            .find(|it| matches!(it.state, ItemState::Running(_)))
    }

    /// Reset cancellation before a new job starts.
    pub(in crate::gui) fn prepare_job(&mut self) {
        cancel::reset();
        self.stop_requested = false;
        self.step_started = Some(Instant::now());
        self.item_started = None;
        self.item_key = None;
    }

    /// Ask the running job or scan to stop and kill its child process tree.
    pub(in crate::gui) fn stop_job(&mut self, cx: &mut Context<Self>) {
        let active = self.mode == Mode::Updating
            || self.mode == Mode::Scanning
            || self.installed_scanning
            || self.disk.scanning;
        if !active {
            return;
        }
        self.stop_requested = true;
        cancel::stop();
        if self.disk.scanning {
            self.disk_stop_scans();
        }
        let message = if self.mode == Mode::Updating {
            "Stopping current job..."
        } else {
            "Stopping scan..."
        };
        self.status = message.to_string();
        self.push_log(message.to_string());
        cx.notify();
    }

    /// Call `start_job_items` for the packages of a new job and return them.
    pub(in crate::gui) fn begin_job(&mut self, selected: Vec<Package>) -> Vec<Package> {
        self.prepare_job();
        self.start_job_items(&selected);
        selected
    }

    pub(in crate::gui) fn start_update(&mut self, cx: &mut Context<Self>) {
        if self.progress_active() {
            self.do_update(cx);
            return;
        }
        let n = self
            .packages
            .iter()
            .filter(|p| self.is_selected_update(p))
            .count();
        if n == 0 {
            self.status = "No packages selected.".to_string();
            self.push_log("No packages selected.".to_string());
            cx.notify();
            return;
        }
        if self.config.confirm_before_update {
            self.modal = Some(Modal::Confirm);
        } else {
            self.do_update(cx);
        }
        cx.notify();
    }

    pub(in crate::gui) fn do_update(&mut self, cx: &mut Context<Self>) {
        let selected: Vec<Package> = self
            .packages
            .iter()
            .filter(|p| self.is_selected_update(p))
            .cloned()
            .collect();
        if selected.is_empty() {
            return;
        }
        let label = if selected.len() == 1 {
            format!("Update {}", selected[0].name)
        } else {
            format!("Update {} packages", util::format_count(selected.len()))
        };
        self.queue_or_run(
            QueuedAction {
                label,
                kind: QueuedKind::Update(selected),
            },
            cx,
        );
    }

    pub(super) fn start_update_packages(&mut self, selected: Vec<Package>) {
        self.mode = Mode::Updating;
        self.job = JobKind::Upgrade;
        self.progress = (0, selected.len());
        self.status = if selected.len() == 1 {
            format!("Updating {}...", selected[0].name)
        } else {
            format!(
                "Updating {} packages...",
                util::format_count(selected.len())
            )
        };
        let selected = self.begin_job(selected);
        let label = if selected.len() == 1 {
            format!("Updating {}", selected[0].name)
        } else {
            format!("Updating {} packages", util::format_count(selected.len()))
        };
        self.push_log_run(label);
        workers::spawn_job_gui(
            selected,
            JobKind::Upgrade,
            self.tx.clone(),
            self.config.stop_on_error,
            None,
        );
    }

    pub(in crate::gui) fn update_one(&mut self, pkg: Package, cx: &mut Context<Self>) {
        if self.age_policy_blocked(&pkg) {
            return;
        }
        let label = format!("Update {}", pkg.name);
        self.queue_or_run(
            QueuedAction {
                label,
                kind: QueuedKind::Update(vec![pkg]),
            },
            cx,
        );
    }

    /// Uninstall one package from the Updates row menu, with leftover cleanup.
    pub(in crate::gui) fn do_uninstall(&mut self, pkg: Package, cx: &mut Context<Self>) {
        let label = format!("Uninstall {}", pkg.name);
        self.queue_or_run(
            QueuedAction {
                label,
                kind: QueuedKind::UninstallPackage(pkg),
            },
            cx,
        );
    }

    /// Uninstall the old version, then install the new version, as one job.
    /// Used when the new version uses a different install method.
    pub(super) fn start_reinstall_package(&mut self, pkg: Package) {
        self.mode = Mode::Updating;
        self.job = JobKind::Reinstall;
        self.progress = (0, 1);
        self.status = format!("Reinstalling {}...", pkg.name);
        let pkgs = self.begin_job(vec![pkg]);
        self.push_log_run(format!("Reinstalling {}", pkgs[0].name));
        // The ARP row for the fallback when winget cannot uninstall the
        // old version (Microsoft Edge), resolved like a plain uninstall.
        let cleanup =
            resolve_uninstall_target(&pkgs[0], &self.installed, &self.installed_raw).cloned();
        workers::spawn_job_gui(pkgs, JobKind::Reinstall, self.tx.clone(), false, cleanup);
    }

    pub(super) fn start_uninstall_package(&mut self, pkg: Package) {
        self.mode = Mode::Updating;
        self.job = JobKind::Uninstall;
        self.progress = (0, 1);
        self.status = format!("Uninstalling {}...", pkg.name);
        let pkg = self.begin_job(vec![pkg]);
        self.push_log_run(format!("Uninstalling {}", pkg[0].name));
        let cleanup =
            resolve_uninstall_target(&pkg[0], &self.installed, &self.installed_raw).cloned();
        workers::spawn_job_gui(pkg, JobKind::Uninstall, self.tx.clone(), false, cleanup);
    }
}

#[cfg(test)]
mod tests {
    use super::resolve_uninstall_target;
    use pergo_core::base::model::{InstalledItem, Package};

    fn pkg(source: &str, id: &str, name: &str) -> Package {
        Package {
            name: name.to_string(),
            id: id.to_string(),
            current: String::new(),
            available: String::new(),
            source: source.to_string(),
            selected: false,
        }
    }

    fn item(source: &str, id: &str, name: &str, location: &str) -> InstalledItem {
        InstalledItem {
            source: source.to_string(),
            id: id.to_string(),
            name: name.to_string(),
            install_location: location.to_string(),
            ..InstalledItem::default()
        }
    }

    #[test]
    fn uninstall_target_prefers_source_id_then_id_then_name() {
        let p = pkg("winget", "Example.App", "Example App");
        let same_source = item("winget", "Example.App", "Winget Name", r"C:\Winget");
        let other_source = item(
            "programs",
            r"HKLM\Uninstall\Example",
            "Example App",
            r"C:\Program Files\Example",
        );
        let by_id = item("programs", "Example.App", "Other", r"C:\Other");
        let by_name = item(
            "programs",
            r"HKLM\Uninstall\Other",
            "example app",
            r"C:\Name",
        );

        let installed = vec![other_source.clone(), same_source.clone()];
        let raw = vec![by_id.clone(), by_name.clone()];
        let Some(found) = resolve_uninstall_target(&p, &installed, &raw) else {
            panic!("same source row");
        };
        assert_eq!(found.install_location, r"C:\Winget");

        let only_other = [other_source.clone()];
        let Some(found) = resolve_uninstall_target(&p, &only_other, &raw) else {
            panic!("id row");
        };
        assert_eq!(found.id, "Example.App");
        assert_eq!(found.install_location, r"C:\Other");

        let p_name = pkg("winget", "Missing.Id", "Example App");
        let unrelated = [item(
            "programs",
            r"HKLM\Uninstall\Unrelated",
            "Different App",
            r"C:\Different",
        )];
        let named = [by_name];
        let Some(found) = resolve_uninstall_target(&p_name, &unrelated, &named) else {
            panic!("name row");
        };
        assert_eq!(found.install_location, r"C:\Name");

        let missing = pkg("winget", "No.Match", "No Match");
        assert!(resolve_uninstall_target(&missing, &[same_source], &[]).is_none());
    }
}
