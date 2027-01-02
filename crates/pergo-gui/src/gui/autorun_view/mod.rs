//! Autorun tab: startup registry entries, Startup folder items, and services.
//!
//! Column defaults and labels live here. Filtering and selection queries are in
//! `rows`, table building in `render`, the sidebar in `sidebar`, and actions in
//! `actions`.

mod actions;
mod render;
mod rows;
mod sidebar;

use super::table::Column;
use pergo_core::base::model::AutorunEntry;

const AUTORUN_COLUMNS: [Column; 7] = [
    Column::Name,
    Column::Publisher,
    Column::Description,
    Column::Status,
    Column::Start,
    Column::Command,
    Column::Location,
];

const SERVICE_COLUMNS: [Column; 6] = [
    Column::Name,
    Column::Description,
    Column::Status,
    Column::Start,
    Column::Account,
    Column::Command,
];

const TASK_COLUMNS: [Column; 6] = [
    Column::Name,
    Column::Description,
    Column::Status,
    Column::Account,
    Column::Command,
    Column::Location,
];

/// Display text of one Autorun field, for column autofit sampling.
pub(super) fn autorun_column_text(entry: &AutorunEntry, col: Column) -> String {
    match col {
        Column::Name => entry.name.clone(),
        Column::Command => entry.command.clone(),
        Column::Description => entry.description.clone(),
        Column::Status => entry.status.clone(),
        Column::Account => entry.account.clone(),
        Column::Type => entry.kind.label().to_string(),
        // Tasks have no service start type; the Start column shows their
        // trigger summary when one is known.
        Column::Start => {
            if entry.kind == pergo_core::base::model::AutorunKind::ScheduledTask
                && !entry.trigger.is_empty()
            {
                entry.trigger.clone()
            } else {
                entry.start_label()
            }
        }
        Column::Location => entry.location.clone(),
        Column::Scope => entry.user.clone(),
        Column::Publisher => entry.publisher.clone(),
        _ => String::new(),
    }
}

const AUTORUN_EXTRAS: [Column; 2] = [Column::Scope, Column::Type];
const SERVICE_EXTRAS: [Column; 2] = [Column::Scope, Column::Type];
const TASK_EXTRAS: [Column; 2] = [Column::Scope, Column::Type];

fn non_empty(text: &str) -> String {
    if text.trim().is_empty() {
        "—".to_string()
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::{AUTORUN_COLUMNS, AUTORUN_EXTRAS};
    use pergo_core::base::config::Config;

    #[test]
    fn autorun_default_order_puts_start_after_status_and_keeps_it_visible() {
        let defaults: Vec<&str> = AUTORUN_COLUMNS.iter().map(|c| c.key()).collect();
        let extras: Vec<&str> = AUTORUN_EXTRAS.iter().map(|c| c.key()).collect();
        assert_eq!(
            defaults,
            vec![
                "name",
                "publisher",
                "description",
                "status",
                "start",
                "command",
                "location"
            ]
        );
        assert_eq!(extras, vec!["scope", "type"]);
        assert_eq!(
            Config::default().visible_columns_for("autorun", &defaults, &extras),
            defaults
        );
    }
}
