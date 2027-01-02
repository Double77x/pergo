//! The treemap canvas: tiles painted as quads (never one element per
//! tile), labels shaped straight into the paint pass and clipped to
//! their tile, hatch over reclaimable space, danger wash over marked
//! tiles, and signal/hover outlines on top. Layout is recomputed in
//! the canvas prepaint from the exact bounds, and the resulting tiles
//! are handed back through a shared slot for mouse hit-testing.

use super::super::PergoApp;
use crate::ui::theme;
use crate::ui::widgets::menu_item;
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::menu::ContextMenuExt;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::cleanup::disk_usage::{
    AgeBand, Category, DiskTree, Metric, Rect, Tile, TileKind, category_of, guard::refuse_reason,
    hit, layout, layout::LayoutOptions, layout_filtered, reclaim_of,
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// One-line hover text for a tile: name, size at the active metric,
/// category and reclaim reason. Rendered into the frame overlay on
/// every hover change (the stock tooltip caches its content at
/// hover start and goes stale tile to tile).
fn hover_text(tree: &DiskTree, node: u32, metric: Metric) -> String {
    let name = if node == 0 {
        tree.root_path().display().to_string()
    } else {
        tree.name(node).to_string()
    };
    let size = tree.size_text(node, metric);
    let mut text = format!("{name} · {size} · {}", category_of(tree, node).label());
    if let Some(reclaim) = reclaim_of(tree, node) {
        use std::fmt::Write as _;
        let _ = write!(text, " · {}", reclaim.label());
    }
    text
}

/// Darken a data fill with nesting depth so structure reads without
/// leaving the theme's hue family.
fn stepped_fill(mut fill: Hsla, depth: u32) -> Hsla {
    fill.l = (fill.l - 0.035 * (depth.min(6) as f32)).clamp(0.12, 0.85);
    fill
}

/// Small deterministic lightness jitter hashed from the node id, so
/// neighbouring tiles that share one colour still read as individual
/// blocks instead of one flat slab.
fn jittered_fill(mut fill: Hsla, node: u32) -> Hsla {
    let unit = ((node.wrapping_mul(0x9E37_79B1) >> 24) & 0xff) as f32 / 255.0;
    fill.l = (fill.l + (unit - 0.5) * 0.06).clamp(0.12, 0.85);
    fill
}

/// Fill colour for a category at a nesting depth: the active
/// theme's data colour for the category, stepped darker with depth
/// so nesting reads without leaving the theme's hue family. The
/// legend swatch form (no node) is the flat category colour.
pub(in crate::gui) fn category_fill(category: Category, depth: u32) -> Hsla {
    stepped_fill(theme::data_color(category.index()), depth)
}

/// Per-tile fill: the category fill with the node jitter so
/// neighbouring tiles of one category read as individual blocks.
fn tile_fill(category: Category, depth: u32, node: u32) -> Hsla {
    jittered_fill(category_fill(category, depth), node)
}

/// Age-mode fill: the theme data colour for the age band, stepped
/// darker with depth like the category fill.
pub(in crate::gui) fn age_fill(band: AgeBand, depth: u32) -> Hsla {
    stepped_fill(theme::data_color(band.index()), depth)
}

/// Per-tile age fill with the same deterministic jitter as
/// `tile_fill` so neighbouring tiles of one age still read as blocks.
fn age_tile_fill(band: AgeBand, depth: u32, node: u32) -> Hsla {
    jittered_fill(age_fill(band, depth), node)
}

fn label_color(fill: Hsla) -> Hsla {
    if fill.l > 0.62 {
        Hsla {
            h: 0.0,
            s: 0.0,
            l: 0.14,
            a: 0.92,
        }
    } else {
        Hsla {
            h: 0.0,
            s: 0.0,
            l: 0.97,
            a: 0.95,
        }
    }
}

/// ASCII case-insensitive substring test without allocating a
/// lowercased copy of `name` (per tile, per frame).
fn name_contains_ci(name: &str, needle_lower: &str) -> bool {
    util::find_ascii_ci(name, needle_lower).is_some()
}

fn is_covered(tree: &DiskTree, marked: &BTreeSet<u32>, node: u32) -> bool {
    if marked.is_empty() {
        return false;
    }
    let mut current = tree.parent(node);
    while let Some(parent) = current {
        if marked.contains(&parent) {
            return true;
        }
        current = tree.parent(parent);
    }
    false
}

/// Facts both paint passes need for one tile: its node, the node its
/// colour and size come from, its category, whether it is reclaimable
/// and the display name (allocated only for the merged `Others` tile).
struct TileFacts<'a> {
    node: Option<u32>,
    key_node: u32,
    category: Category,
    reclaimable: bool,
    name: std::borrow::Cow<'a, str>,
}

