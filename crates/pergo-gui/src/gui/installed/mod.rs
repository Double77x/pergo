//! Installed tab: the single software inventory and uninstaller. Lists rows
//! from every checked source with icons, source checkboxes, and unified
//! uninstall routing. Rows are virtualized with `v_virtual_list`, so only the
//! visible range is built on scroll and filter changes.
//!
//! Shared labels live here. The source sidebar is in `sidebar`, the table card
//! and rows in `render`, filter and selection queries in `rows`, and uninstall
//! and leftover actions in `actions`.

mod actions;
mod render;
mod rows;
mod sidebar;

pub(in crate::gui) use rows::InstalledIndicesKey;

use super::table::Column;
use pergo_core::base::model::InstalledItem;
use pergo_core::base::util;

/// Display text of one Installed field, for column autofit sampling.
pub(super) fn installed_column_text(item: &InstalledItem, col: Column) -> String {
    match col {
        Column::Name => item.name.clone(),
        Column::Id => item.id.clone(),
        Column::Source => source_label(&item.source),
        Column::Publisher => item.publisher.clone(),
        Column::Version => item.version.clone(),
        Column::Size => {
            if item.size_kb > 0 {
                util::format_bytes(item.size_kb * 1024)
            } else {
                "—".to_string()
            }
        }
        Column::Installed => util::date_label(&item.install_date),
        Column::Website => item.website.clone(),
        Column::Comment => item.comment.clone(),
        Column::Installer => item.installer.clone(),
        Column::Scope => item.scope.clone(),
        Column::Arch => item.arch.clone(),
        Column::Location => item.install_location.clone(),
        Column::Uninstall => item.uninstall_command.clone(),
        Column::RegistryKey => item.registry_key.clone(),
        _ => String::new(),
    }
}

/// Display label for an Installed source key.
pub(super) fn source_label(source: &str) -> String {
    match source {
        "programs" => "EXE installs".to_string(),
        "ms_store" => "MS Store".to_string(),
        "uvtool" => "uv tool".to_string(),
        "dotnet" => ".NET tools".to_string(),
        "vscode" => "VS Code extensions".to_string(),
        other => other.to_string(),
    }
}
