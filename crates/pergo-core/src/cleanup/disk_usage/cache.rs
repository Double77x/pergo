//! Persistent on-disk snapshot cache for Disk usage scans.
//!
//! One file per scan root lives under `<data folder>/disk-cache`, holding
//! the tree arena (names, node records, and enough state to rebuild
//! totals and classification) plus the scan time. A scan result is saved
//! on a background thread after it lands, and the next visit to that root
//! shows the snapshot at once while a fresh scan revalidates it in the
//! background. Only a bounded number of snapshots is kept; huge scans
//! above the size cap are simply not cached.
//!
//! The format is a small versioned binary blob with no extra dependency:
//! recomputed fields (subtree totals, child order, classification) are
//! not stored, so the file stays as small as practical for multi-million
//! node trees.

use super::classify::{self, DiskAggregates};
use super::scan::ScanOptions;
use super::tree::{DiskNode, DiskTree, Metric, NO_PARENT, NodeKind};
use super::usn::{self, ChangeToken};
use crate::base::{storage, util};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MAGIC: [u8; 8] = *b"PERGDSK2";
/// Size of one serialised node record: 3 `u64`/`i64` values, 5 `u32`
/// values and the node kind byte.
const NODE_RECORD_BYTES: usize = 45;
/// Largest snapshot written to disk. Bigger scans stay session-only.
const MAX_FILE_BYTES: u64 = 384 * 1024 * 1024;
/// Most cache files kept in the folder. Older files are pruned.
const MAX_FILES: usize = 4;
/// Reject absurd lengths from a corrupt header before allocating.
const MAX_NAME_BYTES: usize = 512 * 1024 * 1024;
const MAX_NODES: usize = 8_000_000;

/// Folder holding cached scan snapshots.
pub fn cache_dir() -> PathBuf {
    storage::dir().join("disk-cache")
}

/// Cache file for a folded root key (`root_key` in the GUI).
pub fn cache_path(root_key: &str) -> PathBuf {
    cache_dir().join(format!("{:016x}.bin", util::fnv1a64(root_key.as_bytes())))
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

const fn kind_code(kind: NodeKind) -> u8 {
    match kind {
        NodeKind::Directory => 0,
        NodeKind::File => 1,
        NodeKind::Link => 2,
        NodeKind::Other => 3,
    }
}

const fn kind_from_code(code: u8) -> Option<NodeKind> {
    Some(match code {
        0 => NodeKind::Directory,
        1 => NodeKind::File,
        2 => NodeKind::Link,
        3 => NodeKind::Other,
        _ => return None,
    })
}

/// Serialise `tree` (owned sizes, mtime, structure and names) with
/// `timestamp` and the volume `token` captured before the scan.
/// Rebuilt on load: totals, child order and classes.
pub fn encode_tree(
    tree: &DiskTree,
    timestamp: u64,
    token: Option<ChangeToken>,
) -> Result<Vec<u8>, String> {
    let root_text = tree.root_path.to_string_lossy();
    let root_bytes = root_text.as_bytes();
    let root_len =
        u32::try_from(root_bytes.len()).map_err(|_| "root path is too long".to_string())?;
    let node_count =
        u32::try_from(tree.nodes.len()).map_err(|_| "tree has too many nodes".to_string())?;
    let names_len =
        u64::try_from(tree.names.len()).map_err(|_| "names arena is too large".to_string())?;
    let node_bytes = tree
        .nodes
        .len()
        .checked_mul(NODE_RECORD_BYTES)
        .ok_or_else(|| "tree is too large".to_string())?;
    let header_bytes = 8 + 8 + 8 + 8 + 4 + 4 + root_bytes.len() + 8;
    let total = header_bytes
        .checked_add(tree.names.len())
        .and_then(|value| value.checked_add(node_bytes))
        .ok_or_else(|| "tree is too large".to_string())?;
    if total as u64 > MAX_FILE_BYTES {
        return Err(format!(
            "snapshot is above the {} MB cache limit",
            MAX_FILE_BYTES / (1024 * 1024)
        ));
    }
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&timestamp.to_le_bytes());
    out.extend_from_slice(&token.map_or(0, |token| token.journal_id).to_le_bytes());
    out.extend_from_slice(&token.map_or(0, |token| token.next_usn).to_le_bytes());
    out.extend_from_slice(&node_count.to_le_bytes());
    out.extend_from_slice(&root_len.to_le_bytes());
    out.extend_from_slice(root_bytes);
    out.extend_from_slice(&names_len.to_le_bytes());
    out.extend_from_slice(&tree.names);
    for node in &tree.nodes {
        out.extend_from_slice(&node.own_allocated.to_le_bytes());
        out.extend_from_slice(&node.own_apparent.to_le_bytes());
        out.extend_from_slice(&node.mtime.to_le_bytes());
        out.extend_from_slice(&node.name_len.to_le_bytes());
        out.extend_from_slice(&node.parent.to_le_bytes());
        out.extend_from_slice(&node.first_child.to_le_bytes());
        out.extend_from_slice(&node.child_count.to_le_bytes());
        out.extend_from_slice(&node.flags.to_le_bytes());
        out.push(kind_code(node.kind));
    }
    Ok(out)
}

