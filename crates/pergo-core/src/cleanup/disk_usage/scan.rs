//! Parallel directory walk that builds a [`DiskTree`].
//!
//! A rayon scope drives the walk: one task per directory lists it,
//! appends all of its entries as one contiguous batch of nodes under
//! the tree lock, then spawns one task per subdirectory. Rayon's
//! work-stealing evens out uneven trees (one huge cache folder beside
//! thousands of small ones) better than a shared FIFO queue. The
//! scope ends only when every spawned task has run, which is when the
//! walk is done. Cancellation is cooperative: the global job flag and
//! the per-scan flag are checked between directories, and a cancelled
//! scan discards its tree.
//!
//! Links and cloud-only directories are recorded but not descended
//! into (unless links are followed, with a visited set against loops).
//! Hardlink identities are collected during the walk and resolved in
//! one sort afterwards, so workers never contend on a set per file.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::tree::{
    DiskTree, FLAG_CLOUD_SKIPPED, FLAG_DEDUPED, FLAG_ERROR, FLAG_HIDDEN, Metric, NodeKind,
};
use super::winlist::{RawEntry, RawKind, list_dir, volume_serial};
use crate::base::cancel;

/// How a scan measures and projects the tree.
#[derive(Clone, Copy, Debug)]
pub struct ScanOptions {
    /// Descend into links (off by default).
    pub follow_links: bool,
    /// Count hidden entries in totals (on by default: `AppData` is
    /// hidden on Windows and is usually the point of the scan).
    pub include_hidden: bool,
    /// Rank nodes by this metric in the initial projection.
    pub metric: Metric,
    /// Project apparent lengths instead of allocated bytes.
    pub apparent: bool,
    /// Worker count; `None` uses up to available parallelism (cap 8).
    pub threads: Option<usize>,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            follow_links: false,
            include_hidden: true,
            metric: Metric::Bytes,
            apparent: false,
            threads: None,
        }
    }
}

/// Named top-level buckets kept for the live preview mosaic.
const PREVIEW_CAP: usize = 128;

/// Measured-so-far totals for one top-level child of the scan root,
/// for the provisional preview mosaic shown while the walk runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewBucket {
    /// Top-level folder name (empty for files in the root itself).
    pub name: String,
    pub allocated: u64,
    pub apparent: u64,
    pub files: u64,
}

#[derive(Debug, Default)]
struct PreviewState {
    entries: Vec<PreviewBucket>,
    index: std::collections::HashMap<String, usize>,
    overflow_keys: HashSet<String>,
    overflow_allocated: u64,
    overflow_apparent: u64,
    overflow_files: u64,
}

impl PreviewState {
    fn add(&mut self, key: &str, allocated: u64, apparent: u64, files: u64) {
        if let Some(&slot) = self.index.get(key) {
            let entry = &mut self.entries[slot];
            entry.allocated += allocated;
            entry.apparent += apparent;
            entry.files += files;
            return;
        }
        if self.entries.len() < PREVIEW_CAP {
            self.index.insert(key.to_string(), self.entries.len());
            self.entries.push(PreviewBucket {
                name: key.to_string(),
                allocated,
                apparent,
                files,
            });
            return;
        }
        self.overflow_keys.insert(key.to_string());
        self.overflow_allocated += allocated;
        self.overflow_apparent += apparent;
        self.overflow_files += files;
    }

    fn snapshot(&self) -> Vec<PreviewBucket> {
        let mut out = self.entries.clone();
        if self.overflow_files > 0 || self.overflow_allocated > 0 {
            let count = self.overflow_keys.len();
            out.push(PreviewBucket {
                name: if count == 1 {
                    "Other folder".to_string()
                } else {
                    format!("Other {count} folders")
                },
                allocated: self.overflow_allocated,
                apparent: self.overflow_apparent,
                files: self.overflow_files,
            });
        }
        out
    }
}

