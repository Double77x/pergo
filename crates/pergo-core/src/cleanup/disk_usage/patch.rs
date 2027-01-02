//! Incremental patch of a cached [`DiskTree`] from changed paths.
//!
//! The USN journal gives paths that changed since a snapshot's token.
//! Instead of walking the whole root again, each changed path is
//! inspected once and applied to the tree: present files update their
//! metadata, new files and folders are added (a new folder lists its
//! subtree once), and missing paths remove their subtree. Totals and
//! classification are then rebuilt on the compacted tree.
//!
//! Hard links: a changed file that reports more than one link, or a
//! listing that cannot be read for a changed path, makes the patch
//! fail so the caller falls back to a full scan. Hard links inside a
//! newly listed subtree are deduplicated within that subtree.
//!
//! Links are never followed here: a scan with `follow_links` is not
//! patched (`apply_changes` returns an error and the caller rescans).

use super::classify::{self, DiskAggregates};
use super::scan::ScanOptions;
use super::tree::{
    DiskNode, DiskTree, FLAG_CLOUD_SKIPPED, FLAG_DEDUPED, FLAG_ERROR, FLAG_HIDDEN, NO_PARENT,
    NodeKind,
};
use super::usn::{self, ChangeToken, ChangedPath, JournalChanges, is_under, path_key};
use super::winlist::{self, RawEntry, RawKind};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What one changed path looks like on disk right now.
#[derive(Clone, Copy, Debug)]
struct EntryStat {
    kind: NodeKind,
    allocated: u64,
    apparent: u64,
    mtime: i64,
    hidden: bool,
    cloud_skipped: bool,
    links: u32,
}

/// Result of inspecting one changed path.
#[derive(Clone, Copy, Debug)]
enum Probe {
    Present(EntryStat),
    Missing,
    Failed,
}

#[cfg(windows)]
struct ProbeHandle(windows::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for ProbeHandle {
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

const ATTR_DIRECTORY: u32 = 0x10;
const ATTR_REPARSE: u32 = 0x400;
const ATTR_CLOUD: u32 = 0x4_0000 | 0x40_0000;
const TAG_NAME_SURROGATE: u32 = 0x2000_0000;

#[cfg(windows)]
fn probe_path(path: &Path) -> Probe {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_TAG_INFO, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FILE_STANDARD_INFO, FileAttributeTagInfo, FileBasicInfo, FileStandardInfo,
        GetFileInformationByHandleEx, OPEN_EXISTING,
    };
    use windows::core::PCWSTR;

    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let opened = {
        #[allow(unsafe_code)]
        unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        }
    };
    let handle = match opened {
        Ok(handle) => ProbeHandle(handle),
        Err(error) => {
            let code = error.code().0 as u32 & 0xFFFF;
            return if matches!(code, 2 | 3) {
                Probe::Missing
            } else {
                Probe::Failed
            };
        }
    };
    let mut standard = FILE_STANDARD_INFO::default();
    let ok = {
        #[allow(unsafe_code)]
        unsafe {
            GetFileInformationByHandleEx(
                handle.0,
                FileStandardInfo,
                std::ptr::from_mut(&mut standard).cast(),
                u32::try_from(std::mem::size_of::<FILE_STANDARD_INFO>()).unwrap_or(u32::MAX),
            )
            .is_ok()
        }
    };
    if !ok {
        return Probe::Failed;
    }
    let mut basic = FILE_BASIC_INFO::default();
    let ok = {
        #[allow(unsafe_code)]
        unsafe {
            GetFileInformationByHandleEx(
                handle.0,
                FileBasicInfo,
                std::ptr::from_mut(&mut basic).cast(),
                u32::try_from(std::mem::size_of::<FILE_BASIC_INFO>()).unwrap_or(u32::MAX),
            )
            .is_ok()
        }
    };
    let attrs = if ok {
        basic.FileAttributes
    } else {
        return Probe::Failed;
    };
    let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
    let tagged = {
        #[allow(unsafe_code)]
        unsafe {
            GetFileInformationByHandleEx(
                handle.0,
                FileAttributeTagInfo,
                std::ptr::from_mut(&mut tag).cast(),
                u32::try_from(std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>()).unwrap_or(u32::MAX),
            )
            .is_ok()
        }
    };
    let reparse_tag = if tagged { tag.ReparseTag } else { 0 };
    let attrs_all = if tagged && tag.FileAttributes != 0 {
        tag.FileAttributes
    } else {
        attrs
    };
    let kind = if attrs_all & ATTR_REPARSE != 0 && reparse_tag & TAG_NAME_SURROGATE != 0 {
        NodeKind::Link
    } else if attrs_all & ATTR_DIRECTORY != 0 {
        NodeKind::Directory
    } else {
        NodeKind::File
    };
    let hidden = attrs_all & 0x2 != 0
        || path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'));
    let cloud_skipped = kind == NodeKind::Directory && attrs_all & ATTR_CLOUD != 0;
    let (allocated, apparent) = if kind == NodeKind::File {
        (
            u64::try_from(standard.AllocationSize).unwrap_or(0),
            u64::try_from(standard.EndOfFile).unwrap_or(0),
        )
    } else {
        (0, 0)
    };
    Probe::Present(EntryStat {
        kind,
        allocated,
        apparent,
        mtime: winlist::unix_seconds(basic.LastWriteTime),
        hidden,
        cloud_skipped,
        links: standard.NumberOfLinks,
    })
}

