//! Disk usage actions: navigation, marking, folder picking, opening
//! locations, and starting the recycle job through the shared queue.

use super::super::{DiskReviewItem, JobKind, QueuedAction, QueuedKind, Tab};
use super::{PergoApp, toggle_mark, toggled_category_filter};
use crate::ui::dialogs;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::model::{InstalledItem, Package};
use pergo_core::base::util;
use pergo_core::cleanup::disk_usage::layout::TileKind;
use pergo_core::cleanup::disk_usage::{Category, NodeKind};
use std::path::{Path, PathBuf};

impl PergoApp {
    /// Show the directory at `crumbs`, recording history.
    pub(in crate::gui) fn disk_go_to(&mut self, crumbs: Vec<usize>, cx: &mut Context<Self>) {
        self.disk.view = crumbs;
        self.disk.history.truncate(self.disk.history_index + 1);
        self.disk.history.push(self.disk.view.clone());
        self.disk.history_index = self.disk.history.len() - 1;
        self.refresh_disk_legend();
        cx.notify();
    }

    /// Select a node; directories also become the canvas root.
    pub(in crate::gui) fn disk_select(&mut self, node: u32, drill: bool, cx: &mut Context<Self>) {
        self.disk.selected = Some(node);
        self.disk.hovered = Some(node);
        if drill
            && let Some(tree) = self.disk.tree.clone()
            && tree.kind(node).is_dir()
        {
            let crumbs = tree.crumbs_of(node);
            self.disk_go_to(crumbs, cx);
            self.disk.selected = Some(node);
        }
        cx.notify();
    }

    /// Jump so `node` is a visible tile and selected (sidebar findings).
    pub(in crate::gui) fn disk_jump_to(&mut self, node: u32, cx: &mut Context<Self>) {
        if let Some(tree) = self.disk.tree.clone() {
            let parent_crumbs = tree
                .parent(node)
                .map_or_else(Vec::new, |parent| tree.crumbs_of(parent));
            self.disk_go_to(parent_crumbs, cx);
        }
        self.disk.selected = Some(node);
        self.disk.hovered = Some(node);
        cx.notify();
    }

    pub(in crate::gui) fn disk_back(&mut self, cx: &mut Context<Self>) {
        if self.disk.history_index > 0 {
            self.disk.history_index -= 1;
            self.disk.view = self
                .disk
                .history
                .get(self.disk.history_index)
                .cloned()
                .unwrap_or_default();
            self.disk.selected = None;
            self.refresh_disk_legend();
        }
        cx.notify();
    }

    pub(in crate::gui) fn disk_forward(&mut self, cx: &mut Context<Self>) {
        if self.disk.history_index + 1 < self.disk.history.len() {
            self.disk.history_index += 1;
            self.disk.view = self
                .disk
                .history
                .get(self.disk.history_index)
                .cloned()
                .unwrap_or_default();
            self.disk.selected = None;
            self.refresh_disk_legend();
        }
        cx.notify();
    }

    /// Toggle a legend category isolation filter (click again to clear).
    pub(in crate::gui) fn disk_toggle_category(
        &mut self,
        category: Category,
        cx: &mut Context<Self>,
    ) {
        self.disk.category_filter = toggled_category_filter(self.disk.category_filter, category);
        cx.notify();
    }

    /// Toggle the legend's Recyclable isolation filter.
    pub(in crate::gui) fn disk_toggle_reclaim(&mut self, cx: &mut Context<Self>) {
        self.disk.reclaim_only = !self.disk.reclaim_only;
        cx.notify();
    }

    /// Mark or unmark the pane node.
    pub(in crate::gui) fn disk_toggle_mark(&mut self, cx: &mut Context<Self>) {
        let (Some(tree), Some(node)) = (self.disk.tree.clone(), self.disk.pane_node()) else {
            return;
        };
        toggle_mark(&mut self.disk.marked, &tree, node);
        cx.notify();
    }

