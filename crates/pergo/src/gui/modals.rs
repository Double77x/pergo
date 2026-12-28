//! Modal overlay dispatch and confirmation dialogs.

use super::{Modal, PergoApp};
use crate::base::model::{AutorunEntry, InstalledItem, Package};
use crate::base::util;
use crate::ui::theme::{self, ButtonKind};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

/// Rounded modal panel chrome with a title and one-line heading.
pub(super) fn modal_panel(title: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::GAP_MD)
        .w(theme::MODAL_W)
        .p(theme::MODAL_PAD)
        .rounded(theme::R_12)
        .bg(theme::overlay())
        .border_1()
        .border_color(theme::line())
        .shadow(theme::elev_dialog())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(theme::type_title(div()).child(title))
}

/// Muted body text inside a modal.
pub(super) fn modal_text(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .text_color(theme::text_muted())
        .child(text.into())
}

impl PergoApp {
    pub(super) fn render_modal(
        &self,
        modal: Modal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let panel = match modal {
            Modal::Settings => self.render_settings(window, cx),
            Modal::Fonts => self.render_fonts(cx),
            Modal::Confirm => self.render_confirm(cx),
            Modal::ClearAppCache => Self::render_clear_app_cache_confirm(cx),
            Modal::ClearUninstalls => Self::render_clear_uninstalls_confirm(cx),
            Modal::Uninstall(pkg) => Self::render_uninstall_confirm(&pkg, cx),
            Modal::ClearCaches => self.render_cache_confirm(cx),
            Modal::Install(candidate) => Self::render_install_confirm(&candidate, cx),
            Modal::UninstallInstalled(list) => Self::render_uninstall_installed_confirm(&list, cx),
            Modal::RemoveEntry(item) => Self::render_remove_entry_confirm(&item, cx),
            Modal::LeftoverDelete => self.render_leftover_confirm(cx),
            Modal::AutorunRemove(list) => Self::render_autorun_remove_confirm(&list, cx),
            Modal::Backups => self.render_backups(cx),
            Modal::Hunter => self.render_hunter(cx),
            Modal::CleanerConfirm(kind) => self.render_cleaner_confirm(kind, cx),
            Modal::EvidenceConfirm => self.render_evidence_confirm(cx),
            Modal::UnrecoverableConfirm => self.render_unrecoverable_confirm(cx),
            Modal::BrokenEntriesDelete => self.render_broken_entries_confirm(cx),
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
                    this.modal = None;
                    cx.notify();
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
        let folder = crate::sources::cache::dir().to_string_lossy().into_owned();
        modal_panel("Clear Pergo cache")
            .child(modal_text(
                "Delete the Pergo cache files? The installed list, release info and cached icons will be rebuilt when needed.",
            ))
            .child(
                crate::ui::theme::type_mono(
                    crate::ui::widgets::truncated_text("app-cache-path", folder),
                )
                .text_size(px(12.))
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
                                let freed = crate::sources::cache::clear();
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
                                crate::sources::cache::clear_uninstalled();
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

    fn render_remove_entry_confirm(item: &InstalledItem, cx: &mut Context<Self>) -> Div {
        let item = item.clone();
        modal_panel("Remove program entry")
            .child(modal_text(format!(
                "Remove the registry entry for {}? The program files stay on disk.",
                item.name
            )))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("remove-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::button("remove-ok", "Remove entry", ButtonKind::Danger).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.remove_entry(&item, cx);
                                cx.notify();
                            }),
                        ),
                    ),
            )
    }

    fn render_cache_confirm(&self, cx: &mut Context<Self>) -> Div {
        let (caches, files, bytes) = self.cache_confirm_totals();
        let mut parts = Vec::new();
        if caches > 0 {
            parts.push(format!(
                "{} package {}",
                util::format_count(caches),
                if caches == 1 { "cache" } else { "caches" }
            ));
        }
        if files > 0 || bytes > 0 {
            parts.push(format!(
                "{} junk files ({})",
                util::format_count(files),
                util::format_bytes(bytes)
            ));
        }
        let body = format!(
            "Clear selected items ({})? Locked files are skipped.",
            parts.join(" and ")
        );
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
                    theme::button("cache-ok", "Clear selected", ButtonKind::Danger).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.do_clear_caches(cx);
                            cx.notify();
                        }),
                    ),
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
        kind: crate::cleanup::cleaner::CleanKind,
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
            crate::cleanup::cleaner::CleanKind::Browsers => "Browsers",
            crate::cleanup::cleaner::CleanKind::Office => "Office",
            crate::cleanup::cleaner::CleanKind::Windows => "Windows",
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

    fn render_evidence_confirm(&self, cx: &mut Context<Self>) -> Div {
        let roots: Vec<String> = self
            .evidence_drives
            .iter()
            .filter(|d| d.selected)
            .map(|d| d.root.clone())
            .collect();
        let body = format!(
            "Erase free space on {}? Free space is overwritten with zeros. This cannot be undone.",
            roots.join(", ")
        );
        modal_panel("Erase free space")
            .child(modal_text(body))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("evidence-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::button("evidence-ok", "Erase free space", ButtonKind::Danger)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.do_evidence_erase(cx);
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