#[cfg(not(windows))]
fn probe_path(path: &Path) -> Probe {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Probe::Missing;
    };
    let kind = if meta.is_dir() {
        NodeKind::Directory
    } else if meta.file_type().is_symlink() {
        NodeKind::Link
    } else {
        NodeKind::File
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |duration| i64::try_from(duration.as_secs()).unwrap_or(0));
    let len = if kind == NodeKind::File {
        meta.len()
    } else {
        0
    };
    Probe::Present(EntryStat {
        kind,
        allocated: len,
        apparent: len,
        mtime,
        hidden: path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.')),
        cloud_skipped: false,
        links: 1,
    })
}

/// Working state while a patch is applied: dead nodes to remove, and
/// lookups for nodes added since the patch started (their parent's
/// child ranges are only rebuilt at the end).
struct PatchState {
    dead: Vec<bool>,
    new_children: HashMap<(u32, String), u32>,
    children_added: HashMap<u32, Vec<u32>>,
    volume: u64,
    hardlink_seen: HashSet<(u64, u128)>,
}

impl PatchState {
    fn new(tree: &DiskTree) -> Self {
        Self {
            dead: vec![false; tree.len()],
            new_children: HashMap::new(),
            children_added: HashMap::new(),
            volume: winlist::volume_serial(tree.root_path()),
            hardlink_seen: HashSet::new(),
        }
    }
}

/// Resolve `path` under the tree root to a node, including nodes added
/// earlier in this patch and skipping nodes marked dead.
fn resolve_patched(tree: &DiskTree, state: &PatchState, path: &Path) -> Option<u32> {
    let root_components: Vec<_> = tree.root_path().components().collect();
    let path_components: Vec<_> = path.components().collect();
    if path_components.len() < root_components.len() {
        return None;
    }
    for (root, part) in root_components.iter().zip(&path_components) {
        if !root
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&part.as_os_str().to_string_lossy())
        {
            return None;
        }
    }
    let mut current = 0u32;
    for component in &path_components[root_components.len()..] {
        let name = component.as_os_str().to_string_lossy().to_lowercase();
        let added = state
            .new_children
            .get(&(current, name.clone()))
            .copied()
            .filter(|id| !state.dead.get(*id as usize).copied().unwrap_or(true));
        current = match added {
            Some(id) => id,
            None => tree.children(current).find(|&child| {
                !state.dead.get(child as usize).copied().unwrap_or(false)
                    && tree.name(child).eq_ignore_ascii_case(&name)
            })?,
        };
    }
    Some(current)
}

