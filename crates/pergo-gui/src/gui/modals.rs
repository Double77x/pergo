//! Modal overlay dispatch and confirmation dialogs.

use super::{DiskReviewItem, Modal, PergoApp};
use crate::ui::theme::{self, ButtonKind};
use gpui::Rems;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::model::{AutorunEntry, FreeSpaceMethod, InstalledItem, Package};
use pergo_core::base::util;
use pergo_core::cleanup::free_space;

/// Rounded modal panel chrome with a title and one-line heading. The panel
/// never grows past the window: on a short window the cap binds and list
/// modals shrink their list box instead (see [`modal_list_height`]).
pub(super) fn modal_panel(title: impl Into<SharedString>) -> Div {
    modal_panel_at(title, theme::MODAL_W)
}

/// Rounded modal panel chrome at the wide width for option forms that pair
/// inputs with buttons. The panel never grows past the window.
pub(super) fn modal_panel_wide(title: &'static str) -> Div {
    modal_panel_at(title, theme::MODAL_W_WIDE)
}

/// Rounded modal panel chrome at a given width, capped at the window.
fn modal_panel_at(title: impl Into<SharedString>, width: Rems) -> Div {
    let title: SharedString = title.into();
    div()
        .flex()
        .flex_col()
        .gap(theme::GAP_MD)
        .w(width)
        .max_w_full()
        .max_h_full()
        .p(theme::MODAL_PAD)
        .rounded(theme::R_12)
        .bg(theme::overlay())
        .border_1()
        .border_color(theme::line())
        .shadow(theme::elev_dialog())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(theme::type_title(div()).child(title))
}

/// Height of a modal list box for a window height: the standard
/// [`theme::MODAL_LIST_H`], shrunk so the whole panel (the list plus
/// `chrome_height` for padding, title, text and footer) keeps
/// [`theme::MODAL_MARGIN`] clear of the window's top and bottom edges.
/// The list scrolls, so a shorter box only shows fewer rows.
pub(super) fn modal_list_height(viewport_height: f32, chrome_height: f32) -> Pixels {
    let margin: f32 = theme::MODAL_MARGIN.into();
    let budget = viewport_height - 2.0 * margin - chrome_height;
    px(budget.clamp(140.0, f32::from(theme::MODAL_LIST_H)))
}

/// Muted body text inside a modal.
pub(super) fn modal_text(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(rems(0.8125))
        .text_color(theme::text_muted())
        .child(text.into())
}

