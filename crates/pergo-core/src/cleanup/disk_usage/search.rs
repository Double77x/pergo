//! Fast file-name search over a scanned [`DiskTree`].
//!
//! The search runs on the flat node arena and never allocates per file:
//! query tokens are compiled once into a case-insensitive Aho-Corasick
//! matcher, and every token must appear in the file name (which covers
//! extensions too, because the extension is part of the name). Non-ASCII
//! names fall back to a lowercased copy so case folding stays correct.

use super::tree::{DiskTree, NodeKind};
use aho_corasick::AhoCorasickBuilder;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Longest query (in whitespace tokens) the bitmask matcher handles.
const MAX_TOKENS: usize = 128;
/// Most matching ids sent in one streamed batch.
const BATCH_IDS: usize = 128;
/// Minimum time between progress heartbeats while scanning many files.
const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(80);
/// Check the clock only every this many files checked.
const HEARTBEAT_FILES: usize = 8_192;

/// Extension of a file name without the leading dot, or `None` when the
/// name has no real extension (a leading-dot name such as `.gitignore`
/// has none).
pub fn file_extension(name: &str) -> Option<&str> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then_some(ext)
}

/// Matches of one file-name search: the first `ids` (node ids, capped by
/// the caller's limit) and the full match count.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchResults {
    /// Node ids of matching files, up to the requested limit.
    pub ids: Vec<u32>,
    /// Total matching files, even past the limit.
    pub total: usize,
}

/// Files under `tree` whose name contains every whitespace token of
/// `query`, case-insensitively. With an empty query the result is empty.
/// Returns at most `limit` ids, while `total` counts every match.
pub fn search_file_names(tree: &DiskTree, query: &str, limit: usize) -> SearchResults {
    search_file_names_cancellable(tree, query, limit, &AtomicBool::new(false))
}

/// One streamed chunk of a file-name search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchBatch {
    /// Newly found matching node ids, up to the caller's limit in total.
    pub ids: Vec<u32>,
    /// Matching files found so far, including matches past the limit.
    pub total: usize,
    /// Files checked so far.
    pub scanned: usize,
    /// True on the final batch, even when it has no new ids.
    pub done: bool,
}

/// Like [`search_file_names`], but stops early when `cancelled` is set.
/// Returns an empty result when the search was cancelled.
pub fn search_file_names_cancellable(
    tree: &DiskTree,
    query: &str,
    limit: usize,
    cancelled: &AtomicBool,
) -> SearchResults {
    let mut results = SearchResults::default();
    search_file_names_streaming(tree, query, limit, cancelled, |batch| {
        results.ids.extend(batch.ids);
        results.total = batch.total;
    });
    if cancelled.load(Ordering::Relaxed) {
        return SearchResults::default();
    }
    results
}