/// Mark `id` and its whole subtree for removal.
fn mark_dead(tree: &DiskTree, state: &mut PatchState, id: u32) {
    if id == 0 {
        return;
    }
    let mut stack = vec![id];
    while let Some(current) = stack.pop() {
        if let Some(slot) = state.dead.get_mut(current as usize) {
            if *slot {
                continue;
            }
            *slot = true;
        } else {
            continue;
        }
        for child in tree.children(current) {
            stack.push(child);
        }
        if let Some(added) = state.children_added.get(&current) {
            stack.extend(added.iter().copied());
        }
    }
}

fn node_flags(hidden: bool, cloud_skipped: bool) -> u32 {
    (if hidden { FLAG_HIDDEN } else { 0 }) | (if cloud_skipped { FLAG_CLOUD_SKIPPED } else { 0 })
}

fn add_node(
    tree: &mut DiskTree,
    state: &mut PatchState,
    parent: u32,
    name: &str,
    stat: &EntryStat,
) -> u32 {
    let id = tree.push_named(name, stat.kind, parent);
    state.dead.push(false);
    if let Some(node) = tree.node_mut(id) {
        node.own_allocated = stat.allocated;
        node.own_apparent = stat.apparent;
        node.mtime = stat.mtime;
        node.flags = node_flags(stat.hidden, stat.cloud_skipped);
    }
    state.new_children.insert((parent, name.to_lowercase()), id);
    state.children_added.entry(parent).or_default().push(id);
    id
}

/// List a newly added or newly hydrated directory into the tree.
fn scan_new_directory(tree: &mut DiskTree, state: &mut PatchState, dir_id: u32, dir_path: &Path) {
    let mut stack: Vec<(u32, PathBuf)> = vec![(dir_id, dir_path.to_path_buf())];
    let mut entries: Vec<RawEntry> = Vec::new();
    while let Some((node_id, path)) = stack.pop() {
        if let Ok(volume) = winlist::list_dir(&path, state.volume, &mut entries) {
            if state.volume == 0 && volume != 0 {
                state.volume = volume;
            }
        } else {
            if let Some(node) = tree.node_mut(node_id) {
                node.flags |= FLAG_ERROR;
            }
            continue;
        }
        for entry in entries.drain(..) {
            let kind = match entry.kind {
                RawKind::Directory => NodeKind::Directory,
                RawKind::File => NodeKind::File,
                RawKind::Link => NodeKind::Link,
                RawKind::Other => NodeKind::Other,
            };
            let deduped = entry.kind == RawKind::File
                && entry
                    .identity
                    .is_some_and(|identity| !state.hardlink_seen.insert(identity));
            let child = tree.push_named(&entry.name, kind, node_id);
            state.dead.push(false);
            if let Some(node) = tree.node_mut(child) {
                node.own_allocated = entry.allocated;
                node.own_apparent = entry.apparent;
                node.mtime = entry.mtime;
                let mut flags = node_flags(entry.hidden, entry.cloud_skipped);
                if deduped {
                    flags |= FLAG_DEDUPED;
                }
                node.flags = flags;
            }
            state
                .new_children
                .insert((node_id, entry.name.to_lowercase()), child);
            state.children_added.entry(node_id).or_default().push(child);
            if entry.kind == RawKind::Directory && !entry.cloud_skipped {
                stack.push((child, path.join(&entry.name)));
            }
        }
    }
}

fn add_present(
    tree: &mut DiskTree,
    state: &mut PatchState,
    path: &Path,
    stat: &EntryStat,
) -> Result<(), String> {
    let parent_path = path
        .parent()
        .ok_or_else(|| format!("changed path {} has no parent", path.display()))?;
    let parent = resolve_patched(tree, state, parent_path)
        .ok_or_else(|| format!("parent of {} is not in the tree", path.display()))?;
    if !tree.kind(parent).is_dir() {
        return Err(format!("parent of {} is not a folder", path.display()));
    }
    let name = path
        .file_name()
        .ok_or_else(|| format!("changed path {} has no name", path.display()))?
        .to_string_lossy()
        .into_owned();
    let id = add_node(tree, state, parent, &name, stat);
    if stat.kind == NodeKind::Directory && !stat.cloud_skipped {
        scan_new_directory(tree, state, id, path);
    }
    Ok(())
}

