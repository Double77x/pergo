# Disk usage page: implementation plan

Status: implemented through Phase 5 (MFT fast path, persistent snapshot
cache with background revalidation, legend isolation, permanent delete,
Age mode, keyboard navigation, filtered layout, and the memory/speed
changes below). Based on a read of
[tobi/disktree](https://github.com/tobi/disktree) at commit `a487cc7`
(cloned locally for this review, not vendored into this repo).

## Summary

Add a **Disk usage** top-level tab, modelled on disktree's treemap
explorer, but rebuilt in Pergo's own layers and style. Placement is
decided: its own tab (section 4.1), plus **Explore in Disk usage**
context-menu entry points on rows elsewhere in the app.

- Core scanner and pure layout/classification logic in `pergo-core`
  (no GPUI dependency, fully unit-testable on temporary folders).
- GPUI tab in `pergo-gui` with its own dedicated sidebar (like
  Caches), reusing the shared details (preview) pane, the action
  queue, the log card and the Recycle Bin helpers.
- Treemap canvas as the main view, breadcrumb trail to navigate, sidebar
  for locations / legend / findings / marked totals / free-space meter,
  details pane for the hovered or selected tile.
- Marking flow: mark tiles, review one list, then **Move to Recycle Bin**
  (v1). Permanent delete is a later phase behind its own confirmation.

Recommended shape in one line: top tab + context-menu entry points +
canvas treemap + guarded mark-and-recycle. The bigger machinery disktree
carries (redb/protobuf cache database, SSH remote scans, scroll zoom) is
dropped; Pergo uses a compact local snapshot cache, an optional whole-drive
NTFS MFT read, and Age mode, with reasons below.

## 1. Goal and non-goals

Goal: answer "what is filling this drive, what kind of data is it, and how
much of it can I safely recycle?" without leaving Pergo, using the same
sidebar + list + details-pane layout as the other tabs.

Non-goals for v1:

- No TUI or CLI mode (`--tui`, `--list` stay as they are).
- No remote/SSH scanning and no redb/protobuf cache database; persistent
  snapshots use the compact local `disk_usage::cache` format.
- No deletion of system trees; recycle is the default, with permanent delete
  behind its own confirmation.
- No whole-table replacement: this page is a canvas, not another
  `gui/table/` table. A flat children list may come later inside the
  details pane, not as a new table view.

## 2. What disktree does (verified from source)

disktree is a GPUI treemap disk-usage explorer (MIT, 2026 Tobi Lütke).
Workspace: `disktree-app` (GPUI UI), `disktree-core` (scan, tree, layout,
classification, space, removal), `disktree-scanner` (parallel walker,
compact arena, cache DB, platform fast paths), `disktree-cli`.

### 2.1 Scanning and performance

The parts that matter for Pergo, with the numbers disktree documents in
its own comments:

- **Windows bulk listing.** `std::fs::read_dir` (FindNextFileW) returns
  neither allocated size nor a file id, so measuring costs one open per
  file. disktree calls `GetFileInformationByHandleEx` with
  `FileIdExtdDirectoryInfo` (`crates/disktree-scanner/src/windows.rs`),
  which returns each entry's allocated bytes (whole clusters, less for
  compressed/sparse, zero for resident files) and its 128-bit file id in
  the same buffer as the listing. Documented effect: about **7x faster**
  on a 1.3M-file home directory.
- **Parallel walk, no intermediate tree.** One rayon scope per root, a
  `+1` completion sentinel per directory so a directory never completes
  before its children, direct leaves pre-sorted off-lock and packed
  straight into arena leaf blocks (`walk.rs`). Worker count is capped
  (4-8 on typical laptops, up to 32 on servers).
- **Compact arena storage.** Roughly 85% of entries are leaves. Only
  directories get a flat 36-byte `DirSlot`; each directory's leaves are
  packed into variable-width blocks in 4 MiB chunks with a Bloom-filtered
  name dictionary (`tree.rs` in disktree-scanner). Claimed effect: about
  **8x less memory** than a recursive `Box<Node>` tree, lossless for both
  allocated and apparent sizes, timestamps, flags and hardlinks.
  `disktree-core::Tree` then wraps `Arc<TreeArena>` plus **1 byte per
  directory** holding its classification; leaves inherit their parent
  directory's classification at zero bytes per leaf. Node handles are
  16-byte `Copy` values.
- **One pass records everything.** Both allocated and apparent bytes, a
  hidden flag (not dropped), and hardlink identity are captured in a
  single walk, so toggling apparent size / hidden files / Files-vs-Size
  metric re-projects the tree (**no rescan**). Hardlinks count once:
  a sparse `(volume serial, file id)` table is kept only for files with
  `nlink > 1`.
