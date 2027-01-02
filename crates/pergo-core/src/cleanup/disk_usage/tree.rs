//! Flat arena tree produced by a disk scan.
//!
//! Nodes live in one `Vec` in discovery order, so a parent always has a
//! smaller index than its children and one reverse pass aggregates
//! subtree totals. Node ids never move: a directory's children are
//! listed in a separate `order` array (one contiguous range per
//! directory, `first_child..first_child + child_count` into that
//! array), filled in a single batch when the directory was listed and
//! re-sorted by the active metric without touching the nodes. Paths
//! are never stored per node: [`DiskTree::path_of`] rebuilds one
//! from the root path plus the name chain to the root. Leaf names are
//! packed into one shared byte arena (`names`, addressed by offset
//! and length per node) instead of one `String` allocation per file:
//! on a multi-million-file scan that allocation-per-name was the
//! largest single memory and time cost.

use std::path::PathBuf;

/// Node is hidden (dot name or the Windows hidden attribute).
pub(crate) const FLAG_HIDDEN: u32 = 1;
/// Listing this node (or a directory it names) failed.
pub(crate) const FLAG_ERROR: u32 = 2;
/// A hardlink whose bytes were already counted under another name.
pub(crate) const FLAG_DEDUPED: u32 = 4;
/// A cloud-only directory that was not opened, so the scan would not
/// download its contents.
pub(crate) const FLAG_CLOUD_SKIPPED: u32 = 8;
/// Parent index of the scan root.
pub(crate) const NO_PARENT: u32 = u32::MAX;

/// What a node represents on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    /// A folder.
    Directory,
    /// A regular file.
    File,
    /// A symlink, junction or mounted folder. Never descended into
    /// unless the scan followed links.
    Link,
    /// Anything else (device, socket, ...).
    Other,
}

impl NodeKind {
    /// Whether this node is a folder.
    pub const fn is_dir(self) -> bool {
        matches!(self, Self::Directory)
    }
}

/// How a node's importance is ranked and sized in the view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Metric {
    /// Allocated bytes (what the file system reports for the file).
    #[default]
    Bytes,
    /// Apparent length (`ls -l` size).
    ApparentBytes,
    /// Number of files at or beneath the node.
    Files,
}

impl Metric {
    /// Toolbar label for the metric.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Bytes => "Size",
            Self::ApparentBytes => "Apparent size",
            Self::Files => "Files",
        }
    }
}

/// One scanned entry. Own sizes are the entry's own values; totals are
/// subtree sums under the current projection (see
/// [`DiskTree::reproject`]).
#[derive(Clone, Debug)]
pub(crate) struct DiskNode {
    pub own_allocated: u64,
    pub own_apparent: u64,
    pub total_allocated: u64,
    pub total_apparent: u64,
    /// Last write of this entry, Unix seconds (0 when unknown).
    pub mtime: i64,
    /// Latest last-write at or beneath this node.
    pub total_mtime: i64,
    /// Byte offset of this node's leaf name in `DiskTree.names`.
    pub name_off: u32,
    /// Length of the leaf name in `DiskTree.names`.
    pub name_len: u32,
    pub parent: u32,
    pub first_child: u32,
    pub child_count: u32,
    pub total_files: u32,
    pub total_dirs: u32,
    pub total_links: u32,
    pub total_errors: u32,
    pub flags: u32,
    pub kind: NodeKind,
}

impl DiskNode {
    pub(crate) const fn new(name_off: u32, name_len: u32, kind: NodeKind, parent: u32) -> Self {
        Self {
            own_allocated: 0,
            own_apparent: 0,
            total_allocated: 0,
            total_apparent: 0,
            mtime: 0,
            total_mtime: 0,
            name_off,
            name_len,
            kind,
            parent,
            first_child: 0,
            child_count: 0,
            total_files: 0,
            total_dirs: 0,
            total_links: 0,
            total_errors: 0,
            flags: 0,
        }
    }

    pub(crate) const fn hidden(&self) -> bool {
        self.flags & FLAG_HIDDEN != 0
    }

    /// Own allocated bytes as aggregated: a deduplicated hardlink
    /// contributes nothing, its bytes live under the first name.
    pub(crate) const fn effective_allocated(&self) -> u64 {
        if self.flags & FLAG_DEDUPED != 0 && matches!(self.kind, NodeKind::File) {
            0
        } else {
            self.own_allocated
        }
    }