fn tile_facts<'a>(tree: &'a DiskTree, tile: &Tile, filter: &str) -> TileFacts<'a> {
    match tile.kind {
        TileKind::Node(node) => TileFacts {
            node: Some(node),
            key_node: node,
            category: category_of(tree, node),
            reclaimable: reclaim_of(tree, node).is_some(),
            name: std::borrow::Cow::Borrowed(tree.name(node)),
        },
        TileKind::Others { parent, count } => TileFacts {
            node: None,
            key_node: parent,
            category: category_of(tree, parent),
            reclaimable: reclaim_of(tree, parent).is_some(),
            name: if filter.is_empty() {
                // Unused when there is no filter.
                std::borrow::Cow::Borrowed("")
            } else {
                std::borrow::Cow::Owned(format!("Other {count} items"))
            },
        },
    }
}

/// Whether a tile passes the filter-text, category and reclaim
/// isolation filters (the shared rule for dimming and labels).
fn tile_matches(
    facts: &TileFacts<'_>,
    filter: &str,
    match_only: bool,
    category_filter: Option<Category>,
    reclaim_only: bool,
) -> bool {
    (match_only || filter.is_empty() || name_contains_ci(&facts.name, filter))
        && category_filter.is_none_or(|selected| selected == facts.category)
        && (!reclaim_only || facts.reclaimable)
}

/// Everything the mosaic needs for one frame, resolved by the caller.
pub(super) struct MosaicParams {
    pub(super) tree: Arc<DiskTree>,
    pub(super) view_root: u32,
    pub(super) metric: Metric,
    pub(super) max_depth: u32,
    pub(super) marked: BTreeSet<u32>,
    pub(super) hovered: Option<u32>,
    pub(super) selected: Option<u32>,
    /// Lower-cased trimmed filter text (empty = no filter).
    pub(super) filter: String,
    /// Legend isolation: when set, only this category keeps its colour.
    pub(super) category_filter: Option<Category>,
    /// Legend isolation: when set, only reclaimable tiles keep their colour.
    pub(super) reclaim_only: bool,
    /// Colour tiles by last-modified age instead of category.
    pub(super) age_mode: bool,
    /// Matches-only layout: draw only filter matches and their ancestors.
    pub(super) match_only: bool,
    /// Keyboard focus handle for the treemap canvas.
    pub(super) focus: FocusHandle,
    pub(super) tiles_out: Rc<RefCell<Vec<Tile>>>,
    /// False for the mid-scan preview mosaic: tiles paint and resize
    /// with the scan, but hover and clicks do nothing.
    pub(super) interactive: bool,
    /// Cached layout from the last prepaint (see `LayoutKey`).
    pub(super) layout_cache: LayoutCache,
    /// Bumped on every in-place tree change (reprojection).
    pub(super) layout_generation: u64,
    /// Shaped label lines reused across frames (see `ShapeCache`).
    pub(super) shaped_cache: ShapeCache,
    /// Persistent cursor cells shared with the app state.
    pub(super) mouse_pos: Rc<Cell<Point<Pixels>>>,
    pub(super) mouse_size: Rc<Cell<Size<Pixels>>>,
    pub(super) mouse_inside: Rc<Cell<bool>>,
}

/// Shared layout cache slot: the last computed tiles with their key.
pub(in crate::gui) type LayoutCache = Rc<RefCell<Option<(LayoutKey, Rc<Vec<Tile>>)>>>;

/// Identity of one shaped label line in the shape cache. Name lines
/// key on the node alone (names never change for a node id in a
/// living tree; the cache is cleared when a tree is replaced, so a
/// recycled tree address cannot collide). Size lines also key on
/// the metric and layout generation, because their text follows the
/// projection totals.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gui) struct ShapeKey {
    tree_ptr: usize,
    node: u32,
    /// `Others` tile count (0 for node tiles).
    extra: u32,
    /// 0 = name line, 1 = size line.
    kind: u8,
    /// Metric discriminant for size lines (0 for name lines).
    metric: u8,
    /// Layout generation for size lines (0 for name lines).
    generation: u64,
    weight: u8,
    size_bits: u32,
    scale_bits: u32,
    color: (u32, u32, u32, u32),
}

/// Shared shaped-line cache: text shaping is the dominant per-frame
/// cost of repainting labels, and a tile's name/size lines are
/// identical from frame to frame until the projection changes.
pub(in crate::gui) type ShapeCache =
    Rc<RefCell<std::collections::HashMap<ShapeKey, Rc<ShapedLine>>>>;