fn read_u32(data: &[u8], offset: &mut usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let bytes: [u8; 4] = data.get(*offset..end)?.try_into().ok()?;
    *offset = end;
    Some(u32::from_le_bytes(bytes))
}

fn read_u64(data: &[u8], offset: &mut usize) -> Option<u64> {
    let end = offset.checked_add(8)?;
    let bytes: [u8; 8] = data.get(*offset..end)?.try_into().ok()?;
    *offset = end;
    Some(u64::from_le_bytes(bytes))
}

fn read_i64(data: &[u8], offset: &mut usize) -> Option<i64> {
    let end = offset.checked_add(8)?;
    let bytes: [u8; 8] = data.get(*offset..end)?.try_into().ok()?;
    *offset = end;
    Some(i64::from_le_bytes(bytes))
}

/// Parse a snapshot produced by [`encode_tree`]. Returns `None` for any
/// short, old-version or corrupt file. Totals and classes are rebuilt
/// by the caller (`reproject` and `classify`).
pub fn decode_tree(data: &[u8]) -> Option<(DiskTree, u64, Option<ChangeToken>)> {
    let mut offset = 0usize;
    let magic = data.get(0..8)?;
    if magic != MAGIC {
        return None;
    }
    offset += 8;
    let timestamp = read_u64(data, &mut offset)?;
    let journal_id = read_u64(data, &mut offset)?;
    let next_usn = read_i64(data, &mut offset)?;
    let token = (journal_id != 0).then_some(ChangeToken {
        journal_id,
        next_usn,
    });
    let node_count = read_u32(data, &mut offset)? as usize;
    if node_count == 0 || node_count > MAX_NODES {
        return None;
    }
    let root_len = read_u32(data, &mut offset)? as usize;
    if root_len > 32_768 {
        return None;
    }
    let root_end = offset.checked_add(root_len)?;
    let root_path = PathBuf::from(std::str::from_utf8(data.get(offset..root_end)?).ok()?);
    offset = root_end;
    let arena_len = read_u64(data, &mut offset)? as usize;
    if arena_len > MAX_NAME_BYTES {
        return None;
    }
    let arena_end = offset.checked_add(arena_len)?;
    let node_bytes = node_count.checked_mul(NODE_RECORD_BYTES)?;
    let expected_end = arena_end.checked_add(node_bytes)?;
    if expected_end != data.len() {
        return None;
    }
    let names = data.get(offset..arena_end)?.to_vec();
    offset = arena_end;
    let mut nodes = Vec::with_capacity(node_count);
    let mut name_off = 0u32;
    for _ in 0..node_count {
        let own_allocated = read_u64(data, &mut offset)?;
        let own_apparent = read_u64(data, &mut offset)?;
        let mtime = read_i64(data, &mut offset)?;
        let name_len = read_u32(data, &mut offset)?;
        let parent = read_u32(data, &mut offset)?;
        let first_child = read_u32(data, &mut offset)?;
        let child_count = read_u32(data, &mut offset)?;
        let flags = read_u32(data, &mut offset)?;
        let kind = kind_from_code(*data.get(offset)?)?;
        offset += 1;
        let entry_end = (name_off as usize).checked_add(name_len as usize)?;
        if entry_end > names.len() {
            return None;
        }
        if parent != NO_PARENT && parent as usize >= node_count {
            return None;
        }
        let order_len = node_count.saturating_sub(1);
        let last_slot = first_child.checked_add(child_count)? as usize;
        if last_slot > order_len {
            return None;
        }
        let mut node = DiskNode::new(name_off, name_len, kind, parent);
        node.own_allocated = own_allocated;
        node.own_apparent = own_apparent;
        node.mtime = mtime;
        node.first_child = first_child;
        node.child_count = child_count;
        node.flags = flags;
        nodes.push(node);
        name_off = u32::try_from(entry_end).ok()?;
    }
    if name_off as usize != names.len() {
        return None;
    }
    // Discovery order put node children in id order; totals and the
    // ranked child order are rebuilt by `reproject` after loading.
    let order: Vec<u32> = (1..u32::try_from(node_count).ok()?).collect();
    let classes = vec![0u8; node_count];
    let tree = DiskTree {
        root_path,
        nodes,
        names,
        order,
        classes,
        metric: Metric::Bytes,
        apparent: false,
        include_hidden: true,
    };
    Some((tree, timestamp, token))
}