fn update_directory(tree: &mut DiskTree, id: u32, stat: &EntryStat) {
    if let Some(node) = tree.nodes.get_mut(id as usize) {
        node.mtime = stat.mtime;
        let keep_error = node.flags & FLAG_ERROR;
        node.flags = keep_error | node_flags(stat.hidden, stat.cloud_skipped);
    }
}

/// Apply `changes` (absolute paths under the root) to `tree` and
/// rebuild totals and classification. Returns the number of paths
/// processed, or an error when the patch cannot be done safely (the
/// caller then rescans).
pub fn apply_changes(
    tree: &mut DiskTree,
    changes: &[ChangedPath],
    options: &ScanOptions,
) -> Result<usize, String> {
    if options.follow_links {
        return Err("a scan that follows links is not patched incrementally".to_string());
    }
    let root_key = path_key(tree.root_path());
    let mut seen = HashSet::new();
    let mut probed: Vec<(PathBuf, bool, Probe, usize)> = Vec::new();
    for changed in changes {
        let key = path_key(&changed.path);
        if !is_under(&key, &root_key) || !seen.insert(key) {
            continue;
        }
        let probe = probe_path(&changed.path);
        if let Probe::Present(stat) = &probe
            && stat.kind == NodeKind::File
            && stat.links > 1
        {
            return Err(format!(
                "changed file {} has hard links",
                changed.path.display()
            ));
        }
        if matches!(probe, Probe::Failed) {
            return Err(format!("could not inspect {}", changed.path.display()));
        }
        let depth = changed.path.components().count();
        probed.push((changed.path.clone(), changed.moved_in, probe, depth));
    }
    if probed.is_empty() {
        return Ok(0);
    }
    let mut state = PatchState::new(tree);
    let applied = probed.len();

    // Remove vanished paths first. Marking a folder removes its whole
    // subtree, so a listed child that is also gone resolves to nothing
    // and is skipped.
    let mut missing: Vec<&(PathBuf, bool, Probe, usize)> = probed
        .iter()
        .filter(|(_, _, probe, _)| matches!(probe, Probe::Missing))
        .collect();
    missing.sort_by_key(|(_, _, _, depth)| *depth);
    for (path, _, _, _) in missing {
        if let Some(id) = resolve_patched(tree, &state, path) {
            mark_dead(tree, &mut state, id);
        }
    }

    // Present changes shallow to deep so a new folder exists before its
    // children are resolved.
    let mut present: Vec<&(PathBuf, bool, Probe, usize)> = probed
        .iter()
        .filter(|(_, _, probe, _)| matches!(probe, Probe::Present(_)))
        .collect();
    present.sort_by_key(|(_, _, _, depth)| *depth);
    for (path, moved_in, probe, _) in present {
        let Probe::Present(stat) = probe else {
            continue;
        };
        let stat = *stat;
        let key = path_key(path);
        if key == root_key {
            // The scanned root itself: refresh its flags and time.
            if let Some(node) = tree.nodes.get_mut(0) {
                node.mtime = stat.mtime;
                let keep_error = node.flags & FLAG_ERROR;
                node.flags = keep_error | node_flags(stat.hidden, stat.cloud_skipped);
            }
            continue;
        }
        match resolve_patched(tree, &state, path) {
            Some(id) => {
                let old_kind = tree.kind(id);
                if old_kind.is_dir() && stat.kind.is_dir() {
                    let old_cloud = tree
                        .nodes
                        .get(id as usize)
                        .is_some_and(|node| node.flags & FLAG_CLOUD_SKIPPED != 0);
                    if *moved_in {
                        // A folder was created or renamed onto this path:
                        // its cached contents cannot be trusted.
                        mark_dead(tree, &mut state, id);
                        add_present(tree, &mut state, path, &stat)?;
                    } else if old_cloud && !stat.cloud_skipped {
                        // Contents were never listed: refresh them.
                        if let Some(node) = tree.nodes.get_mut(id as usize) {
                            node.mtime = stat.mtime;
                            let keep_error = node.flags & FLAG_ERROR;
                            node.flags = keep_error | node_flags(stat.hidden, false);
                        }
                        let dir_path = tree.path_of(id);
                        scan_new_directory(tree, &mut state, id, &dir_path);
                    } else {
                        update_directory(tree, id, &stat);
                    }
                } else if !old_kind.is_dir() && !stat.kind.is_dir() {
                    if let Some(node) = tree.nodes.get_mut(id as usize) {
                        node.kind = stat.kind;
                        node.own_allocated = stat.allocated;
                        node.own_apparent = stat.apparent;
                        node.mtime = stat.mtime;
                        node.flags = node_flags(stat.hidden, stat.cloud_skipped);
                    }
                } else {
                    // Folder became a file or the other way around.
                    mark_dead(tree, &mut state, id);
                    add_present(tree, &mut state, path, &stat)?;
                }
            }
            None => add_present(tree, &mut state, path, &stat)?,
        }
    }

    // Parents precede their children in the arena, so one forward pass
    // catches any node whose parent was removed.
    let node_count = tree.len();
    for id in 1..node_count {
        if state.dead.get(id).copied().unwrap_or(false) {
            continue;
        }
        let parent = tree.nodes.get(id).map_or(NO_PARENT, |node| node.parent);
        if parent != NO_PARENT
            && state.dead.get(parent as usize).copied().unwrap_or(true)
            && let Some(slot) = state.dead.get_mut(id)
        {
            *slot = true;
        }
    }
    compact(tree, &state.dead);
    tree.reproject(options.metric, options.apparent, options.include_hidden);
    classify::classify(tree);
    Ok(applied)
}

