//! Bundle export/import: save the installed set as one portable JSON
//! file, and reinstall a bundle through the shared queue.
//!
//! Export builds the bundle in core (`base::bundle`) from Installed rows
//! plus saved per-package options. Import parses and validates the file,
//! shows a confirmation listing what will install (and what is already
//! installed), persists each entry's options, then queues one
//! `InstallBundle` job so manager batching (one elevated prompt for all
//! Chocolatey packages) survives the import.

use super::modals::{modal_list_height, modal_panel, modal_text};
use super::{JobKind, Modal, PergoApp, QueuedAction, QueuedKind, plural, workers};
use crate::ui::dialogs;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::truncated_text;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::bundle::{Bundle, BundleEntry, build_bundle, parse_bundle};
use pergo_core::base::model::{InstalledItem, Package};
use pergo_core::base::util;

impl PergoApp {
    /// Export `items` (the Installed selection, or every row when nothing
    /// is selected) to a bundle file chosen by the user.
    pub(in crate::gui) fn export_bundle(
        &mut self,
        items: Vec<InstalledItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hwnd) = dialogs::window_hwnd(window) else {
            self.push_log("Could not open the save dialog.".to_string());
            return;
        };
        Self::run_native_dialog(
            window,
            cx,
            hwnd,
            dialogs::save_bundle_dialog,
            move |this, path, _window, cx| {
                let Some(path) = path else { return };
                let (bundle, skipped) = build_bundle(&items, &this.config.package_options);
                if util::write_json_atomic_pretty(&path, &bundle) {
                    let count = bundle.packages.len();
                    let mut message = format!(
                        "Exported {count} {} to {}.",
                        plural(count, "package", "packages"),
                        path.display()
                    );
                    if skipped > 0 {
                        use std::fmt::Write as _;
                        let _ = write!(
                            message,
                            " Skipped {skipped} {} that bundles cannot install.",
                            plural(skipped, "program", "programs")
                        );
                    }
                    this.push_log(message);
                } else {
                    this.log_error(format!("Could not write the bundle to {}.", path.display()));
                }
                cx.notify();
            },
        );
    }

    /// Pick a bundle file, validate it, and open the import confirmation.
    pub(in crate::gui) fn import_bundle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hwnd) = dialogs::window_hwnd(window) else {
            self.push_log("Could not open the file dialog.".to_string());
            return;
        };
        Self::run_native_dialog(
            window,
            cx,
            hwnd,
            dialogs::open_bundle_dialog,
            |this, path, _window, cx| {
                let Some(path) = path else { return };
                let text = match std::fs::read_to_string(&path) {
                    Ok(text) => text,
                    Err(e) => {
                        this.log_error(format!("Could not read {}: {e}", path.display()));
                        cx.notify();
                        return;
                    }
                };
                let bundle = match parse_bundle(&text) {
                    Ok(bundle) => bundle,
                    Err(e) => {
                        this.log_error(e);
                        cx.notify();
                        return;
                    }
                };
                if let Err(e) = bundle.validated_options() {
                    this.log_error(e);
                    cx.notify();
                    return;
                }
                let (install, _already) = bundle.partition_installed(&this.installed);
                if install.is_empty() {
                    this.push_log("Everything in this bundle is already installed.".to_string());
                    cx.notify();
                    return;
                }
                this.modal = Some(Modal::BundleImport(Box::new(bundle)));
                cx.notify();
            },
        );
    }

    /// Confirm an import: persist each entry's saved options, then queue
    /// the missing packages as one Install job.
    pub(in crate::gui) fn start_bundle_import(&mut self, bundle: &Bundle, cx: &mut Context<Self>) {
        let options = match bundle.validated_options() {
            Ok(options) => options,
            Err(e) => {
                self.log_error(e);
                cx.notify();
                return;
            }
        };
        for option in options {
            if let Err(e) = self.config.set_package_options(option) {
                self.log_error(e);
                cx.notify();
                return;
            }
        }
        self.config.save();
        let (install, _already) = bundle.partition_installed(&self.installed);
        if install.is_empty() {
            self.modal = None;
            self.push_log("Everything in this bundle is already installed.".to_string());
            cx.notify();
            return;
        }
        let packages: Vec<Package> = install.iter().map(BundleEntry::to_package).collect();
        let count = packages.len();
        self.modal = None;
        self.status = format!(
            "Installing bundle ({count} {})...",
            plural(count, "package", "packages")
        );
        self.queue_or_run(
            QueuedAction {
                label: format!(
                    "Install bundle ({count} {})",
                    plural(count, "package", "packages")
                ),
                kind: QueuedKind::InstallBundle(packages),
            },
            cx,
        );
    }

    /// Start one bundle install job (queue dispatch target).
    pub(in crate::gui) fn start_install_bundle(
        &mut self,
        packages: Vec<Package>,
        cx: &mut Context<Self>,
    ) {
        let count = packages.len();
        let items = Self::package_job_items(&packages);
        let label = format!(
            "Install bundle ({count} {})",
            plural(count, "package", "packages")
        );
        self.status = format!("{label}...");
        let job_id = self.begin_running_job(JobKind::Install, label.clone(), items, count);
        self.push_log_run(label);
        workers::spawn_job_gui(
            packages,
            JobKind::Install,
            self.tx.clone(),
            self.config.stop_on_error,
            None,
            Vec::new(),
            job_id,
        );
        cx.notify();
    }

    /// Import confirmation: what will install, what is already installed.
    pub(in crate::gui) fn render_bundle_import_confirm(
        &self,
        bundle: &Bundle,
        cx: &mut Context<Self>,
    ) -> Div {
        let (install, already) = bundle.partition_installed(&self.installed);
        let count = install.len();
        let title = format!(
            "Install bundle ({count} {})",
            plural(count, "package", "packages")
        );
        let mut body = div()
            .flex()
            .flex_col()
            .gap(theme::GAP_SM)
            .child(modal_text(format!(
                "Install {count} {} at their pinned versions? Already-installed packages are skipped.",
                plural(count, "package", "packages")
            )));
        if !already.is_empty() {
            body = body.child(modal_text(format!(
                "Already installed: {} {}.",
                util::format_count(already.len()),
                plural(already.len(), "package", "packages")
            )));
        }
        let mut list = div()
            .id("bundle-import-list")
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .overflow_y_scrollbar()
            .h(modal_list_height(self.viewport_height, 244.0));
        for entry in &install {
            let label = match (&entry.name, &entry.version) {
                (Some(name), Some(version)) => format!("{name} ({version})"),
                (Some(name), None) => name.clone(),
                (None, Some(version)) => format!("{} ({version})", entry.id),
                (None, None) => entry.id.clone(),
            };
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(theme::LIST_ROW_PAD)
                    .child(
                        truncated_text(
                            SharedString::from(format!("bundle-{}-{}", entry.source, entry.id)),
                            label,
                        )
                        .flex_1()
                        .text_size(theme::FS_13)
                        .text_color(theme::text()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(theme::FS_12)
                            .text_color(theme::text_subtle())
                            .child(entry.source.clone()),
                    ),
            );
        }
        body = body.child(list);
        let bundle_owned = bundle.clone();
        modal_panel(title).child(body).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    theme::button("bundle-cancel", "Cancel", ButtonKind::Standard).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    theme::button("bundle-ok", "Install", ButtonKind::Primary).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.start_bundle_import(&bundle_owned, cx);
                        }),
                    ),
                ),
        )
    }
}