/// Save `tree` for `root_key` on the current thread. Callers run this on
/// a background thread so the UI never waits for the write.
pub fn save_tree(
    root_key: &str,
    tree: &DiskTree,
    token: Option<ChangeToken>,
) -> Result<PathBuf, String> {
    let dir = cache_dir();
    fs::create_dir_all(&dir)
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    let dest = cache_path(root_key);
    let bytes = encode_tree(tree, now_unix(), token)?;
    let (temp, mut file) = util::atomic_temp_file(&dest)
        .map_err(|error| format!("could not create {}: {error}", dest.display()))?;
    if let Err(error) = file.write_all(&bytes).and_then(|()| file.flush()) {
        let _ = fs::remove_file(&temp);
        return Err(format!("could not write {}: {error}", dest.display()));
    }
    drop(file);
    util::commit_atomic_file(&temp, &dest)
        .map_err(|error| format!("could not replace {}: {error}", dest.display()))?;
    prune_cache(&dir);
    Ok(dest)
}

/// Load the cached snapshot for `root_key`, if one exists and is valid.
/// Returns the tree (with totals not yet rebuilt), the scan time and
/// the volume change token stored with it.
pub fn load_tree(root_key: &str) -> Option<(DiskTree, u64, Option<ChangeToken>)> {
    let data = fs::read(cache_path(root_key)).ok()?;
    decode_tree(&data)
}

/// A cached snapshot rebuilt and checked, ready to show on the UI
/// thread.
#[derive(Debug)]
pub struct LoadedSnapshot {
    /// Tree with totals, classes and child order rebuilt.
    pub tree: DiskTree,
    /// Findings, legend totals and reclaimable bytes.
    pub aggregates: DiskAggregates,
    /// Volume change token stored with the snapshot.
    pub token: Option<ChangeToken>,
    /// True when the volume has had no changes outside Pergo's own
    /// data folder since the snapshot was saved.
    pub fresh: bool,
}

/// Load the saved snapshot for `root_key`, rebuild its totals and
/// classes, compute its aggregates, and check its change token
/// against the volume holding `root`. Runs on a worker thread: the
/// decode and classification of a large drive are heavy.
///
/// No cache file or an unreadable one returns `None`. A snapshot is
/// `fresh` only when a change token was saved and the volume reports
/// no changes since.
pub fn load_fresh(root_key: &str, root: &Path, options: &ScanOptions) -> Option<LoadedSnapshot> {
    let (mut tree, _timestamp, token) = load_tree(root_key)?;
    tree.reproject(options.metric, options.apparent, options.include_hidden);
    classify::classify(&mut tree);
    let aggregates = classify::aggregates(&tree);
    let fresh = token.is_some_and(|token| usn::unchanged_since(root, token) == Some(true));
    Some(LoadedSnapshot {
        tree,
        aggregates,
        token,
        fresh,
    })
}

