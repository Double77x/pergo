//! Worker-to-frontend messages shared by the GUI and the TUI.
//!
//! Scan and job workers run on background threads and report through an
//! `mpsc` channel of [`AppMsg`] values; the frontends drain the channel on
//! their UI thread. The types live here, with the core data they carry, so
//! neither frontend depends on the other.

use crate::base::model::{
    AutorunEntry, BrokenEntry, CleanItem, InstalledItem, JunkGroup, LeftoverItem, Package,
    ThemeEntry,
};
use crate::cleanup::cleaner::CleanKind;
use crate::cleanup::disk_usage::cache::LoadedSnapshot;
use crate::cleanup::disk_usage::{DiskAggregates, DiskRefreshOutcome, DiskTree, ScanOutcome};
use crate::sources::catalog::InstallCandidate;
use crate::sources::release::ReleaseInfo;
use crate::sources::runtimes::{AvailableSection, RuntimeToolState};
use crate::sources::supply_chain::PolicyStatus;
use crate::sources::update::AppRelease;
use std::path::PathBuf;

/// Top-level job mode shared by the frontends: what the app is currently
/// doing (scanning, ready, running a job, confirming, in settings).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Scanning,
    Ready,
    Updating,
    Done,
    Settings,
    Confirm,
}

/// State of one package in a running update or uninstall job.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ItemState {
    /// The job has not reached this package yet.
    Pending,
    /// The package is being worked on. The value is its own progress (0.0..=1.0)
    /// when the package manager reports it.
    Running(Option<f32>),
    /// The package finished without errors.
    Done,
    /// The package command failed.
    Failed,
}