/// Identity of a cached layout: same tree allocation at the same
/// generation, same view and viewport, same metric and depth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::gui) struct LayoutKey {
    tree_ptr: usize,
    generation: u64,
    view_root: u32,
    metric: Metric,
    max_depth: u32,
    width_bits: u32,
    height_bits: u32,
    filter_hash: u64,
    match_only: bool,
}

/// The interactive treemap: a canvas inside a div that owns the mouse
/// handlers (hover selects for the details pane, click selects and
/// drills into directories).
pub(super) fn mosaic(params: &MosaicParams, cx: &mut Context<PergoApp>) -> impl IntoElement {
    let origin = Rc::new(Cell::new(Point::new(px(0.0), px(0.0))));
    let paint_origin = Rc::clone(&origin);
    let tiles_out = Rc::clone(&params.tiles_out);
    let paint_tiles_out = Rc::clone(&params.tiles_out);
    let tree = params.tree.clone();
    let paint_tree = params.tree.clone();
    let paint_marked = params.marked.clone();
    let hovered = params.hovered;
    let selected = params.selected;
    let paint_filter = params.filter.clone();
    let paint_category = params.category_filter;
    let paint_reclaim_only = params.reclaim_only;
    let paint_age_mode = params.age_mode;
    let paint_match_only = params.match_only;
    let filter_active = params.match_only && !params.filter.is_empty();
    let layout_filter_text = params.filter.clone();
    let layout_filter_hash = if filter_active {
        util::fnv1a64(params.filter.as_bytes())
    } else {
        0
    };
    let interactive = params.interactive;
    let metric = params.metric;
    let paint_metric = params.metric;
    let max_depth = params.max_depth;
    let view_root = params.view_root;
    let focus_handle = params.focus.clone();
    let focus_for_click = params.focus.clone();

    let hit_tiles = Rc::clone(&tiles_out);
    let hit_origin = Rc::clone(&origin);
    let menu_app = cx.entity().downgrade();
    // Hover overlay state: cursor position/size are written by the
    // mouse handlers and paint prepass, read when building the
    // overlay child below so it tracks the current tile each frame.
    let mouse_pos = Rc::clone(&params.mouse_pos);
    let mouse_size = Rc::clone(&params.mouse_size);
    let mouse_inside = Rc::clone(&params.mouse_inside);
    let paint_layout_cache = Rc::clone(&params.layout_cache);
    let layout_generation = params.layout_generation;
    let paint_shape_cache = Rc::clone(&params.shaped_cache);
    let move_pos = Rc::clone(&mouse_pos);
    let move_inside = Rc::clone(&mouse_inside);
    let hover_inside = Rc::clone(&mouse_inside);
    let paint_size = Rc::clone(&mouse_size);
    let mut element = div()
        .id("disk-treemap")
        .relative()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        // Card surface shows through the tile gaps as the separator.
        .bg(theme::card())
        .track_focus(&focus_handle)
        .on_key_down(cx.listener(
            move |this: &mut PergoApp, event: &KeyDownEvent, _window, cx| {
                if !interactive {
                    return;
                }
                this.disk_key(
                    event.keystroke.key.as_str(),
                    event.keystroke.modifiers.alt,
                    event.keystroke.modifiers.control,
                    cx,
                );
            },
        ))
        .on_mouse_move(cx.listener(
            move |this: &mut PergoApp, event: &MouseMoveEvent, _window, cx| {
                if !interactive {
                    return;
                }
                let origin = hit_origin.get();
                let x = (event.position.x - origin.x).as_f32();
                let y = (event.position.y - origin.y).as_f32();
                move_pos.set(point(px(x), px(y)));
                move_inside.set(true);
                let tiles = hit_tiles.borrow();
                if let Some(tile) = hit(&tiles, x, y)
                    && let TileKind::Node(node) = tile.kind
                    && this.disk.hovered != Some(node)
                {
                    this.disk.hovered = Some(node);
                    cx.notify();
                }
            },
        ))
        .on_any_mouse_down(
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                if !interactive {
                    return;
                }
                window.focus(&focus_for_click, cx);
                let origin = origin.get();
                let x = (event.position.x - origin.x).as_f32();
                let y = (event.position.y - origin.y).as_f32();
                let hit_kind = {
                    let tiles = tiles_out.borrow();
                    hit(&tiles, x, y).map(|tile| tile.kind)
                };
                match event.button {
                    MouseButton::Right => {
                        // Record the tile for the context menu builder, and
                        // select it so the pane and menu agree.
                        this.disk.context_tile = hit_kind;
                        if let Some(TileKind::Node(node)) = hit_kind {
                            this.disk.hovered = Some(node);
                            this.disk.selected = Some(node);
                        }
                        cx.notify();
                    }
                    MouseButton::Left => {
                        if let Some(TileKind::Node(node)) = hit_kind {
                            this.disk_select(node, true, cx);
                        }
                    }
                    _ => {}
                }
            }),
        )
        .on_hover(cx.listener(move |_this, hovered: &bool, _window, cx| {
            hover_inside.set(*hovered);
            if !*hovered {
                cx.notify();
            }
        }))
        .context_menu(move |menu, _window, cx| {
            if !interactive {
                return menu;
            }
            let Some(entity) = menu_app.upgrade() else {
                return menu;
            };
            let snapshot = {
                let app = entity.read(cx);
                let target = app
                    .disk
                    .context_tile
                    .filter(|kind| matches!(kind, TileKind::Node(_)))
                    .or_else(|| app.disk.hovered.map(TileKind::Node))
                    .or(app.disk.context_tile);
                (
                    target,
                    app.disk.tree.clone(),
                    app.disk.marked.clone(),
                    app.disk.root.clone(),
                )
            };
            let (target, tree, marked, root) = snapshot;
            let Some(tree) = tree else {
                return menu;
            };
            let (node, is_others) = match target {
                Some(TileKind::Node(node)) => (node, false),
                Some(TileKind::Others { parent, .. }) => (parent, true),
                None => (0, true),
            };
            let path = tree.path_of(node);
            let path_text = path.display().to_string();
            let is_dir = tree.kind(node).is_dir();
            let blocked = refuse_reason(&path, &root).is_some();
            let covering = is_covered(&tree, &marked, node);
            let is_marked = marked.contains(&node);
            let mut menu = menu;
            if !is_others && node != 0 {
                let mark_app = menu_app.clone();
                menu = menu.item(
                    menu_item(
                        AssetIconName::Trash,
                        if is_marked {
                            "Unmark"
                        } else {
                            "Mark for removal"
                        },
                    )
                    .disabled(blocked || covering)
                    .on_click(move |_, _, cx| {
                        let _ = mark_app.update(cx, |this, cx| {
                            this.disk.selected = Some(node);
                            this.disk.hovered = Some(node);
                            this.disk_toggle_mark(cx);
                        });
                    }),
                );
            }
            let open_app = menu_app.clone();
            menu = menu.item(
                menu_item(AssetIconName::FolderOpen, "Open location").on_click(move |_, _, cx| {
                    let _ = open_app.update(cx, |this, cx| {
                        this.disk.selected = Some(node);
                        this.disk.hovered = Some(node);
                        this.disk_open_location(cx);
                    });
                }),
            );
            if is_dir && !is_others {
                let scan_app = menu_app.clone();
                let scan_path = path.clone();
                menu = menu.item(
                    menu_item(AssetIconName::ChartPie, "Scan this folder").on_click(
                        move |_, _, cx| {
                            let scan_path = scan_path.clone();
                            let _ = scan_app.update(cx, |this, cx| {
                                this.open_disk_usage(scan_path, cx);
                            });
                        },
                    ),
                );
            }
            let copy_app = menu_app.clone();
            menu.item(
                menu_item(AssetIconName::Copy, "Copy path").on_click(move |_, _, cx| {
                    let text = path_text.clone();
                    let _ = copy_app.update(cx, |this, cx| {
                        this.copy_to_clipboard(text, "Path", cx);
                    });
                }),
            )
        })
        .child(
            canvas(
                move |bounds, window, _cx| {
                    paint_origin.set(bounds.origin);
                    paint_size.set(bounds.size);
                    // Reuse the last layout when nothing it depends on
                    // changed: hover and click frames then cost a
                    // cache hit instead of a full treemap layout.
                    let key = LayoutKey {
                        tree_ptr: Arc::as_ptr(&tree) as usize,
                        generation: layout_generation,
                        view_root,
                        metric,
                        max_depth,
                        width_bits: bounds.size.width.as_f32().to_bits(),
                        height_bits: bounds.size.height.as_f32().to_bits(),
                        filter_hash: layout_filter_hash,
                        match_only: filter_active,
                    };
                    if let Some((cached_key, tiles)) = &*paint_layout_cache.borrow()
                        && *cached_key == key
                    {
                        return tiles.clone();
                    }
                    // Header bands sized from the label type: tall
                    // enough for the full line height plus padding at
                    // every interface zoom, never clipped.
                    let name_size = 0.75 * window.rem_size().as_f32();
                    let area = Rect::new(
                        0.0,
                        0.0,
                        bounds.size.width.as_f32(),
                        bounds.size.height.as_f32(),
                    );
                    let options = LayoutOptions {
                        max_depth,
                        header: name_size * 2.1,
                        header_inner: name_size * 1.8,
                        ..LayoutOptions::default()
                    };
                    let tiles = if filter_active {
                        layout_filtered(
                            &tree,
                            view_root,
                            area,
                            metric,
                            &options,
                            &layout_filter_text,
                        )
                    } else {
                        layout(&tree, view_root, area, metric, &options)
                    };
                    paint_tiles_out.borrow_mut().clone_from(&tiles);
                    let shared = Rc::new(tiles);
                    *paint_layout_cache.borrow_mut() = Some((key, shared.clone()));
                    shared
                },
                move |bounds, tiles: Rc<Vec<Tile>>, window, cx| {
                    paint_mosaic(
                        &paint_tree,
                        &tiles,
                        bounds,
                        &paint_marked,
                        hovered,
                        selected,
                        &paint_filter,
                        paint_category,
                        paint_reclaim_only,
                        paint_age_mode,
                        paint_match_only,
                        paint_metric,
                        &paint_shape_cache,
                        layout_generation,
                        window,
                        cx,
                    );
                },
            )
            .absolute()
            .inset_0(),
        );
    // Hover overlay: rebuilt from current state every frame, so it
    // follows the tile under the cursor tile to tile instead of
    // showing the text captured when the hover began.
    if interactive
        && mouse_inside.get()
        && let Some(node) = params.hovered
    {
        let text = hover_text(&params.tree, node, params.metric);
        let pos = mouse_pos.get();
        let size = mouse_size.get();
        let left = if pos.x.as_f32() + 260.0 > size.width.as_f32() {
            (pos.x.as_f32() - 248.0).max(0.0)
        } else {
            pos.x.as_f32() + 12.0
        };
        let top = if pos.y.as_f32() + 64.0 > size.height.as_f32() {
            (pos.y.as_f32() - 40.0).max(0.0)
        } else {
            pos.y.as_f32() + 16.0
        };
        element = element.child(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .max_w(rems(20.))
                .px(theme::GAP_SM)
                .py(theme::GAP_XS)
                .rounded(theme::R_4)
                .bg(theme::overlay())
                .border_1()
                .border_color(theme::line())
                .child(
                    div()
                        .text_size(theme::FS_12)
                        .text_color(theme::text())
                        .child(text),
                ),
        );
    }
    element
}

