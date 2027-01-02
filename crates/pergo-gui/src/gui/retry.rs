//! Retry-after-restart prompt, store refresh, and the History banner.
//!
//! Failed package operations that asked for a Windows restart are saved in
//! the core retry store. After the next boot a modal offers them again;
//! entries stay reachable from the History toolbar.

use super::modals::{modal_list_height, modal_panel, modal_text};
use super::{Modal, PergoApp, QueuedAction, QueuedKind, plural};
use crate::ui::theme::{self, ButtonKind};
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::messages::Mode;
use pergo_core::sources::catalog::InstallCandidate;
use pergo_core::system::reboot::{self, RetryAction, RetryEntry};

/// Map a saved retry entry to the normal queued action for its kind.
pub(super) fn retry_queued_action(entry: &RetryEntry) -> QueuedAction {
    let pkg = entry.package.clone();
    let kind = match entry.action {
        RetryAction::Update => QueuedKind::Update(vec![pkg]),
        RetryAction::Uninstall => QueuedKind::UninstallPackage(pkg),
        RetryAction::Install => QueuedKind::InstallOne(InstallCandidate {
            name: pkg.name.clone(),
            id: pkg.id.clone(),
            version: pkg.available.clone(),
            source: pkg.source.clone(),
            description: String::new(),
            publisher: String::new(),
            homepage: String::new(),
            release_date: String::new(),
            created: String::new(),
            downloads: String::new(),
            deprecated: String::new(),
            yanked: false,
            installed: false,
        }),
    };
    QueuedAction {
        label: entry.label.clone(),
        kind,
    }
}

impl PergoApp {
    /// Reload the saved retry entries into the interface state.
    pub(super) fn reload_retry_store(&mut self) {
        self.retry_entries = reboot::load().entries;
    }

    /// Open the retry prompt once after a restart when entries wait. Called
    /// on every drain tick; a closed "Not now" modal does not reopen until
    /// the next start.
    pub(super) fn show_retry_prompt(&mut self) {
        if !self.retry_prompt_pending
            || self.modal.is_some()
            || self.mode != Mode::Ready
            || self.queue_busy()
        {
            return;
        }
        self.retry_prompt_pending = false;
        let entries = reboot::load().eligible_for_prompt(reboot::boot_time());
        if entries.is_empty() {
            return;
        }
        self.modal = Some(Modal::RetryAfterRestart(entries));
    }

    /// Queue every listed retry as its normal action.
    pub(super) fn retry_all_after_restart(&mut self, cx: &mut Context<Self>) {
        let Some(Modal::RetryAfterRestart(entries)) = self.modal.clone() else {
            return;
        };
        self.modal = None;
        for entry in entries {
            reboot::mark_attempted(entry.action, &entry.package.source, &entry.package.id);
            let action = retry_queued_action(&entry);
            self.queue_or_run(action, cx);
        }
        self.reload_retry_store();
        cx.notify();
    }

    /// Remove every saved retry entry and close the prompt.
    pub(super) fn remove_all_retries(&mut self, cx: &mut Context<Self>) {
        reboot::clear();
        self.reload_retry_store();
        self.modal = None;
        self.push_log("Removed saved retries.".to_string());
        cx.notify();
    }

    /// History toolbar banner shown while retry entries exist.
    pub(super) fn render_retry_banner(&self, cx: &mut Context<Self>) -> Option<Div> {
        let count = self.retry_entries.len();
        if count == 0 {
            return None;
        }
        let entries = self.retry_entries.clone();
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(theme::GAP_MD)
                .px(theme::CARD_PAD)
                .py(px(8.))
                .border_b_1()
                .border_color(theme::divider())
                .bg(theme::wash())
                .child(theme::type_caption(div()).flex_1().child(format!(
                    "{count} {} wait for a restart",
                    plural(count, "action", "actions")
                )))
                .child(
                    theme::button("retry-banner-open", "Retry", ButtonKind::Standard).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.modal = Some(Modal::RetryAfterRestart(entries.clone()));
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    theme::button("retry-banner-remove", "Remove", ButtonKind::Standard)
                        .on_click(cx.listener(|this, _, _, cx| this.remove_all_retries(cx))),
                ),
        )
    }

    /// Body of the Retry after restart modal.
    pub(super) fn render_retry_modal(&self, entries: &[RetryEntry], cx: &mut Context<Self>) -> Div {
        let count = entries.len();
        let rows = entries.iter().map(|entry| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(theme::GAP_SM)
                .py(theme::GAP_XS)
                .child(
                    div()
                        .text_size(theme::FS_12)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text())
                        .child(entry.label.clone()),
                )
                .child(
                    div()
                        .text_size(theme::FS_12)
                        .text_color(theme::text_subtle())
                        .child(entry.reason.clone()),
                )
        });
        let list = div()
            .id("retry-list")
            .flex()
            .flex_col()
            .gap(px(4.))
            .max_h(modal_list_height(self.viewport_height, 250.0))
            .overflow_y_scrollbar()
            .rounded(theme::R_8)
            .border_1()
            .border_color(theme::line())
            .p(px(6.))
            .children(rows);
        modal_panel("Retry after restart")
            .child(modal_text(format!(
                "{count} {} from before the restart failed because Windows needed a restart.",
                plural(count, "action", "actions")
            )))
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("retry-remove-all", "Remove all", ButtonKind::Standard)
                            .on_click(cx.listener(|this, _, _, cx| this.remove_all_retries(cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme::GAP_SM)
                            .child(
                                theme::button("retry-not-now", "Not now", ButtonKind::Standard)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                theme::button("retry-all", "Retry all", ButtonKind::Primary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.retry_all_after_restart(cx);
                                    })),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::retry_queued_action;
    use crate::gui::QueuedKind;
    use pergo_core::base::model::Package;
    use pergo_core::system::reboot::{RetryAction, RetryEntry};

    fn entry(action: RetryAction) -> RetryEntry {
        RetryEntry {
            id: 1,
            created_at: 100,
            boot_time: 50,
            action,
            package: Package {
                name: "App".to_string(),
                id: "App.Id".to_string(),
                current: "1.0".to_string(),
                available: "2.0".to_string(),
                source: "winget".to_string(),
                selected: false,
            },
            label: "Update App (winget)".to_string(),
            reason: "reboot required".to_string(),
            attempts: 0,
        }
    }

    #[test]
    fn maps_each_retry_action_to_its_queue_payload() {
        let update = retry_queued_action(&entry(RetryAction::Update));
        assert!(
            matches!(update.kind, QueuedKind::Update(ref pkgs) if pkgs.len() == 1 && pkgs[0].id == "App.Id")
        );
        let uninstall = retry_queued_action(&entry(RetryAction::Uninstall));
        assert!(
            matches!(uninstall.kind, QueuedKind::UninstallPackage(ref pkg) if pkg.id == "App.Id")
        );
        let install = retry_queued_action(&entry(RetryAction::Install));
        assert!(
            matches!(install.kind, QueuedKind::InstallOne(ref candidate) if candidate.id == "App.Id" && candidate.version == "2.0")
        );
        assert_eq!(update.label, "Update App (winget)");
    }
}
