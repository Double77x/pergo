//! What a directory is, and whether its space can be had back.
//!
//! Colour in the treemap means a kind of data, a hatch means
//! reclaimable space, so "what is it" and "can it go" read off a tile
//! at a glance. Both answers come mostly from directory names: a short
//! lookup of well-known names (adapted from disktree's tables to
//! Windows shapes), parent inheritance, and sibling checks where a
//! name alone is too common to trust (`target` is build output only
//! beside a `Cargo.toml`). Classification is one byte per directory;
//! leaves inherit their parent directory's byte.

use super::tree::DiskTree;

/// A kind of data, for colour in the treemap and the sidebar legend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Category {
    /// Source code and checkouts.
    Code,
    /// Compilers, runtimes and package-manager installs.
    Toolchain,
    /// Installed programs (`Program Files`, Scoop apps).
    Apps,
    /// Operating-system trees Windows owns.
    System,
    /// Folders a sync client owns.
    Synced,
    /// Version-control object stores.
    Git,
    /// Music, video and other time-based media.
    Media,
    /// Documents and the desktop.
    Documents,
    /// Caches and other regenerable state.
    Cache,
    /// Agent worktrees and sandboxes.
    AgentScratch,
    /// Nothing recognisable.
    #[default]
    Other,
    /// Game installs and libraries.
    Games,
    /// Pictures, screenshots and camera rolls.
    Photos,
    /// Virtual machine and container disks.
    VirtualMachines,
    /// The Downloads folder.
    Downloads,
    /// Backup and archive folders.
    Backups,
}

impl Category {
    /// Categories the legend lists, in display order.
    pub const LEGEND: [Self; 15] = [
        Self::Code,
        Self::Toolchain,
        Self::Apps,
        Self::System,
        Self::Synced,
        Self::Git,
        Self::Media,
        Self::Documents,
        Self::Cache,
        Self::AgentScratch,
        Self::Games,
        Self::Photos,
        Self::VirtualMachines,
        Self::Downloads,
        Self::Backups,
    ];

    /// Sidebar and pane label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Code => "Code",
            Self::Toolchain => "Toolchains",
            Self::Apps => "Apps",
            Self::System => "System",
            Self::Synced => "Synced",
            Self::Git => "Git",
            Self::Media => "Media",
            Self::Documents => "Documents",
            Self::Cache => "Cache",
            Self::AgentScratch => "Agent scratch",
            Self::Other => "Other",
            Self::Games => "Games",
            Self::Photos => "Photos",
            Self::VirtualMachines => "Virtual machines",
            Self::Downloads => "Downloads",
            Self::Backups => "Backups",
        }
    }

    /// Palette slot index for this category (theme `data_colors` order).
    pub const fn index(self) -> usize {
        self.to_u8() as usize
    }

    pub(crate) const fn to_u8(self) -> u8 {
        match self {
            Self::Code => 0,
            Self::Toolchain => 1,
            Self::Apps => 2,
            Self::System => 3,
            Self::Synced => 4,
            Self::Git => 5,
            Self::Media => 6,
            Self::Documents => 7,
            Self::Cache => 8,
            Self::AgentScratch => 9,
            Self::Other => 10,
            Self::Games => 11,
            Self::Photos => 12,
            Self::VirtualMachines => 13,
            Self::Downloads => 14,
            Self::Backups => 15,
        }
    }

    pub(crate) const fn from_u8(code: u8) -> Self {
        match code {
            0 => Self::Code,
            1 => Self::Toolchain,
            2 => Self::Apps,
            3 => Self::System,
            4 => Self::Synced,
            5 => Self::Git,
            6 => Self::Media,
            7 => Self::Documents,
            8 => Self::Cache,
            9 => Self::AgentScratch,
            11 => Self::Games,
            12 => Self::Photos,
            13 => Self::VirtualMachines,
            14 => Self::Downloads,
            15 => Self::Backups,
            _ => Self::Other,
        }
    }
}