impl PergoApp {
    /// Close the open dialog with the Esc key, like its Cancel or Back button.
    pub(super) fn dismiss_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.modal.clone() {
            None => {}
            Some(Modal::ClearAppCache) => {
                self.open_settings_page(super::settings::SettingsPage::General, window, cx);
            }
            Some(Modal::ClearUninstalls) => {
                self.open_settings_page(super::settings::SettingsPage::Uninstalled, window, cx);
            }
            Some(Modal::InstallerTypeChanged(_)) => {
                self.resolve_installer_type_changed(false, cx);
            }
            Some(_) => {
                self.modal = None;
                self.show_next_installer_prompt();
                cx.notify();
            }
        }
    }

    /// Clicking the veil outside an install method prompt just closes the
    /// modal. On that prompt it means Skip, so the paused queue resumes.
    fn backdrop_dismiss(&mut self, cx: &mut Context<Self>) {
        if let Some(Modal::InstallerTypeChanged(_)) = self.modal.clone() {
            self.resolve_installer_type_changed(false, cx);
        } else {
            self.modal = None;
            self.show_next_installer_prompt();
            cx.notify();
        }
    }

    pub(super) fn render_modal(
        &self,
        modal: Modal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let panel = match modal {
            Modal::Settings => self.render_settings(window, cx),
            Modal::Confirm => self.render_confirm(cx),
            Modal::ClearAppCache => Self::render_clear_app_cache_confirm(cx),
            Modal::ClearUninstalls => Self::render_clear_uninstalls_confirm(cx),
            Modal::Uninstall(pkg) => Self::render_uninstall_confirm(&pkg, cx),
            Modal::ClearCaches { names, groups } => Self::render_cache_confirm(&names, &groups, cx),
            Modal::Install(candidate) => self.render_install_confirm(&candidate, cx),
            Modal::UninstallInstalled(list) => Self::render_uninstall_installed_confirm(&list, cx),
            Modal::RepairInstalled(list) => Self::render_repair_installed_confirm(&list, cx),
            Modal::BundleImport(bundle) => self.render_bundle_import_confirm(&bundle, cx),
            Modal::RollbackConfirm(record) => self.render_rollback_confirm(&record, cx),
            Modal::PathFixConfirm(findings) => self.render_path_fix_confirm(&findings, cx),
            Modal::CommandPalette => self.render_command_palette(cx),
            Modal::LeftoverDelete => self.render_leftover_confirm(cx),
            Modal::AutorunRemove(list) => Self::render_autorun_remove_confirm(&list, cx),
            Modal::Backups => self.render_backups(cx),
            Modal::Hunter => self.render_hunter(cx),
            Modal::CleanerConfirm(kind) => self.render_cleaner_confirm(kind, cx),
            Modal::FreeSpaceConfirm => self.render_free_space_confirm(cx),
            Modal::UnrecoverableConfirm => self.render_unrecoverable_confirm(cx),
            Modal::BrokenEntriesDelete => self.render_broken_entries_confirm(cx),
            Modal::InstallerTypeChanged(pkg) => {
                self.render_installer_type_changed_confirm(&pkg, cx)
            }
            Modal::RuntimeInstall(tool) => self.render_runtime_install_modal(&tool, window, cx),
            Modal::RuntimeManagers => self.render_runtime_managers_modal(cx),
            Modal::RuntimeRemove(list) => Self::render_runtime_remove_confirm(&list, cx),
            Modal::DiskUsageReview { items, permanent } => {
                Self::render_disk_review(&items, permanent, window, cx)
            }
            Modal::DiskPermanentConfirm(items) => Self::render_disk_permanent_confirm(&items, cx),
            Modal::SwapManager { item, target } => {
                Self::render_swap_manager_confirm(&item, &target, cx)
            }
            Modal::ConfirmClearHistory => Self::render_clear_history_confirm(cx),
            Modal::MaintenanceConfirm { action_id } => {
                Self::render_maintenance_confirm(&action_id, cx)
            }
            Modal::PackageOptions(draft) => self.render_package_options(&draft, cx),
            Modal::RetryAfterRestart(entries) => self.render_retry_modal(&entries, cx),
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme::veil())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.backdrop_dismiss(cx);
                }),
            )
            .child(panel.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()))
    }

    fn render_confirm(&self, cx: &mut Context<Self>) -> Div {
        let n = self
            .packages
            .iter()
            .filter(|p| self.is_selected_update(p))
            .count();
        let body = if n == 1 {
            "Update 1 selected package?".to_string()
        } else {
            format!("Update {} selected packages?", util::format_count(n))
        };
        modal_panel("Update packages")
            .child(modal_text(body))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("confirm-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::button("confirm-ok", "Update", ButtonKind::Primary).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                this.do_update(cx);
                                cx.notify();
                            }),
                        ),
                    ),
            )
    }

    /// Confirmation for clearing Pergo's own caches from Settings. Both
    /// outcomes return to the General settings page.
    fn render_clear_app_cache_confirm(cx: &mut Context<Self>) -> Div {
        let folder = pergo_core::sources::cache::dir()
            .to_string_lossy()
            .into_owned();
        modal_panel("Clear Pergo cache")
            .child(modal_text(
                "Delete the Pergo cache files? The installed list, release info, icons, startup entries and disk snapshots will be rebuilt when needed.",
            ))
            .child(
                crate::ui::theme::type_mono(
                    crate::ui::widgets::truncated_text("app-cache-path", folder),
                )
                .text_size(rems(0.75))
                .text_color(theme::text_subtle()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("app-cache-cancel", "Cancel", ButtonKind::Standard)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_settings_page(
                                    super::settings::SettingsPage::General,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        theme::button("app-cache-ok", "Clear cache", ButtonKind::Danger)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let freed = pergo_core::sources::cache::clear();
                                this.push_log(format!(
                                    "Cleared Pergo cache ({}).",
                                    util::format_bytes(freed)
                                ));
                                this.open_settings_page(
                                    super::settings::SettingsPage::General,
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
    }

    /// Confirmation for clearing the uninstalled programs list from Settings.
    /// Both outcomes return to the Uninstalled settings page.
    fn render_clear_uninstalls_confirm(cx: &mut Context<Self>) -> Div {
        modal_panel("Clear uninstalled list")
            .child(modal_text(
                "Clear the uninstalled programs list? This removes the history only. Files and registry keys on disk do not change.",
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("uninstalled-clear-cancel", "Cancel", ButtonKind::Standard)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_settings_page(
                                    super::settings::SettingsPage::Uninstalled,
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        theme::button("uninstalled-clear-ok", "Clear list", ButtonKind::Danger)
                            .on_click(cx.listener(|this, _, window, cx| {
                                pergo_core::sources::cache::clear_uninstalled();
                                this.uninstalled.clear();
                                this.push_log("Cleared the uninstalled programs list.".to_string());
                                this.open_settings_page(
                                    super::settings::SettingsPage::Uninstalled,
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
    }

    fn render_uninstall_confirm(pkg: &Package, cx: &mut Context<Self>) -> Div {
        let pkg = pkg.clone();
        modal_panel("Uninstall package")
            .child(modal_text(format!(
                "Uninstall {} ({}) via {}? This removes the package from your system.",
                pkg.name, pkg.id, pkg.source
            )))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("uninstall-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::button("uninstall-ok", "Uninstall", ButtonKind::Danger).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.modal = None;
                                this.do_uninstall(pkg.clone(), cx);
                                cx.notify();
                            }),
                        ),
                    ),
            )
    }

    /// Offer an uninstall and reinstall when winget cannot update in place
    /// because the new version uses a different install method. The queue
    /// stays paused while this is open. Skip keeps the old version.
    fn render_installer_type_changed_confirm(&self, pkg: &Package, cx: &mut Context<Self>) -> Div {
        let label = if pkg.name.trim().is_empty() {
            pkg.id.clone()
        } else {
            pkg.name.clone()
        };
        let current = pkg.current.trim();
        let available = pkg.available.trim();
        let body = match (current.is_empty(), available.is_empty()) {
            (false, false) => format!(
                "{label} {current} cannot be updated in place to {available}. The new version uses a different install method."
            ),
            (false, true) => format!(
                "{label} {current} cannot be updated in place. The new version uses a different install method."
            ),
            _ => format!(
                "{label} cannot be updated in place. The new version uses a different install method."
            ),
        };
        let queued = self.queue.len();
        let queue_line = if queued == 0 {
            "The queue is paused.".to_string()
        } else {
            format!(
                "The queue is paused with {} {} waiting.",
                util::format_count(queued),
                super::plural(queued, "action", "actions")
            )
        };
        modal_panel("Install method changed")
            .child(modal_text(body))
            .child(modal_text(
                "Uninstall and reinstall runs through winget, first the old version and then the new one. Files and settings outside the install folder are usually kept. Settings inside the install folder may be removed by the uninstaller.",
            ))
            .child(modal_text(queue_line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("installer-type-skip", "Skip", ButtonKind::Standard)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.resolve_installer_type_changed(false, cx);
                            })),
                    )
                    .child(
                        theme::button(
                            "installer-type-reinstall",
                            "Uninstall and reinstall",
                            ButtonKind::Danger,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.resolve_installer_type_changed(true, cx);
                        })),
                    ),
            )
    }

    fn render_uninstall_installed_confirm(list: &[InstalledItem], cx: &mut Context<Self>) -> Div {
        let count = list.len();
        let title = if count == 1 {
            "Uninstall program"
        } else {
            "Uninstall programs"
        };
        let body = if let Some(only) = list.first().filter(|_| count == 1) {
            let label = if only.version.trim().is_empty() {
                only.name.clone()
            } else {
                format!("{} {}", only.name, only.version)
            };
            format!(
                "Uninstall {label}? The uninstaller runs, then leftovers are scanned for cleanup."
            )
        } else {
            format!(
                "Uninstall {} programs? They run one after another, then leftovers are scanned for cleanup.",
                util::format_count(count)
            )
        };
        let targets = list.to_vec();
        modal_panel(title).child(modal_text(body)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    theme::button("uninstall-cancel", "Cancel", ButtonKind::Standard).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    theme::button("uninstall-ok", "Uninstall", ButtonKind::Danger).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.start_uninstall_installed(targets.clone(), cx);
                        }),
                    ),
                ),
        )
    }

    fn render_repair_installed_confirm(list: &[InstalledItem], cx: &mut Context<Self>) -> Div {
        let count = list.len();
        let title = if count == 1 {
            "Repair program"
        } else {
            "Repair programs"
        };
        let body = if let Some(only) = list.first().filter(|_| count == 1) {
            let label = if only.version.trim().is_empty() {
                only.name.clone()
            } else {
                format!("{} {}", only.name, only.version)
            };
            format!(
                "Repair {label}? Windows Installer checks the program's files and registry entries and restores anything damaged."
            )
        } else {
            format!(
                "Repair {} programs? Windows Installer checks each program's files and registry entries and restores anything damaged.",
                util::format_count(count)
            )
        };
        let targets = list.to_vec();
        modal_panel(title).child(modal_text(body)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    theme::button("repair-cancel", "Cancel", ButtonKind::Standard).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    theme::button("repair-ok", "Repair", ButtonKind::Standard).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.start_repair_installed(targets.clone(), cx);
                        }),
                    ),
                ),
        )
    }

    fn render_swap_manager_confirm(
        item: &InstalledItem,
        target: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let spec = pergo_core::managers::pin_at(&item.id, &item.version);
        let body = format!(
            "Install {spec} with {target}, then remove the {} copy at the same version? \
             If removing the {} copy fails, both copies stay installed. \
             Leftovers from the {} copy are scanned afterwards.",
            item.source, item.source, item.source
        );
        let item = item.clone();
        let target = target.to_string();
        let action = match target.as_str() {
            "npm" => "Move to npm",
            "pnpm" => "Move to pnpm",
            "yarn" => "Move to yarn",
            "bun" => "Move to bun",
            _ => "Move",
        };
        modal_panel("Move package").child(modal_text(body)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    theme::button("swap-cancel", "Cancel", ButtonKind::Standard).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    theme::button("swap-ok", action, ButtonKind::Standard).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.queue_swap_manager(item.clone(), target.clone(), cx);
                        },
                    )),
                ),
        )
    }

    fn render_cache_confirm(
        names: &[String],
        groups: &[pergo_core::base::model::JunkGroup],
        cx: &mut Context<Self>,
    ) -> Div {
        let files: usize = groups.iter().map(|g| g.files).sum();
        let bytes: u64 = groups.iter().map(|g| g.size).sum();
        let mut parts = Vec::new();
        if !names.is_empty() {
            parts.push(format!(
                "{} package {}",
                util::format_count(names.len()),
                if names.len() == 1 { "cache" } else { "caches" }
            ));
        }
        if files > 0 || bytes > 0 {
            parts.push(format!(
                "{} junk files ({})",
                util::format_count(files),
                util::format_bytes(bytes)
            ));
        }
        let (body, action) = match (names, groups) {
            ([name], []) => (
                format!("Clear the {name} cache? Locked files are skipped."),
                "Clear cache",
            ),
            ([], [group]) => (
                format!(
                    "Clear {} ({})? Locked files are skipped.",
                    group.name,
                    parts.join(" and ")
                ),
                "Clear",
            ),
            _ => (
                format!(
                    "Clear selected items ({})? Locked files are skipped.",
                    parts.join(" and ")
                ),
                "Clear selected",
            ),
        };
        let target_names = names.to_vec();
        let target_groups = groups.to_vec();
        modal_panel("Clear caches").child(modal_text(body)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    theme::button("cache-cancel", "Cancel", ButtonKind::Standard).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    theme::button("cache-ok", action, ButtonKind::Danger).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.do_clear_targets(target_names.clone(), target_groups.clone(), cx);
                            cx.notify();
                        },
                    )),
                ),
        )
    }

    fn render_leftover_confirm(&self, cx: &mut Context<Self>) -> Div {
        let items = self.selected_leftovers();
        let count = items.len();
        let body = if count == 1 {
            "Delete 1 selected leftover item? Files go to the Recycle Bin and registry keys are backed up."
                .to_string()
        } else {
            format!(
                "Delete {} selected leftover items? Files go to the Recycle Bin and registry keys are backed up.",
                util::format_count(count)
            )
        };
        modal_panel("Delete leftover items")
            .child(modal_text(body))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("lo-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::button("lo-ok", "Delete selected", ButtonKind::Danger).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.do_leftover_delete(items.clone(), cx);
                            }),
                        ),
                    ),
            )
    }

    fn render_autorun_remove_confirm(list: &[AutorunEntry], cx: &mut Context<Self>) -> Div {
        let count = list.len();
        let body = if count == 1 {
            format!(
                "Remove {} from startup? A registry backup is saved first when backups are on.",
                list[0].name
            )
        } else {
            format!(
                "Remove {} startup items? Registry backups are saved first when backups are on.",
                util::format_count(count)
            )
        };
        let entries = list.to_vec();
        modal_panel("Remove startup items")
            .child(modal_text(body))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("auto-remove-cancel", "Cancel", ButtonKind::Standard)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        theme::button("auto-remove-ok", "Remove", ButtonKind::Danger).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.do_autorun_remove(&entries, cx);
                            }),
                        ),
                    ),
            )
    }

    fn render_cleaner_confirm(
        &self,
        kind: pergo_core::cleanup::cleaner::CleanKind,
        cx: &mut Context<Self>,
    ) -> Div {
        let selected: Vec<_> = self
            .cleaner_items(kind)
            .iter()
            .filter(|i| i.selected)
            .cloned()
            .collect();
        let count = selected.len();
        let bytes: u64 = selected.iter().map(|i| i.size).sum();
        let label = match kind {
            pergo_core::cleanup::cleaner::CleanKind::Browsers => "Browsers",
            pergo_core::cleanup::cleaner::CleanKind::Office => "Office",
            pergo_core::cleanup::cleaner::CleanKind::Windows => "Windows",
        };
        let body = format!(
            "Clear {} selected {label} items ({})? History and trace files are deleted permanently.",
            util::format_count(count),
            util::format_bytes(bytes)
        );
        modal_panel("Clear history").child(modal_text(body)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    theme::button("clean-cancel", "Cancel", ButtonKind::Standard).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    theme::button("clean-ok", "Clear selected", ButtonKind::Danger).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.modal = None;
                            this.do_cleaner_clean(kind, cx);
                        }),
                    ),
                ),
        )
    }

    fn render_free_space_confirm(&self, cx: &mut Context<Self>) -> Div {
        let targets = self.selected_free_space_targets();
        let has_zero = targets
            .iter()
            .any(|target| matches!(target.method, FreeSpaceMethod::ZeroWrite { .. }));
        let has_trim = targets
            .iter()
            .any(|target| matches!(target.method, FreeSpaceMethod::Trim));
        let zero_roots: Vec<String> = targets
            .iter()
            .filter(|target| matches!(target.method, FreeSpaceMethod::ZeroWrite { .. }))
            .map(|target| target.root.clone())
            .collect();
        let trim_roots: Vec<String> = targets
            .iter()
            .filter(|target| matches!(target.method, FreeSpaceMethod::Trim))
            .map(|target| target.root.clone())
            .collect();
        let title = match (has_zero, has_trim) {
            (true, true) => "Start Zero Write and Trim",
            (true, false) => "Start zero write",
            (false, true) => "Start Trim",
            (false, false) => "Start",
        };
        let action = match (has_zero, has_trim) {
            (true, true) => "Start selected",
            (true, false) => "Zero write",
            (false, true) => "Trim",
            (false, false) => "Start",
        };
        let mut panel = modal_panel(title);
        if has_zero {
            let seconds = self.selected_free_space_zero_seconds();
            panel = panel.child(modal_text(format!(
                "Zero write free space on {} with {}? Free space is overwritten with zeros. This cannot be undone. Estimated time: {}.",
                zero_roots.join(", "),
                free_space::passes_label(self.free_space_passes),
                free_space::format_duration(seconds)
            )));
        }
        if has_trim {
            panel = panel.child(modal_text(format!(
                "Trim free space on {}? Windows sends Trim hints for unused space. Existing files do not change. Trim is not a secure erase.",
                trim_roots.join(", ")
            )));
        }
        panel.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    theme::button("free-space-cancel", "Cancel", ButtonKind::Standard).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    theme::button(
                        "free-space-ok",
                        action,
                        if has_zero {
                            ButtonKind::Danger
                        } else {
                            ButtonKind::Primary
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.do_free_space(cx);
                    })),
                ),
        )
    }

    fn render_broken_entries_confirm(&self, cx: &mut Context<Self>) -> Div {
        let count = self
            .broken_entries
            .iter()
            .filter(|entry| entry.selected)
            .count();
        let backup = if self.config.backup_before_delete {
            "Registry backups are saved first. "
        } else {
            "Registry backups are off. "
        };
        let body = format!(
            "Remove {} orphaned uninstall {} from the registry? {backup}Program files, if any, stay on disk.",
            util::format_count(count),
            super::plural(count, "entry", "entries")
        );
        modal_panel("Remove broken entries")
            .child(modal_text(body))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("broken-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::button("broken-ok", "Remove entries", ButtonKind::Danger).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.do_broken_entry_delete(cx);
                            }),
                        ),
                    ),
            )
    }

    /// Review screen for Disk usage marks: every marked item with its
    /// size, blocked items named with their reason, then one action.
    fn render_disk_review(
        items: &[DiskReviewItem],
        permanent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        use gpui_kit::component::scroll::ScrollableElement as _;
        let actionable: Vec<&DiskReviewItem> =
            items.iter().filter(|item| item.blocked.is_none()).collect();
        let total: u64 = actionable.iter().map(|item| item.bytes).sum();
        let noun = if actionable.len() == 1 {
            "item"
        } else {
            "items"
        };
        let body = if actionable.is_empty() {
            if permanent {
                "None of these items can be deleted permanently.".to_string()
            } else {
                "None of these items can be recycled.".to_string()
            }
        } else if permanent {
            format!(
                "Permanently delete {} {noun} ({})? Items do not go to the Recycle Bin and cannot be restored.",
                util::format_count(actionable.len()),
                util::format_bytes(total)
            )
        } else {
            format!(
                "Move {} {noun} ({}) to the Recycle Bin? Items can be restored until the Bin is emptied.",
                util::format_count(actionable.len()),
                util::format_bytes(total)
            )
        };
        let mut list = div()
            .id("disk-review-list")
            .h(modal_list_height(
                window.viewport_size().height.as_f32(),
                210.0,
            ))
            .flex_none()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .p(theme::LIST_INSET)
            .rounded(theme::R_8)
            .bg(theme::wash())
            .border_1()
            .border_color(theme::line());
        for (index, item) in items.iter().enumerate() {
            let mut row = div()
                .id(("disk-review-row", index))
                .h(theme::H_ROW)
                .flex_none()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .px(theme::LIST_ROW_PAD)
                .rounded(theme::R_8)
                .child(
                    crate::ui::widgets::truncated_text(
                        ("disk-review-path", index),
                        item.path.display().to_string(),
                    )
                    .flex_1()
                    .text_size(rems(0.8125))
                    .text_color(theme::text()),
                );
            row = if item.blocked.is_some() {
                row.child(
                    div()
                        .flex_none()
                        .text_size(theme::FS_12)
                        .text_color(theme::danger())
                        .child("Blocked"),
                )
            } else {
                row.child(
                    div()
                        .flex_none()
                        .text_size(rems(0.75))
                        .text_color(theme::text_subtle())
                        .child(util::format_bytes(item.bytes)),
                )
            };
            list = list.child(row);
        }
        let mut panel = modal_panel(if permanent {
            "Delete marked items permanently"
        } else {
            "Recycle marked items"
        })
        .child(modal_text(body))
        .child(list)
        .child(
            div().flex().items_center().justify_end().child(
                theme::button(
                    "disk-review-mode",
                    if permanent {
                        "Use Recycle Bin instead"
                    } else {
                        "Delete permanently instead..."
                    },
                    ButtonKind::Standard,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let next = match &this.modal {
                        Some(Modal::DiskUsageReview { items, permanent }) => {
                            Some((items.clone(), !*permanent))
                        }
                        _ => None,
                    };
                    if let Some((items, permanent)) = next {
                        this.modal = Some(Modal::DiskUsageReview { items, permanent });
                        cx.notify();
                    }
                })),
            ),
        );
        for blocked in items.iter().filter(|item| item.blocked.is_some()) {
            if let Some(reason) = &blocked.blocked {
                panel = panel.child(modal_text(format!("{}: {reason}", blocked.path.display())));
            }
        }
        let confirm_items = items.to_vec();
        panel.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    theme::button("disk-review-cancel", "Cancel", ButtonKind::Standard).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    theme::button(
                        "disk-review-ok",
                        if permanent {
                            "Continue"
                        } else {
                            "Move to Recycle Bin"
                        },
                        if actionable.is_empty() {
                            ButtonKind::Disabled
                        } else {
                            ButtonKind::Danger
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if permanent {
                            this.modal = Some(Modal::DiskPermanentConfirm(confirm_items.clone()));
                            cx.notify();
                        } else if let Some(Modal::DiskUsageReview { items, .. }) =
                            this.modal.clone()
                        {
                            this.do_disk_delete(items, false, cx);
                        }
                    })),
                ),
        )
    }

    /// Final confirmation for permanent Disk usage deletion: names the
    /// count, total bytes and paths, and cannot be undone.
    fn render_disk_permanent_confirm(items: &[DiskReviewItem], cx: &mut Context<Self>) -> Div {
        let actionable: Vec<&DiskReviewItem> =
            items.iter().filter(|item| item.blocked.is_none()).collect();
        let total: u64 = actionable.iter().map(|item| item.bytes).sum();
        let noun = if actionable.len() == 1 {
            "item"
        } else {
            "items"
        };
        let body = if actionable.is_empty() {
            "None of these items can be deleted permanently.".to_string()
        } else {
            format!(
                "Delete {} {noun} permanently? {} will be removed without going to the Recycle Bin and cannot be recovered.",
                util::format_count(actionable.len()),
                util::format_bytes(total)
            )
        };
        let mut preview = String::new();
        for item in actionable.iter().take(10) {
            if !preview.is_empty() {
                preview.push('\n');
            }
            preview.push_str(&item.path.display().to_string());
        }
        let hidden = actionable.len().saturating_sub(10);
        if hidden > 0 {
            use std::fmt::Write as _;
            let _ = write!(preview, "\nand {} more", util::format_count(hidden));
        }
        modal_panel("Delete permanently")
            .child(modal_text(body))
            .when(!preview.is_empty(), |panel| {
                panel.child(
                    div()
                        .p(theme::LIST_INSET)
                        .rounded(theme::R_8)
                        .bg(theme::wash())
                        .border_1()
                        .border_color(theme::line())
                        .text_size(theme::FS_12)
                        .text_color(theme::text_muted())
                        .child(preview),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("disk-perm-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::button(
                            "disk-perm-ok",
                            "Delete forever",
                            if actionable.is_empty() {
                                ButtonKind::Disabled
                            } else {
                                ButtonKind::Danger
                            },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(Modal::DiskPermanentConfirm(items)) = this.modal.clone() {
                                this.do_disk_delete(items, true, cx);
                            }
                        })),
                    ),
            )
    }

    fn render_unrecoverable_confirm(&self, cx: &mut Context<Self>) -> Div {
        let count = self.unrecoverable.len();
        let body = format!(
            "Permanently overwrite and delete {} items? Files are overwritten with zeros and cannot be recovered.",
            util::format_count(count)
        );
        modal_panel("Unrecoverable delete")
            .child(modal_text(body))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("unrec-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::button("unrec-ok", "Delete forever", ButtonKind::Danger).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.do_unrecoverable_delete(cx);
                            }),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::modal_list_height;
    use crate::ui::theme;

    #[test]
    fn modal_list_height_shrinks_on_short_windows() {
        // Tall window: the standard list height stands.
        assert_eq!(modal_list_height(900.0, 192.0), theme::MODAL_LIST_H);
        // 571 px window (14 inch laptop at 150% scaling): the panel keeps
        // 48 px clear at the top and bottom, so the list gives up the rest.
        assert_eq!(f32::from(modal_list_height(571.0, 192.0)), 283.0);
        // Very short window: the list stops at a usable floor.
        assert_eq!(f32::from(modal_list_height(400.0, 192.0)), 140.0);
    }
}