- **NTFS MFT fast path (whole drive only, elevated).** Reading the
  master file table in large parallel reads instead of opening every
  directory: about **3.4 s vs 20 s walk (11.2 s for WizTree)** on a
  4M-file `C:\`. Only used for a whole NTFS drive root; folder scans
  always walk. Falls back to the walk on any parse failure.
- **Live progress and preview.** Atomic counters (files, dirs, bytes,
  errors) plus a top-level-only preview mosaic built from directory
  tallies (max 128 buckets + overflow), updated at most once a second.
  The preview is explicitly non-actionable; no guessed percentage.
- **Cache database (deferred for Pergo).** A redb + protobuf + lz4
  stale-while-revalidate store (15 min TTL, 256 MiB cap) grafts fresh
  subtrees without touching disk and revalidates stale ones in the
  background with priority interrupts. This is most of
  disktree-scanner's `db.rs`/`session.rs`/`compact.rs` weight and is
  the main reason we do not vendor the scanner wholesale.
- **Safety built into the walk.** Symlinks, junctions and mounted
  folders are not followed (they are reparse points and show as link
  leaves); one-filesystem scans stop at mount boundaries checked by
  path before reading a directory, so automounts are never
  triggered; cloud placeholders (`RECALL_ON_OPEN`) are not opened, so
  a scan never downloads OneDrive/iCloud content.

### 2.2 Treemap layout

Squarified layout (Bruls/Huizing/van Wijk) in pure pixel space
(`crates/disktree-core/src/treemap.rs`): `layout(root, area, metric,
options)` returns tiles with crumbs that always address the scanned
tree. Defaults worth copying as starting points: max depth 4, gap 1px
inside a directory and 3px between top-level directories, minimum tile
5px, max 96 children per directory with the tail merged into one
`Others` tile so area is never silently dropped. A `hit()` helper
returns the deepest tile under a point (children are emitted after
parents). Layout depends only on tree + viewport size + depth, so the
view caches it and only re-lays out on resize, depth or metric change.

### 2.3 Classification and findings

Colour means *kind of data*, hatch means *space can be had back*; the
two questions are independent (`classify.rs`):

- `Category` (9): Code, Agent scratch, Toolchain, Synced, Git, Media,
  Documents, Cache, Other. Rules are directory-name lookups with
  parent inheritance; a top-level unknown name takes the kind of its
  largest recognisable child. One BFS pass, 1 byte per directory.
- `Reclaim` (9): regenerable, sync history, package store, build
  output, reinstallable, sandbox layers, snapshots, trash, temporary.
  Name-based, plus sibling checks where a name alone is too common:
  `target` is build output only beside a `Cargo.toml`, `node_modules`
  only beside a manifest.
- `insights.rs` "Worth a look": the largest reclaimable directories,
  agent worktrees, and experiments untouched for 30+ days, expanded out
  of shared cache roots (`~/.cache`, `~/Library/Caches`) so a bloated
  tool cache surfaces by name. Findings never nest, so their total is
  real space counted once.

### 2.4 UI and marking

- Canvas painting, never one GPUI element per tile (thousands of
  rectangles would spend the frame in layout). Labels are shaped with
  `shape_line` straight into the canvas and clipped to their tile.
  Palette: one muted hue per category (lighter with depth), a diagonal
  hatch (`pattern_slash`) over reclaimable space, one amber reserved
  for selection / marks / the main action.
- Screen: breadcrumb trail + metric toggles on top, legend row, the
  mosaic, and a side panel holding the selection, "Worth a look", the
  marked list and the volume free-space meter.
- Marking: marked tiles (and everything inside them) take the danger
  colour; marking a directory absorbs marks inside it; a tile inside a
  marked directory cannot be marked on its own. Totals never double
  count. `c` opens the review screen: unmark there, then Move to trash
  (default, commits directly) or Delete permanently (always asks,
  naming paths and bytes). After removal it rescans and reports the
  volume's actual free-space gain.
- Removal guards (`removal.rs`, ~2,900 lines with tests): only paths
  strictly under the scanned root; root, filesystem root and home are
  refused; system trees refused even where permissions allow
  (on Windows: `%WINDIR%`, Program Files, ProgramData, `C:\Users\*`
  profiles, System Volume Information, Recovery, Boot, page/hibernation
  files); mount points refused and permanent delete stops at mount
  boundaries; symlinks unlinked, never followed; the parent chain is
  re-opened component-by-component at delete time so a directory
  swapped for a link after scanning cannot redirect the delete;
  nothing goes through a shell. Path comparison uses a case-folded
  guard key on Windows (`C:\WINDOWS` is inside `C:\Windows`,
  `\\?\C:\` is `C:\`).

## 3. What we take, adapt, or leave

| disktree piece | Pergo decision |
|---|---|
| `FileIdExtdDirectoryInfo` bulk listing | **Take.** It is the single biggest Windows win and fits the existing `windows` crate usage (small `#[allow(unsafe_code)]` blocks). |
| Parallel walk with atomic progress + cancel checks | **Take the shape, adapt the tooling.** Implemented with a Rayon scope in `disk_usage/scan.rs` (one task per directory, work stealing, periodic cancel checks); Rayon is a direct workspace dependency. |
| Compact packed-leaf arena | **Phase 2+.** v1 uses a simpler flat `Vec` arena (below); switch leaf packing only if measurements on a real home scan demand it. Do not copy the 3,900-line `tree.rs` up front. |
| Squarified layout (`treemap.rs`) | **Take the algorithm**, rewritten against our node ids. Pure function, easy unit tests (area conservation, Others merging, hit test). |
| Classification + findings | **Take the model, adapt the tables to Windows** (section 6.3). |
| Free-space meter (before/after on one volume) | **Take.** Pergo already reads drive space in `cleanup/free_space.rs`. |
| Removal guards | **Take the rules**, adapted to Pergo's existing protected-path lists (section 6.5). Implement a small pure `refuse()` first; grow only as tests demand. |
| Recycle Bin via shell | **Adapt.** Pergo's `util::recycle_path` (SHFileOperationW) already does this, but it **falls back to permanent delete** when the shell fails. The disk page must not inherit that fallback: add a strict recycle-only helper that returns the error instead (section 6.5). |
| Cache DB / SWR sessions (redb, prost, lz4) | **Leave the heavy DB; the simple snapshot cache landed.** `disk_usage/cache.rs` writes a compact versioned binary snapshot per folded root under `<data folder>/disk-cache` (4 files, 384 MB cap) and paints it while a background rescan with a USN change token revalidates. |
| NTFS MFT read | **Take for elevated whole-drive roots.** Implemented in `disk_usage/mft.rs` with fallback to the folder walk on any failure. |
| SSH remote scans, export scripts | **Leave.** Out of scope; Pergo is a local Windows tool. |
| Age colour mode, scroll zoom, minimap, git status in panel | **Leave for now.** Size/Files metrics and click-to-drill cover v1. |
| Keyboard-first tile navigation (arrows move between tiles) | **Defer.** v1 is mouse hover/click + breadcrumb + details pane actions. Keyboard tile-walking is a Phase 5 candidate. |

Licence note: disktree is MIT. We are reimplementing algorithms and
rules in Pergo's idiom, not vendoring its crates (its GPUI version also
differs: disktree uses gpui-kit 0.6.6 + gpui-omarchy; Pergo uses
gpui-kit 1.1.0 / gpui 0.3.0, where `canvas`, `quad`, `pattern_slash`
and `shape_line` are all present in the GPUI sources we already
depend on). If any function is ported closely, keep a one-line
attribution comment and the MIT notice reference in this plan.

## 4. Where it sits in Pergo

### 4.1 Its own top-level tab, plus context-menu entry points (decided)

Add `Tab::DiskUsage` as the eighth top-level tab, between Caches and
Autorun in both the `Tab` enum and the top-bar order in
`chrome/topbar.rs` (icon: the bundled Lucide `chart-pie` asset; verify
the exact `AssetIconName` variant when implementing). Reasons:

- Disk usage is a place users go to explore, not a sub-tool: they will
  scan the profile, then a whole drive, then a folder a context menu
  pointed at. One click from anywhere beats Tools, then a sidebar page.
- The tab gets a full dedicated sidebar (locations, legend, findings,
  marked, disk meter) in the Caches mould, instead of squeezing those
  sections under the Tools page list.
- The permanent top-bar slot is accepted deliberately; cleanup
  adjacency (next to Caches, above Tools) keeps it findable.

Context menus expose the same destination from the rows that already
know a folder. Add one shared item, **Explore in Disk usage**, beside
the existing "Open location" item, shown only when the row resolves a
real folder:

- Updates rows (`gui/package_view/row.rs`): the package location from
  the matched Installed row (`icons::package_location` pattern).
- Installed rows (`gui/installed/render.rs`): the resolved install
  location (`sources::programs::resolve_install_location`).
- Caches rows (`gui/caches/render.rs`): the manager cache folder resolved
  through `managers::cache_usage`, or the junk folder path. Manager rows prefer
  an existing folder; junk rows use the group paths.

Clicking it calls one state helper, `open_disk_usage(root)`:
switch to `Tab::DiskUsage`, set the scan root to that folder, persist
it (`Config.disk_root`), clear marks/history/selection, and start the
scan on a worker thread. The folder itself becomes the scan root (a
fast, focused scan); the user widens to the drive from the sidebar
Location section when they want the full picture.
Rows with no known location get no menu item; never add a disabled
fake entry (style rule 2: delete extra text).

Alternative considered and set aside: a Tools inner page
(`ToolPage::DiskUsage`). It stays out of the top bar but buries a
headlining feature two clicks deep and shares its sidebar with seven
other pages. If the tab ever needs to move, the page modules under
`gui/disk_view/` stay put and only the dispatch changes.

### 4.2 Reused Pergo pieces

- **Sidebar**: a new dedicated `render_disk_sidebar` dispatched from
  `chrome/sidebar.rs` on `Tab::DiskUsage`, modelled on the Caches
  sidebar (section labels, 30 px rows, right-aligned counts, rail
  form via `rail_row`). The Tools sidebar is unchanged.