/// Drop dead nodes, pack surviving names, and rebuild the child-order
/// ranges. Totals and sorting are left to `reproject`.
fn compact(tree: &mut DiskTree, dead: &[bool]) {
    let old_len = tree.nodes.len();
    let mut map = vec![u32::MAX; old_len];
    let mut nodes: Vec<DiskNode> = Vec::with_capacity(old_len);
    let mut names: Vec<u8> = Vec::with_capacity(tree.names.len());
    for (old_id, node) in tree.nodes.iter().enumerate() {
        if dead.get(old_id).copied().unwrap_or(false) {
            continue;
        }
        let new_id = u32::try_from(nodes.len()).unwrap_or(u32::MAX);
        if let Some(slot) = map.get_mut(old_id) {
            *slot = new_id;
        }
        let mut copy = node.clone();
        let start = copy.name_off as usize;
        let end = start.saturating_add(copy.name_len as usize);
        let slice = tree.names.get(start..end).unwrap_or(&[]);
        copy.name_off = u32::try_from(names.len()).unwrap_or(u32::MAX);
        copy.name_len = u32::try_from(slice.len()).unwrap_or(u32::MAX);
        names.extend_from_slice(slice);
        if copy.parent != NO_PARENT {
            copy.parent = map.get(copy.parent as usize).copied().unwrap_or(u32::MAX);
        }
        nodes.push(copy);
    }
    let count = nodes.len();
    for node in &mut nodes {
        node.first_child = 0;
        node.child_count = 0;
    }
    let mut counts = vec![0u32; count];
    for node in nodes.iter().skip(1) {
        if let Some(slot) = counts.get_mut(node.parent as usize) {
            *slot = slot.saturating_add(1);
        }
    }
    let mut first = vec![0u32; count];
    let mut cursor = vec![0u32; count];
    let mut total = 0u32;
    for parent in 0..count {
        first[parent] = total;
        cursor[parent] = total;
        total = total.saturating_add(counts[parent]);
    }
    let mut order = vec![0u32; total as usize];
    for (index, node) in nodes.iter().enumerate().skip(1) {
        let parent = node.parent as usize;
        if parent >= count {
            continue;
        }
        let slot = cursor[parent] as usize;
        let id = u32::try_from(index).unwrap_or(u32::MAX);
        if let Some(entry) = order.get_mut(slot) {
            *entry = id;
        }
        cursor[parent] = cursor[parent].saturating_add(1);
    }
    for parent in 0..count {
        nodes[parent].first_child = first[parent];
        nodes[parent].child_count = counts[parent];
    }
    tree.nodes = nodes;
    tree.names = names;
    tree.order = order;
    tree.classes = vec![0u16; count];
}