    /// Apparent bytes as aggregated, with the same hardlink rule.
    pub(crate) const fn effective_apparent(&self) -> u64 {
        if self.flags & FLAG_DEDUPED != 0 && matches!(self.kind, NodeKind::File) {
            0
        } else {
            self.own_apparent
        }
    }
}

/// A scanned folder tree plus its current projection (metric, apparent
/// size, hidden inclusion) and per-directory classification bytes.
#[derive(Clone, Debug)]
pub struct DiskTree {
    pub(super) root_path: PathBuf,
    pub(super) nodes: Vec<DiskNode>,
    /// Packed leaf names (UTF-8 bytes, no separators; each node
    /// addresses its slice by `name_off`/`name_len`).
    pub(super) names: Vec<u8>,
    /// Child ids grouped by parent range. Nodes themselves never move,
    /// so ids recorded during the scan (parent links, hardlink
    /// identities, GUI selection) stay valid across re-sorts.
    pub(super) order: Vec<u32>,
    /// One packed classification code per node (see `classify`): the
    /// category (12 bits) and optional reclaim reason (4 bits).
    pub(super) classes: Vec<u16>,
    pub(super) metric: Metric,
    pub(super) apparent: bool,
    pub(super) include_hidden: bool,
}

impl DiskTree {
    /// An empty tree holding only the root node for `root_path`.
    pub fn new(root_path: PathBuf) -> Self {
        let name = root_path.file_name().map_or_else(
            || root_path.to_string_lossy().into_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let mut tree = Self {
            root_path,
            nodes: Vec::new(),
            names: Vec::new(),
            order: Vec::new(),
            classes: Vec::new(),
            metric: Metric::Bytes,
            apparent: false,
            include_hidden: true,
        };
        tree.push_named(&name, NodeKind::Directory, NO_PARENT);
        tree
    }

    /// Append a node with `name` packed into the names arena,
    /// returning its id. Ids stay stable for the life of the tree:
    /// reprojection only re-sorts children within their ranges and
    /// recomputes totals.
    pub(crate) fn push_named(&mut self, name: &str, kind: NodeKind, parent: u32) -> u32 {
        let name_off = u32::try_from(self.names.len()).unwrap_or(u32::MAX);
        let name_len = u32::try_from(name.len()).unwrap_or(u32::MAX);
        self.names.extend_from_slice(name.as_bytes());
        let id = u32::try_from(self.nodes.len()).unwrap_or(u32::MAX);
        self.nodes
            .push(DiskNode::new(name_off, name_len, kind, parent));
        self.classes.push(0);
        id
    }

    /// Bytes held by the packed names arena (scan-memory reporting).
    #[cfg(test)]
    pub(crate) fn names_bytes(&self) -> usize {
        self.names.len()
    }

    pub(crate) fn node_mut(&mut self, id: u32) -> Option<&mut DiskNode> {
        self.nodes.get_mut(id as usize)
    }

    /// Current length of the child-order array; the scanner records it
    /// as a directory's `first_child` before appending that
    /// directory's children, so each directory's range stays contiguous.
    pub(crate) fn order_len(&self) -> usize {
        self.order.len()
    }

    /// Append one child id to the order array (see [`Self::order_len`]).
    pub(crate) fn push_order(&mut self, child: u32) {
        self.order.push(child);
    }

    /// The scan root path, as passed to the scan.
    pub fn root_path(&self) -> &std::path::Path {
        &self.root_path
    }

    /// Total node count, root included.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the tree holds no nodes beyond the root.
    pub fn is_empty(&self) -> bool {
        self.nodes.len() <= 1
    }

    /// The active metric.
    pub const fn metric(&self) -> Metric {
        self.metric
    }

    /// Whether sizes currentlyproject apparent lengths.
    pub const fn apparent(&self) -> bool {
        self.apparent
    }

    /// Whether hidden entries currently count in totals.
    pub const fn include_hidden(&self) -> bool {
        self.include_hidden
    }

    /// Leaf name of a node (never a full path).
    pub fn name(&self, id: u32) -> &str {
        let Some(node) = self.nodes.get(id as usize) else {
            return "";
        };
        let start = node.name_off as usize;
        let end = start.saturating_add(node.name_len as usize);
        let bytes = self.names.get(start..end).unwrap_or(&[]);
        std::str::from_utf8(bytes).unwrap_or("")
    }

    /// What a node represents on disk.
    pub fn kind(&self, id: u32) -> NodeKind {
        self.nodes
            .get(id as usize)
            .map_or(NodeKind::Other, |node| node.kind)
    }

    /// Parent id, or `None` for the root.
    pub fn parent(&self, id: u32) -> Option<u32> {
        let parent = self.nodes.get(id as usize)?.parent;
        (parent != NO_PARENT).then_some(parent)
    }

    /// Direct children of a node, in ranked order.
    pub fn children(&self, id: u32) -> impl Iterator<Item = u32> + '_ {
        let (first, count) = self
            .nodes
            .get(id as usize)
            .map_or((0, 0), |node| (node.first_child, node.child_count));
        (first..first.saturating_add(count))
            .filter_map(|slot| self.order.get(slot as usize).copied())
            .filter(move |child| (*child as usize) < self.nodes.len())
    }