- **Details pane** (`gui/preview/`): extend, do not fork. The pane
  shell, `info_block`, copyable Info rows, `preview_shell` sizing and
  the `show_preview` / Details-toggle behaviour are shared. Add
  `Tab::DiskUsage` to the supported set in `preview/panel.rs`
  (`preview_has_selection`, `render_details_panel`); Tools itself
  stays pane-less.
- **Queue** (`state/queue.rs`): the delete job goes through
  `queue_or_run` with a new `QueuedKind::DiskDelete` and
  `JobKind::DiskDelete`, so Stop, the queue popover and "Queue ..."
  button labels work exactly like every other mutating action.
  Read-only scans run on background threads like the junk scan;
  they do not block the queue.
- **Log card**: scan start/finish and each removal log lines through
  the existing run helpers; Stop cancels a running scan (cooperative
  flag checked between directories) as well as a running delete.
- **Dialogs**: `ui::dialogs::open_folder_dialog` for "Change folder";
  `util::shell_open` (via `workers::spawn_shell_open`) for "Open
  folder"; drive list from `cleanup::free_space::drives()`.
- **Formatting**: `util::format_bytes` for sizes and
  `util::format_count` for counts everywhere (sidebar totals, scan
  summary, pane), per `docs/style.md`.

## 5. User experience specification

Layout follows the existing shell: the tab's own sidebar left, main
card centre, details pane right (when open), log card below. No new
skeleton; the main card keeps the standard header height
(`H_CARD_HEAD`) and padding tokens.

```text
+----------------+------------------------------------------------+-----------+
| Disk usage     | Disk usage  [filter........]  [Scan] [Folder]  | Details   |
|  Location      |  C:\Users\Dan > AppData > Local > pnpm         |  pnpm     |
|   Profile      |  1,234,567 files · 412.5 GB · 3 unreadable     +-----------+
|   C:      412G | +--------------------------------------------+ | (info)    |
|   D:      96G  | | ########## |        |           | hatch    | | Size ...  |
|  Legend        | | ########## | tiles  |  tiles    | tiles    | | Files ... |
|   Cache  84 GB | | ########## |        |           |          | | [Mark]    |
|   Code   41 GB | +--------------------------------------------+ | [Open]    |
|   Git    12 GB | Marked: 3 · 9.2 GB   [Review and recycle...]             |
|  Worth a look  |                                                    |
|   pnpm store   |                                                    |
|  Disk C: meter |                                                    |
+----------------+------------------------------------------------+-----------+
```

### 5.1 Main card

- **Toolbar** (the standard card toolbar pattern from `tools_view`,
  title left; the small `card`/`toolbar` helpers are reimplemented in
  `disk_view/mod.rs` rather than shared across siblings):
  shared filter box (`search_field`, fills free space, live filter);
  root label when narrow (the breadcrumb already shows the root, so
  the toolbar shows it only as the scan root chip while idle);
  action group (`toolbar_group`, `Joined*` segments): **Scan** /
  **Refresh** (icon `ScanSearch` / `RefreshCw`), **Change folder**
  (`FolderOpen`); utility group at the far right: **Size / Files**
  toggle, **Apparent size** toggle (only while a tree is loaded),
  **Details** last (the shared preview toggle). Labels collapse to
  icon-only via `adaptive_button` when `toolbar_compact`, as elsewhere.
- **Breadcrumb trail** under the toolbar: one segment per level from
  the scan root to the current directory, each a plain text button;
  clicking a segment goes back to that directory. Current directory is
  semibold. Segments use `truncated_text` with tooltips so long paths
  never push the layout (no layout shift, style rule 7).
- **Scan summary line** (12 px, subtle): while scanning, live counts
  from atomic counters, throttled to the existing ~8 Hz poll:
  `Scanning · 84,102 files · 12,400 folders · 61.2 GB · 2 unreadable`.
  When done: `1,234,567 files · 412 folders · 412.5 GB · 3 unreadable`,
  plus `· N links not followed` when the scan skipped reparse points.
  No percentage: the total is unknown until the walk finishes.
- **Treemap canvas** fills the rest of the card (`flex_1`, `min_h_0`,
  clipped). Hover resolves the deepest tile; click selects it, and
  clicking a directory tile also drills into it (the breadcrumb grows).
  Double-click is not needed. Tiles below the minimum size are not
  drawn but their area is accounted by the `Others` tile.
- **Marked footer strip** appears (reserved space, no shift) when at
  least one tile is marked: `Marked: N · X to free` plus the primary
  action button **Review and recycle...** (danger when a permanent
  delete phase lands). With nothing marked the strip shows the scan
  summary only.
