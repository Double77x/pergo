//! Disk usage tab state: the scanned tree, navigation, selection and
//! marks. Rendering lives in `render`, `sidebar` and `canvas`;
//! actions that start jobs live in `actions`.
//!
//! Entry points (top tab first open, sidebar Location rows, row
//! context menus, Change folder) all funnel through
//! [`PergoApp::open_disk_usage`], which switches to the tab, saves the
//! root, clears navigation and marks, and starts a background scan.

mod actions;
pub(super) mod canvas;
mod render;
mod search;
mod search_render;
mod sidebar;

use super::{DiskReviewItem, Modal, PergoApp, Tab};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
// Named imports only: a gpui_kit::* glob would shadow the std
// #[test] attribute in the tests module below.
use gpui_kit::gpui::{Pixels, Point, Size, px};
use pergo_core::base::cancel;
use pergo_core::base::config::Config;
use pergo_core::base::model::FreeSpaceDrive;
use pergo_core::base::util;
use pergo_core::cleanup::disk_usage::{
    AgeBand, Category, ChangeToken, DiskAggregates, DiskRefreshOutcome, DiskTree, Finding, Metric,
    ScanOptions, ScanOutcome, ScanProgress, age_totals_from, aggregates,
    cache::{self, LoadedSnapshot},
    category_totals_from,
    guard::refuse_reason,
    layout::{Tile, TileKind},
    reclaimable_total_from, refresh_tree,
};
use pergo_core::messages::AppMsg;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

/// Default scan root before any folder was picked: the user profile,
/// which is where the space usually is.
pub(super) fn default_root() -> PathBuf {
    std::env::var_os("USERPROFILE").map_or_else(|| PathBuf::from("C:\\"), PathBuf::from)
}

/// One session-cached tree: revisiting its root paints this
/// immediately; a background revalidation runs only when the volume
/// changed since the scan.
#[derive(Clone)]
pub(super) struct CachedDiskTree {
    pub(super) tree: Arc<DiskTree>,
    pub(super) view: Vec<usize>,
    pub(super) selected: Option<u32>,
    /// Volume change token captured before the scan.
    pub(super) token: Option<ChangeToken>,
    /// Findings, legend totals and reclaimable bytes for the tree.
    pub(super) aggregates: DiskAggregates,
}