/// Live counters for one scan, readable from the UI thread while the
/// walk runs. Scalars are atomic; preview buckets sit behind one
/// mutex touched once per listed directory.
#[derive(Debug, Default)]
pub struct ScanProgress {
    files: AtomicU64,
    dirs: AtomicU64,
    allocated: AtomicU64,
    apparent: AtomicU64,
    errors: AtomicU64,
    links_skipped: AtomicU64,
    cancelled: AtomicBool,
    preview: Mutex<PreviewState>,
}

/// Point-in-time view of [`ScanProgress`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanSnapshot {
    pub files: u64,
    pub dirs: u64,
    pub allocated: u64,
    pub apparent: u64,
    pub errors: u64,
    pub links_skipped: u64,
    /// Whether a stop was requested for this scan or the current job.
    pub cancelled: bool,
    /// Top-level preview buckets measured so far (largest first is
    /// the caller's sort; insertion order is discovery order).
    pub preview: Vec<PreviewBucket>,
}

impl ScanProgress {
    /// A fresh progress handle with zeroed counters.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ask this scan to stop at the next directory boundary.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Whether this scan should stop: its own flag, or the shared job
    /// cancel flag the log Stop button sets.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst) || cancel::is_cancelled()
    }

    /// Batch-add whole-scan counters (the MFT path reports per chunk).
    pub(super) fn add_counts(&self, files: u64, dirs: u64, allocated: u64, apparent: u64) {
        self.files.fetch_add(files, Ordering::Relaxed);
        self.dirs.fetch_add(dirs, Ordering::Relaxed);
        self.allocated.fetch_add(allocated, Ordering::Relaxed);
        self.apparent.fetch_add(apparent, Ordering::Relaxed);
    }

    /// Clear every counter and the preview buckets. Used when a
    /// failed MFT attempt falls back to the walk, so stale partial
    /// counts never leak into the walk's totals.
    pub(super) fn reset(&self) {
        self.files.store(0, Ordering::Relaxed);
        self.dirs.store(0, Ordering::Relaxed);
        self.allocated.store(0, Ordering::Relaxed);
        self.apparent.store(0, Ordering::Relaxed);
        self.errors.store(0, Ordering::Relaxed);
        self.links_skipped.store(0, Ordering::Relaxed);
        self.cancelled.store(false, Ordering::SeqCst);
        *lock(&self.preview) = PreviewState::default();
    }

    /// Add one listed directory's direct-file totals to its top-level
    /// preview bucket. Called by workers once per directory.
    pub fn add_preview(&self, key: &str, allocated: u64, apparent: u64, files: u64) {
        if allocated == 0 && apparent == 0 && files == 0 {
            return;
        }
        lock(&self.preview).add(key, allocated, apparent, files);
    }

    /// Current counter values, including the preview buckets.
    pub fn snapshot(&self) -> ScanSnapshot {
        ScanSnapshot {
            files: self.files.load(Ordering::Relaxed),
            dirs: self.dirs.load(Ordering::Relaxed),
            allocated: self.allocated.load(Ordering::Relaxed),
            apparent: self.apparent.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
            links_skipped: self.links_skipped.load(Ordering::Relaxed),
            cancelled: self.is_cancelled(),
            preview: lock(&self.preview).snapshot(),
        }
    }
}

/// One hardlink identity sighting: `(volume serial, file id, node)`.
type IdentityRecord = (u64, u128, u32);

struct Shared {
    identities: Mutex<Vec<IdentityRecord>>,
    visited_dirs: Mutex<HashSet<(u64, u128)>>,
    root_failed: AtomicBool,
}

