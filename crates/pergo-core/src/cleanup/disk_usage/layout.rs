//! Squarified treemap layout (Bruls, Huizing and van Wijk).
//!
//! Grow a row of tiles while the worst aspect ratio inside it keeps
//! improving, then start a new row in the remaining space. That gives
//! the legible mosaic disk explorers use instead of the slivers a
//! naive slice-and-dice gives. Layout is pure pixel geometry over a
//! [`DiskTree`]: the same tree, area and options always produce the
//! same tiles, which is what makes it unit-testable without a window.
//! The view re-runs it only when the tree, viewport size, current
//! directory or metric changes.

use super::tree::{DiskTree, Metric};

/// An axis-aligned rectangle in viewport pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn right(&self) -> f32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn area(&self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }

    pub const fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    /// Shrink on every side, never past empty.
    #[must_use]
    pub fn inset(&self, padding: f32) -> Self {
        let w = (self.w - padding * 2.0).max(0.0);
        let h = (self.h - padding * 2.0).max(0.0);
        Self::new(self.x + padding, self.y + padding, w, h)
    }
}

/// What a tile stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileKind {
    /// One real node in the tree.
    Node(u32),
    /// The merged tail of a directory with more children than the cap:
    /// its area is still drawn so totals stay honest.
    Others {
        /// The directory whose children were merged.
        parent: u32,
        /// How many children the tile stands for.
        count: usize,
    },
}

/// One rectangle of the mosaic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub kind: TileKind,
    pub rect: Rect,
    /// Nesting level: 0 tiles are children of the laid-out root.
    pub depth: u32,
    /// The band a subdivided directory keeps for its name. Children
    /// are laid out below it, and the band belongs to the parent for
    /// hit-testing, so a parent is reachable at its header.
    pub header: Option<Rect>,
}

/// How much of the tree to draw, and how finely.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutOptions {
    /// Nesting levels drawn at once; 1 draws only the root's children.
    pub max_depth: u32,
    /// Gap between siblings inside a directory.
    pub padding: f32,
    /// Gap between top-level directories: wider, so the first level
    /// reads before the detail inside it.
    pub padding_outer: f32,
    /// Tiles narrower or shorter than this (px) are dropped.
    pub min_tile: f32,
    /// Children kept per directory; the tail merges into `Others`.
    pub max_children: usize,
    /// Height of the name band for top-level directories.
    pub header: f32,
    /// Height of the slimmer band for deeper open directories.
    pub header_inner: f32,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            max_depth: 4,
            padding: 2.0,
            padding_outer: 4.0,
            min_tile: 5.0,
            max_children: 96,
            header: 20.0,
            header_inner: 15.0,
        }
    }
}

fn metric_value(tree: &DiskTree, metric: Metric, id: u32) -> f64 {
    let value = match metric {
        Metric::Bytes => tree.allocated(id),
        Metric::ApparentBytes => tree.apparent_bytes(id),
        Metric::Files => u64::from(tree.files(id)),
    };
    value as f64
}

/// Lay out everything beneath `root` inside `area`. Tiles come out
/// parent-first, then children, so painters draw in order and
/// [`hit`] can take the last match for the deepest tile.
pub fn layout(
    tree: &DiskTree,
    root: u32,
    area: Rect,
    metric: Metric,
    options: &LayoutOptions,
) -> Vec<Tile> {
    let mut tiles = Vec::new();
    place_children(
        tree, root, area, 0, metric, options, None, false, &mut tiles,
    );
    tiles
}

/// Per-node values for the matches-only layout. Negative values mark a
/// node whose own name matches (its whole subtree is included); positive
/// values are the summed value of matching descendants for ancestors.
struct FilteredValues {
    values: Vec<f64>,
}

fn filtered_values(tree: &DiskTree, needle: &str, metric: Metric) -> FilteredValues {
    let mut values = vec![0.0f64; tree.len()];
    for id in (1..tree.len()).rev() {
        let node = id as u32;
        let value = if crate::base::util::find_ascii_ci(tree.name(node), needle).is_some() {
            let value = metric_value(tree, metric, node);
            if value > 0.0 { -value } else { 0.0 }
        } else {
            values[id]
        };
        values[id] = value;
        if let Some(parent) = tree.parent(node) {
            values[parent as usize] += value.abs();
        }
    }
    FilteredValues { values }
}