/// Result of refreshing an in-memory tree against the journal.
#[derive(Debug)]
pub enum DiskRefreshOutcome {
    /// Nothing under the root changed; the carried token is current.
    UpToDate {
        /// Token to keep with the tree, when known.
        token: Option<ChangeToken>,
    },
    /// The tree was patched in place (returned as a new tree) and is
    /// current at the carried token.
    Patched {
        /// The updated tree.
        tree: DiskTree,
        /// Aggregates for the updated tree.
        aggregates: DiskAggregates,
        /// Token after the applied changes.
        token: ChangeToken,
        /// Number of changed paths processed.
        changes: usize,
    },
    /// The journal cannot update this tree: rescan the root.
    Rescan,
}

/// Check `tree` against the journal from `token` and patch it when
/// only changed paths are reported. The tree is cloned only when a
/// patch is actually applied.
///
/// `saved_at` is the snapshot's save time when it came from the disk
/// cache. When the journal cannot be queried (for example without
/// elevation) a recent snapshot is kept as is until the reuse window
/// passes; a session tree passes `None` and rescans instead.
pub fn refresh_tree(
    tree: Arc<DiskTree>,
    root: &Path,
    options: &ScanOptions,
    token: Option<ChangeToken>,
    saved_at: Option<u64>,
) -> DiskRefreshOutcome {
    let recent = saved_at.is_some_and(super::cache::snapshot_is_recent);
    let Some(token) = token else {
        return if recent {
            DiskRefreshOutcome::UpToDate { token: None }
        } else {
            DiskRefreshOutcome::Rescan
        };
    };
    match usn::pending_changes(root, token) {
        Some(JournalChanges::UpToDate { token }) => {
            DiskRefreshOutcome::UpToDate { token: Some(token) }
        }
        Some(JournalChanges::Changed { paths, token }) => {
            let mut patched = Arc::unwrap_or_clone(tree);
            match apply_changes(&mut patched, &paths, options) {
                Ok(changes) => {
                    let aggregates = classify::aggregates(&patched);
                    DiskRefreshOutcome::Patched {
                        tree: patched,
                        aggregates,
                        token,
                        changes,
                    }
                }
                Err(_) => DiskRefreshOutcome::Rescan,
            }
        }
        None if recent => DiskRefreshOutcome::UpToDate { token: Some(token) },
        Some(JournalChanges::Rescan) | None => DiskRefreshOutcome::Rescan,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleanup::disk_usage::scan::{ScanProgress, scan};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    fn fixture(name: &str) -> PathBuf {
        let root = Path::new("target")
            .join("test-disk-patch")
            .join(name)
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(&root);
        root
    }

    fn scan_of(root: &Path) -> DiskTree {
        scan(
            root,
            &ScanOptions::default(),
            &Arc::new(ScanProgress::new()),
        )
        .unwrap_or_else(|error| panic!("scan {root:?}: {error}"))
    }

    fn snapshot(tree: &DiskTree) -> BTreeMap<String, (NodeKind, u64, u64)> {
        let mut out = BTreeMap::new();
        for id in 0..tree.len() as u32 {
            let path = tree
                .path_of(id)
                .strip_prefix(tree.root_path())
                .map_or_else(|_| tree.name(id).to_string(), |p| p.display().to_string());
            out.insert(
                path,
                (tree.kind(id), tree.allocated(id), tree.apparent_bytes(id)),
            );
        }
        out
    }

    #[test]
    fn patch_applies_file_and_folder_changes_like_a_rescan() {
        let root = fixture("changes");
        let _ = std::fs::create_dir_all(root.join("a/b"));
        let _ = std::fs::create_dir_all(root.join("c"));
        let _ = std::fs::write(root.join("a/one.bin"), vec![b'x'; 4_096]);
        let _ = std::fs::write(root.join("b/two.bin"), vec![b'x'; 2_048]);
        let _ = std::fs::write(root.join("c/three.txt"), vec![b'x'; 100]);
        let mut tree = scan_of(&root);

        // Changes after the snapshot.
        let _ = std::fs::write(root.join("a/new.bin"), vec![b'x'; 8_192]);
        let _ = std::fs::write(root.join("b/two.bin"), vec![b'x'; 16_384]);
        let _ = std::fs::remove_file(root.join("c/three.txt"));
        let _ = std::fs::remove_dir(root.join("c"));
        let _ = std::fs::create_dir_all(root.join("d/sub"));
        let _ = std::fs::write(root.join("d/sub/deep.bin"), vec![b'x'; 5_000]);

        let changes = [
            root.join("a/new.bin"),
            root.join("b/two.bin"),
            root.join("c/three.txt"),
            root.join("c"),
            root.join("d"),
            root.join("d/sub"),
            root.join("d/sub/deep.bin"),
            // A path outside the root is ignored.
            root.parent()
                .map_or_default(|parent| parent.join("outside.bin")),
        ];
        let changes: Vec<ChangedPath> = changes.into_iter().map(ChangedPath::at).collect();
        let applied = apply_changes(&mut tree, &changes, &ScanOptions::default())
            .unwrap_or_else(|error| panic!("patch failed: {error}"));
        assert_eq!(applied, 7);
        assert!(tree.resolve_path(&root.join("c")).is_none());
        assert!(tree.resolve_path(&root.join("a/new.bin")).is_some());
        assert!(tree.resolve_path(&root.join("d/sub/deep.bin")).is_some());

        let fresh = scan_of(&root);
        assert_eq!(tree.allocated(0), fresh.allocated(0));
        assert_eq!(tree.apparent_bytes(0), fresh.apparent_bytes(0));
        assert_eq!(tree.files(0), fresh.files(0));
        assert_eq!(snapshot(&tree), snapshot(&fresh));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn patch_handles_a_renamed_folder() {
        let root = fixture("rename");
        let _ = std::fs::create_dir_all(root.join("old/nested"));
        let _ = std::fs::write(root.join("old/nested/file.bin"), vec![b'x'; 6_000]);
        let mut tree = scan_of(&root);

        let _ = std::fs::rename(root.join("old"), root.join("new"));
        let changes = [
            ChangedPath::at(root.join("old")),
            ChangedPath {
                path: root.join("new"),
                moved_in: true,
            },
        ];
        apply_changes(&mut tree, &changes, &ScanOptions::default())
            .unwrap_or_else(|error| panic!("patch failed: {error}"));
        assert!(tree.resolve_path(&root.join("old")).is_none());
        assert!(
            tree.resolve_path(&root.join("new/nested/file.bin"))
                .is_some()
        );

        let fresh = scan_of(&root);
        assert_eq!(tree.allocated(0), fresh.allocated(0));
        assert_eq!(tree.files(0), fresh.files(0));
        assert_eq!(snapshot(&tree), snapshot(&fresh));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn patch_rejects_follow_links_scans() {
        let root = fixture("links");
        let _ = std::fs::write(root.join("one.bin"), vec![b'x'; 100]);
        let mut tree = scan_of(&root);
        let options = ScanOptions {
            follow_links: true,
            ..ScanOptions::default()
        };
        let result = apply_changes(
            &mut tree,
            &[ChangedPath::at(root.join("one.bin"))],
            &options,
        );
        assert!(result.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