/// Fold a path the way Windows compares it: forward slashes become
/// backslashes, trailing separators drop and case folds. Pure, so UI
/// code can compare roots without touching the disk.
pub(super) fn fold_root_path(path: &std::path::Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Whether two roots name the same folder (folded, no disk access).
pub(super) fn same_root(left: &std::path::Path, right: &std::path::Path) -> bool {
    fold_root_path(left) == fold_root_path(right)
}

/// Cache key for a scan root: canonical spelling folded like
/// Windows compares paths, so `C:\Users\Dan` and `c:\users\dan\`
/// share one entry.
pub(super) fn root_key(path: &std::path::Path) -> String {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    fold_root_path(&canonical)
}

/// One running disk scan: its id, root, cache key and progress
/// handle. Scans for different roots run in parallel, each on its
/// own thread.
pub(super) struct PendingDiskScan {
    pub(super) scan_id: u64,
    pub(super) root: PathBuf,
    pub(super) key: String,
    pub(super) progress: Arc<ScanProgress>,
}

/// State owned by `PergoApp` for the Disk usage tab.
pub(super) struct DiskUsageState {
    pub(super) tree: Option<Arc<DiskTree>>,
    pub(super) root: PathBuf,
    pub(super) scanning: bool,
    /// A tree for the current root has loaded at least once.
    pub(super) scanned: bool,
    /// Running scans, in start order. Switching roots never cancels
    /// one: parallel scans finish into the session cache.
    pub(super) pending_scans: std::collections::VecDeque<PendingDiskScan>,
    pub(super) scan_id: u64,
    /// Crumbs of the directory the canvas is showing.
    pub(super) view: Vec<usize>,
    pub(super) history: Vec<Vec<usize>>,
    pub(super) history_index: usize,
    pub(super) hovered: Option<u32>,
    pub(super) selected: Option<u32>,
    /// Tile kind under the last right-click, for its context menu.
    pub(super) context_tile: Option<TileKind>,
    /// Marked node ids (topmost only: marking a folder absorbs the
    /// marks inside it, and a marked folder's contents cannot be
    /// marked separately).
    pub(super) marked: BTreeSet<u32>,
    /// Legend isolation filter: when set, only this category keeps its
    /// colour on the canvas.
    pub(super) category_filter: Option<Category>,
    /// Legend isolation: when set, only reclaimable tiles keep their
    /// colour (the "Recyclable" legend row).
    pub(super) reclaim_only: bool,
    /// Filtered treemap mode: show only tiles matching the filter
    /// (and the ancestors needed to reach them). Toggled with Enter
    /// in the filter box or the Matches toolbar button.
    pub(super) match_only: bool,
    pub(super) findings: Vec<Finding>,
    pub(super) category_totals: Vec<(Category, u64)>,
    /// Allocated bytes per age band for the Age colour legend.
    pub(super) age_totals: Vec<(AgeBand, u64)>,
    /// Request keyboard focus for the treemap on the next render.
    pub(super) focus_pending: Cell<bool>,
    /// Allocated bytes under topmost reclaimable directories in the
    /// current drilled view (the legend row).
    pub(super) reclaimable_bytes: u64,
    /// Root-wide reclaimable bytes, kept so drilling does not have to
    /// re-walk the whole tree to return to the root total.
    pub(super) root_reclaimable_bytes: u64,
    /// Next worker reprojection request id (hidden toggle).
    pub(super) reproject_request: u64,
    /// Target hidden projection of an in-flight reprojection worker.
    pub(super) reproject_pending: Option<bool>,
    /// Next background reclaimable-total walk id for drilled views.
    pub(super) legend_reclaim_request: u64,
    /// Background file search state for the filter box.
    pub(super) search: search::DiskSearchState,
    pub(super) drives: Vec<FreeSpaceDrive>,
    pub(super) drives_loaded: bool,
    /// `(volume label,total bytes, free bytes)` for the meter.
    pub(super) meter: Option<(String, u64, u64)>,
    /// Meter free bytes captured when a recycle job starts, for the
    /// measured-gain log line when it finishes.
    pub(super) free_before: Option<u64>,
    /// Tiles from the last canvas paint, for hit-testing mouse events
    /// (the canvas prepaint stores them here).
    pub(super) last_tiles: Rc<RefCell<Vec<Tile>>>,
    /// Session cache by root key: trees to paint instantly on revisit
    /// while they revalidate in the background when stale.
    pub(super) cache: HashMap<String, CachedDiskTree>,
    /// Volume change token of the loaded tree (captured before the
    /// scan that produced it).
    pub(super) token: Option<ChangeToken>,
    /// Root keys whose saved snapshot is loading on a worker thread.
    pub(super) loading_cache: HashSet<String>,
    /// Root keys whose session-cached tree is being checked or patched
    /// against the change journal on a worker thread, mapped to the
    /// request id of that refresh.
    pub(super) refreshing: HashMap<String, u64>,
    /// Next refresh request id (ignores results from an older refresh).
    pub(super) refresh_id: u64,
    /// Cursor position/size/inside flags for the hover overlay,
    /// written by mouse handlers and read on the next render. These
    /// must live in state: created per render they would reset
    /// before the overlay reads them.
    pub(super) mouse_pos: Rc<Cell<Point<Pixels>>>,
    pub(super) mouse_size: Rc<Cell<Size<Pixels>>>,
    pub(super) mouse_inside: Rc<Cell<bool>>,
    /// Cached treemap layout from the last canvas prepaint, keyed by
    /// tree identity plus generation/viewport/view/metric/depth, so
    /// hover and click frames do not re-lay-out the visible tree.
    pub(super) layout_cache: canvas::LayoutCache,
    /// Bumped whenever the tree contents change in place
    /// (reprojection), invalidating the layout cache.
    pub(super) layout_generation: u64,
    /// Shaped treemap label lines reused across frames; cleared
    /// when a scan lands a new tree.
    pub(super) shaped_lines: canvas::ShapeCache,
}

impl DiskUsageState {
    pub(super) fn new(config: &Config) -> Self {
        Self {
            tree: None,
            root: config.disk_root.clone().unwrap_or_else(default_root),
            scanning: false,
            scanned: false,
            pending_scans: std::collections::VecDeque::new(),
            scan_id: 0,
            view: Vec::new(),
            history: vec![Vec::new()],
            history_index: 0,
            hovered: None,
            selected: None,
            context_tile: None,
            marked: BTreeSet::new(),
            category_filter: None,
            reclaim_only: false,
            match_only: false,
            findings: Vec::new(),
            category_totals: Vec::new(),
            age_totals: Vec::new(),
            focus_pending: Cell::new(true),
            reclaimable_bytes: 0,
            root_reclaimable_bytes: 0,
            reproject_request: 0,
            reproject_pending: None,
            legend_reclaim_request: 0,
            search: search::DiskSearchState::default(),
            drives: Vec::new(),
            drives_loaded: false,
            meter: None,
            free_before: None,
            last_tiles: Rc::new(RefCell::new(Vec::new())),
            cache: HashMap::new(),
            token: None,
            loading_cache: HashSet::new(),
            refreshing: HashMap::new(),
            refresh_id: 0,
            mouse_pos: Rc::new(Cell::new(Point::new(px(0.0), px(0.0)))),
            mouse_size: Rc::new(Cell::new(Size::new(px(0.0), px(0.0)))),
            mouse_inside: Rc::new(Cell::new(false)),
            layout_cache: Rc::new(RefCell::new(None)),
            layout_generation: 0,
            shaped_lines: Rc::new(RefCell::new(std::collections::HashMap::new())),
        }
    }

    /// Reset navigation, selection and marks for a new tree.
    pub(super) fn reset_navigation(&mut self) {
        self.view = Vec::new();
        self.history = vec![Vec::new()];
        self.history_index = 0;
        self.hovered = None;
        self.selected = None;
        self.marked.clear();
        self.reproject_request = self.reproject_request.wrapping_add(1);
        self.reproject_pending = None;
        self.legend_reclaim_request = self.legend_reclaim_request.wrapping_add(1);
    }

    /// Progress handle of the queued/running scan for the current
    /// root, if any (for the summary line and live preview).
    pub(super) fn progress_for_current(&self) -> Option<Arc<ScanProgress>> {
        let key = root_key(&self.root);
        self.pending_scans
            .iter()
            .find(|pending| pending.key == key)
            .map(|pending| pending.progress.clone())
    }

    /// Whether a scan for the current root is queued or running.
    pub(super) fn has_pending_for_current(&self) -> bool {
        self.progress_for_current().is_some()
    }

    /// The node the details pane should show: selection first, then
    /// hover (hover drives the pane live in this view).
    pub(super) fn pane_node(&self) -> Option<u32> {
        self.selected.or(self.hovered)
    }

    /// Whether a strict ancestor of `node` is marked (so the node
    /// itself cannot be marked separately). Returns that ancestor.
    pub(super) fn covering_mark(&self, tree: &DiskTree, node: u32) -> Option<u32> {
        let mut current = tree.parent(node);
        while let Some(parent) = current {
            if self.marked.contains(&parent) {
                return Some(parent);
            }
            current = tree.parent(parent);
        }
        None
    }

    /// Total allocated bytes of the marked (topmost) nodes.
    pub(super) fn marked_bytes(&self, tree: &DiskTree) -> u64 {
        self.marked.iter().map(|&id| tree.allocated(id)).sum()
    }
}

impl PergoApp {
    /// Switch to the Disk usage tab scanning `root`. The one entry
    /// point used by the top tab, sidebar Location rows, context
    /// menus and Change folder.
    pub(super) fn open_disk_usage(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.tab = Tab::DiskUsage;
        self.log_fullscreen = false;
        let key = root_key(&root);
        // Stash the tree being left so returning to it is instant.
        if key != root_key(&self.disk.root) {
            self.cache_disk_snapshot();
        }
        if self.config.disk_root.as_deref() != Some(root.as_path()) {
            self.config.disk_root = Some(root.clone());
            self.config.save();
        }
        let cached = self.disk.cache.get(&key).cloned();
        self.disk.root = root;
        self.disk.category_filter = None;
        self.disk.reclaim_only = false;
        self.disk.match_only = false;
        self.disk.focus_pending.set(true);
        if let Some(cached) = cached {
            // Session cache: paint the tree now. Only revalidate in the
            // background when the volume changed since the scan; an
            // unchanged volume skips the scan completely. View and
            // selection return with it; marks stay valid because it is
            // the same tree until a fresh one lands.
            let cached_tree = cached.tree.clone();
            self.disk.tree = Some(cached.tree);
            self.disk.scanned = true;
            self.disk.token = cached.token;
            self.disk.view = cached.view;
            self.disk.history = vec![self.disk.view.clone()];
            self.disk.history_index = 0;
            self.disk.selected = cached.selected;
            self.disk.hovered = None;
            self.disk.reproject_request = self.disk.reproject_request.wrapping_add(1);
            self.disk.reproject_pending = None;
            self.apply_disk_aggregates(cached.aggregates);
            self.refresh_disk_meter();
            self.start_disk_refresh(cached_tree, cached.token, None);
            self.schedule_disk_search(cx);
            cx.notify();
            return;
        }
        self.disk.tree = None;
        self.disk.scanned = false;
        self.disk.token = None;
        self.disk.findings.clear();
        self.disk.category_totals.clear();
        self.disk.age_totals.clear();
        self.disk.reclaimable_bytes = 0;
        self.disk.root_reclaimable_bytes = 0;
        self.disk.reset_navigation();
        // The saved snapshot decodes on a worker thread (decoding and
        // classifying a big drive must not block the UI thread); its
        // reply paints it and starts a scan only when the volume changed.
        self.disk.layout_generation = self.disk.layout_generation.wrapping_add(1);
        self.refresh_disk_meter();
        self.start_disk_cache_load();
        self.schedule_disk_search(cx);
        cx.notify();
    }

    /// Decode the saved snapshot for the current root on a worker
    /// thread. The reply either paints the snapshot (current at once,
    /// or patched from the journal) or starts the first scan when no
    /// valid snapshot exists.
    pub(super) fn start_disk_cache_load(&mut self) {
        let key = root_key(&self.disk.root);
        if !self.disk.loading_cache.insert(key.clone()) {
            return;
        }
        let root = self.disk.root.clone();
        let options = self.disk_scan_options();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let outcome = cache::load_snapshot(&key, &options);
            let _ = tx.send(AppMsg::DiskCacheLoaded { key, root, outcome });
        });
    }

    /// Check a shown tree against the change journal on a worker
    /// thread and patch it when only changed paths were found. An
    /// unchanged volume costs one journal query; a stale one is
    /// updated in place instead of starting a full scan. `saved_at` is
    /// the snapshot's save time for a disk-cache load, or `None` for a
    /// tree from this session.
    pub(super) fn start_disk_refresh(
        &mut self,
        tree: Arc<DiskTree>,
        token: Option<ChangeToken>,
        saved_at: Option<u64>,
    ) {
        let key = root_key(&self.disk.root);
        if self.disk.refreshing.contains_key(&key)
            || self
                .disk
                .pending_scans
                .iter()
                .any(|pending| pending.key == key)
        {
            return;
        }
        self.disk.refresh_id = self.disk.refresh_id.wrapping_add(1);
        let request = self.disk.refresh_id;
        self.disk.refreshing.insert(key.clone(), request);
        let root = self.disk.root.clone();
        let options = self.disk_scan_options();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let outcome = refresh_tree(tree, &root, &options, token, saved_at);
            let _ = tx.send(AppMsg::DiskRefreshDone {
                key,
                root,
                request,
                outcome,
            });
        });
    }

    /// Snapshot the current tree into the session cache under its
    /// root key.
    pub(super) fn cache_disk_snapshot(&mut self) {
        if let Some(tree) = &self.disk.tree {
            let entry = CachedDiskTree {
                tree: tree.clone(),
                view: self.disk.view.clone(),
                selected: self.disk.selected,
                token: self.disk.token,
                aggregates: DiskAggregates {
                    findings: self.disk.findings.clone(),
                    category_totals: category_totals_from(tree, 0),
                    reclaimable_bytes: self.disk.root_reclaimable_bytes,
                },
            };
            self.disk.cache.insert(root_key(&self.disk.root), entry);
        }
    }

    /// Lazy first load when the tab is opened from the top bar.
    pub(super) fn ensure_disk_scan(&mut self) {
        self.refresh_drives();
        let key = root_key(&self.disk.root);
        if !self.disk.scanned
            && !self.disk.has_pending_for_current()
            && !self.disk.loading_cache.contains(&key)
        {
            self.start_disk_cache_load();
        }
    }

    /// Load the drive list for the sidebar Location rows and meter.
    pub(super) fn refresh_drives(&mut self) {
        if !self.disk.drives_loaded {
            self.disk.drives = pergo_core::cleanup::free_space::drives();
            self.disk.drives_loaded = true;
            self.refresh_disk_meter();
        }
    }

    /// Refresh the `(label, total, free)` meter for the current root's
    /// volume from the cached drive list.
    pub(super) fn refresh_disk_meter(&mut self) {
        let root = fold_root_path(&self.disk.root);
        self.disk.meter = self
            .disk
            .drives
            .iter()
            .filter(|drive| {
                let drive_key = fold_root_path(std::path::Path::new(&drive.root));
                root.starts_with(&drive_key)
            })
            .min_by_key(|drive| std::cmp::Reverse(drive.root.len()))
            .map(|drive| {
                (
                    drive.root.trim_end_matches('\\').to_string(),
                    drive.total_bytes,
                    drive.free_bytes,
                )
            });
    }

    /// The metric the view currently projects.
    pub(super) fn disk_metric(&self) -> Metric {
        if self.config.disk_files_metric {
            Metric::Files
        } else if self.config.disk_apparent_size {
            Metric::ApparentBytes
        } else {
            Metric::Bytes
        }
    }

    fn disk_scan_options(&self) -> ScanOptions {
        ScanOptions {
            metric: self.disk_metric(),
            apparent: self.config.disk_apparent_size,
            include_hidden: self.config.disk_include_hidden,
            ..ScanOptions::default()
        }
    }

    /// Queue a scan of the current root on the FIFO scan worker.
    /// Scans are never cancelled by switching roots: each starts at
    /// once on its own thread, runs in parallel with other roots'
    /// scans, and caches its tree when it finishes. With `force`,
    /// any running scan of this root is cancelled and replaced;
    /// without it, an already running scan of this root makes the
    /// call a no-op.
    pub(super) fn start_disk_scan(&mut self, cx: &mut Context<Self>, force: bool) {
        let key = root_key(&self.disk.root);
        self.disk.refreshing.remove(&key);
        if force {
            let mut kept = std::collections::VecDeque::new();
            for pending in std::mem::take(&mut self.disk.pending_scans) {
                if pending.key == key {
                    pending.progress.cancel();
                } else {
                    kept.push_back(pending);
                }
            }
            self.disk.pending_scans = kept;
        } else if self
            .disk
            .pending_scans
            .iter()
            .any(|pending| pending.key == key)
        {
            cx.notify();
            return;
        }
        if !self.disk.scanning && !self.is_busy() {
            cancel::reset();
        }
        self.disk.scan_id = self.disk.scan_id.wrapping_add(1);
        let scan_id = self.disk.scan_id;
        let progress = Arc::new(ScanProgress::new());
        self.disk.pending_scans.push_back(PendingDiskScan {
            scan_id,
            root: self.disk.root.clone(),
            key,
            progress: progress.clone(),
        });
        self.disk.scanning = true;
        // Parallel: this scan starts now whatever else is running;
        // the walk inside self-limits its worker threads.
        super::workers::spawn_disk_scan(
            self.tx.clone(),
            super::workers::DiskScanJob {
                scan_id,
                root: self.disk.root.clone(),
                options: self.disk_scan_options(),
                progress,
            },
        );
        if self.busy.is_none() {
            self.busy = Some(format!("Scanning {}", self.disk.root.display()));
        }
        self.status = format!("Scanning {}...", self.disk.root.display());
        cx.notify();
    }

    /// Cancel one running disk scan (its queue popover remove
    /// button). The scan's late completion is dropped because it
    /// leaves the pending list here.
    pub(super) fn disk_cancel_scan(&mut self, scan_id: u64, cx: &mut Context<Self>) {
        let Some(position) = self
            .disk
            .pending_scans
            .iter()
            .position(|pending| pending.scan_id == scan_id)
        else {
            return;
        };
        if let Some(pending) = self.disk.pending_scans.remove(position) {
            pending.progress.cancel();
            self.push_log(format!(
                "Removed scan of {} from the queue.",
                pending.root.display()
            ));
        }
        self.disk.scanning = !self.disk.pending_scans.is_empty();
        if self.disk.pending_scans.is_empty()
            && self
                .busy
                .as_deref()
                .is_some_and(|label| label.starts_with("Scanning "))
        {
            self.busy = None;
        }
        cx.notify();
    }

    /// Stop every queued and running disk scan (the log Stop button
    /// while a disk scan is active). Their completions are dropped
    /// because the queue is cleared here.
    pub(super) fn disk_stop_scans(&mut self) {
        for pending in self.disk.pending_scans.drain(..) {
            pending.progress.cancel();
        }
        self.disk.scanning = false;
        if self
            .busy
            .as_deref()
            .is_some_and(|label| label.starts_with("Scanning "))
        {
            self.busy = None;
        }
    }

    /// Apply a finished disk scan (called from `drain`). Completions
    /// from superseded scans are dropped by id.
    pub(super) fn apply_disk_scan_done(
        &mut self,
        scan_id: u64,
        root: &PathBuf,
        result: Result<ScanOutcome, String>,
        cx: &mut Context<Self>,
    ) {
        // Only scans still on the queue can complete into state:
        // stopped-away and force-replaced scans were dequeued when
        // they were cancelled, so their late completions drop here.
        let Some(position) = self
            .disk
            .pending_scans
            .iter()
            .position(|pending| pending.scan_id == scan_id)
        else {
            return;
        };
        let Some(finished) = self.disk.pending_scans.remove(position) else {
            return;
        };
        let was_current = finished.key == root_key(&self.disk.root);
        self.disk.scanning = !self.disk.pending_scans.is_empty();
        if self.disk.pending_scans.is_empty()
            && self
                .busy
                .as_deref()
                .is_some_and(|label| label.starts_with("Scanning "))
        {
            self.busy = None;
        }
        match result {
            Err(error) if error == "stopped" => {
                if was_current {
                    let _stopped = std::mem::take(&mut self.stop_requested);
                    cancel::reset();
                    self.status = "Disk scan stopped.".to_string();
                    self.push_log("Disk scan stopped.".to_string());
                }
            }
            Err(error) => {
                self.log_error(format!("Disk scan of {} failed: {error}", root.display()));
                if was_current {
                    let _stopped = std::mem::take(&mut self.stop_requested);
                    cancel::reset();
                    self.status = "Disk scan failed.".to_string();
                }
            }
            Ok(outcome) if !was_current => {
                self.disk.shaped_lines.borrow_mut().clear();
                // A scan for a root the user has moved away from:
                // cache it for instant paint on return, and leave
                // the current view completely alone.
                let shared = Arc::new(outcome.tree);
                spawn_disk_cache_save(finished.key.clone(), shared.clone(), outcome.token);
                self.disk.cache.insert(
                    finished.key,
                    CachedDiskTree {
                        tree: shared,
                        view: Vec::new(),
                        selected: None,
                        token: outcome.token,
                        aggregates: outcome.aggregates,
                    },
                );
            }
            Ok(outcome) => {
                let ScanOutcome {
                    tree,
                    aggregates,
                    token,
                } = outcome;
                self.disk.root.clone_from(root);
                let new_tree = self.install_disk_tree(tree, aggregates, token, cx);
                spawn_disk_cache_save(finished.key, new_tree.clone(), token);
                let (files, bytes, errors) = self.disk.tree.as_ref().map_or((0, 0, 0), |tree| {
                    (tree.files(0), tree.allocated(0), tree.errors(0))
                });
                let links = self.disk.tree.as_ref().map_or(0, |tree| tree.links(0));
                let mut summary = format!(
                    "Disk scan of {}: {} files, {}, {} unreadable",
                    root.display(),
                    util::format_count(files as usize),
                    util::format_bytes(bytes),
                    util::format_count(errors as usize)
                );
                if links > 0 {
                    use std::fmt::Write as _;
                    let _ = write!(
                        summary,
                        ", {} links not followed",
                        util::format_count(links as usize)
                    );
                }
                summary.push('.');
                self.set_status_and_log(summary);
            }
        }
        cx.notify();
    }

    /// Apply a finished saved-snapshot load for `key`: show the
    /// snapshot at once and revalidate in the background only when it
    /// is stale; without a snapshot, start the scan instead. Results
    /// for a root the user already left are dropped.
    pub(super) fn apply_disk_cache_loaded(
        &mut self,
        key: &str,
        root: &PathBuf,
        outcome: Option<LoadedSnapshot>,
        cx: &mut Context<Self>,
    ) {
        self.disk.loading_cache.remove(key);
        if root_key(&self.disk.root) != key {
            cx.notify();
            return;
        }
        match outcome {
            Some(loaded) if self.disk.tree.is_none() => {
                let LoadedSnapshot {
                    tree,
                    aggregates,
                    token,
                    saved_at,
                } = loaded;
                self.disk.shaped_lines.borrow_mut().clear();
                self.disk.root.clone_from(root);
                let new_tree = Arc::new(tree);
                self.disk.tree = Some(new_tree.clone());
                self.disk.scanned = true;
                self.disk.token = token;
                self.disk.layout_generation = self.disk.layout_generation.wrapping_add(1);
                self.disk.reset_navigation();
                self.apply_disk_aggregates(aggregates);
                self.cache_disk_snapshot();
                self.refresh_disk_meter();
                // The saved tree is on screen now; check the change
                // journal and patch or rescan in the background.
                self.start_disk_refresh(new_tree, token, Some(saved_at));
            }
            Some(_) => {}
            None => {
                if self.disk.tree.is_none() && !self.disk.has_pending_for_current() {
                    self.start_disk_scan(cx, false);
                }
            }
        }
        self.schedule_disk_search(cx);
        cx.notify();
    }

    /// Apply the result of checking a session-cached tree against the
    /// change journal: keep it when current, swap in the patched tree
    /// when paths changed, or fall back to a full scan.
    pub(super) fn apply_disk_refresh_done(
        &mut self,
        key: &str,
        root: &std::path::Path,
        request: u64,
        outcome: DiskRefreshOutcome,
        cx: &mut Context<Self>,
    ) {
        if self.disk.refreshing.get(key) != Some(&request) {
            cx.notify();
            return;
        }
        self.disk.refreshing.remove(key);
        if root_key(&self.disk.root) != key {
            cx.notify();
            return;
        }
        match outcome {
            DiskRefreshOutcome::UpToDate { token } => {
                if self.disk.tree.is_some() {
                    self.disk.token = token;
                    if let Some(entry) = self.disk.cache.get_mut(key) {
                        entry.token = token;
                    }
                }
            }
            DiskRefreshOutcome::Patched {
                tree,
                aggregates,
                token,
                changes,
            } => {
                let new_tree = self.install_disk_tree(tree, aggregates, Some(token), cx);
                spawn_disk_cache_save(key.to_string(), new_tree, Some(token));
                let message = format!(
                    "Disk usage of {} updated: {} {} applied.",
                    root.display(),
                    util::format_count(changes),
                    if changes == 1 { "change" } else { "changes" }
                );
                self.push_log(message.clone());
                self.status = message;
            }
            DiskRefreshOutcome::Rescan => {
                self.start_disk_scan(cx, false);
            }
        }
        cx.notify();
    }

    /// Replace the shown tree (scan, journal patch, or rescan) while
    /// carrying view, selection and marks across by path: node ids are
    /// per-tree, paths are not.
    fn install_disk_tree(
        &mut self,
        tree: DiskTree,
        aggregates: DiskAggregates,
        token: Option<ChangeToken>,
        cx: &mut Context<Self>,
    ) -> Arc<DiskTree> {
        self.disk.shaped_lines.borrow_mut().clear();
        let previous = self.disk.tree.clone();
        let saved = previous.as_ref().map(|old| {
            let view_path = old.resolve(&self.disk.view).map(|id| old.path_of(id));
            let selected_path = self
                .disk
                .selected
                .filter(|&id| (id as usize) < old.len())
                .map(|id| old.path_of(id));
            let marked_paths: Vec<PathBuf> = self
                .disk
                .marked
                .iter()
                .filter(|&&id| (id as usize) < old.len())
                .map(|&id| old.path_of(id))
                .collect();
            (view_path, selected_path, marked_paths)
        });
        let new_tree = Arc::new(tree);
        self.disk.tree = Some(new_tree.clone());
        self.disk.scanned = true;
        self.disk.token = token;
        self.disk.layout_generation = self.disk.layout_generation.wrapping_add(1);
        self.disk.reset_navigation();
        if let Some((view_path, selected_path, marked_paths)) = saved {
            if let Some(view_path) = view_path
                && let Some(view_node) = new_tree.resolve_path(&view_path)
            {
                self.disk.view = new_tree.crumbs_of(view_node);
                self.disk.history = vec![self.disk.view.clone()];
                self.disk.history_index = 0;
            }
            self.disk.selected = selected_path
                .as_ref()
                .and_then(|path| new_tree.resolve_path(path));
            self.disk.marked = marked_paths
                .iter()
                .filter_map(|path| new_tree.resolve_path(path))
                .collect();
        }
        self.apply_disk_aggregates(aggregates);
        self.cache_disk_snapshot();
        self.refresh_disk_meter();
        self.schedule_disk_search(cx);
        new_tree
    }

    /// Recompute the legend for the folder currently shown: category and
    /// age totals are split across that folder's direct children, and the
    /// Recyclable row counts reclaimable bytes inside it. A legend filter
    /// with no bytes in the new view is cleared instead of leaving the
    /// canvas dimmed by a missing category.
    pub(super) fn refresh_disk_legend(&mut self) {
        self.disk.legend_reclaim_request = self.disk.legend_reclaim_request.wrapping_add(1);
        let Some(tree) = self.disk.tree.clone() else {
            self.disk.category_totals.clear();
            self.disk.age_totals.clear();
            self.disk.reclaimable_bytes = 0;
            return;
        };
        let view_root = tree.resolve(&self.disk.view).unwrap_or(0);
        let now = util::now_secs() as i64;
        let category_totals = category_totals_from(&tree, view_root);
        let age_totals = age_totals_from(&tree, view_root, now);
        let category_gone = self
            .disk
            .category_filter
            .is_some_and(|category| !category_totals.iter().any(|(entry, _)| *entry == category));
        self.disk.category_totals = category_totals;
        self.disk.age_totals = age_totals;
        if category_gone {
            self.disk.category_filter = None;
        }
        if view_root == 0 {
            let reclaimable_bytes = self.disk.root_reclaimable_bytes;
            self.disk.reclaimable_bytes = reclaimable_bytes;
            if self.disk.reclaim_only && reclaimable_bytes == 0 {
                self.disk.reclaim_only = false;
            }
            return;
        }
        // Small views are cheap to walk directly. Large drilled subtrees
        // (millions of entries) walk on a worker so navigation and drill
        // clicks never freeze the UI thread; the result replaces the row
        // when it arrives if the view is still current.
        if tree.dirs(view_root) <= 2_000 {
            let reclaimable_bytes = reclaimable_total_from(&tree, view_root);
            self.disk.reclaimable_bytes = reclaimable_bytes;
            if self.disk.reclaim_only && reclaimable_bytes == 0 {
                self.disk.reclaim_only = false;
            }
            return;
        }
        self.disk.reclaimable_bytes = 0;
        let request = self.disk.legend_reclaim_request;
        let tree_ptr = Arc::as_ptr(&tree) as usize;
        let tree_len = tree.len();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let bytes = reclaimable_total_from(&tree, view_root);
            let _ = tx.send(AppMsg::DiskLegendReclaim {
                request,
                tree_ptr,
                tree_len,
                bytes,
            });
        });
    }

    /// Apply a background reclaimable-total walk when it still belongs to
    /// the current tree and view.
    pub(super) fn apply_disk_legend_reclaim(
        &mut self,
        request: u64,
        tree_ptr: usize,
        tree_len: usize,
        bytes: u64,
        cx: &mut Context<Self>,
    ) {
        if request != self.disk.legend_reclaim_request {
            return;
        }
        let Some(tree) = self.disk.tree.as_ref() else {
            return;
        };
        if Arc::as_ptr(tree) as usize != tree_ptr || tree.len() != tree_len {
            return;
        }
        self.disk.reclaimable_bytes = bytes;
        if self.disk.reclaim_only && bytes == 0 {
            self.disk.reclaim_only = false;
        }
        cx.notify();
    }

    /// Install worker-computed aggregates: root findings and the root
    /// reclaimable total, then refresh the legend for the active view.
    pub(super) fn apply_disk_aggregates(&mut self, aggregates: DiskAggregates) {
        self.disk.findings = aggregates.findings;
        self.disk.root_reclaimable_bytes = aggregates.reclaimable_bytes;
        self.refresh_disk_legend();
    }

    /// Re-project the loaded tree after a metric/apparent/hidden
    /// toggle. Metric and apparent toggles only change which ready-made
    /// totals the view reads (both are always computed), so they never
    /// touch the tree. A hidden toggle changes totals: it runs on a
    /// worker thread so neither the totals walk nor a possible copy of
    /// a shared tree can block the UI thread. Child order is never
    /// re-sorted on toggle: the layout sorts by metric value itself,
    /// the pane sorts its top-5 locally, and stable order keeps view
    /// crumbs valid.
    pub(super) fn reproject_disk(&mut self, cx: &mut Context<Self>) {
        let metric = self.disk_metric();
        let apparent = self.config.disk_apparent_size;
        let include_hidden = self.config.disk_include_hidden;
        if self.disk.reproject_pending == Some(include_hidden) {
            cx.notify();
            return;
        }
        let Some(tree) = self.disk.tree.clone() else {
            self.disk.reproject_request = self.disk.reproject_request.wrapping_add(1);
            self.disk.reproject_pending = None;
            cx.notify();
            return;
        };
        if tree.include_hidden() == include_hidden {
            // Desired state matches the tree: drop any older pending
            // toggle that would move it away again.
            self.disk.reproject_request = self.disk.reproject_request.wrapping_add(1);
            self.disk.reproject_pending = None;
            cx.notify();
            return;
        }
        self.disk.reproject_request = self.disk.reproject_request.wrapping_add(1);
        let request = self.disk.reproject_request;
        self.disk.reproject_pending = Some(include_hidden);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut owned = Arc::unwrap_or_clone(tree);
            owned.reproject_totals(metric, apparent, include_hidden);
            let aggregates = aggregates(&owned);
            let _ = tx.send(AppMsg::DiskReprojectDone {
                request,
                include_hidden,
                tree: owned,
                aggregates,
            });
        });
        cx.notify();
    }

    /// Apply a finished hidden-toggle reprojection when it still belongs
    /// to the current tree and desired setting.
    pub(super) fn apply_disk_reproject_done(
        &mut self,
        request: u64,
        include_hidden: bool,
        tree: DiskTree,
        aggregates: DiskAggregates,
        cx: &mut Context<Self>,
    ) {
        if request != self.disk.reproject_request {
            return;
        }
        self.disk.reproject_pending = None;
        if include_hidden != self.config.disk_include_hidden || self.disk.tree.is_none() {
            if self.disk.tree.is_some() {
                self.reproject_disk(cx);
            }
            return;
        }
        self.disk.tree = Some(Arc::new(tree));
        // Totals changed: layout cache and shaped size lines key on the
        // generation, so this also forces one relayout and one reshaping
        // pass, after which both are cached.
        self.disk.layout_generation = self.disk.layout_generation.wrapping_add(1);
        self.apply_disk_aggregates(aggregates);
        self.cache_disk_snapshot();
        if self.disk_search_active() {
            self.schedule_disk_search(cx);
        }
        cx.notify();
    }

    /// Open the review modal for the current marks.
    pub(super) fn open_disk_review(&mut self, cx: &mut Context<Self>) {
        let Some(tree) = self.disk.tree.clone() else {
            return;
        };
        if self.disk.marked.is_empty() {
            return;
        }
        let root = self.disk.root.clone();
        let mut items: Vec<DiskReviewItem> = self
            .disk
            .marked
            .iter()
            .map(|&id| {
                let path = tree.path_of(id);
                DiskReviewItem {
                    blocked: refuse_reason(&path, &root),
                    bytes: tree.allocated(id),
                    path,
                }
            })
            .collect();
        items.sort_by(|a, b| a.path.cmp(&b.path));
        self.modal = Some(Modal::DiskUsageReview {
            items,
            permanent: false,
        });
        cx.notify();
    }
}

