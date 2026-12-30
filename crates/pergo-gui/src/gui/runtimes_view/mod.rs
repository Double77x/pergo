//! Runtimes tab: installed versions under rustup, the Python Install
//! Manager, and fnm, with install, uninstall, and set-default actions
//! driven through each manager's own CLI.
//!
//! Column defaults live here. Filtering and selection queries are in
//! `rows`, the sidebar in `sidebar`, the card in `render`, and actions
//! (including the install modal) in `actions`.

mod actions;
mod render;
mod rows;
mod sidebar;

use super::table::Column;
use pergo_core::sources::runtimes::RuntimeVersion;

pub(super) const RUNTIME_COLUMNS: [Column; 4] = [
    Column::Version,
    Column::Status,
    Column::Released,
    Column::Description,
];

pub(super) const RUNTIME_EXTRAS: [Column; 2] = [Column::Website, Column::Location];

/// Display text of one runtime version field, for cells and sorting.
pub(super) fn runtime_column_text(version: &RuntimeVersion, col: Column) -> String {
    match col {
        Column::Version => version.version.clone(),
        Column::Status => match (version.default, version.available.is_empty()) {
            (true, true) => "Default".to_string(),
            (true, false) => format!("Default · update to {}", version.available),
            (false, false) => format!("Update to {}", version.available),
            (false, true) => String::new(),
        },
        Column::Description => version.detail.clone(),
        Column::Released => version.released.clone(),
        Column::Website => version.website.clone(),
        Column::Location => version.location.clone(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{RUNTIME_COLUMNS, RUNTIME_EXTRAS};

    #[test]
    fn runtime_default_columns() {
        let keys: Vec<&str> = RUNTIME_COLUMNS.iter().map(|c| c.key()).collect();
        assert_eq!(keys, vec!["version", "status", "released", "description"]);
        let extras: Vec<&str> = RUNTIME_EXTRAS.iter().map(|c| c.key()).collect();
        assert_eq!(extras, vec!["website", "location"]);
    }
}
