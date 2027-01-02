//! Disk usage file search: background matching over the loaded tree,
//! result table state, column metadata, and reveal/open/copy actions.

use super::super::table::{Column, TableScroll, compare_text};
use super::super::{PergoApp, Tab};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::cleanup::disk_usage::{DiskTree, file_extension, search_file_names_streaming};
use pergo_core::messages::AppMsg;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Maximum results kept for the table; `total` still counts all matches.
pub(super) const SEARCH_RESULT_CAP: usize = 5000;

/// Default search columns, in display order.
pub(super) const SEARCH_COLUMNS: [Column; 5] = [
    Column::Name,
    Column::Location,
    Column::Size,
    Column::Type,
    Column::Modified,
];

/// Search has no optional columns.
pub(super) const SEARCH_EXTRAS: [Column; 0] = [];

/// Pause after typing before the background search starts.
const SEARCH_DEBOUNCE_MS: u64 = 120;

/// Results accumulated from one worker search. Ids and counts grow as
/// streamed batches arrive until `done` is true.
pub(super) struct DiskSearchSnapshot {
    pub(super) query: String,
    pub(super) tree_ptr: usize,
    pub(super) tree_len: usize,
    pub(super) ids: Vec<u32>,
    pub(super) total: usize,
    pub(super) scanned: usize,
    pub(super) done: bool,
    pub(super) generation: u64,
}

/// Key for the sorted-result cache.
#[derive(PartialEq)]
struct SearchSortKey {
    generation: u64,
    sort: Option<(Column, bool)>,
}

/// Filtered and sorted search result ids (node ids as usize row keys).
#[derive(Clone, Default)]
pub(super) struct SearchMatches {
    pub(super) ids: Vec<usize>,
}

/// State owned by `PergoApp` for search inside the Disk usage tab.
pub(in crate::gui) struct DiskSearchState {
    /// Last query that was scheduled, so a query change can clear selection.
    pub(super) query: String,
    /// Completed result for `snapshot_query` and its tree.
    pub(super) snapshot: Option<DiskSearchSnapshot>,
    /// True while a query is waiting for its debounce or worker result.
    pub(super) searching: bool,
    pub(super) debounce_id: u64,
    pub(super) request_id: u64,
    pub(super) cancel: Option<Arc<AtomicBool>>,
    pub(super) scroll: TableScroll,
    next_generation: u64,
    sort_cache: RefCell<Option<(SearchSortKey, Rc<SearchMatches>)>>,
}

impl Default for DiskSearchState {
    fn default() -> Self {
        Self {
            query: String::new(),
            snapshot: None,
            searching: false,
            debounce_id: 0,
            request_id: 0,
            cancel: None,
            scroll: TableScroll::default(),
            next_generation: 0,
            sort_cache: RefCell::new(None),
        }
    }
}

impl PergoApp {
    /// True when the Disk usage filter box holds a search query.
    pub(in crate::gui) fn disk_search_active(&self) -> bool {
        !self.filter_text.trim().is_empty()
    }

    /// The completed search when it belongs to the current tree and query.
    pub(super) fn current_disk_search(&self) -> Option<&DiskSearchSnapshot> {
        let tree = self.disk.tree.as_ref()?;
        let query = self.filter_text.trim();
        if query.is_empty() {
            return None;
        }
        let snapshot = self.disk.search.snapshot.as_ref()?;
        (snapshot.query == query
            && snapshot.tree_ptr == Arc::as_ptr(tree) as usize
            && snapshot.tree_len == tree.len())
        .then_some(snapshot)
    }