/// Why a directory's space can be had back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reclaim {
    /// A cache: whatever wrote it will write it again.
    Regenerable,
    /// Compiler or bundler output beside its sources.
    BuildOutput,
    /// Installed dependencies beside their manifest.
    Reinstallable,
    /// A package manager's content store.
    PackageStore,
    /// Temp folders.
    Temporary,
    /// A sync client's old versions.
    SyncHistory,
    /// Already in the Recycle Bin.
    Trash,
    /// Restore-point snapshots (recognised, but refused: see `guard`).
    Snapshots,
}

impl Reclaim {
    /// Reason text used in findings and the details pane.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Regenerable => "regenerable",
            Self::BuildOutput => "build output",
            Self::Reinstallable => "reinstallable",
            Self::PackageStore => "package store",
            Self::Temporary => "temporary",
            Self::SyncHistory => "sync history",
            Self::Trash => "trash",
            Self::Snapshots => "snapshots",
        }
    }

    pub(crate) const fn to_u8(self) -> u8 {
        match self {
            Self::Regenerable => 0,
            Self::BuildOutput => 1,
            Self::Reinstallable => 2,
            Self::PackageStore => 3,
            Self::Temporary => 4,
            Self::SyncHistory => 5,
            Self::Trash => 6,
            Self::Snapshots => 7,
        }
    }

    pub(crate) const fn from_u8(code: u8) -> Option<Self> {
        Some(match code {
            0 => Self::Regenerable,
            1 => Self::BuildOutput,
            2 => Self::Reinstallable,
            3 => Self::PackageStore,
            4 => Self::Temporary,
            5 => Self::SyncHistory,
            6 => Self::Trash,
            7 => Self::Snapshots,
            _ => return None,
        })
    }
}

pub(crate) const fn pack(category: Category, reclaim: Option<Reclaim>) -> u8 {
    let rec = match reclaim {
        None => 0,
        Some(reclaim) => reclaim.to_u8() + 1,
    };
    (category.to_u8() & 0x0F) | ((rec & 0x0F) << 4)
}

pub(crate) const fn unpack(byte: u8) -> (Category, Option<Reclaim>) {
    let category = Category::from_u8(byte & 0x0F);
    let reclaim = match byte >> 4 {
        0 => None,
        code => Reclaim::from_u8(code - 1),
    };
    (category, reclaim)
}

/// Category of a node. Leaves take their parent directory's category.
pub fn category_of(tree: &DiskTree, id: u32) -> Category {
    let mut current = id;
    loop {
        if tree.kind(current).is_dir() {
            return unpack(tree.class_byte(current)).0;
        }
        match tree.parent(current) {
            Some(parent) => current = parent,
            None => return Category::Other,
        }
    }
}

/// Reclaim reason of a node, inherited from its parent directory the
/// same way as [`category_of`].
pub fn reclaim_of(tree: &DiskTree, id: u32) -> Option<Reclaim> {
    let mut current = id;
    loop {
        if tree.kind(current).is_dir() {
            return unpack(tree.class_byte(current)).1;
        }
        current = tree.parent(current)?;
    }
}

/// Assign a category and reclaim reason to every directory in `tree`.
/// One top-down pass (parents precede children in the arena); a
/// directory's own name wins, otherwise it inherits its parent's
/// category. A top-level directory still unknown afterwards takes the
/// category of its largest recognisable child directory.
pub fn classify(tree: &mut DiskTree) {
    tree.ensure_classes();
    for id in 0..tree.len() as u32 {
        if !tree.kind(id).is_dir() {
            continue;
        }
        let name = tree.name(id).to_lowercase();
        let parent = tree.parent(id);
        // Parent names stay borrowed (case-insensitive compares in the
        // rules): only the node's own name is lowercased, once.
        let parent_name = parent.map_or("", |p| tree.name(p));
        let grandparent_name = parent
            .and_then(|p| tree.parent(p))
            .map_or("", |g| tree.name(g));
        let mut category = category_of_name(&name, parent_name, grandparent_name);
        if category.is_none()
            && let Some(parent) = parent
        {
            category = Some(unpack(tree.class_byte(parent)).0).filter(|c| *c != Category::Other);
        }
        let mut reclaim = reclaim_of_name(tree, id, &name, parent_name, grandparent_name);
        // A known cache tool folder inside a cache umbrella regenerates
        // with its parent.
        if reclaim.is_none()
            && let Some(parent) = parent
            && unpack(tree.class_byte(parent)).0 == Category::Cache
        {
            reclaim = Some(Reclaim::Regenerable);
        }
        tree.set_class_byte(id, pack(category.unwrap_or(Category::Other), reclaim));
    }
    adopt_largest_child_category(tree);
}

