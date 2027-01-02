//! Disk usage scan: measure a folder tree, classify what fills it,
//! lay it out as a treemap, and guard what may be recycled.
//!
//! This module is the core behind the GUI Disk usage tab. Scanning,
//! classification, layout and removal guards are pure and testable
//! without a window; the GUI owns painting, marking state and jobs.
//! The model follows tobi/disktree (MIT): bulk Windows directory
//! listing, one-pass recording of allocated and apparent sizes,
//! squarified layout, and name-based "kind of data" plus "can be had
//! back" classification.

pub mod cache;
pub mod classify;
pub mod guard;
pub mod layout;
mod mft;
mod patch;
pub mod scan;
pub mod search;
pub mod tree;
pub mod usn;
mod winlist;

pub use classify::{
    AgeBand, Category, DiskAggregates, Finding, Reclaim, age_totals, age_totals_from, aggregates,
    category_of, category_totals, category_totals_from, findings, reclaim_of, reclaimable_total,
    reclaimable_total_from,
};
pub use guard::{delete_permanent, refuse_reason, validate_at_delete};
pub use layout::{LayoutOptions, Rect, Tile, TileKind, hit, layout, layout_filtered};
pub use patch::{DiskRefreshOutcome, refresh_tree};
pub use scan::{
    PreviewBucket, ScanOptions, ScanOutcome, ScanProgress, ScanSnapshot, preview_tree, scan,
    scan_outcome,
};
pub use search::{
    SearchBatch, SearchResults, file_extension, search_file_names, search_file_names_cancellable,
    search_file_names_streaming,
};
pub use tree::{DiskTree, Metric, NodeKind};
pub use usn::ChangeToken;
