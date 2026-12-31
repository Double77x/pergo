//! Cache row keys, sorting, filtering, and selection state.

use super::super::table::{Column, GroupedRow, compare_text};
use super::super::{CacheView, PergoApp};
use crate::ui::theme;
use pergo_core::base::model::JunkGroup;
use pergo_core::base::util;
use pergo_core::managers;
use std::cmp::Ordering;

/// One row of the combined Caches table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::gui) enum CacheRowKey {
    Manager(String),
    Junk(usize),
}

/// Sortable fields of one cache row, computed once per sort.
#[derive(Clone, Default)]
struct CacheSortKey {
    name: String,
    detail: String,
    size: u64,
    files: usize,
    command: String,
}

/// Whether a manager cache row shows: enabled in Settings, with scanned
/// cache content. No scan result yet means the row appears only once the
/// scan finds files. Cargo follows its checkbox like every other row.
fn cache_row_shows(enabled: bool, stats: Option<&(u64, usize)>) -> bool {
    enabled && stats.is_some_and(|&(bytes, files)| bytes > 0 || files > 0)
}

fn compare_cache_keys(a: &CacheSortKey, b: &CacheSortKey, col: Column) -> Ordering {
    match col {
        Column::Name => compare_text(&a.name, &b.name),
        Column::Details => compare_text(&a.detail, &b.detail),
        Column::Size => a.size.cmp(&b.size),
        Column::Files => a.files.cmp(&b.files),
        Column::Command => compare_text(&a.command, &b.command),
        _ => Ordering::Equal,
    }
}

fn sort_cache_rows(rows: &mut [CacheRowKey], keys: &[CacheSortKey], col: Column, asc: bool) {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| {
        let ord = compare_cache_keys(&keys[a], &keys[b], col);
        if asc { ord } else { ord.reverse() }
    });
    let sorted: Vec<CacheRowKey> = order.iter().map(|&i| rows[i].clone()).collect();
    rows.clone_from_slice(&sorted);
}

pub(super) fn defaults() -> [Column; 4] {
    [Column::Name, Column::Details, Column::Size, Column::Files]
}

pub(super) fn extras() -> [Column; 1] {
    [Column::Command]
}

pub(super) fn columns(app: &PergoApp) -> Vec<Column> {
    let default_keys: Vec<&'static str> = defaults().iter().map(|col| col.key()).collect();
    let extra_keys: Vec<&'static str> = extras().iter().map(|col| col.key()).collect();
    app.config
        .visible_columns_for("caches", &default_keys, &extra_keys)
        .iter()
        .filter_map(|key| Column::from_key(key))
        .collect()
}

