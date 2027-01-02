//! Table sorting: column comparators and index ordering.

use super::super::{PergoApp, Tab, UpdatesExtra};
use super::{Column, compare_text};
use pergo_core::base::config::HiddenPackage;
use pergo_core::base::model::{AutorunEntry, InstalledItem, LeftoverItem};
use pergo_core::base::util;
use pergo_core::sources::update_rules;
use std::cmp::Ordering;

impl PergoApp {
    /// Cycle the sort of a column: ascending, descending, then default order.
    pub(in crate::gui) fn toggle_view_sort(&mut self, col: Column) {
        self.view_sort = match self.view_sort {
            Some((c, true)) if c == col => Some((col, false)),
            Some((c, false)) if c == col => None,
            _ => Some((col, true)),
        };
    }

    fn compare_installed(x: &InstalledItem, y: &InstalledItem, col: Column) -> Ordering {
        match col {
            Column::Name => compare_text(&x.name, &y.name),
            Column::Id => compare_text(&x.id, &y.id),
            Column::Source => compare_text(&x.source, &y.source),
            Column::Publisher => compare_text(&x.publisher, &y.publisher),
            Column::Version => compare_text(&x.version, &y.version),
            Column::Size => x.size_kb.cmp(&y.size_kb),
            Column::Installed => compare_text(
                &util::date_label(&x.install_date),
                &util::date_label(&y.install_date),
            ),
            Column::Website => compare_text(&x.website, &y.website),
            Column::Comment => compare_text(&x.comment, &y.comment),
            Column::Installer => compare_text(&x.installer, &y.installer),
            Column::Scope => compare_text(&x.scope, &y.scope),
            Column::Arch => compare_text(&x.arch, &y.arch),
            Column::Location => compare_text(&x.install_location, &y.install_location),
            Column::Uninstall => compare_text(&x.uninstall_command, &y.uninstall_command),
            Column::RegistryKey => compare_text(&x.registry_key, &y.registry_key),
            _ => Ordering::Equal,
        }
    }

    fn compare_leftover(x: &LeftoverItem, y: &LeftoverItem, col: Column) -> Ordering {
        match col {
            Column::Path => compare_text(&x.path, &y.path),
            Column::Type => compare_text(x.kind.label(), y.kind.label()),
            Column::Details => compare_text(&x.detail, &y.detail),
            Column::Size => x.size.cmp(&y.size),
            _ => Ordering::Equal,
        }
    }

    fn compare_autorun(x: &AutorunEntry, y: &AutorunEntry, col: Column) -> Ordering {
        match col {
            Column::Name => compare_text(&x.name, &y.name),
            Column::Command => compare_text(&x.command, &y.command),
            Column::Type => compare_text(x.kind.label(), y.kind.label()),
            Column::Location => compare_text(&x.location, &y.location),
            Column::Description => compare_text(&x.description, &y.description),
            Column::Publisher => compare_text(&x.publisher, &y.publisher),
            Column::Status => compare_text(&x.status, &y.status),
            Column::Account => compare_text(&x.account, &y.account),
            Column::Scope => compare_text(&x.user, &y.user),
            Column::Start => x.start.cmp(&y.start),
            _ => Ordering::Equal,
        }
    }

    fn compare_hidden(&self, x: &HiddenPackage, y: &HiddenPackage, col: Column) -> Ordering {
        match col {
            Column::Name => compare_text(&x.name, &y.name),
            Column::Id => compare_text(&x.id, &y.id),
            Column::Version => compare_text(
                &self.hidden_installed_version(x),
                &self.hidden_installed_version(y),
            ),
            Column::Source => compare_text(&x.source, &y.source),
            Column::Rule => {
                compare_text(&update_rules::rule_label(x), &update_rules::rule_label(y))
            }
            _ => Ordering::Equal,
        }
    }

    fn compare_view(&self, a: usize, b: usize, col: Column) -> Ordering {
        if self.updates_extra == Some(UpdatesExtra::Hidden) {
            let (Some(x), Some(y)) = (
                self.config.hidden_packages.get(a),
                self.config.hidden_packages.get(b),
            ) else {
                return Ordering::Equal;
            };
            return self.compare_hidden(x, y, col);
        }
        if self.leftovers_open {
            let (Some(x), Some(y)) = (self.leftovers.items.get(a), self.leftovers.items.get(b))
            else {
                return Ordering::Equal;
            };
            return Self::compare_leftover(x, y, col);
        }
        match self.tab {
            Tab::Installed => {
                let (Some(x), Some(y)) = (self.installed.get(a), self.installed.get(b)) else {
                    return Ordering::Equal;
                };
                Self::compare_installed(x, y, col)
            }
            Tab::Autorun => {
                let (Some(x), Some(y)) = (self.autorun.get(a), self.autorun.get(b)) else {
                    return Ordering::Equal;
                };
                Self::compare_autorun(x, y, col)
            }
            Tab::Runtimes => {
                let Some(state) = self.runtime_tool_state() else {
                    return Ordering::Equal;
                };
                let (Some(x), Some(y)) = (state.versions.get(a), state.versions.get(b)) else {
                    return Ordering::Equal;
                };
                Self::compare_runtime_version(x, y, col)
            }
            Tab::DiskUsage => self.compare_search_nodes(a, b, col),
            _ => Ordering::Equal,
        }
    }

    /// Sort item indices by the active sort column, if any.
    pub(in crate::gui) fn sort_view_indices(&self, idxs: &mut [usize]) {
        let Some((col, asc)) = self.view_sort else {
            return;
        };
        idxs.sort_by(|&a, &b| {
            let ord = self.compare_view(a, b, col);
            if asc { ord } else { ord.reverse() }
        });
    }

    pub(super) fn toggle_all_active(&mut self) {
        if self.leftovers_open {
            self.toggle_all_leftovers();
            return;
        }
        match self.tab {
            Tab::Installed => self.toggle_all_installed(),
            Tab::Autorun => self.toggle_all_autorun(),
            Tab::Runtimes => self.toggle_all_runtimes(),
            Tab::Caches => self.toggle_all_cache_rows(),
            _ => {}
        }
    }
}
