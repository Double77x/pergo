//! Background workers that scan for updates and installed packages.

use crate::tui::app::AppMsg;
use std::sync::mpsc::Sender;

pub(super) fn spawn_scan_gui(tx: Sender<AppMsg>, enabled: Vec<String>) {
    crate::sources::scan::spawn_update_scan(tx, enabled);
}

pub(super) fn spawn_installed_scan_gui(
    tx: Sender<AppMsg>,
    sources: Vec<String>,
    show_system: bool,
) {
    crate::sources::scan::spawn_installed_scan(tx, sources, show_system);
}