- **Filter behaviour** (toolbar search box): while typing, tiles that
  do not match dim to the card wash and matches keep their category
  fill (disktree's `/` behaviour, first half). Pressing Enter in the
  box switches the canvas to matched-only layout (ancestors sized by
  matches). v1 may ship the dimming half only; note it in the todo.
- **Empty/loading states** use the shared widgets: not scanned yet
  shows `empty_state(Search, "Ready to scan", "Press Scan to measure a
  folder or drive.")`; scanning shows `loading_state` **only** until
  first counts arrive, then the summary line + live preview (below);
  filter with no matches shows the standard no-match state over a
  washed canvas.

### 5.2 Sidebar sections (expanded sidebar)

One scrollable list under the shared sidebar header, `section_label`
headings in sentence case, modelled on the Caches sidebar:

- **Location**: the scan roots worth one click. A **Profile** row
  (`%USERPROFILE%`) first, then one row per drive from
  `cleanup::free_space::drives()` (`C:`, `D:`, ...), right-aligned
  free size (`412.5 GB free`), active root highlighted with
  `list_selection`. Clicking a row scans that root (profile folder or
  whole drive) through the same `open_disk_usage(root)` helper the
  context menus use. In rail mode these become icon rails rows
  (`HardDrive` icon, tooltip `C: · 412.5 GB free`, per `rail_row`).
  A **Whole disk** toolbar action is not needed with drive rows here;
  the toolbar keeps **Change folder** for arbitrary paths.
- **Legend**: one row per category present in the scan: 12 px colour
  swatch (the same fill the canvas uses at depth 0), category label,
  right-aligned total (`format_bytes`). Rows for zero-byte categories
  are omitted. Plus a final row: hatch swatch, "Can be recycled",
  reclaimable total. Clicking a legend row is a Phase 5 candidate
  (isolate that category); v1 rows are passive.
- **Worth a look**: up to 5 findings (largest first): name (leaf
  folder name, tooltip = full path), reason in the reclaim label
  (`regenerable`, `build output`, ...), size at right. Clicking a
  finding navigates the canvas to that node and selects it. Empty
  before any scan; section hides when the tree has no findings.
- **Marked**: `N marked · X` (hidden at zero), with the same Review
  button as the footer strip (one of the two may be dropped after
  visual review; keep both only if the sidebar is not crowded).
- **Disk**: volume of the scan root: `C: · 412.5 GB free of 1 TB`
  with a meter row (used length, then the marked slice in the signal
  colour). Values refresh on scan start/finish and after a delete,
  not live. This is disktree's "free, and free after marks" meter,
  drawn with flat theme colours (no gradients, style rule 11).

Sidebar width is `SIDEBAR_W` (212 px): label + size rows fit, but
Worth-a-look paths must truncate with tooltips. Verify at rail width
too (section labels hide, Location rows become drive rail rows, and
the legend/findings sections drop out like other sidebars).

### 5.3 Details pane (`preview/disk.rs`, new)

Single-selection pane following the Updates/Caches pattern
(`preview_shell`, icon tile, name, action row, `info_block`):

- Header: folder/file icon tile (shared `widgets::app_icon` slot with
  folder fallback; no per-file icon extraction in v1), name via
  `truncated_text`, subtitle `Cache · regenerable` (category ·
  reclaim reason, plain `·` join per style rule 4) or `Folder` /
  `File` when unclassified (`Other`, no reclaim).
- Actions: primary button **Mark for removal** / **Unmark** (danger
  kind while marked, naming the action per style rule 16), beside one
  bordered `widgets::toolbar_group` badge with icon actions:
  **Open folder** (shell-open the parent in Explorer, or the folder
  itself), **Copy path** (icon + "Path" text label, mirroring Caches,
  with full name in tooltip). When the tile sits inside a marked
  directory, the primary button is replaced by plain text: "Inside a
  marked folder. Unmark the folder to mark this on its own." When the
  tile is blocked (section 6.5), show one muted line with the reason
  and no Mark button.
- **Info** block (`info_block` rows, copyable where sensible):
  Size (allocated; apparent shown as its own row only when it
  differs), Share (`412.5 GB · 24% of scan` as two rows or one value),
  Files, Folders, Last modified (only if the scanner recorded mtimes;
  see 6.1), Path (copyable).
- Largest children (Phase 3 stretch): top 5 children by size with
  size at right; clicking one selects and drills. Cheap once the tree
  exists and a big usability win on narrow panes. Decide after first
  visual pass.
- The pane opens on selection while `show_preview` is on and closes
  when nothing is selected, exactly like other tabs (style rule 22).
  Hover-selection updates the pane live; that is the point of the
  pane here, so `preview_has_selection` for this page means "a tile
  is hovered or clicked".

### 5.4 Mark, review, recycle

- **Mark** toggles a tile (folder or file). Marking a folder absorbs
  marks inside it; marking inside a marked folder is refused with the
  pane message above. Marks are stored as node ids plus their paths;
  totals sum allocated bytes of topmost marks only (never double
  counted). The marked set is cleared when the scan root changes or a
  rescan lands (paths may have moved); a rescan asked from Refresh
  keeps the old tree and marks visible until the new tree arrives,
  then clears marks and says so in the log.
- **Review** opens one modal (`Modal::DiskUsageReview`, never nested):
  title "Recycle marked items", body list (one-line rows, `check_slot`
  pattern not needed; each row: name tail, full path truncated with
  tooltip, size right), footer: **Cancel** left, **Move to Recycle
  Bin** right (danger), plus a total line `N items · X`. Blocked items
  (should be impossible via the pane, but races happen) list under a
  "Cannot be recycled" section with reasons and are excluded from the
  action. Confirming here is the confirmation; there is no second
  prompt (v1 recycle-only).
- **Delete job**: planned targets are re-validated at delete time
  (section 6.5), then recycled one by one on a worker thread through
  the queue; progress lands in the log header, each item logs
  `Recycled <path> (X)` or the error. Stop checks the cooperative
  cancel flag between items. On finish: log `Recycled N items · X`,
  toast, then **auto-rescan the same root** and report the measured
  free-space gain in the log (`C: free space 412.5 GB -> 421.7 GB`).
- Permanent delete, when it lands (Phase 5 candidate), reuses the
  review modal with a mode switch and always asks with the total
  named, like disktree. It is **not** in v1.

### 5.5 Copy (EN-GB, style rule 4)

Plain sentences, `·` joins, no ` - ` separators. Examples: page title
"Disk usage"; toolbar "Change folder"; row menu "Explore in Disk
usage"; summary "3
unreadable"; pane subtitle "Cache · regenerable"; blocked note "This
folder is part of Windows and cannot be recycled from here."; review
title "Recycle marked items"; success log "Recycled 3 items · 9.2 GB".

## 6. Core design (`pergo-core`)

New module folder `cleanup/disk_usage/` (cleanup owns the delete side;
scanning is read-only measurement of folders, like junk scans).
Keep each file under the 500-line target. Public items get `///` docs.

```text
cleanup/disk_usage/
  mod.rs       re-exports, ScanOptions, ScanStats
  scan.rs      parallel walker (FileIdExtdDirectoryInfo), progress, preview
  tree.rs      arena tree + NodeId + reproject (metric/apparent/hidden)
  classify.rs  Category, Reclaim, AgeBand, name rules, classify(), findings()
  layout.rs    squarified treemap layout, Rect, Tile, hit(), filtered layout
  guard.rs     refuse() removability rules + strict recycle helper
  mft.rs       whole-drive NTFS Master File Table parser and assembly
  cache.rs     compact persistent snapshot cache (PERGDSK2)
  usn.rs       volume change tokens for snapshot revalidation
  winlist.rs   bulk Windows directory listing

```

### 6.1 Scanner (`scan.rs`)

Entry point mirrors `dir_stats_many` ergonomics but builds a tree:

```rust
pub struct ScanOptions {
    pub follow_links: bool,      // default false
    pub include_hidden: bool,    // default true (AppData is hidden)
    pub one_filesystem: bool,    // default true
    pub threads: Option<usize>,  // None = capped available_parallelism
}

pub struct ScanProgress { /* Atomics: files, dirs, bytes, errors, links_skipped */ }

pub fn scan(root: &Path, options: &ScanOptions,
            progress: &Arc<ScanProgress>) -> Result<DiskTree, String>
```

Windows walk details:

- List each directory with `GetFileInformationByHandleEx` +
  `FileIdExtdDirectoryInfo` on an overlapped-off handle opened with
  backup semantics, in a reused buffer (hundreds of entries per call).
  Each record yields name (UTF-16, decoded once), allocated bytes,
  apparent length (`EndOfFile`), file attributes, file id, and last
  write FILETIME. Fall back to `std::fs::read_dir` + `metadata()` per
  entry when the extended call fails (non-NTFS volumes, FAT/exFAT
  returns zero ids), so behaviour stays correct everywhere.
- Directory entries return **allocated 0** for the directory record
  itself (NTFS reports the directory's own clusters separately);
  disktree counts file allocations only, and so do we: a folder's size
  is the sum of its files.
- Reparse points (symlinks, junctions, mounted folders, OneDrive
  recall attributes): record as link leaves with their apparent size,
  never descend (unless `follow_links`, with a visited file-id set to
  break loops). Cloud placeholders (`FILE_ATTRIBUTE_RECALL_ON_OPEN`)
  are counted as skipped, not opened.
- Hidden attribute and dot-names set the `hidden` flag on the node;
  nothing is dropped during the walk (reprojection handles toggling).
- Hardlinks: only entries with `NumberOfLinks > 1` enter a
  `HashSet<(u64 serial, u64 id)>` guarded for the parallel phase;
  duplicates contribute 0 to allocated/apparent aggregates (the leaf
  stays visible with its real apparent size shown in the pane).
- Parallelism: a Rayon scope drives the walk, with one work-stealing
  task per directory and `min(8, parallelism)` worker threads by default
  (`ScanOptions.threads` can override). Each task lists a directory,
  records direct leaves, spawns subdirectory tasks, and updates batched
  atomics. Tasks cooperatively check `base::cancel::is_cancelled()`
  between directories; on cancel the scan returns `Err("stopped")` and
  the partial tree is discarded.
- Errors per entry/directory increment `errors` and are otherwise
  skipped (matching `dir_stats` rules). The root itself failing to
  list is a hard `Err` surfaced in the summary line.
- mtimes: record last-write per node when cheap (the extended listing
  gives it free). Used later for Age mode and the pane Info row;
  aggregated directories keep max child mtime.

After the walk: sort each directory's children by the active metric
and compute bottom-up aggregates (allocated, apparent, files, dirs,
links, errors) in arena index order (parents before children, so one
reverse pass suffices).

### 6.2 Tree (`tree.rs`)

v1 arena, deliberately simpler than disktree's packed format:

```rust
pub struct DiskTree {
    root: PathBuf,
    nodes: Vec<DiskNode>,          // index 0 = scan root
    options-projected fields...
}
struct DiskNode {
    name: String,                  // leaf name only, never a full path
    kind: NodeKind,                // Dir, File, Link, Other
    parent: u32,
    first_child: u32, child_count: u32,   // children are contiguous
    allocated: u64, apparent: u64,       // subtree sums (dirs) / own (leaves)
    files: u32, dirs: u32,
    mtime: i64,                    // unix seconds, 0 = unknown
    flags: u32,                    // hidden, has_error, deduped_link, ...
}
// classification byte per directory, like disktree: Vec<u8> parallel
// to nodes, meaningful only for dirs; leaves inherit the parent dir.
```

- Paths are reconstructed by walking parents (root + name chain), so
  the tree stores no `PathBuf` per node. `resolve(crumbs)` and
  `path_of(id)` helpers mirror disktree's addressing; crumbs are
  child indices from the root and stay valid across reprojections
  because sorting happens once per aggregation.
- `reproject(metric, apparent, include_hidden)` re-sorts children and
  re-aggregates from stored leaf values without rescanning (hidden
  leaves/dirs excluded from sums when off). This is disktree's
  "toggle without rescan" rule, kept because it is cheap here.
- Memory estimate to verify in Phase 0/1 benchmarks: a `DiskNode` with
  a 24-byte `String` name is roughly 72-96 bytes plus name allocation.
  A home profile with ~500k files lands around 50-80 MB; the pnpm
  store alone is ~273k files. Acceptable for a desktop scan session
  in v1, but the plan's Phase 5 packed-leaf option exists if a
  whole-drive scan (4M files) proves too heavy. Measure and record
  numbers before optimising.

### 6.3 Classification (`classify.rs`)

Adapt disktree's model to Windows paths. Two enums, packed 1 byte per
directory exactly as disktree does (4 bits category, 4 bits reclaim):

- `Category`: Code, Toolchain, Apps, System, Synced, Git, Media,
  Documents, Cache, Agent scratch, Other. (Windows adaptations:
  `Apps` for `Program Files`, `Program Files (x86)`, `WindowsApps`,
  scoop `apps`; `System` for `%WINDIR%`, `ProgramData` roots,
  `System Volume Information`. Agent scratch kept because Pergo's
  audience has worktrees/sandboxes; drop it if the legend gets long.)
- `Reclaim`: Regenerable, Build output, Reinstallable, Package store,
  Temporary, Sync history, Trash, Snapshots. (Sandbox layers dropped
  for v1; snapshots kept so System Volume Information reads as
  recognised-but-refused.)

Rules start from name tables (`category_of_name`, `reclaim_of` with
parent/sibling context) covering the Windows shapes Pergo already
knows from Caches/junk: `.git` stores by shape (`objects` + `refs` +
`HEAD`), `node_modules` beside `package.json`, `target` beside
`Cargo.toml`, `bin`+`obj` beside `.csproj`, `.venv` beside
`pyproject.toml`, pnpm/npm/pip/uv/cargo cache roots under
`%LOCALAPPDATA%`, scoop cache, Temp folders, OneDrive folder tree,
`$Recycle.Bin`. Unknown top-level directories inherit their largest
recognisable child's category (disktree's rule). One top-down pass
over directories only; leaves never classified individually.

`findings(tree, limit) -> Vec<Finding>` (`Worth a look`): largest
reclaimable directories (min size floor, e.g. 100 MB, and a share
floor so tiny scans stay quiet), never nested, largest first. Shared
cache umbrellas (`%LOCALAPPDATA%`, `%APPDATA%`, top-level `.cache`)
expand to their large child tool caches so one opaque entry does not
hide the real hog. Each `Finding { node, reason: Reclaim, bytes }`.

Category totals for the legend are computed in the same pass:
sum subtree allocated bytes per category over top-level classified
directories (leaves inherit, so no double counting).

### 6.4 Layout (`layout.rs`)

Port the squarified algorithm as a pure function over `DiskTree`:

```rust
pub struct LayoutOptions { max_depth: u32, padding: f32,
    padding_outer: f32, min_tile: f32, max_children: usize,
    header: f32, header_inner: f32 }   // defaults from section 2.2
pub struct Tile { rect: Rect, depth: u32, node: Option<NodeId>,
    others: Option<usize>, header: Option<Rect> }
pub fn layout(tree: &DiskTree, root: NodeId, area: Rect,
              metric: Metric, options: &LayoutOptions) -> Vec<Tile>
```

Headers: top-level directories reserve a name band (20 px), deeper
open directories a slim band (15 px); a directory drawn closed puts
its label in its corner. Tiles below `min_tile` are dropped into the
`Others` count. Filtered layout (`layout_filtered` with a match set)
is Phase 3b/5; v1 dims instead of re-laying out.

### 6.5 Guards and deletion (`guard.rs`)

Pure `refuse(path, root) -> Option<String>` (reason shown in the pane
and review modal), tested like `dead_registry::classify_entry`.
Adapted from disktree's `removal.rs` to Windows/Pergo rules:

- Path (case-folded guard key, `\\?\` normalised) must be **strictly
  under** the scan root; the root itself, any drive root (`C:\`), and
  any ancestor of the user's profile are refused.
- System trees refused even when readable: `%WINDIR%` and below,
  `%ProgramFiles%`, `%ProgramFiles(x86)%`, `%ProgramData%` roots,
  `System Volume Information`, `Recovery`, `Boot`, `$Recycle.Bin`
  (emptied from the Caches tab instead), `WindowsApps`, pagefile /
  hiberfile / swapfile names at the drive root, and every profile
  directory directly under the profiles folder (`C:\Users\*`,
  including `Public`/`Default`), while folders *inside* one's own
  profile stay removable. Reuse `leftover::is_protected_path` +
  `UNSAFE_FOLDER_PARTS` as the base list and extend, rather than
  starting a second list.
- A mount-point folder (another volume mounted inside the tree) is
  refused, as is anything containing one when permanently deleting.
- At delete time each target is re-checked: the parent chain from the
  scan root is canonicalised component-wise and must still resolve
  under the canonical root (catches a folder swapped for a junction
  after scanning), and the final component must not be a reparse
  point aimed outside the root. Symlink targets themselves are
  recycled as links, never followed.
- **Strict recycle helper**: `recycle_only(path) -> Result<(), String>`
  calls `SHFileOperationW` exactly like `util::recycle_path` but
  returns the error instead of falling back to
  `delete_path_permanent`. Add it beside `recycle_path` in
  `base/util.rs` (or in `guard.rs`) with tests for the refusal logic
  around it. Permanent delete (Phase 5) gets its own confirmation and
  a mount-boundary-stopping recursive remover; do not reuse
  `remove_dir_all` blindly (it descends into mounted folders).

### 6.6 Space (`space.rs`)

Thin wrapper over `cleanup::free_space::drives()` /
`GetDiskFreeSpaceExW`: given the scan root, return
`{ volume_root, total, free }`. The sidebar meter and the
before/after log line read it. One-volume scans (default) mean every
mark's bytes return to this volume; `Attribution` complexity from
disktree (cross-volume marks) is unnecessary until follow-links or
multi-volume roots exist, and is noted as a Phase 5 concern.

## 7. GUI design (`pergo-gui`)

### 7.1 Files

```text
gui/mod.rs          + Tab::DiskUsage (between Caches and Autorun)
gui/chrome/
  topbar.rs         + eighth tab button (chart-pie icon)
  sidebar.rs        + Tab::DiskUsage dispatch to render_disk_sidebar
  mod.rs            + Tab::DiskUsage arm in render_list_card
gui/disk_view/      (new, sibling of caches/ and autorun_view/)
  mod.rs            DiskUsageState, navigation (crumbs, history),
                    open_disk_usage(root) shared entry point
  sidebar.rs        location rows, legend, findings, marked, disk meter
  render.rs         toolbar, breadcrumb, canvas host, footer strip
  canvas.rs         mosaic painting (canvas + quad + pattern_slash)
  actions.rs        scan/change-folder/mark/review/delete actions
gui/preview/
  panel.rs          + Tab::DiskUsage in supported/preview_has_selection
  disk.rs           details pane content for the selected tile
gui/workers/
  disk.rs           spawn_disk_scan, spawn_disk_delete
gui/state/messages.rs  DiskScanDone/DiskDeleteDone drain
Context menus (one shared "Explore in Disk usage" item each):
gui/package_view/row.rs     Updates rows
gui/installed/render.rs     Installed rows
gui/caches/render.rs        Caches rows
```

`DiskUsageState` (owned by `PergoApp`, beside `free_space_drives`):

```rust
pub(super) struct DiskUsageState {
    tree: Option<Arc<DiskTree>>,
    root: PathBuf,                       // scan root (persisted)
    scanning: bool,
    progress: Option<Arc<ScanProgress>>,
    scan_id: u64,                        // ignore stale completions
    view_root: Vec<usize>,               // crumbs of current directory
    history: Vec<Vec<usize>>,            // back/forward (Phase 3)
    hovered: Option<usize>,              // node id
    selected: Option<usize>,             // node id
    marked: FxHashSet<usize> / BTreeSet  // topmost marks only
    metric: Metric, apparent: bool, include_hidden: bool,
    max_depth: u32,
    tiles_cache: Option<(TilesKey, Rc<Vec<Tile>>)>,
    viewport: Size<f32>,                 // last canvas size
}
```

Marks store node ids; ids are stable within one tree because a
rescan clears marks, and reprojection never rebuilds the arena.

### 7.2 Worker and messages

`workers::spawn_disk_scan(tx, arc_progress, root, options, scan_id)`:
runs `disk_usage::scan_outcome` on a `std::thread`, then sends
`AppMsg::DiskScanDone { scan_id, root, result: Result<ScanOutcome,
String> }` (the tree and aggregates move once by value and are stored as
shared state on arrival; they are never cloned per message). Persistent
snapshots load through `AppMsg::DiskCacheLoaded { key, root, outcome }`.
Progress is
**not** messaged per tick: the GUI holds the same
`Arc<ScanProgress>` and reads atomic snapshots when the existing
poll loop notifies (the ~8 Hz job/scan tick), updating the summary
line. That mirrors disktree's single-snapshot polling and avoids
channel floods.

`AppMsg::DiskDeleteDone { ok, fail, bytes, permanent }` after a recycle or
permanent-delete job; the drain handler logs the summary, measures free
space again, and kicks `start_disk_scan` for the same root (same root =
marks cleared, view crumbs clamped to still-existing nodes).

All entry points (top tab first open, sidebar Location rows, context
menus, Change folder) funnel through `open_disk_usage(root)` in
`disk_view/mod.rs`, which switches tabs, persists `Config.disk_root`,
clears marks/history/selection, and starts the scan: first open scans
the persisted root (default `%USERPROFILE%`); Refresh rescans.
Starting a scan calls
`cancel::reset()` so a previous Stop does not poison it, and bumps
`scan_id`; completions with an old id are dropped in `drain` (the
Install-search pattern). The log Stop button stays enabled while
`disk_scanning` (wire into whatever `progress_active()` checks the
log card already uses).

### 7.3 Canvas painting (`canvas.rs`)

One `canvas` element sized to the card body. Per frame:

1. Resolve tiles (cached `Vec<Tile>` keyed by tree generation +
   viewport size + `view_root` + metric + depth + filter state).
2. For each tile in order: paint the category fill quad (depth
   lightens toward the card colour), then the hatch quad
   (`pattern_slash`) if reclaimable, then the marked fill (danger at
   reduced alpha) if marked/covered, then hover/selected outline.
   Parents paint before children, so overlaps resolve correctly.
3. Labels: for tiles with a header band or large enough closed tiles,
   shape the leaf name (and size when it fits) with `shape_line` at
   12 px, clip to the tile rect, skip when narrower than the text.
   GPUI caches shaped lines, so hover frames stay cheap.
4. Mouse: `on_mouse_move` hit-tests in reverse tile order (deepest
   last painted wins, matching `layout::hit`), sets `hovered`, and
   notifies (throttled naturally by GPUI's frame loop). Click sets
   `selected`; a directory also sets `view_root` (drill-in). The
   breadcrumb is ordinary divs above the canvas, so Back navigation
   needs no canvas hit-testing.

Category fills: fixed hues per category, lightness interpolated by
depth, lightness range chosen per `Palette::is_light()` so tiles stay
readable on glass cards in both modes (check imported themes too).
Marked/selection colours come from the theme (`danger()`,
`list_selection()`/signal), not new tokens, per the "use the app's
own tokens" rule with the obvious exception that category hues are
new fixed data (they must survive theme changes; the legend swatches
use the identical function values).

Zoom/pan (scroll wheel) is deliberately not in v1: click-to-drill plus
breadcrumb plus depth stepper (`[`/`]` equivalents as toolbar
buttons if wanted) covers navigation without wheel-hijacking the
card's scroll (style rule 15). Revisit only with user feedback.

### 7.4 State transitions

- `Change folder` / sidebar Location row / context-menu
  **Explore in Disk usage**: all call `open_disk_usage(root)` (sets
  `root`, clears marks, history and selection, starts a scan). A
  drive row click scans that whole drive (the volume root from
  `free_space::drives()`); the summary then reports unreadable system
  folders honestly. Leaving the tab mid-scan does not stop the scan;
  returning shows its progress or result (stale `scan_id` rules still
  apply if a newer scan started meanwhile).
- `Scan` while scanning becomes `Stop` in the action group (and the
  log Stop works); stopping discards the partial tree and keeps the
  previous tree if one exists.
- Tree arrives: if `view_root` no longer resolves, clamp to root;
  selection cleared; findings/legend recomputed in the worker pass.
- Metric/apparent/hidden toggles call `tree.reproject` (core, no
  rescan), invalidate the tile cache, and log nothing (view-only).

### 7.5 Config (`base/config.rs`, all `#[serde(default)]`)

```rust
pub disk_root: Option<PathBuf>,        // last scan root
pub disk_metric_files: bool,           // false = Size (default)
pub disk_apparent_size: bool,          // default false (allocated)
pub disk_include_hidden: bool,         // default true
pub disk_max_depth: u32,               // default 3 in v1 UI (layout cap 4)
pub disk_age_mode: bool,               // Age colour mode (default off)
```

No `column_widths` keys: there is no table. If a children list view
arrives later, namespace it `disk.*` like the other views. Pergo's
MSRV (1.100) and gpui-kit 1.1.0 support everything used; no version
bumps.

## 8. Phased implementation

Each phase ends green: `cargo fmt --all -- --check`,
`cargo clippy --workspace --all-targets --all-features -- -D warnings`,
`cargo build --workspace --all-targets`, focused tests. File-size
gate (3600-line ceiling, 500 target) respected per file. Update
`docs/architecture.md`, `docs/style.md` (treemap exception note under
Table standard: canvas page, filter box and Details rules still
apply), `docs/todo.md`, and run `bash scripts/generate-llms-txt.sh`
at the end.

### Phase 0: Spike and benchmarks (no UI)

- Prototype the `FileIdExtdDirectoryInfo` listing in a scratch test
  (or a `#[ignore]`d benchmark test) over `%USERPROFILE%` and the
  pnpm store: files/sec and agreement with `dir_stats` totals.
- Confirm `canvas`/`quad`/`pattern_slash`/`shape_line` call shapes in
  gpui-kit 1.1.0 with a throwaway branch or example; record the exact
  imports in this plan's wake.
- Acceptance: numbers recorded in `docs/todo.md` Findings; go/no-go on
  std-threads vs rayon for Phase 1.

### Phase 1: Core scanner and tree (no GUI)

- `cleanup/disk_usage/{mod,scan,tree}.rs`; `ScanOptions`,
  `ScanProgress`, `scan()` with cancel checks, hardlink dedup,
  link/cloud-placeholder handling, `read_dir` fallback.
- `reproject()` for metric/apparent/hidden toggles.
- Tests on temp fixtures: nested sums, hardlink counted once, symlink
  and junction not followed, hidden flag + reproject, apparent vs
  allocated on resident vs clustered files, cancel returns stopped,
  unreadable root is an error.
- Acceptance: scanner totals match `dir_stats` on the same fixture
  (allocated may differ from `dir_stats`' apparent; assert each
  against its own rule).

### Phase 2: Classify, findings, layout, guards (pure core)

- `classify.rs`: category/reclaim tables, `classify()`, category
  totals, `findings()`. Table-driven tests including sibling checks
  (`target` with/without `Cargo.toml`) and Windows shapes (OneDrive,
  `%LOCALAPPDATA%` caches, `$Recycle.Bin`).
- `layout.rs`: squarified layout + `hit()`. Tests: tile areas sum to
  the viewport minus padding, `Others` merging accounts for every
  child, min-tile dropping, depth cap, header bands, deepest-hit.
- `guard.rs` + strict `recycle_only`: `refuse()` tests (root itself,
  drive root, profile ancestor, `C:\WINDOWS\System32`, case variants,
  `\\?\` spellings, outside-root, mount-point fixture).
- Acceptance: all pure logic testable without GPUI; clippy clean.

### Phase 3: GUI tab, read-only (no delete)

- `Tab::DiskUsage` top-bar wiring (enum, topbar button, sidebar
  dispatch, list-card arm), `open_disk_usage(root)` entry point with
  lazy first-open scan, `DiskUsageState`, worker + `DiskScanDone`
  drain, summary line from `Arc<ScanProgress>`.
- Toolbar (filter, Scan/Refresh, Change folder, Size/Files, Apparent,
  Details), breadcrumb, canvas mosaic with hover/click/drill,
  loading/empty states, mid-scan live preview only if Phase 0 shows
  scans of the profile take > ~5 s (top-level tallies from the same
  progress hooks; otherwise loading state suffices).
- Dedicated sidebar: Location rows (profile + drives) + legend +
  Worth a look (click-to-jump) + disk meter.
- Context menus: **Explore in Disk usage** on Updates, Installed and
  Caches rows (only with a resolved folder), each calling
  `open_disk_usage(folder)`; acceptance includes clicking one from
  each tab and landing on a scanning Disk usage tab.
- Details pane (`preview/disk.rs`) wired for `Tab::DiskUsage`:
  identity, Info block, Open/Copy actions; Mark button present but
  disabled with tooltip "Marking arrives in the next step" is **not**
  acceptable shippable copy; either land Phase 4 in the same change
  series or hide the button until Phase 4. Prefer landing 3+4
  together behind the page being reachable only when complete.
- Acceptance: scan profile and one whole drive by hand (read-only),
  screenshot checks at wide/narrow widths, pane open/close, rail mode.

### Phase 4: Mark, review, recycle

- Marks state + absorb rules (pure helpers in core `disk_usage` or
  `actions.rs` with unit tests), footer strip, review modal
  (`Modal::DiskUsageReview`), `QueuedKind::DiskDelete` +
  `JobKind::DiskDelete`, `spawn_disk_delete` with per-item guard
  re-check and `recycle_only`, cancel between items.
- `DiskDeleteDone` handling: summary log line, toast, measured
  free-space before/after in log, auto-rescan same root.
- Acceptance: fixture-driven worker test recycles a marked folder
  tree and leaves a sibling untouched; blocked items surface in the
  review modal with reasons; Stop mid-batch leaves a consistent
  state and a rescan follows.

### Phase 5: Polish and deferred decisions (each optional, measured)

- Memory: packed-leaf arena if Phase 1/3 measurements demand it.
  **Done (subset):** leaf names pack into one shared byte arena
  instead of a `String` per file, and the node struct dropped from
  112 B to 96 B; a full separate dir/leaf storage port was not done
  (it would break the unified node-id/order API all consumers use).
- Speed: rayon direct dependency (needs approval), then NTFS MFT
  whole-drive fast path behind `elevated()` + whole-drive root only.
  **Done:** rayon (approved) drives the walk as a work-stealing
  scope, one task per directory; the MFT fast path also landed.
  Full-profile release scan ~11.1 s for ~4.1M nodes on the dev
  machine (see `docs/todo.md`).
- Navigation: keyboard tile movement, back/forward history buttons,
  scroll zoom, widen-scan-to-parent from breadcrumbs (reuse the
  existing tree as a grafted known subtree, disktree-style).
  **Done (subset):** the treemap takes keyboard focus and arrows move
  the selection spatially, Enter drills in, Backspace goes up,
  Alt+Left/Right walks history and `m` toggles the mark; back/forward
  history buttons already existed. Scroll zoom and widen-scan-to-parent
  were not done.
- Modes: Age colouring from recorded mtimes; filtered layout
  (matches-only) behind Enter in the filter box; legend isolation.
  **Done:** the Age toolbar toggle colours tiles from recorded mtimes
  with an age-band legend replacing the category legend (clearing
  category/reclaim filters), and Enter in the filter box (or the
  Matches button, shown only with filter text) toggles the matches-only
  layout (`layout_filtered`: matched tiles keep their subtree, ancestors
  are sized by their matches). Legend isolation already existed.
- Delete: permanent delete behind its own always-confirm modal with
  mount-boundary-stopping removal. **Done:** the review modal has a
  "Delete permanently instead..." mode switch that leads to a second
  `DiskPermanentConfirm` modal naming the count, total bytes and paths;
  only then does a `DiskDeletePermanent` job run `guard::delete_permanent`,
  which refuses/skips reparse points (symlinks, junctions, mounted
  folders) and never follows them, with a read-only retry.
- Cache: only with measurements, a small on-disk snapshot cache in
  the data folder (no database server): store the arena of the last
  scan per root with a timestamp, show it instantly, revalidate in
  the background. This is the cheap 80% of disktree's SWR.
  **Done:** hand-rolled compact binary snapshots in
  `<data folder>/disk-cache` (`disk_usage/cache.rs`, magic `PERGDSK2`,
  one file per folded root key, newest 4 kept, 384 MB per-file cap);
  names, owned sizes, mtime and structure are stored, totals/order/
  classes rebuild on load. Loaded before the background rescan when no
  session entry exists; saved on a background thread after each scan.

## 9. Testing and verification

- **Core unit tests** (temp dirs under `target/`, never the real
  profile): scanner sums/dedup/links/hidden/cancel; classification
  tables; findings non-nesting and totals; layout area conservation
  and hit-testing; guard refusals including case and `\\?\` variants;
  marks absorb/no-double-count; recycle re-validation against a
  swapped-junction fixture (junction creation already has a helper
  pattern in the codebase tests).
- **GUI unit tests** in-module, following `autorun_view` precedent:
  breadcrumb resolution, tile-cache keys, selection-to-pane mapping,
  review modal totals, stale `scan_id` dropping.
- **Manual checks** recorded in `docs/todo.md` as usual: profile scan
  timing, whole-drive scan (user machine, read-only), light and dark
  palettes plus one imported theme for tile contrast, narrow window
  with pane open, rail sidebar, and a real recycle of a dummy folder
  created for the test (then removed).
- **Safety**: no real deletes on the dev machine outside the dummy
  fixture; the recycle path is the only delete in v1; every blocked
  reason is user-visible before any action.

## 10. Risks and open decisions

1. **Placement**: decided. Eighth top-level tab plus **Explore in
   Disk usage** context menus (section 4.1). Accepted cost: the top
   bar gains a permanent eighth tab, and three row context menus gain
   one item each; both are revisited only if the page proves unused.
2. **New dependencies**: rayon as a direct dependency (Phase 5
   option). Repo rule: ask before adding production dependencies.
   v1 needs none (`windows` crate features already present cover
   `GetFileInformationByHandleEx`; verify feature list in Phase 0).
3. **Memory on whole-drive scans**: 4M files in the v1 arena may
   reach several hundred MB. Mitigation is phased (packed leaves,
   MFT). The UI must survive a big drive scan without paging the
   machine: cap workers, stream nothing to the UI thread per file.
4. **Canvas API differences** between gpui-kit 0.6.6 (disktree) and
   1.1.0 (Pergo): painting code is rewritten, not ported. Phase 0
   spike de-risks it. Fallback if `canvas` interaction proves awkward:
   absolutely-positioned divs with the tile count capped by layout
   (max_depth 2, max_children small) — noticeably worse, only as a
   fallback.
5. **Category colour contrast** on glass (Acrylic/Mica at low opacity)
   and custom themes: fixed hues could clash or wash out. Mitigation:
   fills are opaque quads over the card, lightness keyed off
   `Palette::is_light()`, and a manual screenshot pass in light, dark
   and one imported theme before Phase 3 is called done.
6. **Junction-rich profiles**: parts of `%LOCALAPPDATA%` and dev
   tooling live behind junctions that v1 will not follow, showing as
   near-empty link tiles. The scan summary's "links not followed"
   count makes this honest; a per-node "follow anyway" rescan of one
   junction is a Phase 5 candidate, with loop protection.
7. **Elevation**: Pergo already relaunches elevated when
   `run_as_admin` is on (the default), so whole-drive walks see more
   than an unelevated walk. When the user declines elevation, unreadable
   counts will be higher; the summary must say so via the error count,
   never by guessing sizes.
8. **Antivirus and cloud sync contention**: a parallel walk competes
   with Defender and OneDrive. Worker caps (section 6.1) and skipping
   cloud placeholders keep this acceptable; Phase 0 benchmarks on this
   machine will show the real pace.

## 11. Alternatives considered

- **Flat tree table instead of a treemap** (expandable rows in
  `gui/table/`): fits the table standard perfectly and is the easiest
  precise-selection UI, but it does not answer "where did 400 GB go"
  at a glance, which is the whole point of looking at disktree. A
  children list inside the details pane (section 5.3) covers most of
  the table's precision without losing the mosaic. Revisit if canvas
  painting fails Phase 0.
- **Vendor `disktree-scanner` as a workspace crate**: fastest correct
  scanner, but it drags in redb/prost/lz4 cache plumbing, Unix and
  macOS code paths, SSH streaming support and a 1.97 MSRV, against
  Pergo's Windows-only, small-dependency shape. Rejected for v1;
  the Phase 5 packed-arena and MFT options keep the door open.
- **Shell out to an external tool** (WizTree/dust-style binaries): no
  such tool is guaranteed present, output parsing is brittle, and the
  classification/marking model needs structured data anyway. Rejected.
- **Tools inner page instead of a top-level tab**: considered and
  set aside (decided, section 4.1). A `ToolPage` under Tools would
  keep the top bar at seven tabs (before Disk usage shipped as the
  eighth), but buries drive exploration two clicks deep and shares its
  sidebar with the other Tools pages. The
  `gui/disk_view/` module layout keeps a later move cheap either way.
- **Delete permanently in v1** (with disktree's always-ask review):
  rejected on Pergo safety grounds. Recycle Bin first; permanent
  delete earns its place only after the guarded recycle flow has
  proven itself, and then only behind its own confirmation naming
  totals.

## Appendix: disktree source map (for implementers)

Clone: `https://github.com/tobi/disktree`, read at `a487cc7`. Paths are
inside that repo.

| File | What to read it for |
|---|---|
| `crates/disktree-scanner/src/windows.rs` | `FileIdExtdDirectoryInfo` listing, allocated bytes, file ids, cloud-placeholder attributes, volume serial |
| `crates/disktree-scanner/src/walk.rs` | parallel walk invariants, completion sentinel, worker caps, `WalkProgress` counters |
| `crates/disktree-scanner/src/tree.rs` | packed-leaf arena design, `DirSlot`, name dictionary, memory rationale (Phase 5 reference) |
| `crates/disktree-scanner/src/mft.rs` | NTFS MFT read plan and benchmarks (Phase 5 reference only) |
| `crates/disktree-core/src/scan.rs` | `ScanOptions`, progress snapshots, live preview tallies |
| `crates/disktree-core/src/tree.rs` | classified tree wrapper, 1 byte per directory, `reproject` without rescan |
| `crates/disktree-core/src/classify.rs` | category/reclaim name tables, sibling checks, git-store shape test |
| `crates/disktree-core/src/insights.rs` | "Worth a look" findings rules and non-nesting totals |
| `crates/disktree-core/src/treemap.rs` | squarified layout, `LayoutOptions` defaults, `Others` merging, `hit()` |
| `crates/disktree-core/src/space.rs` | free-space snapshots and one-volume attribution |
| `crates/disktree-core/src/removal.rs` | refusal rules, guard keys, mount-point handling, parent-chain re-opening at delete time |
| `crates/disktree-app/src/treemap_view.rs` | canvas painting order, hatch/selection drawing, label shaping and clipping |
| `crates/disktree-app/src/palette.rs` | category hues by depth in light/dark themes |
| `crates/disktree-app/src/views.rs` | trail + legend row, side panel sections, review screen layout |
| `crates/disktree-app/src/marks.rs` | mark absorption and no-double-count rules |

## Next step

The page is implemented; see `docs/architecture.md` and `docs/todo.md` for
the current behavior and remaining manual checks. Possible follow-ups are
scroll zoom and widen-scan-to-parent from breadcrumbs; the MFT, persistent
snapshot cache, Age mode, filtered layout, and permanent-delete flows are
already in the code.