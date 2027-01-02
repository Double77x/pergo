//! Disk usage main card: toolbar, breadcrumb trail, scan summary,
//! treemap canvas (or the shared empty/loading states), and the
//! marked-items footer strip.

use super::PergoApp;
use super::canvas::{MosaicParams, mosaic};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{adaptive_button, group_segment_end, group_segment_start, toolbar_group};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::IconName;
use gpui_kit::component::tooltip::Tooltip;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::cleanup::disk_usage::{Metric, preview_tree};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

fn card_toolbar(title: &'static str) -> Div {
    div()
        .h(theme::H_CARD_HEAD)
        .flex_none()
        .flex()
        .items_center()
        .gap(theme::GAP_MD)
        .px(theme::CARD_PAD)
        .border_b_1()
        .border_color(theme::divider())
        .child(theme::type_card_heading(div()).flex_none().child(title))
}

impl PergoApp {
    pub(in crate::gui) fn render_disk_card(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let compact = self.toolbar_compact(980.0);
        let scanning = self.disk.scanning;
        let marked_count = self.disk.marked.len();
        let search_active = self.disk_search_active();

        let scan_segment = if scanning {
            group_segment_start(
                adaptive_button(
                    "disk-stop-scan",
                    AssetIconName::CircleStop,
                    "Stop scan",
                    ButtonKind::JoinedDanger,
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| this.stop_job(cx))),
            )
            .into_any_element()
        } else if self.disk.tree.is_some() {
            group_segment_start(
                adaptive_button(
                    "disk-scan",
                    AssetIconName::RefreshCw,
                    "Refresh",
                    ButtonKind::JoinedStandard,
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.start_disk_scan(cx, true);
                })),
            )
            .into_any_element()
        } else {
            group_segment_start(
                adaptive_button(
                    "disk-scan",
                    AssetIconName::ScanSearch,
                    "Scan",
                    ButtonKind::JoinedStandard,
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.start_disk_scan(cx, true);
                })),
            )
            .into_any_element()
        };
        let folder_segment = group_segment_end(
            adaptive_button(
                "disk-change-folder",
                AssetIconName::FolderOpen,
                "Change folder",
                ButtonKind::JoinedStandard,
                !compact,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.disk_change_folder(window, cx);
            })),
        )
        .into_any_element();

        let metric_button = adaptive_button(
            "disk-metric",
            AssetIconName::ArrowUpDown,
            if self.config.disk_files_metric {
                "Size"
            } else {
                "Files"
            },
            ButtonKind::Quiet,
            !compact,
        )
        .tooltip({
            let tip = if self.config.disk_files_metric {
                "Show sizes instead of file counts"
            } else {
                "Show file counts instead of sizes"
            };
            move |window, cx| Tooltip::new(tip).build(window, cx)
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.config.disk_files_metric = !this.config.disk_files_metric;
            this.config.save();
            this.reproject_disk(cx);
        }));
        let apparent_button = adaptive_button(
            "disk-apparent",
            AssetIconName::File,
            "Apparent",
            ButtonKind::Quiet,
            !compact,
        )
        .tooltip(|window, cx| {
            Tooltip::new("Toggle apparent size (file length) instead of allocated space")
                .build(window, cx)
        })
        .when(self.config.disk_apparent_size, |button| {
            button.bg(theme::wash_strong())
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.config.disk_apparent_size = !this.config.disk_apparent_size;
            this.config.save();
            this.reproject_disk(cx);
        }));
        let hidden_button = adaptive_button(
            "disk-hidden",
            AssetIconName::EyeOff,
            "Hidden",
            ButtonKind::Quiet,
            !compact,
        )
        .tooltip(|window, cx| {
            Tooltip::new("Toggle hidden files and folders in totals and tiles").build(window, cx)
        })
        .when(self.config.disk_include_hidden, |button| {
            button.bg(theme::wash_strong())
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.config.disk_include_hidden = !this.config.disk_include_hidden;
            this.config.save();
            this.reproject_disk(cx);
        }));

        let age_button = adaptive_button(
            "disk-age",
            AssetIconName::Clock,
            "Age",
            ButtonKind::Quiet,
            !compact,
        )
        .tooltip(|window, cx| {
            Tooltip::new("Colour tiles by last-modified age instead of category").build(window, cx)
        })
        .when(self.config.disk_age_mode, |button| {
            button.bg(theme::wash_strong())
        })
        .on_click(cx.listener(|this, _, _, cx| {
            this.disk_toggle_age_mode(cx);
        }));
        // The marked count lives in the footer strip only: one fact
        // in one place.
        let mut toolbar = card_toolbar("Disk usage").child(self.filter_box());
        toolbar = toolbar.child(toolbar_group(vec![scan_segment, folder_segment]));
        if search_active {
            toolbar = toolbar.child(toolbar_group(vec![
                self.render_preview_toggle(compact, cx).into_any_element(),
                self.render_table_columns_button(
                    &super::search::SEARCH_COLUMNS,
                    &super::search::SEARCH_EXTRAS,
                    "search",
                    compact,
                    cx,
                ),
            ]));
        } else {
            let toggles = vec![
                group_segment_start(metric_button).into_any_element(),
                apparent_button.into_any_element(),
                hidden_button.into_any_element(),
                age_button.into_any_element(),
                group_segment_end(self.render_preview_toggle(compact, cx)).into_any_element(),
            ];
            toolbar = toolbar.child(toolbar_group(toggles));
        }

        let breadcrumb = (!search_active).then(|| self.render_disk_breadcrumb(cx));
        let summary = self.render_disk_summary();

        let main = match &self.disk.tree {
            None if scanning => {
                // Live preview: provisional top-level tiles from the
                // buckets measured so far, non-interactive until the
                // real tree lands. Falls back to the loading state
                // only in the first moments before any bucket fills.
                let preview = self.disk.progress_for_current().and_then(|progress| {
                    let snapshot = progress.snapshot();
                    preview_tree(&self.disk.root, &snapshot, self.config.disk_apparent_size)
                });
                match preview {
                    Some(tree) => mosaic(
                        &MosaicParams {
                            tree: Arc::new(tree),
                            view_root: 0,
                            metric: if self.config.disk_apparent_size {
                                Metric::ApparentBytes
                            } else {
                                Metric::Bytes
                            },
                            max_depth: 1,
                            marked: BTreeSet::new(),
                            hovered: None,
                            selected: None,
                            filter: String::new(),
                            category_filter: None,
                            reclaim_only: false,
                            age_mode: false,
                            match_only: false,
                            focus: self.disk_focus.clone(),
                            tiles_out: self.disk.last_tiles.clone(),
                            interactive: false,
                            layout_cache: self.disk.layout_cache.clone(),
                            layout_generation: self.disk.layout_generation,
                            // Fresh cache per frame: the preview tree
                            // is rebuilt each render, so shaped lines
                            // must not carry over between snapshots.
                            shaped_cache: Rc::new(RefCell::new(std::collections::HashMap::new())),
                            mouse_pos: self.disk.mouse_pos.clone(),
                            mouse_size: self.disk.mouse_size.clone(),
                            mouse_inside: self.disk.mouse_inside.clone(),
                        },
                        cx,
                    )
                    .into_any_element(),
                    None => crate::ui::widgets::loading_state(
                        "Scanning disk usage",
                        "Measuring this folder. The counts above update while it runs.",
                    )
                    .into_any_element(),
                }
            }
            None if self
                .disk
                .loading_cache
                .contains(&super::root_key(&self.disk.root)) =>
            {
                crate::ui::widgets::loading_state(
                    "Loading disk usage",
                    "Restoring the last saved scan for this folder.",
                )
                .into_any_element()
            }
            None => crate::ui::widgets::empty_state(
                IconName::Search,
                "Ready to scan",
                "Press Scan to measure this folder or drive.",
            )
            .into_any_element(),
            Some(_) if search_active => self.render_disk_search_results(cx),
            Some(tree) => {
                let view_root = tree.resolve(&self.disk.view).unwrap_or(0);
                let max_depth = match self.config.disk_max_depth {
                    0 => 3,
                    1..=6 => self.config.disk_max_depth,
                    _ => 6,
                };
                mosaic(
                    &MosaicParams {
                        tree: std::sync::Arc::clone(tree),
                        view_root,
                        metric: self.disk_metric(),
                        max_depth,
                        marked: self.disk.marked.clone(),
                        hovered: self.disk.hovered,
                        selected: self.disk.selected,
                        filter: self.filter_text.trim().to_lowercase(),
                        category_filter: self.disk.category_filter,
                        reclaim_only: self.disk.reclaim_only,
                        age_mode: self.config.disk_age_mode,
                        match_only: self.disk.match_only,
                        focus: self.disk_focus.clone(),
                        tiles_out: self.disk.last_tiles.clone(),
                        interactive: true,
                        layout_cache: self.disk.layout_cache.clone(),
                        layout_generation: self.disk.layout_generation,
                        shaped_cache: self.disk.shaped_lines.clone(),
                        mouse_pos: self.disk.mouse_pos.clone(),
                        mouse_size: self.disk.mouse_size.clone(),
                        mouse_inside: self.disk.mouse_inside.clone(),
                    },
                    cx,
                )
                .into_any_element()
            }
        };

        // The marked-items footer exists only while something is marked,
        // so the treemap gets the full card height when nothing is.
        let footer = if marked_count > 0
            && let Some(tree) = &self.disk.tree
        {
            let bytes = self.disk.marked_bytes(tree);
            Some(
                div()
                    .h(theme::H_CARD_HEAD)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_MD)
                    .px(theme::CARD_PAD)
                    .border_t_1()
                    .border_color(theme::divider())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme::FS_12)
                            .text_color(theme::text_muted())
                            .child(format!(
                                "{} marked · {} to free",
                                util::format_count(marked_count),
                                util::format_bytes(bytes)
                            )),
                    )
                    .child(
                        theme::button("disk-review", "Review and recycle", ButtonKind::Danger)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_disk_review(cx);
                            })),
                    ),
            )
        } else {
            None
        };

        if self.disk.focus_pending.replace(false) && self.disk.tree.is_some() && !search_active {
            // First paint after opening the tab: give the treemap
            // keyboard focus so arrows/Enter work without a click.
            window.focus(&self.disk_focus, cx);
        }

        let mut card = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(theme::R_CARD)
            .bg(theme::card())
            .border_1()
            .border_color(theme::card_border())
            .overflow_hidden()
            .child(toolbar);
        if let Some(breadcrumb) = breadcrumb {
            card = card.child(breadcrumb);
        }
        let card = card
            .child(summary)
            .child(div().flex_1().min_h_0().flex().child(main));
        match footer {
            Some(footer) => card.child(footer),
            None => card,
        }
    }

    fn render_disk_breadcrumb(&self, cx: &mut Context<Self>) -> Div {
        let mut row = div()
            .h(theme::H_CARD_HEAD)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::CARD_PAD)
            .border_b_1()
            .border_color(theme::divider());
        let Some(tree) = &self.disk.tree else {
            return row.child(
                div()
                    .text_size(theme::FS_13)
                    .text_color(theme::text_subtle())
                    .child(self.disk.root.display().to_string()),
            );
        };
        let can_back = self.disk.history_index > 0;
        let can_forward = self.disk.history_index + 1 < self.disk.history.len();
        row = row
            .child(
                crate::ui::widgets::icon_button(
                    "disk-back",
                    IconName::ChevronLeft,
                    "Back",
                    can_back,
                )
                .when(can_back, |button| {
                    button.on_click(cx.listener(|this, _, _, cx| {
                        this.disk_back(cx);
                    }))
                }),
            )
            .child(
                crate::ui::widgets::icon_button(
                    "disk-forward",
                    IconName::ChevronRight,
                    "Forward",
                    can_forward,
                )
                .when(can_forward, |button| {
                    button.on_click(cx.listener(|this, _, _, cx| {
                        this.disk_forward(cx);
                    }))
                }),
            );
        let mut segments: Vec<(String, Vec<usize>)> = vec![(
            self.disk.root.file_name().map_or_else(
                || self.disk.root.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            ),
            Vec::new(),
        )];
        for depth in 1..=self.disk.view.len() {
            let prefix = self.disk.view[..depth].to_vec();
            if let Some(node) = tree.resolve(&prefix) {
                segments.push((tree.name(node).to_string(), prefix));
            }
        }
        let last = segments.len() - 1;
        for (index, (label, prefix)) in segments.into_iter().enumerate() {
            if index > 0 {
                row = row.child(
                    div()
                        .flex_none()
                        .text_size(theme::FS_13)
                        .text_color(theme::text_subtle())
                        .child(">"),
                );
            }
            let is_current = index == last;
            let segment = div()
                .id(("disk-crumb", index))
                .flex_none()
                .px(theme::GAP_XS)
                .py(theme::GAP_XS)
                .rounded(theme::R_4)
                .cursor_pointer()
                .hover(|style| style.bg(theme::wash()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.disk.selected = None;
                    this.disk.hovered = None;
                    this.disk_go_to(prefix.clone(), cx);
                }))
                .child(
                    crate::ui::widgets::truncated_text(("disk-crumb-label", index), label)
                        .text_size(theme::FS_13)
                        .when(is_current, |text| text.font_weight(FontWeight::SEMIBOLD))
                        .text_color(if is_current {
                            theme::text()
                        } else {
                            theme::text_muted()
                        }),
                );
            row = row.child(segment);
        }
        row
    }

    fn render_disk_summary(&self) -> Div {
        let text = if self.disk_search_active()
            && let Some(snapshot) = self.current_disk_search()
        {
            let total = snapshot.total;
            let shown = snapshot.ids.len();
            let files = self.disk.tree.as_ref().map_or(0, |tree| tree.files(0)) as usize;
            let root_text = self.disk.root.display();
            if !snapshot.done {
                format!(
                    "Searching · {} {} found · {} checked",
                    util::format_count(total),
                    if total == 1 { "match" } else { "matches" },
                    util::format_count(snapshot.scanned)
                )
            } else if total > shown {
                format!(
                    "First {} of {} matches · {} files in {}",
                    util::format_count(shown),
                    util::format_count(total),
                    util::format_count(files),
                    root_text
                )
            } else {
                format!(
                    "{} {} · {} files in {}",
                    util::format_count(total),
                    if total == 1 { "match" } else { "matches" },
                    util::format_count(files),
                    root_text
                )
            }
        } else if self.disk_search_active() && !self.disk.scanning {
            "Searching files...".to_string()
        } else if self.disk.scanning {
            match self.disk.progress_for_current() {
                Some(progress) => {
                    let snapshot = progress.snapshot();
                    let bytes = if self.config.disk_apparent_size {
                        snapshot.apparent
                    } else {
                        snapshot.allocated
                    };
                    format!(
                        "Scanning · {} files · {} folders · {} · {} unreadable",
                        util::format_count(snapshot.files as usize),
                        util::format_count(snapshot.dirs as usize),
                        util::format_bytes(bytes),
                        util::format_count(snapshot.errors as usize)
                    )
                }
                None => match self.disk.pending_scans.front() {
                    Some(active) => format!(
                        "Scanning {} in the background · {} other scanning",
                        active.root.display(),
                        util::format_count(self.disk.pending_scans.len())
                    ),
                    None => String::new(),
                },
            }
        } else if let Some(tree) = &self.disk.tree {
            let mut text = format!(
                "{} files · {} folders · {} · {} unreadable",
                util::format_count(tree.files(0) as usize),
                util::format_count(tree.dirs(0) as usize),
                util::format_bytes(tree.allocated(0)),
                util::format_count(tree.errors(0) as usize)
            );
            if tree.links(0) > 0 {
                use std::fmt::Write as _;
                let _ = write!(
                    text,
                    " · {} links not followed",
                    util::format_count(tree.links(0) as usize)
                );
            }
            text
        } else {
            String::new()
        };
        div()
            .h(rems(1.25))
            .flex_none()
            .flex()
            .items_center()
            .px(theme::CARD_PAD)
            .child(
                crate::ui::widgets::truncated_text("disk-summary", text)
                    .text_size(theme::FS_12)
                    .text_color(theme::text_subtle()),
            )
    }
}