    /// Pick a new scan root with the native folder dialog.
    pub(in crate::gui) fn disk_change_folder(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hwnd) = dialogs::window_hwnd(window) else {
            self.push_log("Could not open the folder dialog.".to_string());
            return;
        };
        Self::run_native_dialog(
            window,
            cx,
            hwnd,
            dialogs::open_folder_dialog,
            |this, path, _window, cx| {
                if let Some(path) = path {
                    this.open_disk_usage(path, cx);
                }
            },
        );
    }

    /// Open the pane node's folder (or reveal the file) in Explorer.
    pub(in crate::gui) fn disk_open_location(&mut self, cx: &mut Context<Self>) {
        let (Some(tree), Some(node)) = (self.disk.tree.clone(), self.disk.pane_node()) else {
            return;
        };
        let path = tree.path_of(node);
        let result = if tree.kind(node) == NodeKind::Directory || path.is_dir() {
            util::open_folder(&path)
        } else {
            util::reveal_file(&path)
        };
        match result {
            Ok(()) => self.push_log(format!("Opened {}.", path.display())),
            Err(error) => self.log_error(error),
        }
        cx.notify();
    }

    /// Show `folder` on the Disk usage tab. When the loaded tree already
    /// contains the folder, jump to it and select it; otherwise scan the
    /// folder as the new scan root.
    pub(in crate::gui) fn explore_in_disk(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tree) = self.disk.tree.clone()
            && let Some(node) = tree.resolve_path(&folder)
        {
            self.tab = Tab::DiskUsage;
            self.log_fullscreen = false;
            self.disk.category_filter = None;
            self.disk.reclaim_only = false;
            self.disk.match_only = false;
            self.filter_text.clear();
            self.filter
                .update(cx, |state, cx| state.set_value("", window, cx));
            self.schedule_disk_search(cx);
            self.disk.focus_pending.set(true);
            let crumbs = tree.crumbs_of(node);
            self.disk_go_to(crumbs, cx);
            self.disk.selected = Some(node);
            self.disk.hovered = Some(node);
            cx.notify();
            return;
        }
        self.open_disk_usage(folder, cx);
    }

    /// Context-menu entry point for an Updates package: resolve its
    /// install folder (manager package folder, else the matching
    /// Installed row) and show it on the Disk usage tab.
    pub(in crate::gui) fn open_disk_for_package(
        &mut self,
        pkg: &Package,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = crate::ui::icons::package_location(&pkg.source, &pkg.id)
            .filter(|path| path.is_dir())
            .or_else(|| {
                self.installed
                    .iter()
                    .chain(self.installed_raw.iter())
                    .find(|item| item.id == pkg.id || item.name.eq_ignore_ascii_case(&pkg.name))
                    .and_then(installed_folder)
            });
        if let Some(dir) = folder {
            self.explore_in_disk(dir, window, cx);
        } else {
            self.log_error(format!("No install folder found for {}.", pkg.name));
            cx.notify();
        }
    }

    /// Context-menu entry point for an Installed row.
    pub(in crate::gui) fn open_disk_for_installed(
        &mut self,
        item: &InstalledItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dir) = installed_folder(item) {
            self.explore_in_disk(dir, window, cx);
        } else {
            self.log_error(format!("No install location is set for {}.", item.name));
            cx.notify();
        }
    }

    /// Confirm a review modal: queue the unblocked items for recycling
    /// or, when `permanent`, for permanent deletion (already confirmed
    /// in the permanent-confirm modal).
    pub(in crate::gui) fn do_disk_delete(
        &mut self,
        items: Vec<DiskReviewItem>,
        permanent: bool,
        cx: &mut Context<Self>,
    ) {
        let targets: Vec<(std::path::PathBuf, u64)> = items
            .into_iter()
            .filter(|item| item.blocked.is_none())
            .map(|item| (item.path, item.bytes))
            .collect();
        self.modal = None;
        if targets.is_empty() {
            cx.notify();
            return;
        }
        self.disk.marked.clear();
        let total: u64 = targets.iter().map(|(_, bytes)| *bytes).sum();
        let count = util::format_count(targets.len());
        let size = util::format_bytes(total);
        let label = if permanent {
            format!("Delete {count} items permanently · {size}")
        } else {
            format!("Recycle {count} items · {size}")
        };
        self.queue_or_run(
            QueuedAction {
                label,
                kind: QueuedKind::DiskDelete { targets, permanent },
            },
            cx,
        );
    }

    /// Start one delete job (queue dispatch target).
    pub(in crate::gui) fn start_disk_delete_items(
        &mut self,
        targets: Vec<(std::path::PathBuf, u64)>,
        permanent: bool,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        if targets.is_empty() {
            return;
        }
        self.disk.free_before = self.disk.meter.as_ref().map(|(_, _, free)| *free);
        let kind = if permanent {
            JobKind::DiskDeletePermanent
        } else {
            JobKind::DiskDelete
        };
        let total: u64 = targets.iter().map(|(_, bytes)| *bytes).sum();
        let count = util::format_count(targets.len());
        let size = util::format_bytes(total);
        let heading = if permanent {
            self.status = "Deleting marked items permanently...".to_string();
            format!("Delete {count} items permanently · {size}")
        } else {
            self.status = "Recycling marked items...".to_string();
            format!("Recycle {count} items · {size}")
        };
        let job_id = self.begin_running_job(kind, heading.clone(), Vec::new(), targets.len());
        self.push_log_run(heading);
        super::super::workers::spawn_disk_delete(
            self.tx.clone(),
            job_id,
            self.disk.root.clone(),
            targets,
            permanent,
        );
        cx.notify();
    }

    /// Toggle Age colour mode. Category and reclaim filters clear
    /// because their legend is replaced by the age legend.
    pub(in crate::gui) fn disk_toggle_age_mode(&mut self, cx: &mut Context<Self>) {
        self.config.disk_age_mode = !self.config.disk_age_mode;
        self.config.save();
        self.disk.category_filter = None;
        self.disk.reclaim_only = false;
        cx.notify();
    }

    /// Keyboard navigation on the canvas. Called from the mosaic's key
    /// handler: arrows move the selection spatially, Enter drills in,
    /// Backspace goes up, Alt+Left/Right walks history, `m` marks.
    pub(in crate::gui) fn disk_key(
        &mut self,
        key: &str,
        alt: bool,
        control: bool,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_some() || control {
            return;
        }
        if alt {
            match key {
                "left" => self.disk_back(cx),
                "right" => self.disk_forward(cx),
                _ => {}
            }
            return;
        }
        match key {
            "backspace" => self.disk_up(cx),
            "enter" => {
                if let Some(node) = self.disk.pane_node()
                    && let Some(tree) = self.disk.tree.clone()
                    && tree.kind(node).is_dir()
                {
                    self.disk_select(node, true, cx);
                }
            }
            "m" => self.disk_toggle_mark(cx),
            "up" => self.disk_move_selection(0, cx),
            "down" => self.disk_move_selection(1, cx),
            "left" => self.disk_move_selection(2, cx),
            "right" => self.disk_move_selection(3, cx),
            _ => {}
        }
    }

    fn disk_up(&mut self, cx: &mut Context<Self>) {
        let mut view = self.disk.view.clone();
        if view.pop().is_some() {
            self.disk.selected = None;
            self.disk.hovered = None;
            self.disk_go_to(view, cx);
        }
    }

    /// Move selection to the nearest visible tile in a direction:
    /// 0 up, 1 down, 2 left, 3 right.
    fn disk_move_selection(&mut self, direction: u8, cx: &mut Context<Self>) {
        let current = self.disk.selected.or(self.disk.hovered);
        let tiles = self.disk.last_tiles.borrow();
        let center = |tile: &pergo_core::cleanup::disk_usage::layout::Tile| {
            (
                tile.rect.x + tile.rect.w / 2.0,
                tile.rect.y + tile.rect.h / 2.0,
            )
        };
        let start = current.and_then(|node| {
            tiles.iter().find_map(|tile| match tile.kind {
                TileKind::Node(id) if id == node => Some(center(tile)),
                _ => None,
            })
        });
        let Some((cx0, cy0)) = start else {
            let first = tiles.iter().find_map(|tile| match tile.kind {
                TileKind::Node(id) => Some(id),
                TileKind::Others { .. } => None,
            });
            if let Some(node) = first {
                drop(tiles);
                self.disk.selected = Some(node);
                self.disk.hovered = Some(node);
                cx.notify();
            }
            return;
        };
        let mut best: Option<(u32, f32)> = None;
        for tile in tiles.iter() {
            let TileKind::Node(id) = tile.kind else {
                continue;
            };
            if Some(id) == current {
                continue;
            }
            let (tx, ty) = center(tile);
            let (dx, dy) = (tx - cx0, ty - cy0);
            let (primary, ortho) = match direction {
                0 => (-dy, dx.abs()),
                1 => (dy, dx.abs()),
                2 => (-dx, dy.abs()),
                _ => (dx, dy.abs()),
            };
            if primary > 4.0 {
                let score = primary + ortho * 3.0;
                if best.is_none_or(|(_, best_score)| score < best_score) {
                    best = Some((id, score));
                }
            }
        }
        drop(tiles);
        if let Some((node, _)) = best {
            self.disk.selected = Some(node);
            self.disk.hovered = Some(node);
            cx.notify();
        }
    }
}

/// The on-disk install folder of an Installed row, when it resolves
/// to an existing directory (mirroring `open_install_location`, with
/// the same fallback lookup when the ARP entry has no location).
fn installed_folder(item: &InstalledItem) -> Option<std::path::PathBuf> {
    let program = item.to_program();
    let mut loc = util::expand_env(program.install_location.trim().trim_matches('"'));
    if loc.is_empty() {
        loc = pergo_core::sources::programs::fallback_program_location(&program)
            .map_or_default(|dir| dir.to_string_lossy().into_owned());
    }
    if loc.is_empty() {
        return None;
    }
    let path = Path::new(&loc);
    let target = util::find_across_drives(path, &util::drive_letters(), Path::is_dir)
        .unwrap_or_else(|| path.to_path_buf());
    target.is_dir().then_some(target)
}