impl PergoApp {
    /// Managers with a visible cache row, in display order.
    pub(super) fn cache_managers(&self) -> Vec<&'static str> {
        managers::CACHE_MANAGERS
            .iter()
            .copied()
            .filter(|name| self.cache_row_enabled(name))
            .collect()
    }

    /// True when the cache row for `name` shows: enabled in Settings and
    /// the size scan found cache files. A missing manager or an empty
    /// cache folder leaves no row of zeros, like the empty junk groups
    /// the junk scan already drops.
    fn cache_row_enabled(&self, name: &str) -> bool {
        // `npx` has no Settings checkbox of its own; its exec cache row
        // follows the npm one.
        let enabled = self
            .config
            .is_manager_enabled(if name == "npx" { "npm" } else { name });
        cache_row_shows(enabled, self.cache_stats.get(name))
    }

    fn cache_sort_key(&self, key: &CacheRowKey) -> CacheSortKey {
        match key {
            CacheRowKey::Manager(name) => {
                let (label, cmd) = managers::cache_info(name).unwrap_or(("", ""));
                let (size, files) = self.cache_stats.get(name).copied().unwrap_or((0, 0));
                CacheSortKey {
                    name: name.clone(),
                    detail: label.to_string(),
                    size,
                    files,
                    command: cmd.to_string(),
                }
            }
            CacheRowKey::Junk(i) => {
                self.junk
                    .get(*i)
                    .map_or_else(CacheSortKey::default, |g| CacheSortKey {
                        name: g.name.clone(),
                        detail: g.detail.clone(),
                        size: g.size,
                        files: g.files,
                        command: "-".to_string(),
                    })
            }
        }
    }

    /// Display text of one cache row field, for column autofit sampling.
    pub(in crate::gui) fn cache_column_text(&self, row: &CacheRowKey, col: Column) -> String {
        match row {
            CacheRowKey::Manager(name) => match col {
                Column::Name => name.clone(),
                Column::Details => managers::cache_info(name)
                    .map_or_else(String::new, |(label, _)| label.to_string()),
                Column::Size => self
                    .cache_stats
                    .get(name)
                    .map_or_else(|| "-".to_string(), |(bytes, _)| util::format_bytes(*bytes)),
                Column::Files => self
                    .cache_stats
                    .get(name)
                    .map_or_else(|| "-".to_string(), |(_, files)| util::format_count(*files)),
                _ => String::new(),
            },
            CacheRowKey::Junk(i) => {
                let Some(group) = self.junk.get(*i) else {
                    return String::new();
                };
                match col {
                    Column::Name => group.name.clone(),
                    Column::Details => group.detail.clone(),
                    Column::Size => {
                        if group.size > 0 {
                            util::format_bytes(group.size)
                        } else {
                            "-".to_string()
                        }
                    }
                    Column::Files => {
                        if group.files > 0 {
                            util::format_count(group.files)
                        } else {
                            "-".to_string()
                        }
                    }
                    _ => String::new(),
                }
            }
        }
    }

    /// Rows shown for the active sidebar view and filter text, in sort order.
    pub(in crate::gui) fn cache_rows(&self) -> Vec<CacheRowKey> {
        let f = self.filter_text.to_lowercase();
        let mut rows = Vec::new();
        let manager_allowed = |name: &str| -> bool {
            if !self.cache_row_enabled(name) {
                return false;
            }
            let Some((label, cmd)) = managers::cache_info(name) else {
                return false;
            };
            f.is_empty()
                || super::super::table::contains_ci(name, &f)
                || super::super::table::contains_ci(label, &f)
                || super::super::table::contains_ci(cmd, &f)
        };
        match &self.cache_view {
            CacheView::AllCaches => {
                for name in managers::CACHE_MANAGERS {
                    if manager_allowed(name) {
                        rows.push(CacheRowKey::Manager((*name).to_string()));
                    }
                }
            }
            CacheView::Manager(name) => {
                if manager_allowed(name) {
                    rows.push(CacheRowKey::Manager(name.clone()));
                }
            }
            CacheView::Junk(_) => {}
        }
        if !matches!(self.cache_view, CacheView::Manager(_)) {
            for (i, g) in self.junk.iter().enumerate() {
                if let CacheView::Junk(Some(cat)) = &self.cache_view
                    && g.category != *cat
                {
                    continue;
                }
                if f.is_empty()
                    || super::super::table::contains_ci(&g.name, &f)
                    || super::super::table::contains_ci(&g.detail, &f)
                    || super::super::table::contains_ci(g.category.label(), &f)
                {
                    rows.push(CacheRowKey::Junk(i));
                }
            }
        }
        if let Some((col, asc)) = self.view_sort {
            let keys: Vec<CacheSortKey> = rows.iter().map(|k| self.cache_sort_key(k)).collect();
            sort_cache_rows(&mut rows, &keys, col, asc);
        }
        rows
    }

    pub(in crate::gui) fn cache_row_selected(&self, key: &CacheRowKey) -> bool {
        match key {
            CacheRowKey::Manager(name) => self.cache_selected.contains(name),
            CacheRowKey::Junk(i) => self.junk.get(*i).is_some_and(|g| g.selected),
        }
    }

    /// Selected rows in the active view and filter, in table order.
    pub(in crate::gui) fn selected_cache_rows(&self) -> Vec<CacheRowKey> {
        self.cache_rows()
            .into_iter()
            .filter(|key| self.cache_row_selected(key))
            .collect()
    }

    pub(super) fn toggle_cache_row(&mut self, key: &CacheRowKey) {
        match key {
            CacheRowKey::Manager(name) => {
                if !self.cache_selected.remove(name) {
                    self.cache_selected.insert(name.clone());
                }
            }
            CacheRowKey::Junk(i) => {
                if let Some(g) = self.junk.get_mut(*i) {
                    g.selected = !g.selected;
                }
            }
        }
    }

    pub(in crate::gui) fn toggle_all_cache_rows(&mut self) {
        let rows = self.cache_rows();
        if rows.is_empty() {
            return;
        }
        let all = rows.iter().all(|k| self.cache_row_selected(k));
        for key in &rows {
            match key {
                CacheRowKey::Manager(name) => {
                    if all {
                        self.cache_selected.remove(name);
                    } else {
                        self.cache_selected.insert(name.clone());
                    }
                }
                CacheRowKey::Junk(i) => {
                    if let Some(g) = self.junk.get_mut(*i) {
                        g.selected = !all;
                    }
                }
            }
        }
    }

    pub(in crate::gui) fn cache_selection_state(&self, rows: &[CacheRowKey]) -> theme::CheckState {
        if rows.is_empty() {
            return theme::CheckState::Unchecked;
        }
        let selected = rows.iter().filter(|k| self.cache_row_selected(k)).count();
        if selected == 0 {
            theme::CheckState::Unchecked
        } else if selected == rows.len() {
            theme::CheckState::Checked
        } else {
            theme::CheckState::Indeterminate
        }
    }

    pub(super) fn cache_row_size(&self, key: &CacheRowKey) -> u64 {
        match key {
            CacheRowKey::Manager(name) => self.cache_stats.get(name).map_or(0, |(bytes, _)| *bytes),
            CacheRowKey::Junk(i) => self.junk.get(*i).map_or(0, |g| g.size),
        }
    }

    pub(super) fn cache_positions_state(
        &self,
        rows: &[CacheRowKey],
        positions: &[usize],
    ) -> theme::CheckState {
        if positions.is_empty() {
            return theme::CheckState::Unchecked;
        }
        let selected = positions
            .iter()
            .filter(|&&pos| rows.get(pos).is_some_and(|k| self.cache_row_selected(k)))
            .count();
        if selected == 0 {
            theme::CheckState::Unchecked
        } else if selected == positions.len() {
            theme::CheckState::Checked
        } else {
            theme::CheckState::Indeterminate
        }
    }

    /// Set the selection of explicit cache rows (group checkbox).
    pub(super) fn set_cache_rows_selected(&mut self, keys: &[CacheRowKey], selected: bool) {
        for key in keys {
            match key {
                CacheRowKey::Manager(name) => {
                    if selected {
                        self.cache_selected.insert(name.clone());
                    } else {
                        self.cache_selected.remove(name);
                    }
                }
                CacheRowKey::Junk(i) => {
                    if let Some(g) = self.junk.get_mut(*i) {
                        g.selected = selected;
                    }
                }
            }
        }
    }

    /// Rows grouped as Package caches, User junk, then Windows junk.
    /// Windows junk is the Windows-folder targets; every other junk group
    /// lives under the user profile. Positions index into `rows`.
    pub(super) fn grouped_cache_rows(&self, rows: &[CacheRowKey]) -> Vec<GroupedRow> {
        const GROUPS: [&str; 3] = ["caches:packages", "caches:user", "caches:windows"];
        let mut grouped: [Vec<usize>; 3] = Default::default();
        for (pos, key) in rows.iter().enumerate() {
            let group = match key {
                CacheRowKey::Manager(_) => 0,
                CacheRowKey::Junk(i) => {
                    let windows = self.junk.get(*i).is_some_and(|g| {
                        matches!(
                            g.id.as_str(),
                            "windows-temp" | "windows-update-cache" | "prefetch" | "system-dumps"
                        )
                    });
                    if windows { 2 } else { 1 }
                }
            };
            grouped[group].push(pos);
        }
        let mut out = Vec::new();
        for (group, positions) in grouped.into_iter().enumerate() {
            if positions.is_empty() {
                continue;
            }
            let key = GROUPS[group];
            out.push(GroupedRow::Header {
                source: key.to_string(),
                indices: positions.clone(),
            });
            if !self.collapsed.contains(key) {
                out.extend(positions.into_iter().map(GroupedRow::Item));
            }
        }
        out
    }

    pub(super) fn selected_cache_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .cache_managers()
            .into_iter()
            .filter(|name| self.cache_selected.contains(*name))
            .map(str::to_string)
            .collect();
        names.retain(|n| managers::cache_info(n).is_some());
        names
    }

    pub(super) fn selected_junk(&self) -> Vec<JunkGroup> {
        self.junk.iter().filter(|g| g.selected).cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{CacheRowKey, CacheSortKey, cache_row_shows, sort_cache_rows};
    use crate::gui::table::Column;

    fn key(name: &str, detail: &str, size: u64, files: usize, command: &str) -> CacheSortKey {
        CacheSortKey {
            name: name.to_string(),
            detail: detail.to_string(),
            size,
            files,
            command: command.to_string(),
        }
    }

    fn sample() -> (Vec<CacheRowKey>, Vec<CacheSortKey>) {
        (
            vec![
                CacheRowKey::Manager("npm".to_string()),
                CacheRowKey::Junk(0),
                CacheRowKey::Manager("choco".to_string()),
            ],
            vec![
                key("npm", "npm cache", 0, 0, "npm cache clean"),
                key("Brave cookies", "Stored website cookies", 420, 3, "-"),
                key("choco", "Chocolatey cache", 0, 0, "choco cache"),
            ],
        )
    }

    #[test]
    fn cache_rows_sort_by_size_and_name() {
        let (mut rows, keys) = sample();
        sort_cache_rows(&mut rows, &keys, Column::Size, false);
        assert_eq!(rows[0], CacheRowKey::Junk(0));

        let (mut rows, keys) = sample();
        sort_cache_rows(&mut rows, &keys, Column::Size, true);
        assert_eq!(rows[2], CacheRowKey::Junk(0));

        let (mut rows, keys) = sample();
        sort_cache_rows(&mut rows, &keys, Column::Name, true);
        let names: Vec<String> = rows
            .iter()
            .map(|r| match r {
                CacheRowKey::Manager(name) => name.clone(),
                CacheRowKey::Junk(_) => "Brave cookies".to_string(),
            })
            .collect();
        assert_eq!(names, vec!["Brave cookies", "choco", "npm"]);

        let (mut rows, keys) = sample();
        sort_cache_rows(&mut rows, &keys, Column::Files, false);
        assert_eq!(rows[0], CacheRowKey::Junk(0));
    }

    #[test]
    fn cache_row_shows_only_with_cache_content() {
        // Enabled manager whose cache scan found files.
        assert!(cache_row_shows(true, Some(&(10, 1))));
        // Not installed or never used: the scan reports zeros, no row.
        assert!(!cache_row_shows(true, Some(&(0, 0))));
        // Scan still running: no row until a result lands.
        assert!(!cache_row_shows(true, None));
        // Disabled in Settings: no row even with files on disk. Cargo
        // follows its checkbox the same way.
        assert!(!cache_row_shows(false, Some(&(10, 1))));
        assert!(!cache_row_shows(false, Some(&(0, 0))));
        assert!(!cache_row_shows(false, None));
    }
}