    /// Schedule a background search for the current filter text. Runs after
    /// a short pause and cancels older work, so typing never blocks the UI.
    pub(in crate::gui) fn schedule_disk_search(&mut self, cx: &mut Context<Self>) {
        if self.tab != Tab::DiskUsage {
            return;
        }
        let query = self.filter_text.trim().to_string();
        let query_changed = self.disk.search.query != query;
        if let Some(cancel) = self.disk.search.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.disk.search.debounce_id = self.disk.search.debounce_id.wrapping_add(1);
        let debounce_id = self.disk.search.debounce_id;
        self.disk.search.request_id = self.disk.search.request_id.wrapping_add(1);
        let request = self.disk.search.request_id;
        self.disk.search.query.clone_from(&query);
        if query_changed {
            self.disk.selected = None;
            self.disk.hovered = None;
            self.disk.search.scroll = TableScroll::default();
            self.disk.search.sort_cache.borrow_mut().take();
        }
        if query.is_empty() {
            self.disk.search.searching = false;
            self.disk.search.snapshot = None;
            self.disk.search.sort_cache.borrow_mut().take();
            cx.notify();
            return;
        }
        self.disk.search.searching = true;
        // Show the table header and any rows that arrive right away: start
        // from an empty snapshot for the current query and tree.
        self.disk.search.next_generation = self.disk.search.next_generation.wrapping_add(1);
        self.disk.search.snapshot = self.disk.tree.as_ref().map(|tree| DiskSearchSnapshot {
            query: query.clone(),
            tree_ptr: Arc::as_ptr(tree) as usize,
            tree_len: tree.len(),
            ids: Vec::new(),
            total: 0,
            scanned: 0,
            done: false,
            generation: self.disk.search.next_generation,
        });
        self.disk.search.sort_cache.borrow_mut().take();
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SEARCH_DEBOUNCE_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.disk.search.debounce_id != debounce_id || this.tab != Tab::DiskUsage {
                    return;
                }
                let query_now = this.filter_text.trim().to_string();
                if query_now != query || query_now.is_empty() {
                    return;
                }
                // Wait for a scan or saved snapshot to land; those paths
                // reschedule the search when the tree is installed.
                let Some(tree) = this.disk.tree.clone() else {
                    return;
                };
                let cancel = Arc::new(AtomicBool::new(false));
                this.disk.search.cancel = Some(cancel.clone());
                let tx = this.tx.clone();
                let tree_ptr = Arc::as_ptr(&tree) as usize;
                let tree_len = tree.len();
                let worker_query = query_now;
                std::thread::spawn(move || {
                    search_file_names_streaming(
                        &tree,
                        &worker_query,
                        SEARCH_RESULT_CAP,
                        &cancel,
                        |batch| {
                            let _ = tx.send(AppMsg::DiskSearchBatch {
                                request,
                                query: worker_query.clone(),
                                tree_ptr,
                                tree_len,
                                ids: batch.ids,
                                total: batch.total,
                                scanned: batch.scanned,
                                done: batch.done,
                            });
                        },
                    );
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Apply one streamed batch from a background search. Stale requests
    /// and batches for an older tree or query are dropped; rows accumulate
    /// so the table fills in while the worker keeps scanning.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::gui) fn apply_disk_search_batch(
        &mut self,
        request: u64,
        query: &str,
        tree_ptr: usize,
        tree_len: usize,
        ids: Vec<u32>,
        total: usize,
        scanned: usize,
        done: bool,
        cx: &mut Context<Self>,
    ) {
        if request != self.disk.search.request_id || query != self.disk.search.query {
            return;
        }
        let query = query.to_string();
        let Some(tree) = self.disk.tree.as_ref() else {
            if done {
                self.disk.search.searching = false;
                self.disk.search.cancel = None;
            }
            cx.notify();
            return;
        };
        if Arc::as_ptr(tree) as usize != tree_ptr || tree.len() != tree_len {
            if done {
                self.disk.search.searching = false;
                self.disk.search.cancel = None;
                self.schedule_disk_search(cx);
            }
            return;
        }
        let needs_snapshot = self.disk.search.snapshot.as_ref().is_none_or(|snapshot| {
            snapshot.query != query
                || snapshot.tree_ptr != tree_ptr
                || snapshot.tree_len != tree_len
        });
        if needs_snapshot {
            self.disk.search.next_generation = self.disk.search.next_generation.wrapping_add(1);
            self.disk.search.snapshot = Some(DiskSearchSnapshot {
                query: query.clone(),
                tree_ptr,
                tree_len,
                ids: Vec::new(),
                total: 0,
                scanned: 0,
                done: false,
                generation: self.disk.search.next_generation,
            });
            self.disk.search.sort_cache.borrow_mut().take();
        }
        if let Some(snapshot) = self.disk.search.snapshot.as_mut() {
            if !ids.is_empty() {
                let room = SEARCH_RESULT_CAP.saturating_sub(snapshot.ids.len());
                snapshot.ids.extend(ids.into_iter().take(room));
                self.disk.search.next_generation = self.disk.search.next_generation.wrapping_add(1);
                snapshot.generation = self.disk.search.next_generation;
                self.disk.search.sort_cache.borrow_mut().take();
            }
            snapshot.total = total;
            snapshot.scanned = scanned;
            if done {
                snapshot.done = true;
            }
        }
        if done {
            self.disk.search.searching = false;
            self.disk.search.cancel = None;
        }
        cx.notify();
    }

    /// Sorted ids and match total for the current query, cached per sort.
    pub(super) fn disk_search_matches(&self) -> Rc<SearchMatches> {
        let Some(snapshot) = self.current_disk_search() else {
            return Rc::new(SearchMatches::default());
        };
        let key = SearchSortKey {
            generation: snapshot.generation,
            sort: self.view_sort,
        };
        if let Some((cached_key, value)) = self.disk.search.sort_cache.borrow().as_ref()
            && *cached_key == key
        {
            return Rc::clone(value);
        }
        let mut ids: Vec<usize> = snapshot.ids.iter().map(|&id| id as usize).collect();
        self.sort_view_indices(&mut ids);
        let matches = Rc::new(SearchMatches { ids });
        *self.disk.search.sort_cache.borrow_mut() = Some((key, Rc::clone(&matches)));
        matches
    }

    /// Select a search result row for the details pane.
    pub(in crate::gui) fn disk_search_select(&mut self, node: u32, cx: &mut Context<Self>) {
        self.disk.selected = Some(node);
        self.disk.hovered = None;
        cx.notify();
    }

    /// Leave the result table and reveal `node` in its folder on the
    /// treemap, so the surrounding folders are visible.
    pub(in crate::gui) fn disk_search_show_in_treemap(
        &mut self,
        node: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tree) = self.disk.tree.clone() else {
            return;
        };
        if node as usize >= tree.len() {
            return;
        }
        self.filter_text.clear();
        self.filter
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.disk.match_only = false;
        self.disk.category_filter = None;
        self.disk.reclaim_only = false;
        self.schedule_disk_search(cx);
        self.disk_jump_to(node, cx);
        self.disk.focus_pending.set(true);
        cx.notify();
    }

    /// Show a search result in Explorer.
    pub(in crate::gui) fn disk_search_open_location(&mut self, node: u32, cx: &mut Context<Self>) {
        let Some(tree) = self.disk.tree.as_ref() else {
            return;
        };
        if node as usize >= tree.len() {
            return;
        }
        let path = tree.path_of(node);
        match util::reveal_file(&path) {
            Ok(()) => self.push_log(format!("Revealed {}.", path.display())),
            Err(error) => self.log_error(error),
        }
        cx.notify();
    }

    /// Copy a search result's full path.
    pub(in crate::gui) fn disk_search_copy_path(&mut self, node: u32, cx: &mut Context<Self>) {
        let Some(path) = self
            .disk
            .tree
            .as_ref()
            .filter(|tree| (node as usize) < tree.len())
            .map(|tree| tree.path_of(node))
        else {
            return;
        };
        self.copy_to_clipboard(path.display().to_string(), "Path", cx);
    }

    /// Enter in the filter box: reveal the selected result, or the first
    /// match, on the treemap.
    pub(in crate::gui) fn search_open_first(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let matches = self.disk_search_matches();
        let node = self
            .disk
            .selected
            .or_else(|| matches.ids.first().and_then(|&id| u32::try_from(id).ok()));
        if let Some(node) = node {
            self.disk_search_show_in_treemap(node, window, cx);
        }
    }

    pub(super) fn search_columns(&self) -> Vec<Column> {
        let defaults: Vec<&'static str> = SEARCH_COLUMNS.iter().map(|col| col.key()).collect();
        let extras: Vec<&'static str> = SEARCH_EXTRAS.iter().map(|col| col.key()).collect();
        self.config
            .visible_columns_for("search", &defaults, &extras)
            .iter()
            .filter_map(|key| Column::from_key(key))
            .collect()
    }

    /// Sort comparator for search rows (row indices are node ids).
    pub(in crate::gui) fn compare_search_nodes(
        &self,
        a: usize,
        b: usize,
        col: Column,
    ) -> std::cmp::Ordering {
        let Some(tree) = self.disk.tree.as_deref() else {
            return std::cmp::Ordering::Equal;
        };
        let (Ok(x), Ok(y)) = (u32::try_from(a), u32::try_from(b)) else {
            return std::cmp::Ordering::Equal;
        };
        if x as usize >= tree.len() || y as usize >= tree.len() {
            return std::cmp::Ordering::Equal;
        }
        compare_search(tree, x, y, col)
    }

    /// Display text of one search cell, for column autofit sampling.
    pub(in crate::gui) fn search_column_texts(&self, col: Column) -> Vec<String> {
        let Some(tree) = self.disk.tree.as_ref() else {
            return Vec::new();
        };
        self.disk_search_matches()
            .ids
            .iter()
            .take(300)
            .filter_map(|&id| u32::try_from(id).ok())
            .map(|id| search_column_text(tree, id, col))
            .collect()
    }
}

/// Parent folder display path of a file node.
pub(super) fn parent_folder_text(tree: &DiskTree, node: u32) -> String {
    tree.parent(node).map_or_else(
        || tree.root_path().display().to_string(),
        |parent| tree.path_of(parent).display().to_string(),
    )
}

/// Extension label, uppercased, or an em dash for files without one.
pub(super) fn extension_text(name: &str) -> String {
    file_extension(name).map_or_else(|| "—".to_string(), str::to_ascii_uppercase)
}

/// Formatted modified timestamp, or an em dash when unknown.
pub(super) fn modified_text(tree: &DiskTree, node: u32) -> String {
    let mtime = tree.mtime(node);
    if mtime > 0 {
        util::timestamp_label(mtime as u64)
    } else {
        "—".to_string()
    }
}

pub(super) fn compare_search(tree: &DiskTree, a: u32, b: u32, col: Column) -> std::cmp::Ordering {
    match col {
        Column::Name => compare_text(tree.name(a), tree.name(b)),
        Column::Location => {
            let pa = parent_folder_text(tree, a);
            let pb = parent_folder_text(tree, b);
            compare_text(&pa, &pb)
        }
        Column::Size => tree.own_apparent(a).cmp(&tree.own_apparent(b)),
        Column::Modified => tree.mtime(a).cmp(&tree.mtime(b)),
        Column::Type => {
            let ea = file_extension(tree.name(a)).unwrap_or("");
            let eb = file_extension(tree.name(b)).unwrap_or("");
            compare_text(ea, eb)
        }
        _ => std::cmp::Ordering::Equal,
    }
}

/// Display text of one search field, for autofit and row cells.
pub(super) fn search_column_text(tree: &DiskTree, node: u32, col: Column) -> String {
    match col {
        Column::Name => tree.name(node).to_string(),
        Column::Location => parent_folder_text(tree, node),
        Column::Size => util::format_bytes(tree.own_apparent(node)),
        Column::Type => extension_text(tree.name(node)),
        Column::Modified => modified_text(tree, node),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{SEARCH_COLUMNS, SEARCH_EXTRAS};
    use pergo_core::base::config::Config;

    #[test]
    fn search_default_order_shows_name_location_size_type_modified() {
        let defaults: Vec<&str> = SEARCH_COLUMNS.iter().map(|c| c.key()).collect();
        let extras: Vec<&str> = SEARCH_EXTRAS.iter().map(|c| c.key()).collect();
        assert_eq!(
            defaults,
            vec!["name", "location", "size", "type", "modified"]
        );
        assert_eq!(extras.len(), 0);
        assert_eq!(
            Config::default().visible_columns_for("search", &defaults, &extras),
            defaults
        );
    }
}