#[allow(clippy::too_many_arguments)]
fn paint_mosaic(
    tree: &DiskTree,
    tiles: &[Tile],
    bounds: Bounds<Pixels>,
    marked: &BTreeSet<u32>,
    hovered: Option<u32>,
    selected: Option<u32>,
    filter: &str,
    category_filter: Option<Category>,
    reclaim_only: bool,
    age_mode: bool,
    match_only: bool,
    metric: Metric,
    shape_cache: &ShapeCache,
    generation: u64,
    window: &mut Window,
    cx: &mut App,
) {
    let now = util::now_secs() as i64;
    let no_edges = Edges::all(px(0.0));
    let solid = BorderStyle::Solid;
    let scale = window.scale_factor();
    let snap = |value: Pixels| px((value.as_f32() * scale).round() / scale);
    let to_window = |rect: &Rect| -> Bounds<Pixels> {
        let left = snap(bounds.origin.x + px(rect.x));
        let top = snap(bounds.origin.y + px(rect.y));
        let right = snap(bounds.origin.x + px(rect.right()));
        let bottom = snap(bounds.origin.y + px(rect.bottom()));
        Bounds::new(
            Point::new(left, top),
            Size::new((right - left).max(px(0.0)), (bottom - top).max(px(0.0))),
        )
    };

    let mut outlines: Vec<(u8, Bounds<Pixels>, f32, Hsla)> = Vec::new();
    // Pinstripe quads are texture, not meaning: cap how many this
    // frame paints so a wall of large tiles cannot dominate hover
    // repaint cost. The largest tiles (painted first) keep theirs.
    let mut stripe_budget: u32 = 600;
    for tile in tiles {
        let quad_bounds = to_window(&tile.rect);
        if quad_bounds.size.width.as_f32() <= 0.5 || quad_bounds.size.height.as_f32() <= 0.5 {
            continue;
        }
        let facts = tile_facts(tree, tile, filter);
        let node = facts.node;
        let hash_node = facts.key_node;
        let category = facts.category;
        let reclaimable = facts.reclaimable;
        let covered = node.is_some_and(|node| is_covered(tree, marked, node));
        let is_marked = node.is_some_and(|node| marked.contains(&node));
        let matches = tile_matches(&facts, filter, match_only, category_filter, reclaim_only);
        let base_fill = if age_mode {
            age_tile_fill(
                AgeBand::of(tree.mtime(hash_node), now),
                tile.depth,
                hash_node,
            )
        } else {
            tile_fill(category, tile.depth, hash_node)
        };
        let tile_fill = if is_marked || covered {
            let mut danger = Hsla::from(theme::danger());
            danger.a = 0.55;
            danger
        } else {
            base_fill
        };
        window.paint_quad(fill(quad_bounds, tile_fill));
        // Dim non-matching tiles toward the card surface (never
        // toward white): a translucent card overlay keeps a hint of
        // the category hue while dropping the tile well below
        // label contrast. Marked tiles stay at full danger colour.
        if !matches && !is_marked && !covered {
            let mut dimmed = Hsla::from(theme::card());
            dimmed.a = 0.78;
            window.paint_quad(fill(quad_bounds, dimmed));
        }

        // Header band tint: the folder name strip reads as its own
        // band instead of blending into the tile body. The tint goes
        // away from the tile lightness (dark on light tiles, light on
        // dark tiles) and a hairline under it closes the band off.
        if let Some(header) = tile.header {
            let header_bounds = to_window(&header);
            let mut tint = label_color(base_fill);
            tint.a = 0.18;
            window.paint_quad(fill(header_bounds, tint));
            let mut edge = label_color(base_fill);
            edge.a = 0.24;
            let thickness = px(1.0);
            let separator = Bounds::new(
                Point::new(
                    header_bounds.origin.x,
                    header_bounds.origin.y + header_bounds.size.height - thickness,
                ),
                Size::new(header_bounds.size.width, thickness),
            );
            window.paint_quad(fill(separator, edge));
        }

        // Vertical pinstripes on large tiles: subtle texture that
        // breaks up flat same-category slabs without competing with
        // the slash hatch, which means reclaimable.
        let tile_w = quad_bounds.size.width.as_f32();
        let tile_h = quad_bounds.size.height.as_f32();
        if !is_marked && !covered && tile_w >= 72.0 && tile_h >= 36.0 && stripe_budget > 0 {
            let mut stripe = label_color(base_fill);
            stripe.a = 0.05;
            // Coarser step: at most ~64 stripes on the widest tile,
            // and the shared budget stops the frame's total there.
            let step = 14.0f32.max(tile_w / 64.0);
            let mut x = quad_bounds.origin.x.as_f32() + step;
            let right = quad_bounds.origin.x.as_f32() + tile_w;
            while x + 1.0 < right && stripe_budget > 0 {
                window.paint_quad(fill(
                    Bounds::new(
                        Point::new(px(x), quad_bounds.origin.y),
                        Size::new(px(1.0), quad_bounds.size.height),
                    ),
                    stripe,
                ));
                stripe_budget -= 1;
                x += step;
            }
        }

        // Hatch only the outermost reclaimable tile: descendants
        // repaint their own fill over it, and stacking hatches at
        // every depth turns nested caches into noise. The ancestor
        // walk runs only for tiles that could actually hatch.
        let wants_hatch = reclaimable && matches && !is_marked && !covered;
        let ancestor_reclaimable = wants_hatch
            && node.is_some_and(|node| {
                let mut current = tree.parent(node);
                while let Some(parent) = current {
                    if reclaim_of(tree, parent).is_some() {
                        return true;
                    }
                    current = tree.parent(parent);
                }
                false
            });
        if wants_hatch && !ancestor_reclaimable {
            let mut hatch = label_color(base_fill);
            hatch.a = 0.20;
            window.paint_quad(quad(
                quad_bounds,
                Corners::default(),
                pattern_slash(hatch, 1.0, 7.0),
                no_edges,
                hatch,
                solid,
            ));
        }

        let outline = if selected.is_some() && node == selected {
            Some((3, 2.0, Hsla::from(theme::signal())))
        } else if hovered.is_some() && node == hovered {
            Some((2, 1.0, Hsla::from(theme::text()).opacity(0.55)))
        } else if is_marked {
            Some((1, 2.0, Hsla::from(theme::danger())))
        } else if tile.depth == 0 {
            Some((0, 1.0, Hsla::from(theme::text()).opacity(0.18)))
        } else {
            None
        };
        if let Some((rank, width, color)) = outline {
            outlines.push((rank, quad_bounds, width, color));
        }
        let _ = tile;
    }
    outlines.sort_by_key(|(rank, ..)| *rank);
    for (_, ring, width, color) in outlines {
        window.paint_quad(quad(
            ring,
            Corners::default(),
            transparent_black(),
            Edges::all(px(width)),
            color,
            solid,
        ));
    }

    paint_labels(
        tree,
        tiles,
        &to_window,
        marked,
        filter,
        category_filter,
        reclaim_only,
        age_mode,
        match_only,
        metric,
        shape_cache,
        generation,
        window,
        cx,
    );
}