fn adopt_largest_child_category(tree: &mut DiskTree) {
    let top_level: Vec<u32> = tree.children(0).collect();
    for child in top_level {
        if !tree.kind(child).is_dir() {
            continue;
        }
        if unpack(tree.class_byte(child)).0 != Category::Other {
            continue;
        }
        let mut best: Option<(u64, Category)> = None;
        for grandchild in tree.children(child) {
            if !tree.kind(grandchild).is_dir() {
                continue;
            }
            let category = unpack(tree.class_byte(grandchild)).0;
            if category == Category::Other {
                continue;
            }
            let bytes = tree.allocated(grandchild);
            if best.is_none_or(|(size, _)| bytes > size) {
                best = Some((bytes, category));
            }
        }
        if let Some((_, category)) = best {
            let byte = tree.class_byte(child);
            let (_, reclaim) = unpack(byte);
            tree.set_class_byte(child, pack(category, reclaim));
        }
    }
}

/// The kind a directory announces by name (with parent context), if any.
fn category_of_name(name: &str, parent: &str, _grandparent: &str) -> Option<Category> {
    if parent.eq_ignore_ascii_case("scoop") && name == "apps" {
        return Some(Category::Apps);
    }
    if (parent.eq_ignore_ascii_case(".cargo") && name == "registry")
        || (parent.eq_ignore_ascii_case("go") && name == "pkg")
    {
        return Some(Category::Toolchain);
    }
    if is_git_store_name(name) {
        return Some(Category::Git);
    }
    if name.contains("worktree") || name == "sandboxes" || name == ".sandbox" {
        return Some(Category::AgentScratch);
    }
    Some(match name {
        ".git" | ".hg" | ".svn" => Category::Git,
        "node_modules" | "target" | ".pnpm-store" => Category::Code,
        ".cargo" | ".rustup" | ".nvm" | ".fnm" | ".volta" | ".pyenv" | "scoop" => {
            Category::Toolchain
        }
        "program files" | "program files (x86)" | "windowsapps" => Category::Apps,
        "windows"
        | "programdata"
        | "system volume information"
        | "recovery"
        | "boot"
        | "$recycle.bin" => Category::System,
        ".cache" | "cache" | "caches" | "temp" | "tmp" => Category::Cache,
        "music" | "videos" | "movies" => Category::Media,
        "pictures" | "photos" | "dcim" | "camera roll" | "screenshots" | "captures" => {
            Category::Photos
        }
        "documents" | "desktop" => Category::Documents,
        "downloads" => Category::Downloads,
        "steam"
        | "steamapps"
        | "steamlibrary"
        | "steamlibraries"
        | "epic games"
        | "epicgameslauncher"
        | "gog games"
        | "gog galaxy"
        | "battle.net"
        | "blizzard"
        | "riot games"
        | "ubisoft"
        | "ubisoft game launcher"
        | "ea games"
        | "origin games"
        | "xboxgames"
        | "games" => Category::Games,
        "virtual machines" | "virtualmachines" | "hyper-v" | "vms" | "wsl" | "docker"
        | "wsl.localhost" => Category::VirtualMachines,
        "backup" | "backups" | "archive" | "archives" | "system images" | "windowsimagebackup" => {
            Category::Backups
        }
        _ if is_synced_name(name) => Category::Synced,
        _ => return None,
    })
}

fn is_synced_name(name: &str) -> bool {
    name == "onedrive"
        || name.starts_with("onedrive ")
        || name == "dropbox"
        || name == "google drive"
        || name == "icloud drive"
        || name == "icloud-drive"
}

fn is_git_store_name(name: &str) -> bool {
    name == ".git"
}

/// Whether a directory carries a manifest-file sibling (or itself is
/// listed beside one), for the build/reinstallable checks.
fn has_child_named(tree: &DiskTree, id: u32, wanted: &str) -> bool {
    tree.children(id)
        .any(|child| tree.name(child).eq_ignore_ascii_case(wanted))
}