    /// Whether a node has any children.
    pub fn has_children(&self, id: u32) -> bool {
        self.nodes
            .get(id as usize)
            .is_some_and(|node| node.child_count > 0)
    }

    /// Subtree allocated bytes under the current projection.
    pub fn allocated(&self, id: u32) -> u64 {
        self.nodes
            .get(id as usize)
            .map_or(0, |node| node.total_allocated)
    }

    /// Subtree apparent bytes under the current projection.
    pub fn apparent_bytes(&self, id: u32) -> u64 {
        self.nodes
            .get(id as usize)
            .map_or(0, |node| node.total_apparent)
    }

    /// The node's own apparent length, before hardlink deduplication.
    pub fn own_apparent(&self, id: u32) -> u64 {
        self.nodes
            .get(id as usize)
            .map_or(0, |node| node.own_apparent)
    }

    /// Subtree size under the active metric (bytes or file count).
    pub fn size(&self, id: u32) -> u64 {
        match self.metric {
            Metric::Bytes => self.allocated(id),
            Metric::ApparentBytes => self.apparent_bytes(id),
            Metric::Files => u64::from(self.files(id)),
        }
    }

    /// Formatted size under `metric`: a byte size for the byte metrics,
    /// a comma-grouped count for files.
    pub fn size_text(&self, id: u32, metric: Metric) -> String {
        match metric {
            Metric::Files => crate::base::util::format_count(self.files(id) as usize),
            Metric::ApparentBytes => crate::base::util::format_bytes(self.apparent_bytes(id)),
            Metric::Bytes => crate::base::util::format_bytes(self.allocated(id)),
        }
    }

    /// File count at or beneath a node.
    pub fn files(&self, id: u32) -> u32 {
        self.nodes
            .get(id as usize)
            .map_or(0, |node| node.total_files)
    }

    /// Folder count at or beneath a node, including the node itself
    /// when it is a folder.
    pub fn dirs(&self, id: u32) -> u32 {
        self.nodes
            .get(id as usize)
            .map_or(0, |node| node.total_dirs)
    }

    /// Link count at or beneath a node.
    pub fn links(&self, id: u32) -> u32 {
        self.nodes
            .get(id as usize)
            .map_or(0, |node| node.total_links)
    }

    /// Unreadable-entry count at or beneath a node.
    pub fn errors(&self, id: u32) -> u32 {
        self.nodes
            .get(id as usize)
            .map_or(0, |node| node.total_errors)
    }

    /// Latest last-write at or beneath a node, Unix seconds.
    pub fn mtime(&self, id: u32) -> i64 {
        self.nodes
            .get(id as usize)
            .map_or(0, |node| node.total_mtime)
    }

    /// Whether a node is hidden (dot name or hidden attribute).
    pub fn is_hidden(&self, id: u32) -> bool {
        self.nodes.get(id as usize).is_some_and(DiskNode::hidden)
    }

    /// Whether listing this node failed somewhere at or beneath it.
    pub fn has_error(&self, id: u32) -> bool {
        self.errors(id) > 0
    }

    /// Full path of a node, rebuilt from the root path and name chain.
    pub fn path_of(&self, id: u32) -> PathBuf {
        if id == 0 {
            return self.root_path.clone();
        }
        let mut parts: Vec<&str> = Vec::new();
        let mut current = id;
        while current != 0 {
            let Some(node) = self.nodes.get(current as usize) else {
                break;
            };
            let parent = node.parent;
            parts.push(self.name(current));
            if parent == NO_PARENT {
                break;
            }
            current = parent;
        }
        let mut path = self.root_path.clone();
        for part in parts.iter().rev() {
            path.push(part);
        }
        path
    }