/// Nodes that appear as a parent in the tile list (their label would
/// land exactly where their first child's label lands when the tile
/// has no header band). Pure over the tile set.
fn parent_nodes_of(tiles: &[Tile], parent_of: impl Fn(u32) -> Option<u32>) -> HashSet<u32> {
    tiles
        .iter()
        .filter_map(|tile| match tile.kind {
            TileKind::Node(node) => parent_of(node),
            TileKind::Others { parent, .. } => Some(parent),
        })
        .collect()
}

/// Whether a tile's label is suppressed because its children speak for
/// the space: no header band, but child tiles are drawn inside it.
fn label_suppressed(has_header: bool, node: Option<u32>, parents: &HashSet<u32>) -> bool {
    !has_header && node.is_some_and(|node| parents.contains(&node))
}

#[allow(clippy::too_many_arguments)]
fn paint_labels<F>(
    tree: &DiskTree,
    tiles: &[Tile],
    to_window: &F,
    marked: &BTreeSet<u32>,
    filter: &str,
    category_filter: Option<Category>,
    reclaim_only: bool,
    age_mode: bool,
    match_only: bool,
    metric: Metric,
    shape_cache: &ShapeCache,
    generation: u64,
    window: &mut Window,
    cx: &mut App,
) where
    F: Fn(&Rect) -> Bounds<Pixels>,
{
    let now = util::now_secs() as i64;
    let rem = window.rem_size();
    let name_size = px(0.75 * rem.as_f32());
    let size_size = px(0.6875 * rem.as_f32());
    let line_height = name_size * 1.35;
    let padding = name_size * 0.42;
    let inset_top = name_size * 0.25;
    let text_system = window.text_system().clone();
    let base_font = Font {
        family: SharedString::from(theme::DEFAULT_FONT),
        ..Font::default()
    };
    // Shaped-line cache plumbing: a tile's lines are identical from
    // frame to frame, so shape once and reuse. The cache is cleared
    // when a new tree lands (state side), which keeps recycled tree
    // addresses from colliding with stale entries.
    let tree_ptr = std::ptr::from_ref(tree) as usize;
    let scale_bits = window.scale_factor().to_bits();
    let color_bits = |color: Hsla| {
        (
            color.h.to_bits(),
            color.s.to_bits(),
            color.l.to_bits(),
            color.a.to_bits(),
        )
    };
    let metric_bits = match metric {
        Metric::Bytes => 0u8,
        Metric::ApparentBytes => 1,
        Metric::Files => 2,
    };
    let get_line = |key: ShapeKey, text: &str, size: Pixels, run: TextRun| -> Rc<ShapedLine> {
        if let Some(hit) = shape_cache.borrow().get(&key) {
            return hit.clone();
        }
        let shaped = Rc::new(text_system.shape_line(SharedString::from(text), size, &[run], None));
        let mut cache = shape_cache.borrow_mut();
        if cache.len() > 16_384 {
            cache.clear();
        }
        cache.insert(key, shaped.clone());
        shaped
    };

    let parents = parent_nodes_of(tiles, |node| tree.parent(node));
    for tile in tiles {
        // Size gate first: most tiles are too small to label, and
        // they should cost nothing beyond the mask arithmetic (no
        // name allocation, no category walks, no text shaping).
        let owned = tile.header.unwrap_or(tile.rect);
        let mask = to_window(&owned);
        let min_height = if tile.header.is_some() {
            line_height
        } else {
            name_size * 2.2
        };
        if mask.size.width < name_size * 5.0 || mask.size.height < min_height {
            continue;
        }
        // A directory tile without a header band shares its top edge
        // with its first child tile; drawing both labels superimposes
        // them. The children's labels win (the parent stays reachable
        // via hover and the details pane).
        let node_id = match tile.kind {
            TileKind::Node(node) => Some(node),
            TileKind::Others { .. } => None,
        };
        if label_suppressed(tile.header.is_some(), node_id, &parents) {
            continue;
        }
        let facts = tile_facts(tree, tile, filter);
        let node = facts.node;
        let tile_category = facts.category;
        let matches = tile_matches(&facts, filter, match_only, category_filter, reclaim_only);
        let color_node = facts.key_node;
        let origin = Point::new(mask.origin.x + padding, mask.origin.y + inset_top);
        let fill_for_text = if age_mode {
            age_fill(AgeBand::of(tree.mtime(color_node), now), tile.depth)
        } else {
            category_fill(tile_category, tile.depth)
        };
        let color = if node.is_some_and(|node| marked.contains(&node)) {
            Hsla::from(theme::danger())
        } else if matches {
            label_color(fill_for_text)
        } else {
            // Dimmed tiles sit on the card-darkened fill: pick the
            // label colour against the card (the dominant layer),
            // then mute it so filtered-out labels recede without
            // dropping below readable contrast.
            let mut dimmed_label = label_color(Hsla::from(theme::card()));
            dimmed_label.a *= 0.6;
            dimmed_label
        };
        let weight = if tile.depth == 0 && tile.header.is_some() {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        };
        let run = TextRun {
            len: facts.name.len(),
            font: Font {
                weight,
                ..base_font.clone()
            },
            color,
            ..TextRun::default()
        };
        let (key_node, key_extra) = match tile.kind {
            TileKind::Node(node) => (node, 0),
            TileKind::Others { parent, count } => (parent, count as u32),
        };
        let weight_bits = u8::from(weight == FontWeight::BOLD);
        let line = get_line(
            ShapeKey {
                tree_ptr,
                node: key_node,
                extra: key_extra,
                kind: 0,
                metric: 0,
                generation: 0,
                weight: weight_bits,
                size_bits: name_size.as_f32().to_bits(),
                scale_bits,
                color: color_bits(color),
            },
            &facts.name,
            name_size,
            run,
        );
        // A name wider than its tile would only clip mid-word (with the
        // size sub-label behind it); hide the label instead.
        if line.width() > mask.size.width - padding * 2.0 {
            continue;
        }
        let origin_pt = point(origin.x, origin.y);
        // Size sub-label, shaped (or fetched) before the mask: the
        // room check runs first because shaping is the expensive
        // part and many labels have no room for it.
        let room = mask.size.width - padding * 2.0;
        let size_line: Option<(Rc<ShapedLine>, Point<Pixels>)> = (|| {
            let node = node?;
            if room - line.width() < size_size * 3.0 {
                return None;
            }
            let size_text = tree.size_text(node, metric);
            let mut size_color = color;
            size_color.a *= 0.75;
            let size_run = TextRun {
                len: size_text.len(),
                font: base_font.clone(),
                color: size_color,
                ..TextRun::default()
            };
            let shaped = get_line(
                ShapeKey {
                    tree_ptr,
                    node,
                    extra: 0,
                    kind: 1,
                    metric: metric_bits,
                    generation,
                    weight: 0,
                    size_bits: size_size.as_f32().to_bits(),
                    scale_bits,
                    color: color_bits(size_color),
                },
                &size_text,
                size_size,
                size_run,
            );
            let size_origin = if tile.header.is_some() && tile.depth == 0 {
                point(
                    mask.origin.x + mask.size.width - shaped.width() - padding,
                    origin.y,
                )
            } else {
                point(origin.x + line.width() + name_size * 0.5, origin.y)
            };
            (size_origin.x > origin.x + line.width()).then_some((shaped, size_origin))
        })();
        window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
            let _ = line.paint(origin_pt, line_height, TextAlign::Left, None, window, cx);
            if let Some((size_line, size_origin)) = &size_line {
                let _ =
                    size_line.paint(*size_origin, line_height, TextAlign::Left, None, window, cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{label_suppressed, parent_nodes_of};
    use pergo_core::cleanup::disk_usage::{Rect, Tile, TileKind};
    use std::collections::HashSet;

    fn tile(kind: TileKind, header: Option<Rect>) -> Tile {
        Tile {
            kind,
            rect: Rect::new(0.0, 0.0, 100.0, 40.0),
            depth: 0,
            header,
        }
    }

    #[test]
    fn parent_set_includes_parents_of_nodes_and_others_tiles() {
        let tiles = vec![
            tile(TileKind::Node(1), None),
            tile(TileKind::Node(2), None),
            tile(TileKind::Node(3), None),
            tile(
                TileKind::Others {
                    parent: 1,
                    count: 4,
                },
                None,
            ),
        ];
        let parents = parent_nodes_of(&tiles, |node| match node {
            2 | 3 => Some(1),
            _ => None,
        });
        assert_eq!(parents, HashSet::from([1]));
    }

    #[test]
    fn suppression_needs_no_header_and_shown_children() {
        let parents: HashSet<u32> = HashSet::from([7]);
        // Directory tile without a header band, children shown: suppressed.
        assert!(label_suppressed(false, Some(7), &parents));
        // With a header band the label lives in the band: shown.
        assert!(!label_suppressed(true, Some(7), &parents));
        // Leaf tile: shown.
        assert!(!label_suppressed(false, Some(9), &parents));
        // Others tiles have no node label of their own here.
        assert!(!label_suppressed(false, None, &parents));
    }
}