fn has_child_ending(tree: &DiskTree, id: u32, suffix: &str) -> bool {
    tree.children(id)
        .any(|child| ends_with_ascii_ci(tree.name(child), suffix))
}

/// ASCII case-insensitive suffix test without allocating a lowercased
/// copy of the entry name.
fn ends_with_ascii_ci(text: &str, suffix: &str) -> bool {
    let text = text.as_bytes();
    let suffix = suffix.as_bytes();
    text.len() >= suffix.len() && text[text.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

fn reclaim_of_name(
    tree: &DiskTree,
    id: u32,
    name: &str,
    parent: &str,
    grandparent: &str,
) -> Option<Reclaim> {
    let parent_id = tree.parent(id);
    let manifest_beside = |names: &[&str]| {
        parent_id.is_some_and(|parent| {
            names
                .iter()
                .any(|manifest| has_child_named(tree, parent, manifest))
        })
    };
    match name {
        "temp" | "tmp" => return Some(Reclaim::Temporary),
        "$recycle.bin" => return Some(Reclaim::Trash),
        "system volume information" => return Some(Reclaim::Snapshots),
        "node_modules" => {
            if manifest_beside(&[
                "package.json",
                "pnpm-workspace.yaml",
                "yarn.lock",
                "package-lock.json",
                "bun.lock",
                "bun.lockb",
            ]) {
                return Some(Reclaim::Reinstallable);
            }
            return None;
        }
        "target" => {
            if parent_id.is_some_and(|parent| has_child_named(tree, parent, "Cargo.toml")) {
                return Some(Reclaim::BuildOutput);
            }
            return None;
        }
        "bin" | "obj" => {
            if parent_id.is_some_and(|parent| {
                has_child_ending(tree, parent, ".csproj")
                    || has_child_named(tree, parent, "packages.config")
            }) {
                return Some(Reclaim::BuildOutput);
            }
            return None;
        }
        "dist" | "build" | "out" => {
            if manifest_beside(&["package.json", "cargo.toml", "pyproject.toml"]) {
                return Some(Reclaim::BuildOutput);
            }
            return None;
        }
        _ => {}
    }
    if matches!(name, "_cacache" | "_npx" | "_prebuilds") {
        return Some(Reclaim::PackageStore);
    }
    if parent.eq_ignore_ascii_case(".nuget") && name == "packages" {
        return Some(Reclaim::PackageStore);
    }
    if parent.eq_ignore_ascii_case(".cargo")
        && grandparent.eq_ignore_ascii_case("registry")
        && matches!(name, "cache" | "src")
    {
        return Some(Reclaim::PackageStore);
    }
    if parent.eq_ignore_ascii_case("store") && grandparent.eq_ignore_ascii_case("pnpm") {
        return Some(Reclaim::PackageStore);
    }
    if name == ".pnpm-store" {
        return Some(Reclaim::PackageStore);
    }
    if parent.eq_ignore_ascii_case("scoop") && name == "cache" {
        return Some(Reclaim::PackageStore);
    }
    if parent.eq_ignore_ascii_case("yarn") && name == "cache" {
        return Some(Reclaim::PackageStore);
    }
    if name == "cache" || name == ".cache" || name == "caches" || name.contains("cache") {
        return Some(Reclaim::Regenerable);
    }
    None
}

/// One "Worth a look" finding: a reclaimable directory, largest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finding {
    /// Directory node id.
    pub node: u32,
    /// Why its space can be had back.
    pub reason: Reclaim,
    /// Allocated bytes in its subtree.
    pub bytes: u64,
}

/// The largest reclaimable directories beneath the root, largest
/// first, never nested (their total is space counted once). Shared
/// cache umbrella folders are expanded into their children. Folder
/// sizes are allocated bytes under the tree's current projection;
/// callers pass a sensible `min_bytes` floor for the machine.
pub fn findings(tree: &DiskTree, min_bytes: u64, limit: usize) -> Vec<Finding> {
    let mut candidates: Vec<Finding> = Vec::new();
    // Straight scan over every directory: the arena is ordered so
    // parents are visited before children.
    for id in 0..tree.len() as u32 {
        if id == 0 || !tree.kind(id).is_dir() {
            continue;
        }
        let Some(reason) = reclaim_of(tree, id) else {
            continue;
        };
        let name = tree.name(id);
        if name.eq_ignore_ascii_case(".cache")
            || name.eq_ignore_ascii_case("cache")
            || name.eq_ignore_ascii_case("caches")
        {
            continue;
        }
        let bytes = tree.allocated(id);
        if bytes >= min_bytes && bytes > 0 {
            candidates.push(Finding {
                node: id,
                reason,
                bytes,
            });
        }
    }
    candidates.sort_by_key(|finding| std::cmp::Reverse(finding.bytes));
    let mut picked: Vec<Finding> = Vec::new();
    for candidate in candidates {
        if picked.iter().any(|finding| {
            tree.is_ancestor_of(finding.node, candidate.node)
                || tree.is_ancestor_of(candidate.node, finding.node)
        }) {
            continue;
        }
        picked.push(candidate);
        if picked.len() >= limit {
            break;
        }
    }
    picked
}

/// Legend totals: allocated bytes per category, partitioned by the
/// root's top-level children (plus files sitting in the root itself
/// under Other). Zero categories are omitted.
pub fn category_totals(tree: &DiskTree) -> Vec<(Category, u64)> {
    let mut totals: Vec<(Category, u64)> = Category::LEGEND
        .iter()
        .map(|category| (*category, 0u64))
        .collect();
    totals.push((Category::Other, 0));
    let add = |totals: &mut Vec<(Category, u64)>, category: Category, bytes: u64| {
        if let Some(slot) = totals.iter_mut().find(|(entry, _)| *entry == category) {
            slot.1 += bytes;
        }
    };
    for child in tree.children(0) {
        let category = category_of(tree, child);
        let bytes = tree.allocated(child);
        if bytes > 0 {
            add(&mut totals, category, bytes);
        }
    }
    totals.retain(|(_, bytes)| *bytes > 0);
    totals
}

/// Aggregates the view shows for a tree: reclaimable findings, the
/// category legend totals and the total reclaimable bytes. Computed
/// on the scan or cache-load worker thread so the UI thread only
/// copies them into state.
#[derive(Clone, Debug, Default)]
pub struct DiskAggregates {
    /// Largest reclaimable directories (see [`findings`]).
    pub findings: Vec<Finding>,
    /// Allocated bytes per category (see [`category_totals`]).
    pub category_totals: Vec<(Category, u64)>,
    /// Allocated bytes under topmost reclaimable directories.
    pub reclaimable_bytes: u64,
}

/// Compute [`DiskAggregates`] for `tree`. One linear pass per part;
/// call off the UI thread for large trees.
pub fn aggregates(tree: &DiskTree) -> DiskAggregates {
    let total = tree.allocated(0);
    let floor = if total > 10 * 1024 * 1024 * 1024 {
        100 * 1024 * 1024
    } else {
        10 * 1024 * 1024
    };
    DiskAggregates {
        findings: findings(tree, floor, 5),
        category_totals: category_totals(tree),
        reclaimable_bytes: reclaimable_total(tree),
    }
}

/// Allocated bytes under the topmost reclaimable directories (each
/// byte once). One forward pass over the arena: parents precede their
/// children, so a node is covered when its parent was already picked.
pub fn reclaimable_total(tree: &DiskTree) -> u64 {
    let len = tree.len();
    let mut covered = vec![false; len];
    let mut total = 0u64;
    for id in 0..len as u32 {
        if !tree.kind(id).is_dir() {
            continue;
        }
        if tree
            .parent(id)
            .is_some_and(|parent| covered.get(parent as usize).copied().unwrap_or(false))
        {
            if let Some(slot) = covered.get_mut(id as usize) {
                *slot = true;
            }
            continue;
        }
        let bytes = tree.allocated(id);
        if bytes > 0 && reclaim_of(tree, id).is_some() {
            total += bytes;
            if let Some(slot) = covered.get_mut(id as usize) {
                *slot = true;
            }
        }
    }
    total
}

/// Seconds in one day, for the age buckets.
const DAY: i64 = 86_400;

/// Age of a node's last modification, in buckets, for the Age colour
/// mode. Buckets follow how recently the data was touched rather than
/// what kind of data it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AgeBand {
    /// Changed within the last 7 days.
    Week,
    /// 7 to 30 days old.
    Month,
    /// 30 to 90 days old.
    Quarter,
    /// 90 to 365 days old.
    Year,
    /// Older than a year.
    Older,
    /// Last-write time was not recorded.
    Unknown,
}