/// Streaming form of [`search_file_names`]: calls `on_batch` with new
/// matching ids as they are found (at most every [`BATCH_IDS`] matches or
/// [`HEARTBEAT_INTERVAL`] while scanning) and once more with `done: true`.
/// Stops without a final batch when `cancelled` is set.
pub fn search_file_names_streaming(
    tree: &DiskTree,
    query: &str,
    limit: usize,
    cancelled: &AtomicBool,
    mut on_batch: impl FnMut(SearchBatch),
) {
    let tokens: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if tokens.is_empty() || tokens.len() > MAX_TOKENS {
        on_batch(SearchBatch {
            done: true,
            ..SearchBatch::default()
        });
        return;
    }
    let Ok(ac) = AhoCorasickBuilder::new()
        .ascii_case_insensitive(true)
        .build(&tokens)
    else {
        on_batch(SearchBatch {
            done: true,
            ..SearchBatch::default()
        });
        return;
    };
    let full = full_mask(tokens.len());
    if cancelled.load(Ordering::Relaxed) {
        return;
    }
    let mut pending: Vec<u32> = Vec::new();
    let mut emitted = 0usize;
    let mut total = 0usize;
    let mut scanned = 0usize;
    let mut last_emit = Instant::now();
    for id in 1..tree.len() as u32 {
        if id % 256 == 0 && cancelled.load(Ordering::Relaxed) {
            return;
        }
        if tree.kind(id) != NodeKind::File {
            continue;
        }
        scanned += 1;
        let name = tree.name(id);
        if name_matches(&ac, name, full, &tokens) {
            total += 1;
            if emitted + pending.len() < limit {
                pending.push(id);
            }
        }
        let heartbeat =
            scanned.is_multiple_of(HEARTBEAT_FILES) && last_emit.elapsed() >= HEARTBEAT_INTERVAL;
        if pending.len() >= BATCH_IDS || heartbeat {
            emitted += pending.len();
            last_emit = Instant::now();
            on_batch(SearchBatch {
                ids: std::mem::take(&mut pending),
                total,
                scanned,
                done: false,
            });
        }
    }
    if cancelled.load(Ordering::Relaxed) {
        return;
    }
    emitted += pending.len();
    let _ = emitted;
    on_batch(SearchBatch {
        ids: pending,
        total,
        scanned,
        done: true,
    });
}

fn full_mask(len: usize) -> u128 {
    if len >= u128::BITS as usize {
        u128::MAX
    } else {
        (1u128 << len) - 1
    }
}

fn name_matches(ac: &aho_corasick::AhoCorasick, name: &str, full: u128, tokens: &[String]) -> bool {
    if match_mask(ac, name) == full {
        return true;
    }
    if name.is_ascii() || tokens.iter().all(|token| token.is_ascii()) {
        return false;
    }
    let lower = name.to_lowercase();
    match_mask(ac, &lower) == full
}