/// Keep only the newest [`MAX_FILES`] snapshots in the cache folder.
fn prune_cache(dir: &std::path::Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            (path.extension().is_some_and(|ext| ext == "bin")).then(|| {
                let modified = entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH);
                (modified, path)
            })
        })
        .collect();
    if files.len() <= MAX_FILES {
        return;
    }
    files.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    for (_, path) in files.into_iter().skip(MAX_FILES) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleanup::disk_usage::scan::{ScanOptions, ScanProgress, scan};
    use std::sync::Arc;

    fn fixture_tree(name: &str) -> (std::path::PathBuf, DiskTree) {
        let root = std::path::Path::new("target")
            .join("test-disk-cache")
            .join(name)
            .join(std::process::id().to_string());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::create_dir_all(root.join("alpha/beta"));
        let _ = fs::write(root.join("alpha/beta/file.bin"), vec![b'x'; 4_096]);
        let _ = fs::write(root.join("alpha/other.txt"), b"hello");
        let tree = scan(
            &root,
            &ScanOptions::default(),
            &Arc::new(ScanProgress::new()),
        )
        .unwrap_or_else(|error| panic!("scan {root:?}: {error}"));
        (root, tree)
    }

    #[test]
    fn snapshot_round_trip_rebuilds_the_tree() {
        let (root, tree) = fixture_tree("roundtrip");
        let token = ChangeToken {
            journal_id: 7,
            next_usn: 4242,
        };
        let bytes = encode_tree(&tree, 1_700_000_000, Some(token))
            .unwrap_or_else(|error| panic!("{error}"));
        let (mut loaded, timestamp, decoded_token) =
            decode_tree(&bytes).unwrap_or_else(|| panic!("snapshot did not decode"));
        assert_eq!(timestamp, 1_700_000_000);
        assert_eq!(decoded_token, Some(token));
        // Rebuild totals and classification exactly as the GUI does.
        loaded.reproject(Metric::Bytes, false, true);
        crate::cleanup::disk_usage::classify::classify(&mut loaded);
        assert_eq!(loaded.len(), tree.len());
        assert_eq!(loaded.allocated(0), tree.allocated(0));
        assert_eq!(loaded.files(0), tree.files(0));
        for id in 0..tree.len() as u32 {
            assert_eq!(loaded.name(id), tree.name(id));
            assert_eq!(loaded.path_of(id), tree.path_of(id));
            assert_eq!(loaded.allocated(id), tree.allocated(id));
            assert_eq!(loaded.kind(id), tree.kind(id));
            assert_eq!(
                crate::cleanup::disk_usage::category_of(&loaded, id),
                crate::cleanup::disk_usage::category_of(&tree, id)
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_or_truncated_snapshots_are_rejected() {
        let (root, tree) = fixture_tree("corrupt");
        let bytes = encode_tree(&tree, 10, None).unwrap_or_else(|error| panic!("{error}"));
        assert!(decode_tree(&bytes[..bytes.len() - 1]).is_none());
        let mut wrong_magic = bytes.clone();
        wrong_magic[0] = b'X';
        assert!(decode_tree(&wrong_magic).is_none());
        let mut huge = bytes.clone();
        // Node count in the header set above MAX_NODES must be rejected.
        huge[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_tree(&huge).is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cache_paths_are_stable_and_distinct() {
        assert_eq!(cache_path("c:\\users\\dan"), cache_path("c:\\users\\dan"));
        assert_ne!(cache_path("c:\\users\\dan"), cache_path("c:\\users\\other"));
        assert!(
            cache_path("c:\\")
                .extension()
                .is_some_and(|extension| extension == "bin")
        );
    }
}