#[derive(Debug)]
pub enum AppMsg {
    Managers(Vec<String>),
    Scanning {
        name: String,
        index: usize,
        total: usize,
    },
    Packages(Vec<Package>),
    /// A manager listing failed for one source.
    ScanError {
        source: String,
        error: String,
    },
    ScanDone,
    /// Release date and extra metadata for one package.
    ReleaseInfo {
        source: String,
        id: String,
        info: ReleaseInfo,
    },
    /// Results of an Install tab search from one source.
    InstallSearchChunk {
        search_id: u64,
        source: String,
        results: Vec<InstallCandidate>,
        errors: Vec<String>,
    },
    /// End of an Install tab search. Lists sources that timed out.
    InstallSearchDone {
        search_id: u64,
        timed_out: Vec<String>,
    },
    /// Extra details for one Install tab result.
    InstallDetails {
        source: String,
        id: String,
        info: ReleaseInfo,
    },
    InstalledScanning {
        name: String,
        index: usize,
        total: usize,
    },
    /// Rows from one Installed source, after its scan finishes.
    InstalledSource {
        source: String,
        result: Result<Vec<InstalledItem>, String>,
    },
    InstalledScanDone,
    /// A leftover scan started for these target names.
    LeftoversStarted {
        names: Vec<String>,
    },
    /// Leftover scan finished.
    LeftoversDone(Vec<LeftoverItem>),
    /// One leftover item was removed.
    LeftoverDeleted {
        path: String,
        ok: bool,
    },
    /// Leftover removal finished.
    LeftoversDeleteDone {
        ok: usize,
        fail: usize,
    },
    /// Junk scan finished.
    JunkGroups(Vec<JunkGroup>),
    /// Broken registry entry scan finished.
    BrokenEntries(Vec<BrokenEntry>),
    /// Cached autorun rows loaded; a background check is still running.
    AutorunCached(Vec<AutorunEntry>),
    /// Autorun scan finished.
    AutorunLoaded(Vec<AutorunEntry>),
    /// PATH Doctor scan finished.
    PathDoctorLoaded(Vec<crate::system::path_doctor::Finding>),
    /// Lazily computed installed sizes: ((source, id), size in KB) per row.
    InstalledSizes(Vec<((String, String), u64)>),
    /// Byte and file count plus cache folders for one package manager cache.
    CacheStat {
        name: String,
        bytes: u64,
        files: usize,
        dirs: Vec<std::path::PathBuf>,
    },
    /// Installed theme list loaded from disk.
    Themes(Vec<ThemeEntry>),
    /// Installed font families loaded from DirectWrite.
    Fonts(Vec<String>),
    /// Supply-chain policy probe finished (Settings > Sources).
    SupplyChainProbed(Vec<PolicyStatus>),
    /// A supply-chain Apply/Remove finished on a background thread, with
    /// the one re-probed row it changed so the GUI swaps that row only.
    SupplyChainApplied {
        manager: &'static str,
        result: Result<String, String>,
        status: Option<PolicyStatus>,
    },
    /// An Autorun batch action finished on a background thread.
    AutorunActionDone {
        /// Rescan the autorun list afterwards (remove/service changes).
        refresh: bool,
        ok: usize,
        fail: usize,
    },
    /// Broken registry entries were deleted on a background thread.
    BrokenEntriesDeleted {
        /// Lowercased registry keys removed, for list/cache cleanup.
        removed_keys: Vec<String>,
        ok: usize,
        fail: usize,
    },
    /// One runtime manager's detection finished (`None` = not present).
    RuntimeToolLoaded {
        tool: &'static str,
        state: Option<RuntimeToolState>,
    },
    /// Installable versions fetched for one runtime manager, grouped
    /// into picker sections (Suggested/LTS/Stable/Pre-release, series).
    RuntimeAvailable {
        tool: String,
        sections: Vec<AvailableSection>,
    },
    /// A runtime action (install/uninstall/set default) finished.
    RuntimeActionDone {
        label: String,
        result: Result<(), String>,
    },
    /// Cleaner scan finished.
    CleanItems {
        kind: CleanKind,
        items: Vec<CleanItem>,
    },
    /// Cleaner clean finished.
    CleanDone {
        kind: CleanKind,
        removed: usize,
        errors: usize,
    },
    /// Zero Write and Trim finished.
    FreeSpaceDone {
        bytes: u64,
        errors: usize,
    },
    /// Unrecoverable Delete finished.
    UnrecoverableDone {
        ok: usize,
        fail: usize,
    },
    /// In-app Windows tool finished.
    ToolDone {
        name: String,
        ok: bool,
        error: Option<String>,
    },
    /// A shell launch finished on a background thread.
    ShellOpened {
        label: String,
        error: Option<String>,
    },
    /// A batch of extracted icons as `(key, PNG bytes)`.
    ProgramIcons(Vec<(String, Vec<u8>)>),
    UpdateProgress(String),
    /// Progress of one running job: `done` of `total` steps or items.
    JobProgress {
        job_id: u64,
        done: usize,
        total: usize,
    },
    /// A package in the running job changed state or reported progress.
    UpdateItem {
        job_id: u64,
        source: String,
        id: String,
        state: ItemState,
    },
    /// A package was updated or uninstalled successfully.
    Updated {
        job_id: u64,
        source: String,
        id: String,
    },
    /// A winget upgrade failed because the new version uses a different
    /// install method. The GUI offers to uninstall and reinstall instead.
    InstallerTypeChanged {
        job_id: u64,
        pkg: Package,
    },
    /// A reinstall could not uninstall the old version (removal is
    /// blocked) nor install over it, so the GUI hides the package from
    /// updates instead of failing on it every scan.
    AutoHidePackage {
        job_id: u64,
        pkg: Package,
    },
    UpdateFinished {
        job_id: u64,
        ok: usize,
        fail: usize,
    },
    /// A finished job was written to the operation history store.
    HistoryRecorded,
    /// One availability Check probe finished for a manager.
    ManagerChecked {
        manager: String,
        available: bool,
    },
    /// A failed operation was saved to retry after a Windows restart.
    RetryQueued {
        label: String,
    },
    /// A manager maintenance action finished on a background thread.
    MaintenanceDone {
        action: String,
        label: String,
        manager: String,
        result: Result<(), String>,
    },
    /// Result of listing a package's versions for the options modal.
    PackageVersions {
        source: String,
        id: String,
        result: Result<Vec<String>, String>,
    },
    /// Result of checking GitHub Releases for a newer Pergo version.
    AppUpdate(Result<AppRelease, String>),
    /// Result of downloading and starting the Pergo self-update.
    AppUpdateInstalled(Result<(), String>),
    /// A Disk usage scan finished (or was stopped/failed). The `scan_id`
    /// matches the request so stale completions can be dropped.
    DiskScanDone {
        scan_id: u64,
        root: PathBuf,
        result: Result<ScanOutcome, String>,
    },
    /// The saved Disk usage snapshot for a root finished loading on a
    /// worker thread (see `cache::load_snapshot`). `key` is the folded
    /// root key; `outcome` is `None` when no valid snapshot exists.
    DiskCacheLoaded {
        key: String,
        root: PathBuf,
        outcome: Option<LoadedSnapshot>,
    },
    /// A worker checked an in-memory Disk usage tree against the change
    /// journal and patched it when only changed paths were found.
    DiskRefreshDone {
        key: String,
        root: PathBuf,
        request: u64,
        outcome: DiskRefreshOutcome,
    },
    /// A Disk usage delete job finished: items removed, items left
    /// alone, and their allocated bytes. `permanent` is true for the
    /// permanent-delete mode (no Recycle Bin).
    DiskDeleteDone {
        ok: usize,
        fail: usize,
        bytes: u64,
        permanent: bool,
    },
    /// A streamed batch from a background Disk usage file search.
    /// `request` matches the latest search request so stale batches
    /// are dropped; `done` is true on the final batch.
    DiskSearchBatch {
        request: u64,
        query: String,
        tree_ptr: usize,
        tree_len: usize,
        ids: Vec<u32>,
        total: usize,
        scanned: usize,
        done: bool,
    },
    /// Hidden-only tree reprojection finished on a worker thread.
    DiskReprojectDone {
        request: u64,
        include_hidden: bool,
        tree: DiskTree,
        aggregates: DiskAggregates,
    },
    /// Background reclaimable-total walk for a drilled Disk usage view.
    DiskLegendReclaim {
        request: u64,
        tree_ptr: usize,
        tree_len: usize,
        bytes: u64,
    },
}
