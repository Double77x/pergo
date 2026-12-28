//! Updates row: cells, context menu, and job progress cell.

use super::super::columns::Column;
use super::super::table::table_row;
use super::super::{JobKind, Modal, PergoApp};
use crate::tui::app::{ItemState, Mode};
use crate::ui::theme;
use crate::ui::widgets::open_config_folder;
use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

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
            JobKind::Upgrade | JobKind::ReinstallPnpm => self.job_item_state(&p.source, &p.id),
            _ => None,
        };
        let idle = self.mode == Mode::Ready;
        let group: SharedString = format!("pkg-row-{i}").into();
        let pkg = p.clone();
        let is_npm = pkg.source == "npm";
        let app = cx.entity().downgrade();
        let update_app = app.clone();
        let update_pkg = pkg.clone();
        let hide_app = app.clone();
        let hide_pkg = pkg.clone();
        let reinstall_app = app.clone();
        let reinstall_pkg = pkg.clone();
        let copy_app_name = app.clone();
        let copy_app_id = app.clone();
        let copy_app_line = app.clone();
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
                let hide_app = hide_app.clone();
                let hide_pkg = hide_pkg.clone();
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
                let mut menu = menu
                    .item(
                        PopupMenuItem::new(if idle { "Update" } else { "Queue update" })
                            .icon(Icon::new(IconName::ArrowUp))
                            .on_click(move |_, _, cx| {
                                let pkg = update_pkg.clone();
                                let _ = update_app.update(cx, |this, cx| {
                                    this.update_one(pkg, cx);
                                    cx.notify();
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Hide from updates")
                            .icon(Icon::new(IconName::EyeOff))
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
                        PopupMenuItem::new("Reinstall with pnpm")
                            .icon(Icon::new(IconName::RefreshCw))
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
                menu.item(
                    PopupMenuItem::new("Uninstall")
                        .icon(Icon::new(IconName::Delete))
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
                    PopupMenuItem::new("Copy name")
                        .icon(Icon::new(IconName::Copy))
                        .on_click(move |_, _, cx| {
                            let text = copy_name.clone();
                            let _ = copy_app_name.update(cx, |this, cx| {
                                this.copy_to_clipboard(text, "Name", cx);
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new("Copy ID")
                        .icon(Icon::new(IconName::Copy))
                        .on_click(move |_, _, cx| {
                            let text = copy_id.clone();
                            let _ = copy_app_id.update(cx, |this, cx| {
                                this.copy_to_clipboard(text, "ID", cx);
                            });
                        }),
                )
                .item(
                    PopupMenuItem::new("Copy version line")
                        .icon(Icon::new(IconName::Copy))
                        .on_click(move |_, _, cx| {
                            let text = copy_line.clone();
                            let _ = copy_app_line.update(cx, |this, cx| {
                                this.copy_to_clipboard(text, "Version", cx);
                            });
                        }),
                )
                .separator()
                .item(
                    PopupMenuItem::new("Open config folder")
                        .icon(Icon::new(IconName::FolderOpen))
                        .on_click(|_, _, _| open_config_folder()),
                )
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
                    .text_size(px(12.))
                    .text_color(theme::text_subtle())
                    .child("Queued"),
            ),
            ItemState::Running(Some(frac)) => {
                let frac = frac.clamp(0.0, 1.0);
                cell.child(theme::progress(frac, px(76.))).child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(theme::text_muted())
                        .child(format!("{:.0}%", (frac * 100.0).clamp(0.0, 100.0))),
                )
            }
            ItemState::Running(None) => {
                let label = match self.job {
                    JobKind::Uninstall => "Removing…",
                    JobKind::ReinstallPnpm => "Reinstalling…",
                    JobKind::Install => "Installing…",
                    _ => "Updating…",
                };
                let (frac, _) = self.item_estimate(source, id);
                cell.child(theme::progress(frac, px(76.))).child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(theme::text_muted())
                        .child(label),
                )
            }
            ItemState::Done => cell
                .child(
                    Icon::new(IconName::Check)
                        .size(px(13.))
                        .text_color(theme::synced()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::synced())
                        .child("Done"),
                ),
            ItemState::Failed => cell.child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::danger())
                    .child("Failed"),
            ),
        }
    }
}