/// Save a finished scan to the persistent cache on a background
/// thread. Best effort: a failed cache write never affects the view.
fn spawn_disk_cache_save(key: String, tree: Arc<DiskTree>, token: Option<ChangeToken>) {
    std::thread::spawn(move || {
        let _ = cache::save_tree(&key, &tree, token);
    });
}

/// Legend toggle rule: clicking the active category clears the
/// filter, clicking another category isolates that one.
pub(super) fn toggled_category_filter(
    current: Option<Category>,
    clicked: Category,
) -> Option<Category> {
    if current == Some(clicked) {
        None
    } else {
        Some(clicked)
    }
}

/// Toggle `node` in a mark set (topmost-only invariant). Pure so the
/// absorb rules are testable without the app.
pub(super) fn toggle_mark(marked: &mut BTreeSet<u32>, tree: &DiskTree, node: u32) {
    if marked.contains(&node) {
        marked.remove(&node);
        return;
    }
    // Inside a marked folder: cannot mark separately.
    let mut current = tree.parent(node);
    while let Some(parent) = current {
        if marked.contains(&parent) {
            return;
        }
        current = tree.parent(parent);
    }
    // Absorb marks inside this node.
    marked.retain(|&id| !tree.is_ancestor_of(node, id) || id == node);
    marked.insert(node);
}