impl AgeBand {
    /// All bands in display order.
    pub const ALL: [Self; 6] = [
        Self::Week,
        Self::Month,
        Self::Quarter,
        Self::Year,
        Self::Older,
        Self::Unknown,
    ];

    /// Sidebar legend label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Week => "Last 7 days",
            Self::Month => "Last 30 days",
            Self::Quarter => "Last 90 days",
            Self::Year => "Last year",
            Self::Older => "Older than a year",
            Self::Unknown => "Unknown",
        }
    }

    /// Palette slot index (theme `data_colors` order) for Age colours.
    pub const fn index(self) -> usize {
        match self {
            Self::Week => 0,
            Self::Month => 1,
            Self::Quarter => 2,
            Self::Year => 4,
            Self::Older => 6,
            Self::Unknown => 10,
        }
    }

    /// Bucket for a last-write time (Unix seconds; `0` means unknown)
    /// measured against `now` (Unix seconds).
    pub fn of(mtime: i64, now: i64) -> Self {
        if mtime <= 0 {
            return Self::Unknown;
        }
        let age = now.saturating_sub(mtime);
        if age <= 7 * DAY {
            Self::Week
        } else if age <= 30 * DAY {
            Self::Month
        } else if age <= 90 * DAY {
            Self::Quarter
        } else if age <= 365 * DAY {
            Self::Year
        } else {
            Self::Older
        }
    }
}

