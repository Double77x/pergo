//! Updates row: cells, context menu, and job progress cell.

use super::super::columns::Column;
use super::super::table::table_row;
use super::super::{JobKind, Modal, PergoApp};
use crate::ui::theme;
use crate::ui::widgets::menu_item;
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::Icon;
use gpui_kit::component::menu::ContextMenuExt;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::messages::{ItemState, Mode};

impl PergoApp {
    pub(super) fn render_row(
        &self,
        i: usize,
        cols: &[Column],
        widths: &[f32],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = &self.active()[i];
        let selected = p.selected;
        let job_state = match self.job {
            JobKind::Upgrade | JobKind::ReinstallPnpm | JobKind::Reinstall | JobKind::Swap => {
                self.job_item_state(&p.source, &p.id)
            }
            _ => None,
        };
        let idle = self.mode == Mode::Ready;
        let group: SharedString = format!("pkg-row-{i}").into();
        let pkg = p.clone();
        let website = self.package_website(&pkg);
        let is_npm = pkg.source == "npm";
        let app = cx.entity().downgrade();
        let update_app = app.clone();
        let update_pkg = pkg.clone();
        let hide_app = app.clone();
        let hide_pkg = pkg.clone();
        let skip_version_app = app.clone();
        let skip_version_pkg = pkg.clone();
        let skip_major_app = app.clone();
        let skip_major_pkg = pkg.clone();
        let skip_version = pkg.available.trim().to_string();
        let skip_version_label = if skip_version.is_empty() {
            "Skip version".to_string()
        } else {
            format!("Skip version {skip_version}")
        };
        let reinstall_app = app.clone();
        let reinstall_pkg = pkg.clone();
        let copy_app_name = app.clone();
        let copy_app_id = app.clone();
        let copy_app_line = app.clone();
        let open_app = app.clone();
        let open_pkg = pkg.clone();
        let website_app = app.clone();
        let options_app = app.clone();
        let options_pkg = pkg.clone();
        let uninstall_app = app;
        let uninstall_pkg = pkg.clone();
        let copy_name = pkg.name.clone();
        let copy_id = pkg.id.clone();
        let copy_line = format!(
            "{} {} -> {} ({})",
            pkg.name, pkg.current, pkg.available, pkg.source
        );
        table_row(("pkg", i), selected)
            .group(group)
            .mb(theme::ROW_GAP)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(p) = this.packages.get_mut(i) {
                    p.selected = !p.selected;
                }
                cx.notify();
            }))
            .context_menu(move |menu, _, _| {
                let update_app = update_app.clone();
                let update_pkg = update_pkg.clone();
                let options_app = options_app.clone();
                let options_pkg = options_pkg.clone();
                let hide_app = hide_app.clone();
                let hide_pkg = hide_pkg.clone();
                let skip_version_app = skip_version_app.clone();
                let skip_version_pkg = skip_version_pkg.clone();
                let skip_major_app = skip_major_app.clone();
                let skip_major_pkg = skip_major_pkg.clone();
                let skip_version = skip_version.clone();
                let uninstall_app = uninstall_app.clone();
                let uninstall_pkg = uninstall_pkg.clone();
                let copy_name = copy_name.clone();
                let copy_id = copy_id.clone();
                let copy_line = copy_line.clone();
                let copy_app_name = copy_app_name.clone();
                let copy_app_id = copy_app_id.clone();
                let copy_app_line = copy_app_line.clone();
                let reinstall_app = reinstall_app.clone();
                let reinstall_pkg = reinstall_pkg.clone();
                let open_app = open_app.clone();
                let open_pkg = open_pkg.clone();
                let disk_app = open_app.clone();
                let disk_pkg = open_pkg.clone();
                let website_app = website_app.clone();
                let website = website.clone();
                let mut menu = menu
                    .item(
                        menu_item(
                            AssetIconName::ArrowUp,
                            if idle { "Update" } else { "Queue update" },
                        )
                        .on_click(move |_, _, cx| {
                            let pkg = update_pkg.clone();
                            let _ = update_app.update(cx, |this, cx| {
                                this.update_one(pkg, cx);
                                cx.notify();
                            });
                        }),
                    )
                    .item(
                        menu_item(AssetIconName::SlidersHorizontal, "Update options...").on_click(
                            move |_, window, cx| {
                                let pkg = options_pkg.clone();
                                let _ = options_app.update(cx, |this, cx| {
                                    this.open_package_options(
                                        pkg.name.clone(),
                                        pkg.source.clone(),
                                        pkg.id.clone(),
                                        window,
                                        cx,
                                    );
                                    cx.notify();
                                });
                            },
                        ),
                    )
                    .item(
                        menu_item(AssetIconName::SkipForward, skip_version_label.clone())
                            .disabled(!idle || skip_version.is_empty())
                            .on_click(move |_, _, cx| {
                                let pkg = skip_version_pkg.clone();
                                let version = skip_version.clone();
                                let _ = skip_version_app.update(cx, |this, cx| {
                                    this.skip_package_version(&pkg, &version);
                                    cx.notify();
                                });
                            }),
                    )
                    .item(
                        menu_item(AssetIconName::ChevronsUp, "Skip major versions")
                            .disabled(!idle)
                            .on_click(move |_, _, cx| {
                                let pkg = skip_major_pkg.clone();
                                let _ = skip_major_app.update(cx, |this, cx| {
                                    this.skip_package_major(&pkg);
                                    cx.notify();
                                });
                            }),
                    )
                    .item(
                        menu_item(AssetIconName::EyeOff, "Hide from updates")
                            .disabled(!idle)
                            .on_click(move |_, _, cx| {
                                let pkg = hide_pkg.clone();
                                let _ = hide_app.update(cx, |this, cx| {
                                    this.hide_package(&pkg);
                                    cx.notify();
                                });
                            }),
                    );
                if is_npm {
                    menu = menu.item(
                        menu_item(AssetIconName::RefreshCw, "Reinstall with pnpm")
                            .disabled(!idle)
                            .on_click(move |_, _, cx| {
                                let pkg = reinstall_pkg.clone();
                                let _ = reinstall_app.update(cx, |this, cx| {
                                    this.reinstall_with_pnpm(pkg);
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu = menu
                    .item(
                        menu_item(AssetIconName::Trash, "Uninstall")
                            .danger()
                            .disabled(!idle)
                            .on_click(move |_, _, cx| {
                                let pkg = uninstall_pkg.clone();
                                let _ = uninstall_app.update(cx, |this, cx| {
                                    this.modal = Some(Modal::Uninstall(pkg));
                                    cx.notify();
                                });
                            }),
                    )
                    .separator()
                    .item(
                        menu_item(AssetIconName::Copy, "Copy name").on_click(move |_, _, cx| {
                            let text = copy_name.clone();
                            let _ = copy_app_name.update(cx, |this, cx| {
                                this.copy_to_clipboard(text, "Name", cx);
                            });
                        }),
                    )
                    .item(
                        menu_item(AssetIconName::Copy, "Copy ID").on_click(move |_, _, cx| {
                            let text = copy_id.clone();
                            let _ = copy_app_id.update(cx, |this, cx| {
                                this.copy_to_clipboard(text, "ID", cx);
                            });
                        }),
                    )
                    .item(
                        menu_item(AssetIconName::Copy, "Copy version line").on_click(
                            move |_, _, cx| {
                                let text = copy_line.clone();
                                let _ = copy_app_line.update(cx, |this, cx| {
                                    this.copy_to_clipboard(text, "Version", cx);
                                });
                            },
                        ),
                    )
                    .separator()
                    .item(
                        menu_item(AssetIconName::FolderOpen, "Open location").on_click(
                            move |_, _, cx| {
                                let pkg = open_pkg.clone();
                                let _ = open_app.update(cx, |this, cx| {
                                    this.open_package_location(&pkg);
                                    cx.notify();
                                });
                            },
                        ),
                    )
                    .item(
                        menu_item(AssetIconName::ChartPie, "Explore in Disk usage").on_click(
                            move |_, window, cx| {
                                let pkg = disk_pkg.clone();
                                let _ = disk_app.update(cx, |this, cx| {
                                    this.open_disk_for_package(&pkg, window, cx);
                                });
                            },
                        ),
                    );
                if let Some(url) = website {
                    menu = menu.item(menu_item(AssetIconName::Globe, "Open website").on_click(
                        move |_, _, cx| {
                            let url = url.clone();
                            let _ = website_app.update(cx, |this, cx| {
                                this.open_website(&url, cx);
                                cx.notify();
                            });
                        },
                    ));
                }
                menu
            })
            .child({
                let mut cells = div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(theme::COL_GAP)
                    .w_full()
                    .pl(theme::ROW_PAD_L)
                    .pr(theme::ROW_PAD_R)
                    .child(theme::checkbox(("pkg-cb", i), selected));
                for cell in self.render_row_cells(i, &pkg, job_state, true, cols, widths) {
                    cells = cells.child(cell);
                }
                cells
            })
            .into_any_element()
    }

    /// Cell shown in a package row while its job runs: its own progress.
    pub(in crate::gui) fn job_cell(&self, state: ItemState, source: &str, id: &str) -> Div {
        let cell = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme::GAP_SM);
        match state {
            ItemState::Pending => cell.child(
                div()
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child("Queued"),
            ),
            ItemState::Running(Some(frac)) => {
                let frac = frac.clamp(0.0, 1.0);
                cell.child(theme::progress(frac, px(76.))).child(
                    div()
                        .flex_none()
                        .text_size(rems(0.75))
                        .text_color(theme::text_muted())
                        .child(util::format_percent(frac)),
                )
            }
            ItemState::Running(None) => {
                let label = match self.job {
                    JobKind::Uninstall => "Removing…",
                    JobKind::ReinstallPnpm | JobKind::Reinstall => "Reinstalling…",
                    JobKind::Swap => "Moving…",
                    JobKind::Install => "Installing…",
                    _ => "Updating…",
                };
                let (frac, _) = self.item_estimate(source, id);
                cell.child(theme::progress(frac, px(76.))).child(
                    div()
                        .flex_none()
                        .text_size(rems(0.75))
                        .text_color(theme::text_muted())
                        .child(label),
                )
            }
            ItemState::Done => cell
                .child(
                    Icon::new(AssetIconName::Check)
                        .size(px(13.))
                        .text_color(theme::synced()),
                )
                .child(
                    div()
                        .text_size(rems(0.75))
                        .text_color(theme::synced())
                        .child("Done"),
                ),
            ItemState::Failed => cell.child(
                div()
                    .text_size(rems(0.75))
                    .text_color(theme::danger())
                    .child("Failed"),
            ),
        }
    }
}