#[cfg(test)]
mod tests {
    use super::*;
    use pergo_core::cleanup::disk_usage::scan::{ScanProgress, scan};
    use std::path::Path;

    #[test]
    fn root_key_folds_case_and_trailing_separator() {
        use std::path::Path;
        assert_eq!(
            root_key(Path::new(r"C:\Users\Dan")),
            root_key(Path::new(r"c:\users\dan\"))
        );
        assert_ne!(
            root_key(Path::new(r"C:\Users\Dan")),
            root_key(Path::new(r"C:\Users\Other"))
        );
    }

    #[test]
    fn legend_toggle_isolates_then_clears() {
        assert_eq!(
            toggled_category_filter(None, Category::Cache),
            Some(Category::Cache)
        );
        assert_eq!(
            toggled_category_filter(Some(Category::Cache), Category::Code),
            Some(Category::Code)
        );
        assert_eq!(
            toggled_category_filter(Some(Category::Cache), Category::Cache),
            None
        );
    }

    #[test]
    fn marking_a_folder_absorbs_marks_inside_it() {
        let root = Path::new("target")
            .join("test-disk-marks")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(root.join("a/b"));
        let _ = std::fs::write(root.join("a/b/file.bin"), vec![b'x'; 100]);
        let tree = scan(
            &root,
            &ScanOptions::default(),
            &Arc::new(ScanProgress::new()),
        )
        .unwrap_or_else(|error| panic!("scan: {error}"));
        let find = |suffix: &str| {
            (0..tree.len() as u32)
                .find(|&id| tree.path_of(id).ends_with(suffix))
                .unwrap_or_else(|| panic!("no {suffix}"))
        };
        let folder_a = find("a");
        let folder_b = find("a/b");
        let mut marked = BTreeSet::new();
        toggle_mark(&mut marked, &tree, folder_b);
        assert!(marked.contains(&folder_b));
        toggle_mark(&mut marked, &tree, folder_a);
        assert!(marked.contains(&folder_a) && !marked.contains(&folder_b));
        // Inside a marked folder: no separate mark.
        toggle_mark(&mut marked, &tree, folder_b);
        assert!(!marked.contains(&folder_b));
        // Unmark.
        toggle_mark(&mut marked, &tree, folder_a);
        assert!(marked.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
