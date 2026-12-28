//! Autorun actions: run, remove, service enable/disable, and open folder.

use super::super::{Modal, PergoApp};
use crate::base::model::{AutorunEntry, AutorunKind};
use crate::system::autorun;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;

impl PergoApp {
    pub(super) fn run_selected_autorun(&mut self) {
        let entries = self.selected_autorun();
        if entries.is_empty() {
            self.push_log("Select a startup item first.".to_string());
            return;
        }
        for entry in &entries {
            let mut lines = Vec::new();
            let result = autorun::run_entry(entry, &mut |line| lines.push(line));
            for line in lines {
                self.push_log(format!("    {line}"));
            }
            if let Err(e) = result {
                self.push_log(format!("    FAIL {}: {e}", entry.name));
            }
        }
    }

    pub(super) fn start_autorun_remove(&mut self, cx: &mut Context<Self>) {
        if self.is_busy() {
            return;
        }
        let entries = self.selected_autorun();
        if entries.is_empty() {
            self.push_log("Select a startup item first.".to_string());
            cx.notify();
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::AutorunRemove(entries));
            cx.notify();
        } else {
            self.do_autorun_remove(&entries, cx);
        }
    }

    pub(in crate::gui) fn do_autorun_remove(
        &mut self,
        entries: &[AutorunEntry],
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        for entry in entries {
            self.push_log(format!("Removing {} ({})", entry.name, entry.kind.label()));
            let mut lines = Vec::new();
            let result =
                autorun::remove_entry(entry, self.config.backup_before_delete, &mut |line| {
                    lines.push(line);
                });
            for line in lines {
                self.push_log(format!("    {line}"));
            }
            match result {
                Ok(()) => self.push_log("    ok".to_string()),
                Err(e) => self.push_log(format!("    FAIL {e}")),
            }
        }
        self.refresh_autorun();
        cx.notify();
    }

    pub(super) fn toggle_selected_services(&mut self) {
        let services: Vec<AutorunEntry> = self
            .selected_autorun()
            .into_iter()
            .filter(|e| e.kind == AutorunKind::Service)
            .collect();
        if services.is_empty() {
            self.push_log("Select a service first.".to_string());
            return;
        }
        let enable = services.iter().all(|e| e.start == Some(4));
        for entry in &services {
            let mut lines = Vec::new();
            let result = autorun::set_service_enabled(entry, enable, &mut |line| lines.push(line));
            for line in lines {
                self.push_log(format!("    {line}"));
            }
            if let Err(e) = result {
                self.push_log(format!("    FAIL {}: {e}", entry.name));
            }
        }
        self.refresh_autorun();
    }

    pub(super) fn open_selected_autorun_folder(&mut self) {
        let Some(entry) = self.selected_autorun().into_iter().next() else {
            self.push_log("Select one startup item first.".to_string());
            return;
        };
        match autorun::open_entry_folder(&entry) {
            Ok(()) => self.push_log(format!("Opened the folder for {}.", entry.name)),
            Err(e) => self.push_log(format!("    FAIL {e}")),
        }
    }
}