fn match_mask(ac: &aho_corasick::AhoCorasick, text: &str) -> u128 {
    let mut seen = 0u128;
    let mut count = 0usize;
    for found in ac.find_overlapping_iter(text) {
        let bit = 1u128 << found.pattern().as_usize();
        if seen & bit == 0 {
            seen |= bit;
            count += 1;
            if count == ac.patterns_len() {
                break;
            }
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::{
        SearchBatch, SearchResults, file_extension, search_file_names,
        search_file_names_cancellable, search_file_names_streaming,
    };
    use crate::cleanup::disk_usage::scan::{ScanOptions, ScanProgress, scan};
    use crate::cleanup::disk_usage::tree::{DiskTree, NodeKind};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    fn fixture(name: &str) -> PathBuf {
        let root = PathBuf::from("target")
            .join("test-disk-search")
            .join(format!("{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(root.join("docs"));
        let _ = std::fs::write(root.join("alpha.pdf"), b"a");
        let _ = std::fs::write(root.join("Beta.PNG"), b"b");
        let _ = std::fs::write(root.join("docs").join("report.pdf"), b"c");
        let _ = std::fs::write(root.join(".gitignore"), b"d");
        root
    }

    fn names(tree: &DiskTree, query: &str, limit: usize) -> (Vec<String>, usize) {
        let result = search_file_names(tree, query, limit);
        let names = result
            .ids
            .iter()
            .map(|&id| tree.name(id).to_string())
            .collect();
        (names, result.total)
    }

    #[test]
    fn extension_rules() {
        assert_eq!(file_extension("report.pdf"), Some("pdf"));
        assert_eq!(file_extension("archive.tar.gz"), Some("gz"));
        assert_eq!(file_extension(".gitignore"), None);
        assert_eq!(file_extension("readme"), None);
        assert_eq!(file_extension("trailing."), None);
    }

    #[test]
    fn searches_names_and_extensions_case_insensitively() {
        let root = fixture("ext");
        let tree = scan(
            &root,
            &ScanOptions::default(),
            &Arc::new(ScanProgress::new()),
        )
        .unwrap_or_else(|error| panic!("scan: {error}"));
        let (found, total) = names(&tree, "PDF", 10);
        assert_eq!(total, 2);
        assert!(found.contains(&"alpha.pdf".to_string()));
        assert!(found.contains(&"report.pdf".to_string()));
        let (found, total) = names(&tree, "png", 10);
        assert_eq!(total, 1);
        assert_eq!(found, vec!["Beta.PNG".to_string()]);
        let (found, total) = names(&tree, "REPORT pdf", 10);
        assert_eq!(total, 1);
        assert_eq!(found, vec!["report.pdf".to_string()]);
        // Folders are never returned, even when they match.
        let (found, total) = names(&tree, "docs", 10);
        assert_eq!(total, 0);
        assert_eq!(found.len(), 0);
        // Empty query and zero limit behavior.
        assert_eq!(
            search_file_names(&tree, "   ", 10),
            SearchResults::default()
        );
        let (found, total) = names(&tree, "pdf", 1);
        assert_eq!(total, 2);
        assert_eq!(found.len(), 1);
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            search_file_names_cancellable(&tree, "pdf", 10, &cancelled),
            SearchResults::default()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn streams_found_ids_and_finishes_with_a_done_batch() {
        let root = fixture("stream");
        let tree = scan(
            &root,
            &ScanOptions::default(),
            &Arc::new(ScanProgress::new()),
        )
        .unwrap_or_else(|error| panic!("scan: {error}"));
        let cancelled = AtomicBool::new(false);
        let mut ids = Vec::new();
        let mut batches: Vec<SearchBatch> = Vec::new();
        search_file_names_streaming(&tree, "pdf", 10, &cancelled, |batch| {
            ids.extend(batch.ids.iter().copied());
            batches.push(batch);
        });
        let last = batches.last().unwrap_or_else(|| panic!("a done batch"));
        assert!(last.done);
        assert_eq!(last.total, 2);
        assert_eq!(last.scanned, tree.files(0) as usize);
        assert_eq!(ids, search_file_names(&tree, "pdf", 10).ids);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn streams_large_matches_in_batches_and_counts_past_the_cap() {
        let mut tree = DiskTree::new(PathBuf::from(r"C:\root"));
        for index in 0..300 {
            let name = format!("item-{index:03}.csv");
            let id = tree.push_named(&name, NodeKind::File, 0);
            tree.push_order(id);
        }
        if let Some(root) = tree.node_mut(0) {
            root.child_count = 300;
        }
        let cancelled = AtomicBool::new(false);
        let mut ids = Vec::new();
        let mut batches = 0usize;
        let mut non_final_batches = 0usize;
        let mut done = false;
        search_file_names_streaming(&tree, "csv", 150, &cancelled, |batch| {
            batches += 1;
            if batch.done {
                done = true;
            } else {
                non_final_batches += 1;
            }
            ids.extend(batch.ids);
        });
        assert!(done);
        assert!(batches > 1);
        assert!(non_final_batches > 0);
        assert_eq!(ids.len(), 150);
        let results = search_file_names(&tree, "csv", 150);
        assert_eq!(results.total, 300);
        assert_eq!(results.ids, ids);
    }

    #[test]
    fn non_ascii_names_fold_case() {
        let mut tree = DiskTree::new(PathBuf::from(r"C:\root"));
        let file = tree.push_named("ÄPFEL.txt", NodeKind::File, 0);
        let other = tree.push_named("other.txt", NodeKind::File, 0);
        tree.push_order(other);
        tree.push_order(file);
        if let Some(node) = tree.node_mut(0) {
            node.child_count = 2;
        }
        let result = search_file_names(&tree, "äpfel", 10);
        assert_eq!(result.ids, vec![file]);
        assert_eq!(result.total, 1);
        // ASCII-only query tokens still match Unicode names byte-for-byte
        // (Aho-Corasick case-insensitive search is ASCII-only by design).
        let result = search_file_names(&tree, "txt", 10);
        assert_eq!(result.total, 2);
    }
}