    /// Child-index crumbs from the root to a node.
    pub fn crumbs_of(&self, id: u32) -> Vec<usize> {
        let mut crumbs = Vec::new();
        let mut current = id;
        while current != 0 {
            let Some(node) = self.nodes.get(current as usize) else {
                break;
            };
            let parent = node.parent;
            if parent == NO_PARENT {
                break;
            }
            let parent_node = &self.nodes[parent as usize];
            let range_start = parent_node.first_child as usize;
            let range_end = range_start + parent_node.child_count as usize;
            let position = self.order[range_start..range_end.min(self.order.len())]
                .iter()
                .position(|child| *child == current)
                .unwrap_or(0);
            crumbs.push(position);
            current = parent;
        }
        crumbs.reverse();
        crumbs
    }

    /// Resolve crumbs (child indices from the root) to a node id.
    pub fn resolve(&self, crumbs: &[usize]) -> Option<u32> {
        let mut current = 0u32;
        for &crumb in crumbs {
            let node = self.nodes.get(current as usize)?;
            if crumb >= node.child_count as usize {
                return None;
            }
            let slot = node.first_child.checked_add(u32::try_from(crumb).ok()?)?;
            current = *self.order.get(slot as usize)?;
        }
        Some(current)
    }

    /// Resolve a full path under the scan root to a node id by name
    /// at each level (case-insensitive, as Windows compares). Used to
    /// restore view and selection after a rescan replaced the tree.
    pub fn resolve_path(&self, path: &std::path::Path) -> Option<u32> {
        let root_components: Vec<_> = self.root_path.components().collect();
        let path_components: Vec<_> = path.components().collect();
        // Compare the scan root case-insensitively too: Windows paths from
        // the registry or manager commands may spell the same folder in a
        // different case than the scan root.
        if path_components.len() < root_components.len()
            || !root_components
                .iter()
                .zip(&path_components)
                .all(|(root, path)| {
                    root.as_os_str()
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&path.as_os_str().to_string_lossy())
                })
        {
            return None;
        }
        let mut current = 0u32;
        for component in &path_components[root_components.len()..] {
            let name = component.as_os_str().to_string_lossy();
            current = self
                .children(current)
                .find(|&child| self.name(child).eq_ignore_ascii_case(&name))?;
        }
        Some(current)
    }

    /// Whether `ancestor` is `id` itself or one of its parents.
    pub fn is_ancestor_of(&self, ancestor: u32, id: u32) -> bool {
        let mut current = id;
        loop {
            if current == ancestor {
                return true;
            }
            match self.parent(current) {
                Some(parent) => current = parent,
                None => return false,
            }
        }
    }

    /// Packed classification code of a node (see `classify`).
    pub(crate) fn class_code(&self, id: u32) -> u16 {
        self.classes.get(id as usize).copied().unwrap_or(0)
    }

    pub(crate) fn set_class_code(&mut self, id: u32, code: u16) {
        if let Some(slot) = self.classes.get_mut(id as usize) {
            *slot = code;
        }
    }

    /// Grow the classification table to the node count. The scanner
    /// pushes a byte per node already; this keeps direct builders safe.
    pub(crate) fn ensure_classes(&mut self) {
        self.classes.resize(self.nodes.len(), 0);
    }

    /// Recompute subtree totals and child order for a new projection
    /// (metric, apparent size, hidden inclusion) without rescanning.
    /// Hidden nodes keep their own totals for direct display but add
    /// nothing to ancestors while excluded.
    pub fn reproject(&mut self, metric: Metric, apparent: bool, include_hidden: bool) {
        self.reproject_inner(metric, apparent, include_hidden, true);
    }

    /// Reproject without re-sorting child order. The canvas layout
    /// sorts by metric value itself, so a toggle that leaves the sort
    /// key unchanged (Apparent under the Files metric, say) only needs
    /// fresh totals; skipping the sort also keeps child-index crumbs
    /// pointing at the same nodes.
    pub fn reproject_totals(&mut self, metric: Metric, apparent: bool, include_hidden: bool) {
        self.reproject_inner(metric, apparent, include_hidden, false);
    }

    /// Change only the projection fields, leaving every total and
    /// the child order untouched. Valid when the hidden projection
    /// is unchanged: allocated/apparent/file totals are already
    /// computed for both metrics, so a metric or apparent toggle
    /// needs no tree walk at all. The layout pass reads values
    /// through the active metric itself, so tiles follow instantly.
    pub fn set_projection(&mut self, metric: Metric, apparent: bool) {
        self.metric = metric;
        self.apparent = apparent;
    }

    fn reproject_inner(
        &mut self,
        metric: Metric,
        apparent: bool,
        include_hidden: bool,
        sort: bool,
    ) {
        self.metric = metric;
        self.apparent = apparent;
        self.include_hidden = include_hidden;
        for node in &mut self.nodes {
            node.total_allocated = node.effective_allocated();
            node.total_apparent = node.effective_apparent();
            node.total_files = u32::from(matches!(node.kind, NodeKind::File));
            node.total_dirs = u32::from(node.kind.is_dir());
            node.total_links = u32::from(matches!(node.kind, NodeKind::Link));
            node.total_errors = u32::from(node.flags & FLAG_ERROR != 0);
            node.total_mtime = node.mtime;
        }
        for index in (1..self.nodes.len()).rev() {
            let Some(node) = self.nodes.get(index) else {
                continue;
            };
            if node.hidden() && !include_hidden {
                continue;
            }
            let parent = node.parent;
            if parent == NO_PARENT {
                continue;
            }
            let totals = (
                node.total_allocated,
                node.total_apparent,
                node.total_files,
                node.total_dirs,
                node.total_links,
                node.total_errors,
                node.total_mtime,
            );
            let Some(parent_node) = self.nodes.get_mut(parent as usize) else {
                continue;
            };
            parent_node.total_allocated += totals.0;
            parent_node.total_apparent += totals.1;
            parent_node.total_files += totals.2;
            parent_node.total_dirs += totals.3;
            parent_node.total_links += totals.4;
            parent_node.total_errors += totals.5;
            parent_node.total_mtime = parent_node.total_mtime.max(totals.6);
        }
        if !sort {
            return;
        }
        // Sort each directory's contiguous child range by metric value.
        let ranges: Vec<(u32, u32)> = self
            .nodes
            .iter()
            .filter(|node| node.kind.is_dir() && node.child_count > 1)
            .map(|node| (node.first_child, node.child_count))
            .collect();
        // One scratch buffer reused for every directory's ranking.
        let mut ranked: Vec<(u64, u32)> = Vec::new();
        for (first, count) in ranges {
            let start = first as usize;
            let end = start.saturating_add(count as usize).min(self.order.len());
            if start >= end {
                continue;
            }
            // Sort ids in the order array by their nodes' totals. The
            // nodes themselves never move, so every recorded id (parent
            // links, GUI selection, crumbs) stays valid.
            let metric = self.metric;
            ranked.clear();
            ranked.extend(self.order[start..end].iter().map(|&child| {
                let node = &self.nodes[child as usize];
                let value = match metric {
                    Metric::Bytes => node.total_allocated,
                    Metric::ApparentBytes => node.total_apparent,
                    Metric::Files => u64::from(node.total_files),
                };
                (value, child)
            }));
            ranked.sort_by_key(|(value, _)| std::cmp::Reverse(*value));
            for (slot, (_, child)) in self.order[start..end].iter_mut().zip(ranked.iter()) {
                *slot = *child;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn packed_names_round_trip() {
        let mut tree = DiskTree::new(PathBuf::from(r"C:\root"));
        let dir = tree.push_named("café dir", NodeKind::Directory, 0);
        let file = tree.push_named("données.bin", NodeKind::File, dir);
        tree.push_order(dir);
        tree.push_order(file);
        if let Some(node) = tree.node_mut(0) {
            node.child_count = 1;
        }
        if let Some(node) = tree.node_mut(dir) {
            node.first_child = 1;
            node.child_count = 1;
        }
        assert_eq!(tree.name(0), "root");
        assert_eq!(tree.name(dir), "café dir");
        assert_eq!(tree.name(file), "données.bin");
        assert_eq!(tree.name(999), "");
        assert_eq!(
            tree.path_of(file),
            PathBuf::from(r"C:\root")
                .join("café dir")
                .join("données.bin")
        );
        // Packed arena holds exactly the four names' bytes.
        assert_eq!(
            tree.names_bytes(),
            "root".len() + "café dir".len() + "données.bin".len()
        );
    }

    #[test]
    fn node_stays_packed() {
        // The names arena (Phase 5) removed the per-node `String`;
        // keep the node compact so a whole-drive scan of millions of
        // files does not quietly grow back.
        assert!(std::mem::size_of::<DiskNode>() <= 96);
    }
}