thread_local! {
    /// Listing scratch reused across directories on this worker. The
    /// walk takes it out per directory and puts it back when done, so
    /// entry capacity survives without allocating per folder.
    static ENTRIES: std::cell::RefCell<Vec<RawEntry>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn take_entries() -> Vec<RawEntry> {
    ENTRIES.with(|cell| std::mem::take(&mut *cell.borrow_mut()))
}

fn put_entries(entries: Vec<RawEntry>) {
    ENTRIES.with(|cell| {
        if let Ok(mut slot) = cell.try_borrow_mut() {
            *slot = entries;
        }
    });
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Scan `root` into a classified [`DiskTree`], reporting progress
/// through `progress`. Returns `Err("stopped")` when cancelled; a
/// partial tree is discarded in that case.
pub fn scan(
    root: &Path,
    options: &ScanOptions,
    progress: &Arc<ScanProgress>,
) -> Result<DiskTree, String> {
    let meta = std::fs::metadata(root)
        .map_err(|error| format!("could not read {}: {error}", root.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a folder", root.display()));
    }
    // Whole-drive NTFS roots scan from the Master File Table when
    // elevated; everything else (and every MFT failure) walks.
    if !options.follow_links {
        match super::mft::try_scan_drive(root, options, progress) {
            Ok(Some(tree)) => return Ok(tree),
            Ok(None) => {}
            Err(_error) => {
                if progress.is_cancelled() {
                    return Err("stopped".to_string());
                }
                progress.reset();
            }
        }
    }
    let workers = options
        .threads
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map_or(1, std::num::NonZero::get)
                .min(8)
        })
        .max(1);

    let shared = Shared {
        identities: Mutex::new(Vec::new()),
        visited_dirs: Mutex::new(HashSet::new()),
        root_failed: AtomicBool::new(false),
    };
    let tree = Mutex::new(DiskTree::new(root.to_path_buf()));
    // One volume query for the whole walk: identities are tagged with
    // the root volume, which every directory on it shares. (Followed
    // links are the exception; their identities may carry the root
    // volume's tag, which can only under-deduplicate, never merge
    // different files on the same volume.)
    let root_volume = volume_serial(root);

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .build()
        .map_err(|error| format!("could not start scan workers: {error}"))?;
    pool.scope(|scope| {
        spawn_dir(
            scope,
            &shared,
            &tree,
            options,
            progress,
            root,
            root_volume,
            0,
            root.to_path_buf(),
        );
    });

    if progress.is_cancelled() {
        return Err("stopped".to_string());
    }
    if shared.root_failed.load(Ordering::SeqCst) {
        return Err(format!(
            "could not read {}: permission denied",
            root.display()
        ));
    }

    let mut tree = tree
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    dedupe_hardlinks(&shared, &mut tree);
    tree.reproject(options.metric, options.apparent, options.include_hidden);
    super::classify::classify(&mut tree);
    Ok(tree)
}

/// Result of a scan plus the view facts the UI needs, ready to apply
/// on the UI thread: the computed aggregates and the volume change
/// token taken before the walk.
#[derive(Debug)]
pub struct ScanOutcome {
    /// The scanned tree, totals and classes already built.
    pub tree: DiskTree,
    /// Findings, legend totals and reclaimable bytes.
    pub aggregates: super::classify::DiskAggregates,
    /// Volume change token captured before the walk started.
    pub token: Option<super::usn::ChangeToken>,
}

/// Scan `root` and compute its aggregates on the calling (worker)
/// thread. The change token is captured before the walk, so a change
/// made while the scan runs still invalidates the snapshot later.
pub fn scan_outcome(
    root: &Path,
    options: &ScanOptions,
    progress: &Arc<ScanProgress>,
) -> Result<ScanOutcome, String> {
    let token = super::usn::volume_token(root);
    let tree = scan(root, options, progress)?;
    let aggregates = super::classify::aggregates(&tree);
    Ok(ScanOutcome {
        tree,
        aggregates,
        token,
    })
}

/// Build a provisional tree from a mid-scan snapshot's preview
/// buckets, largest first. Buckets become root children sized by the
/// requested byte measure, classified like real top-level folders so
/// colours match the finished view. Returns `None` until anything has
/// been measured. The preview is display-only: it is never stored as
/// the scan result.
pub fn preview_tree(root: &Path, snapshot: &ScanSnapshot, apparent: bool) -> Option<DiskTree> {
    let mut buckets: Vec<(&PreviewBucket, u64)> = snapshot
        .preview
        .iter()
        .map(|bucket| {
            (
                bucket,
                if apparent {
                    bucket.apparent
                } else {
                    bucket.allocated
                },
            )
        })
        .filter(|(_, value)| *value > 0)
        .collect();
    if buckets.is_empty() {
        return None;
    }
    buckets.sort_by_key(|(_, value)| std::cmp::Reverse(*value));
    let root_label = root.file_name().map_or_else(
        || root.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let mut tree = DiskTree::new(root.to_path_buf());
    for (bucket, value) in &buckets {
        let label = if bucket.name.is_empty() {
            root_label.clone()
        } else {
            bucket.name.clone()
        };
        let id = tree.push_named(&label, NodeKind::File, 0);
        if let Some(node) = tree.node_mut(id) {
            node.own_allocated = *value;
            node.own_apparent = *value;
        }
        tree.push_order(id);
    }
    let count = u32::try_from(buckets.len()).unwrap_or(u32::MAX);
    if let Some(root_node) = tree.node_mut(0) {
        root_node.first_child = 0;
        root_node.child_count = count;
    }
    tree.reproject(Metric::Bytes, apparent, true);
    super::classify::classify(&mut tree);
    Some(tree)
}

/// Spawn the task that lists one directory and, in turn, one task
/// per subdirectory it finds. The rayon scope runs until the spawn
/// tree is exhausted, which replaces the old pending-counter queue.
#[allow(clippy::too_many_arguments)]
fn spawn_dir<'scope>(
    scope: &rayon::Scope<'scope>,
    shared: &'scope Shared,
    tree: &'scope Mutex<DiskTree>,
    options: &'scope ScanOptions,
    progress: &'scope Arc<ScanProgress>,
    root: &'scope Path,
    root_volume: u64,
    node_id: u32,
    path: PathBuf,
) {
    scope.spawn(move |scope| {
        if progress.is_cancelled() {
            return;
        }
        let queued = process_dir(
            shared,
            tree,
            options,
            progress,
            root,
            root_volume,
            node_id,
            &path,
        );
        for (child_id, child_path) in queued {
            spawn_dir(
                scope,
                shared,
                tree,
                options,
                progress,
                root,
                root_volume,
                child_id,
                child_path,
            );
        }
    });
}

/// List one directory, append its entries as one batch of nodes, and
/// return the subdirectories to spawn next: plain subdirectories,
/// plus followed links naming a not-yet-visited directory.
#[allow(clippy::too_many_arguments)]
fn process_dir(
    shared: &Shared,
    tree: &Mutex<DiskTree>,
    options: &ScanOptions,
    progress: &Arc<ScanProgress>,
    root: &Path,
    root_volume: u64,
    node_id: u32,
    path: &Path,
) -> Vec<(u32, PathBuf)> {
    let mut entries = take_entries();
    let queued = process_dir_inner(
        shared,
        tree,
        options,
        progress,
        root,
        root_volume,
        node_id,
        path,
        &mut entries,
    );
    put_entries(entries);
    queued
}

#[allow(clippy::too_many_arguments)]
fn process_dir_inner(
    shared: &Shared,
    tree: &Mutex<DiskTree>,
    options: &ScanOptions,
    progress: &Arc<ScanProgress>,
    root: &Path,
    root_volume: u64,
    node_id: u32,
    path: &Path,
    entries: &mut Vec<RawEntry>,
) -> Vec<(u32, PathBuf)> {
    let Ok(_volume) = list_dir(path, root_volume, entries) else {
        progress.errors.fetch_add(1, Ordering::Relaxed);
        if node_id == 0 {
            shared.root_failed.store(true, Ordering::SeqCst);
        }
        let mut guard = lock(tree);
        if let Some(node) = guard.node_mut(node_id) {
            node.flags |= FLAG_ERROR;
        }
        return Vec::new();
    };

    // Live preview tally and batched progress: this directory's
    // direct files belong to its top-level bucket (first component
    // below the scan root). Counters move once per directory, not
    // once per file.
    let (mut bucket_allocated, mut bucket_apparent, mut bucket_files, mut bucket_links) =
        (0u64, 0u64, 0u64, 0u64);
    for entry in entries.iter() {
        match entry.kind {
            RawKind::File => {
                bucket_allocated += entry.allocated;
                bucket_apparent += entry.apparent;
                bucket_files += 1;
            }
            RawKind::Link => bucket_links += 1,
            RawKind::Directory | RawKind::Other => {}
        }
    }
    progress.files.fetch_add(bucket_files, Ordering::Relaxed);
    progress
        .allocated
        .fetch_add(bucket_allocated, Ordering::Relaxed);
    progress
        .apparent
        .fetch_add(bucket_apparent, Ordering::Relaxed);
    progress
        .links_skipped
        .fetch_add(bucket_links, Ordering::Relaxed);
    if bucket_files > 0 || bucket_allocated > 0 || bucket_apparent > 0 {
        let key = path
            .strip_prefix(root)
            .ok()
            .and_then(|relative| relative.components().next());
        match key {
            Some(component) => match component.as_os_str().to_str() {
                Some(name) => {
                    progress.add_preview(name, bucket_allocated, bucket_apparent, bucket_files);
                }
                None => progress.add_preview(
                    &component.as_os_str().to_string_lossy(),
                    bucket_allocated,
                    bucket_apparent,
                    bucket_files,
                ),
            },
            None => progress.add_preview("", bucket_allocated, bucket_apparent, bucket_files),
        }
    }

    let mut subdirs: Vec<(u32, PathBuf)> = Vec::new();
    let mut follow_candidates = Vec::new();
    let mut identities: Vec<IdentityRecord> = Vec::new();

    {
        let mut guard = lock(tree);
        let first_child = guard.order_len() as u32;
        // Drain by value: each name's bytes move into the tree's
        // names arena, and the entries capacity stays for the next folder.
        for entry in entries.drain(..) {
            let kind = match entry.kind {
                RawKind::Directory => NodeKind::Directory,
                RawKind::File => NodeKind::File,
                RawKind::Link => NodeKind::Link,
                RawKind::Other => NodeKind::Other,
            };
            // A child path is only needed where the walk descends.
            let needs_path = (entry.kind == RawKind::Directory && !entry.cloud_skipped)
                || (options.follow_links && entry.kind == RawKind::Link);
            let child_path = if needs_path {
                path.join(&entry.name)
            } else {
                PathBuf::new()
            };
            let child_id = guard.push_named(&entry.name, kind, node_id);
            if let Some(node) = guard.node_mut(child_id) {
                node.own_allocated = entry.allocated;
                node.own_apparent = entry.apparent;
                node.mtime = entry.mtime;
                if entry.hidden {
                    node.flags |= FLAG_HIDDEN;
                }
                if entry.cloud_skipped {
                    node.flags |= FLAG_CLOUD_SKIPPED;
                }
            }
            guard.push_order(child_id);
            match entry.kind {
                RawKind::Directory if !entry.cloud_skipped => {
                    subdirs.push((child_id, child_path));
                }
                RawKind::Link if options.follow_links => {
                    follow_candidates.push((child_id, child_path, entry.identity));
                }
                RawKind::File => {
                    if let Some((volume, file_id)) = entry.identity {
                        identities.push((volume, file_id, child_id));
                    }
                }
                RawKind::Link | RawKind::Directory | RawKind::Other => {}
            }
        }
        let child_count = (guard.order_len() - first_child as usize) as u32;
        if let Some(parent) = guard.node_mut(node_id) {
            parent.first_child = first_child;
            parent.child_count = child_count;
        }
    }

    if !identities.is_empty() {
        lock(&shared.identities).extend(identities);
    }
    progress.dirs.fetch_add(1, Ordering::Relaxed);

    // Directories to spawn from this listing: plain subdirectories
    // straight away, followed links only when they name a directory
    // that has not been visited yet.
    let mut queued: Vec<(u32, PathBuf)> = subdirs;
    if options.follow_links {
        for (id, link_path, identity) in follow_candidates {
            let names_dir = std::fs::metadata(&link_path).is_ok_and(|meta| meta.is_dir());
            if !names_dir {
                continue;
            }
            if let Some(key) = identity {
                let mut visited = lock(&shared.visited_dirs);
                if !visited.insert(key) {
                    continue;
                }
            }
            // The child node id stays the link node; descending into
            // it lists the target under the link's own tree position.
            queued.push((id, link_path));
        }
    }
    queued
}

/// Mark every hardlink name after the first (in identity order) as
/// deduplicated, so aggregates count its bytes once.
fn dedupe_hardlinks(shared: &Shared, tree: &mut DiskTree) {
    let mut identities = std::mem::take(&mut *lock(&shared.identities));
    if identities.len() < 2 {
        return;
    }
    identities.sort_unstable();
    let mut previous: Option<(u64, u128)> = None;
    for (volume, file_id, node_id) in identities {
        let key = (volume, file_id);
        if previous == Some(key) {
            if let Some(node) = tree.node_mut(node_id) {
                node.flags |= FLAG_DEDUPED;
            }
        } else {
            previous = Some(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn fixture_root(name: &str) -> PathBuf {
        let root = Path::new("target")
            .join("test-disk-scan")
            .join(name)
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(&root);
        root
    }

    #[test]
    fn hardlink_bytes_count_once() {
        let root = fixture_root("hardlink");
        let original = root.join("one.bin");
        let subdir = root.join("sub");
        let _ = std::fs::create_dir_all(&subdir);
        if std::fs::write(&original, vec![b'x'; 8192]).is_err() {
            return;
        }
        if std::fs::hard_link(&original, subdir.join("two.bin")).is_err() {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let options = ScanOptions {
            metric: Metric::ApparentBytes,
            ..ScanOptions::default()
        };
        let tree = scan(&root, &options, &Arc::new(ScanProgress::new()))
            .unwrap_or_else(|error| panic!("scan: {error}"));
        assert_eq!(
            tree.apparent_bytes(0),
            8192,
            "hardlinked file counted once, tree len {}",
            tree.len()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hidden_entries_toggle_without_rescan() {
        let root = fixture_root("hidden");
        let _ = std::fs::write(root.join("visible.bin"), vec![b'x'; 5000]);
        let _ = std::fs::write(root.join(".hidden.bin"), vec![b'x'; 7000]);
        let options = ScanOptions {
            metric: Metric::ApparentBytes,
            ..ScanOptions::default()
        };
        let mut tree = scan(&root, &options, &Arc::new(ScanProgress::new()))
            .unwrap_or_else(|error| panic!("scan: {error}"));
        assert_eq!(tree.apparent_bytes(0), 12_000);
        tree.reproject(Metric::ApparentBytes, false, false);
        assert_eq!(tree.apparent_bytes(0), 5_000);
        tree.reproject(Metric::ApparentBytes, false, true);
        assert_eq!(tree.apparent_bytes(0), 12_000);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn preview_buckets_tally_top_level_folders() {
        let root = fixture_root("preview");
        let _ = std::fs::create_dir_all(root.join("alpha/nested"));
        let _ = std::fs::create_dir_all(root.join("beta"));
        let _ = std::fs::write(root.join("alpha/big.bin"), vec![b'x'; 8192]);
        let _ = std::fs::write(root.join("alpha/nested/deep.bin"), vec![b'x'; 4096]);
        let _ = std::fs::write(root.join("beta/small.bin"), vec![b'x'; 2048]);
        let _ = std::fs::write(root.join("loose.bin"), vec![b'x'; 1024]);
        let progress = Arc::new(ScanProgress::new());
        let _tree = scan(&root, &ScanOptions::default(), &progress)
            .unwrap_or_else(|error| panic!("scan: {error}"));
        let snapshot = progress.snapshot();
        let find = |name: &str| {
            snapshot
                .preview
                .iter()
                .find(|bucket| bucket.name == name)
                .unwrap_or_else(|| panic!("no bucket {name:?} in {:?}", snapshot.preview))
        };
        assert_eq!(find("alpha").apparent, 12_288);
        assert_eq!(find("alpha").files, 2);
        assert_eq!(find("beta").apparent, 2048);
        assert_eq!(find("").apparent, 1024);
        let preview = preview_tree(&root, &snapshot, true)
            .unwrap_or_else(|| panic!("preview tree from snapshot"));
        assert_eq!(preview.apparent_bytes(0), 15_360);
        // Largest bucket first.
        let first = preview.children(0).next();
        assert_eq!(first.map(|id| preview.name(id)), Some("alpha"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_path_finds_nodes_by_name() {
        let root = fixture_root("resolvepath");
        let _ = std::fs::create_dir_all(root.join("alpha/nested"));
        let _ = std::fs::write(root.join("alpha/nested/deep.bin"), vec![b'x'; 100]);
        let tree = scan(
            &root,
            &ScanOptions::default(),
            &Arc::new(ScanProgress::new()),
        )
        .unwrap_or_else(|error| panic!("scan: {error}"));
        let deep = tree
            .resolve_path(&root.join("alpha/nested/deep.bin"))
            .unwrap_or_else(|| panic!("deep.bin resolves"));
        assert_eq!(tree.name(deep), "deep.bin");
        assert_eq!(tree.resolve_path(&root), Some(0));
        // Windows paths compare case-insensitively, including the root.
        let upper_root = PathBuf::from(root.to_string_lossy().to_uppercase());
        assert_eq!(tree.resolve_path(&upper_root), Some(0));
        let upper_deep = upper_root.join("ALPHA/Nested/DEEP.bin");
        assert_eq!(tree.resolve_path(&upper_deep), Some(deep));
        assert_eq!(tree.resolve_path(&root.join("alpha/missing.bin")), None);
        assert_eq!(tree.resolve_path(&root.join("../outside.bin")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Manual benchmark: `cargo test -p pergo-core --release bench_scan -- --ignored --nocapture`
    /// with `PERGO_DISK_BENCH_ROOT` set (defaults to `%USERPROFILE%`).
    #[test]
    #[ignore = "benchmark over a real folder tree"]
    fn bench_scan_profile() {
        use super::super::tree::DiskNode;
        let root = std::env::var_os("PERGO_DISK_BENCH_ROOT").map_or_else(
            || std::env::var_os("USERPROFILE").map_or_else(|| PathBuf::from("."), PathBuf::from),
            PathBuf::from,
        );
        let start = std::time::Instant::now();
        let tree = scan(
            &root,
            &ScanOptions::default(),
            &Arc::new(ScanProgress::new()),
        )
        .unwrap_or_else(|error| panic!("bench scan {error}"));
        let elapsed = start.elapsed();
        let node_bytes = tree.len() * std::mem::size_of::<DiskNode>();
        println!(
            "bench root={} elapsed={elapsed:?} nodes={} node_struct={} node_bytes={node_bytes} names_bytes={} allocated={}",
            root.display(),
            tree.len(),
            std::mem::size_of::<DiskNode>(),
            tree.names_bytes(),
            tree.allocated(0),
        );
    }

    #[test]
    fn precancelled_scan_reports_stopped() {
        let root = fixture_root("cancel");
        let _ = std::fs::write(root.join("file.bin"), vec![b'x'; 100]);
        let progress = Arc::new(ScanProgress::new());
        progress.cancel();
        let result = scan(&root, &ScanOptions::default(), &progress);
        assert_eq!(result.err(), Some("stopped".to_string()));
        let _ = std::fs::remove_dir_all(&root);
    }
}