/// Lay out only tiles whose name (or a descendant's name) matches
/// `needle` (lower-case already), plus the ancestor folders needed to
/// reach them. Each ancestor is sized by its matching descendants; a
/// matched node keeps its full subtree and normal size.
pub fn layout_filtered(
    tree: &DiskTree,
    root: u32,
    area: Rect,
    metric: Metric,
    options: &LayoutOptions,
    needle: &str,
) -> Vec<Tile> {
    if needle.is_empty() {
        return layout(tree, root, area, metric, options);
    }
    let filtered = filtered_values(tree, needle, metric);
    let mut tiles = Vec::new();
    place_children(
        tree,
        root,
        area,
        0,
        metric,
        options,
        Some(&filtered),
        false,
        &mut tiles,
    );
    tiles
}

#[allow(clippy::too_many_arguments)]
fn place_children(
    tree: &DiskTree,
    parent: u32,
    area: Rect,
    depth: u32,
    metric: Metric,
    options: &LayoutOptions,
    filter: Option<&FilteredValues>,
    full: bool,
    tiles: &mut Vec<Tile>,
) {
    let inset = if depth == 0 {
        options.padding_outer
    } else {
        options.padding
    };
    let area = area.inset(inset);
    if area.area() <= 0.0 {
        return;
    }
    let mut children: Vec<(u32, f64)> = tree
        .children(parent)
        .filter_map(|child| {
            let value = match filter {
                Some(filter) if !full => filter
                    .values
                    .get(child as usize)
                    .copied()
                    .unwrap_or(0.0)
                    .abs(),
                _ => metric_value(tree, metric, child),
            };
            (value > 0.0).then_some((child, value))
        })
        .collect();
    let cap = options.max_children.max(1);
    // Keep only the largest `cap` children: selecting the top `cap`
    // in linear time avoids sorting a huge directory (tens of
    // thousands of entries) just to merge its tail into `Others`.
    // The kept prefix is then sorted for the squarified row order.
    let descending =
        |a: &(u32, f64), b: &(u32, f64)| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal);
    // The dropped tail merges into one `Others` tile, so its count
    // and total are taken before truncating.
    let mut others: Option<(usize, f64)> = None;
    if children.len() > cap {
        children.select_nth_unstable_by(cap - 1, descending);
        let (count, sum) = children[cap..]
            .iter()
            .fold((0usize, 0.0f64), |acc, (_, value)| {
                (acc.0 + 1, acc.1 + value)
            });
        if sum > 0.0 {
            others = Some((count, sum));
        }
        children.truncate(cap);
    }
    children.sort_by(descending);

    let kept = children.len().min(cap);
    let mut values: Vec<f64> = children[..kept].iter().map(|(_, value)| *value).collect();
    if let Some((_, sum)) = others {
        values.push(sum);
    }
    let rects = squarify(&values, area);
    // Sibling separation comes from insetting every tile by half the
    // gap: neighbours end up one full gap apart, with the parent
    // area's own inset as the outer margin.
    let gap = if depth == 0 {
        options.padding_outer / 2.0
    } else {
        options.padding / 2.0
    };

    for (index, (child, _)) in children[..kept].iter().enumerate() {
        let Some(rect) = rects.get(index).copied().map(|rect| rect.inset(gap)) else {
            continue;
        };
        if rect.w < options.min_tile || rect.h < options.min_tile {
            continue;
        }
        let child_full = full
            || filter.is_some_and(|filter| {
                filter
                    .values
                    .get(*child as usize)
                    .is_some_and(|value| *value < 0.0)
            });
        place_tile(
            tree, *child, rect, depth, metric, options, filter, child_full, tiles,
        );
    }
    if let Some((count, _)) = others
        && let Some(rect) = rects.last().copied().map(|rect| rect.inset(gap))
        && rect.w >= options.min_tile
        && rect.h >= options.min_tile
    {
        tiles.push(Tile {
            kind: TileKind::Others { parent, count },
            rect,
            depth,
            header: None,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn place_tile(
    tree: &DiskTree,
    node: u32,
    rect: Rect,
    depth: u32,
    metric: Metric,
    options: &LayoutOptions,
    filter: Option<&FilteredValues>,
    full: bool,
    tiles: &mut Vec<Tile>,
) {
    let open = tree.kind(node).is_dir() && tree.has_children(node) && depth + 1 < options.max_depth;
    let mut header = None;
    let mut inner = rect;
    if open {
        let band = if depth == 0 {
            options.header
        } else {
            options.header_inner
        };
        if band > 0.0 && rect.h > band + options.min_tile * 2.0 && rect.w > options.min_tile * 2.0 {
            header = Some(Rect::new(rect.x, rect.y, rect.w, band));
            inner = Rect::new(rect.x, rect.y + band, rect.w, rect.h - band);
        }
    }
    tiles.push(Tile {
        kind: TileKind::Node(node),
        rect,
        depth,
        header,
    });
    if open {
        place_children(
            tree,
            node,
            inner,
            depth + 1,
            metric,
            options,
            filter,
            full,
            tiles,
        );
    }
}

/// Split `area` into one rectangle per value, proportional to it,
/// using the squarified algorithm. Returned in input order; zero
/// values get a zero rect.
pub fn squarify(values: &[f64], area: Rect) -> Vec<Rect> {
    let mut out = vec![Rect::default(); values.len()];
    let total: f64 = values.iter().sum();
    if total <= 0.0 || area.area() <= 0.0 {
        return out;
    }
    let scale = f64::from(area.area()) / total;
    let areas: Vec<f64> = values.iter().map(|value| value * scale).collect();
    let mut remaining = area;
    let mut start = 0usize;
    while start < areas.len() {
        if remaining.area() <= 0.0 {
            break;
        }
        let side = f64::from(remaining.w.min(remaining.h));
        let mut row_len = 1usize;
        let mut worst = worst_ratio(&areas[start..=start], side);
        while start + row_len < areas.len() {
            let candidate = worst_ratio(&areas[start..=start + row_len], side);
            if candidate < worst {
                worst = candidate;
                row_len += 1;
            } else {
                break;
            }
        }
        let row = &areas[start..start + row_len];
        let row_area: f64 = row.iter().sum();
        if remaining.w >= remaining.h {
            // Vertical column on the left.
            let width = (row_area / f64::from(remaining.h.max(1.0))) as f32;
            let mut y = remaining.y;
            for (slot, target_area) in out[start..start + row_len].iter_mut().zip(row.iter()) {
                let height = if width > 0.0 {
                    (target_area / f64::from(width)) as f32
                } else {
                    0.0
                };
                *slot = Rect::new(remaining.x, y, width, height.min(remaining.bottom() - y));
                y += height;
            }
            remaining = Rect::new(
                remaining.x + width,
                remaining.y,
                (remaining.w - width).max(0.0),
                remaining.h,
            );
        } else {
            // Horizontal row on top.
            let height = (row_area / f64::from(remaining.w.max(1.0))) as f32;
            let mut x = remaining.x;
            for (slot, target_area) in out[start..start + row_len].iter_mut().zip(row.iter()) {
                let width = if height > 0.0 {
                    (target_area / f64::from(height)) as f32
                } else {
                    0.0
                };
                *slot = Rect::new(x, remaining.y, width.min(remaining.right() - x), height);
                x += width;
            }
            remaining = Rect::new(
                remaining.x,
                remaining.y + height,
                remaining.w,
                (remaining.h - height).max(0.0),
            );
        }
        start += row_len;
    }
    out
}

fn worst_ratio(areas: &[f64], side: f64) -> f64 {
    if side <= 0.0 {
        return f64::INFINITY;
    }
    let side_sq = side * side;
    areas
        .iter()
        .filter(|area| **area > 0.0)
        .map(|area| (side_sq / area).max(area / side_sq))
        .fold(0.0f64, f64::max)
}

/// The deepest tile containing a point. Children are emitted after
/// their parent and inset inside it, so the last match in reverse
/// order is the most specific one.
pub fn hit(tiles: &[Tile], x: f32, y: f32) -> Option<&Tile> {
    tiles.iter().rev().find(|tile| tile.rect.contains(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleanup::disk_usage::scan::{ScanOptions, ScanProgress, scan};
    use std::path::Path;
    use std::sync::Arc;

    fn fixture_tree(name: &str, files: &[(&str, usize)]) -> (std::path::PathBuf, DiskTree) {
        let root = Path::new("target")
            .join("test-disk-layout")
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
        let tree = scan(
            &root,
            &ScanOptions::default(),
            &Arc::new(ScanProgress::new()),
        )
        .unwrap_or_else(|error| panic!("scan {root:?}: {error}"));
        (root, tree)
    }

    fn flat_options() -> LayoutOptions {
        LayoutOptions {
            max_depth: 1,
            padding: 0.0,
            padding_outer: 0.0,
            min_tile: 0.0,
            max_children: 96,
            header: 0.0,
            header_inner: 0.0,
        }
    }

    #[test]
    fn squarify_conserves_area() {
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let rects = squarify(&[50.0, 25.0, 25.0], area);
        let total: f32 = rects.iter().map(Rect::area).sum();
        assert!((total - 10_000.0).abs() < 1.0, "rects: {rects:?}");
        assert!(rects.iter().all(|rect| rect.area() > 0.0));
    }

    #[test]
    fn layout_covers_the_viewport() {
        let (root, tree) = fixture_tree(
            "cover",
            &[
                ("a/big.bin", 30_000),
                ("b/mid.bin", 20_000),
                ("c/small.bin", 5_000),
            ],
        );
        let tiles = layout(
            &tree,
            0,
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Metric::ApparentBytes,
            &flat_options(),
        );
        let total: f32 = tiles.iter().map(|tile| tile.rect.area()).sum();
        assert!(
            (total - 10_000.0).abs() < 5.0,
            "tiles: {tiles:?} total {total}"
        );
        assert_eq!(tiles.len(), 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tail_merges_into_others() {
        let mut files: Vec<(String, usize)> = Vec::new();
        for index in 0..50 {
            files.push((format!("d{index:02}/f.bin"), 200));
        }
        let owned: Vec<(&str, usize)> = files
            .iter()
            .map(|(path, bytes)| (path.as_str(), *bytes))
            .collect();
        let (root, tree) = fixture_tree("others", &owned);
        let mut options = flat_options();
        options.max_children = 5;
        let tiles = layout(
            &tree,
            0,
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Metric::ApparentBytes,
            &options,
        );
        let others_count = tiles
            .iter()
            .map(|tile| match tile.kind {
                TileKind::Others { count, .. } => count,
                TileKind::Node(_) => 0,
            })
            .sum::<usize>();
        assert_eq!(others_count, 45, "tiles: {tiles:?}");
        assert_eq!(tiles.len(), 6);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn hit_returns_deepest_tile() {
        let (root, tree) = fixture_tree(
            "hit",
            &[("outer/inner/deep.bin", 20_000), ("outer/other.bin", 5_000)],
        );
        let mut options = flat_options();
        options.max_depth = 3;
        let tiles = layout(
            &tree,
            0,
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Metric::ApparentBytes,
            &options,
        );
        let found =
            hit(&tiles, 50.0, 50.0).unwrap_or_else(|| panic!("a tile at centre in {tiles:?}"));
        // Centre should land inside the largest nested path, not the root child.
        let depth = found.depth;
        assert!(
            depth >= 1,
            "expected a nested tile, got depth {depth}: {tiles:?}"
        );
        assert!(hit(&tiles, 500.0, 500.0).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn filtered_layout_keeps_matches_and_ancestors() {
        let (root, tree) = fixture_tree(
            "filtered",
            &[
                ("alpha/needle.bin", 30_000),
                ("alpha/other.bin", 20_000),
                ("beta/keep/needle2.bin", 10_000),
            ],
        );
        let mut options = flat_options();
        options.max_depth = 4;
        let tiles = layout_filtered(
            &tree,
            0,
            Rect::new(0.0, 0.0, 200.0, 200.0),
            Metric::ApparentBytes,
            &options,
            "needle",
        );
        let names: Vec<String> = tiles
            .iter()
            .filter_map(|tile| match tile.kind {
                TileKind::Node(id) => Some(tree.name(id).to_string()),
                TileKind::Others { .. } => None,
            })
            .collect();
        assert!(names.iter().any(|name| name == "needle.bin"), "{names:?}");
        assert!(names.iter().any(|name| name == "needle2.bin"), "{names:?}");
        assert!(names.iter().any(|name| name == "alpha"), "{names:?}");
        assert!(names.iter().any(|name| name == "keep"), "{names:?}");
        assert!(!names.iter().any(|name| name == "other.bin"), "{names:?}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