/// Allocated bytes per age band, partitioned by the root's top-level
/// children (the same split `category_totals` uses) so totals never
/// double count. Zero bands are omitted.
pub fn age_totals(tree: &DiskTree, now: i64) -> Vec<(AgeBand, u64)> {
    let mut totals: Vec<(AgeBand, u64)> = AgeBand::ALL.iter().map(|band| (*band, 0u64)).collect();
    for child in tree.children(0) {
        let bytes = tree.allocated(child);
        if bytes == 0 {
            continue;
        }
        let band = AgeBand::of(tree.mtime(child), now);
        if let Some(slot) = totals.iter_mut().find(|(entry, _)| *entry == band) {
            slot.1 += bytes;
        }
    }
    totals.retain(|(_, bytes)| *bytes > 0);
    totals
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleanup::disk_usage::scan::{ScanOptions, ScanProgress, scan};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    fn fixture(name: &str, files: &[(&str, usize)]) -> PathBuf {
        let root = Path::new("target")
            .join("test-disk-classify")
            .join(name)
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&root);
        for (relative, bytes) in files {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let content = vec![b'x'; *bytes];
            if let Err(error) = std::fs::write(&path, &content) {
                panic!("fixture write {path:?}: {error}");
            }
        }
        root
    }

    fn scanned(root: &Path) -> DiskTree {
        scan(
            root,
            &ScanOptions::default(),
            &Arc::new(ScanProgress::new()),
        )
        .unwrap_or_else(|error| panic!("scan {root:?}: {error}"))
    }

    fn find(tree: &DiskTree, suffix: &str) -> u32 {
        let mut found = None;
        for id in 0..tree.len() as u32 {
            if tree.path_of(id).ends_with(suffix) {
                found = Some(id);
                break;
            }
        }
        found.unwrap_or_else(|| {
            let all: Vec<String> = (0..tree.len() as u32)
                .map(|id| tree.path_of(id).display().to_string())
                .collect();
            panic!("no node ending {suffix}; paths: {all:?}")
        })
    }

    #[test]
    fn git_store_by_shape_and_name() {
        let root = fixture(
            "git",
            &[
                ("repo/.git/objects/pack/data.bin", 9000),
                ("repo/.git/HEAD", 10),
            ],
        );
        let tree = scanned(&root);
        let git = find(&tree, ".git");
        assert_eq!(category_of(&tree, git), Category::Git);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn node_modules_needs_a_manifest_sibling() {
        let root = fixture(
            "node",
            &[
                ("app/package.json", 20),
                ("app/node_modules/dep/index.js", 9000),
                ("bare/node_modules/dep/index.js", 9000),
            ],
        );
        let tree = scanned(&root);
        let with_manifest = find(&tree, "app/node_modules");
        let bare = find(&tree, "bare/node_modules");
        assert_eq!(
            reclaim_of(&tree, with_manifest),
            Some(Reclaim::Reinstallable)
        );
        assert_eq!(reclaim_of(&tree, bare), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn npm_exec_cache_is_a_package_store() {
        let root = fixture(
            "npx-cache",
            &[
                ("npm-cache/_cacache/index/data.bin", 9000),
                ("npm-cache/_npx/abc123/node_modules/tool/index.js", 9000),
                ("npm-cache/_prebuilds/tool.tgz", 9000),
                ("npm-cache/_logs/debug.log", 9000),
            ],
        );
        let tree = scanned(&root);
        assert_eq!(
            reclaim_of(&tree, find(&tree, "_npx")),
            Some(Reclaim::PackageStore)
        );
        assert_eq!(
            reclaim_of(&tree, find(&tree, "_prebuilds")),
            Some(Reclaim::PackageStore)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn target_needs_cargo_toml_beside_it() {
        let root = fixture(
            "target",
            &[
                ("crate/Cargo.toml", 20),
                ("crate/target/debug/app.bin", 9000),
                ("other/target/debug/app.bin", 9000),
            ],
        );
        let tree = scanned(&root);
        assert_eq!(
            reclaim_of(&tree, find(&tree, "crate/target")),
            Some(Reclaim::BuildOutput)
        );
        assert_eq!(reclaim_of(&tree, find(&tree, "other/target")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn findings_never_nest_and_skip_cache_umbrellas() {
        let root = fixture(
            "findings",
            &[
                ("work/node_modules/dep/index.js", 20000),
                ("work/package.json", 20),
                (".cache/bigtool/data.bin", 30000),
                ("plain/readme.txt", 20),
            ],
        );
        let tree = scanned(&root);
        let found = findings(&tree, 1000, 5);
        assert!(
            found
                .iter()
                .all(|finding| finding.node != find(&tree, ".cache")),
            "umbrella itself must not be a finding: {found:?}"
        );
        assert!(
            found
                .iter()
                .any(|finding| finding.node == find(&tree, ".cache/bigtool")),
            "tool subcache should surface: {found:?}"
        );
        assert!(
            found
                .iter()
                .any(|finding| finding.node == find(&tree, "work/node_modules")),
            "node_modules should surface: {found:?}"
        );
        for (index, finding) in found.iter().enumerate() {
            for other in found.iter().skip(index + 1) {
                assert!(
                    !tree.is_ancestor_of(finding.node, other.node)
                        && !tree.is_ancestor_of(other.node, finding.node),
                    "findings nest: {found:?}"
                );
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn category_totals_partition_the_root() {
        let root = fixture(
            "totals",
            &[
                ("Downloads/big.zip", 30000),
                ("Pictures/photo.bin", 20000),
                ("Music/song.flac", 10000),
                ("SteamLibrary/common/game.bin", 5000),
                ("Backups/old.bin", 4000),
            ],
        );
        let tree = scanned(&root);
        let totals = category_totals(&tree);
        let bytes_of = |category: Category| {
            totals
                .iter()
                .find(|(entry, _)| *entry == category)
                .map_or(0, |(_, bytes)| *bytes)
        };
        assert!(bytes_of(Category::Downloads) > 0, "totals: {totals:?}");
        assert!(bytes_of(Category::Photos) > 0, "totals: {totals:?}");
        assert!(bytes_of(Category::Media) > 0, "totals: {totals:?}");
        assert!(bytes_of(Category::Games) > 0, "totals: {totals:?}");
        assert!(bytes_of(Category::Backups) > 0, "totals: {totals:?}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
