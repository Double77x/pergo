//! Tools > Managers: saved manager health, availability checks, and
//! maintenance actions.

use super::super::{Modal, PergoApp, workers};
use super::{card, toolbar};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{
    empty_state, group_segment_end, group_segment_start, source_icon, toolbar_group, truncated_text,
};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::system::maintenance::{self, ManagerAction};
use pergo_core::system::manager_health::{HealthEntry, ListingHealth};

const ADMIN_TIP: &str = "Restart Pergo as administrator to use this action.";

/// Badge state shown for one manager row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ManagerState {
    Healthy,
    Failing(u32),
    NotFound,
    NotChecked,
}

fn manager_state(entry: Option<&HealthEntry>) -> ManagerState {
    let Some(entry) = entry else {
        return ManagerState::NotChecked;
    };
    if entry.unavailable {
        return ManagerState::NotFound;
    }
    let failures = entry
        .updates
        .consecutive_failures
        .max(entry.installed.consecutive_failures);
    if failures > 0 {
        ManagerState::Failing(failures)
    } else {
        ManagerState::Healthy
    }
}

fn latest_success(entry: &HealthEntry) -> Option<u64> {
    match (
        entry.updates.last_success_at,
        entry.installed.last_success_at,
    ) {
        (Some(updates), Some(installed)) => Some(updates.max(installed)),
        (updates, installed) => updates.or(installed),
    }
}

fn latest_error(entry: &HealthEntry) -> Option<&str> {
    let updates = entry
        .updates
        .last_error
        .as_deref()
        .map(|error| (entry.updates.last_failure_at.unwrap_or(0), error));
    let installed = entry
        .installed
        .last_error
        .as_deref()
        .map(|error| (entry.installed.last_failure_at.unwrap_or(0), error));
    match (updates, installed) {
        (Some(updates), Some(installed)) => Some(if updates.0 >= installed.0 {
            updates.1
        } else {
            installed.1
        }),
        (updates, installed) => updates.or(installed).map(|(_, error)| error),
    }
}

fn duration_text(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

fn listing_detail(label: &str, listing: &ListingHealth) -> String {
    let mut parts = vec![label.to_string()];
    if let Some(count) = listing.last_package_count {
        parts.push(format!("{} packages", util::format_count(count)));
    }
    if let Some(ms) = listing.last_duration_ms {
        parts.push(duration_text(ms));
    }
    if listing.consecutive_failures > 0 {
        parts.push(format!(
            "{} failures in a row",
            listing.consecutive_failures
        ));
    }
    if listing.last_error.is_some() && listing.consecutive_failures == 0 {
        parts.push("last attempt failed".to_string());
    }
    parts.join(" · ")
}

fn action_icon(action: &ManagerAction) -> AssetIconName {
    if action.id.starts_with("clear-cache:") {
        AssetIconName::Trash
    } else if action.id.contains("cleanup") {
        AssetIconName::Broom
    } else {
        AssetIconName::RefreshCw
    }
}

fn row_button(
    id: (&'static str, usize),
    icon: AssetIconName,
    label: &'static str,
    kind: ButtonKind,
    show_label: bool,
    tip: Option<String>,
) -> Stateful<Div> {
    let el = if show_label {
        theme::button_with_icon(id, icon, label, kind)
    } else {
        theme::button_icon(id, icon, kind)
    };
    let tip = tip.unwrap_or_else(|| label.to_string());
    el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
}

impl PergoApp {
    /// Re-read saved manager health from disk.
    pub(in crate::gui) fn reload_manager_health(&mut self) {
        self.manager_health = pergo_core::system::manager_health::load();
        self.manager_health_loaded = true;
    }

    /// Enabled CLI managers in display order.
    pub(super) fn enabled_manager_names(&self) -> Vec<&'static str> {
        pergo_core::managers::MANAGER_NAMES
            .iter()
            .copied()
            .filter(|name| self.config.is_manager_enabled(name))
            .collect()
    }

    /// Number of enabled managers whose saved health needs attention.
    pub(super) fn managers_needing_attention(&self) -> usize {
        self.enabled_manager_names()
            .into_iter()
            .filter(|name| {
                self.manager_health
                    .managers
                    .get(*name)
                    .is_some_and(pergo_core::system::manager_health::needs_attention)
            })
            .count()
    }

    /// Clear the cached availability probe for one manager and re-probe it
    /// on a worker thread.
    pub(super) fn start_manager_check(&mut self, manager: &str, cx: &mut Context<Self>) {
        self.status = format!("Checking {manager}...");
        self.push_log(format!("Checking {manager}..."));
        workers::spawn_manager_check(self.tx.clone(), manager.to_string());
        cx.notify();
    }

    /// Clear every enabled manager's cached availability probe and re-probe
    /// them in parallel.
    pub(super) fn start_check_all_managers(&mut self, cx: &mut Context<Self>) {
        let names = self.enabled_manager_names();
        if names.is_empty() {
            self.push_log("No managers enabled.".to_string());
            cx.notify();
            return;
        }
        self.status = "Checking managers...".to_string();
        self.push_log_run(format!(
            "Checking {} {}",
            util::format_count(names.len()),
            if names.len() == 1 {
                "manager"
            } else {
                "managers"
            }
        ));
        for name in names {
            workers::spawn_manager_check(self.tx.clone(), name.to_string());
        }
        cx.notify();
    }

    /// Start a maintenance action, asking for confirmation or reporting the
    /// admin requirement first when needed.
    pub(super) fn start_maintenance(&mut self, action_id: &str, cx: &mut Context<Self>) {
        let Some(action) = maintenance::find_action(action_id) else {
            return;
        };
        if action.needs_admin && !pergo_core::base::elevate::is_elevated() {
            self.log_error(ADMIN_TIP);
            self.status = "Administrator rights needed.".to_string();
            cx.notify();
            return;
        }
        if self.maintenance_running.is_some() {
            self.push_log("A maintenance action is already running.".to_string());
            cx.notify();
            return;
        }
        if action.destructive && self.config.confirm_before_uninstall {
            self.modal = Some(Modal::MaintenanceConfirm {
                action_id: action.id,
            });
            cx.notify();
            return;
        }
        self.run_maintenance(&action.id, cx);
    }

    /// Run one maintenance action on a worker thread. Streamed output goes
    /// to the log; history and health are saved by the worker.
    pub(super) fn run_maintenance(&mut self, action_id: &str, cx: &mut Context<Self>) {
        let Some(action) = maintenance::find_action(action_id) else {
            return;
        };
        if action.needs_admin && !pergo_core::base::elevate::is_elevated() {
            self.log_error(ADMIN_TIP);
            self.status = "Administrator rights needed.".to_string();
            cx.notify();
            return;
        }
        self.modal = None;
        if self.maintenance_running.is_some() {
            return;
        }
        self.maintenance_running = Some(action.id.clone());
        self.log_expanded = true;
        self.status = format!("{}...", action.label);
        self.push_log_run(format!("{} ({})", action.label, action.manager));
        workers::spawn_maintenance(
            self.tx.clone(),
            action.id,
            action.label.to_string(),
            action.manager,
        );
        cx.notify();
    }

    /// Confirmation modal for a destructive maintenance action.
    pub(in crate::gui) fn render_maintenance_confirm(
        action_id: &str,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(action) = maintenance::find_action(action_id) else {
            return super::super::modals::modal_panel("Manager maintenance").child(
                super::super::modals::modal_text("This action is no longer available."),
            );
        };
        let id = action.id;
        super::super::modals::modal_panel("Manager maintenance")
            .child(super::super::modals::modal_text(action.label))
            .child(super::super::modals::modal_text(action.detail))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("maint-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::button("maint-run", "Run", ButtonKind::Danger).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.run_maintenance(&id, cx);
                            }),
                        ),
                    ),
            )
    }

    pub(super) fn render_managers(&self, cx: &mut Context<Self>) -> Div {
        let names = self.enabled_manager_names();
        let filter = self.filter_text.trim().to_lowercase();
        let rows: Vec<&'static str> = names
            .iter()
            .copied()
            .filter(|name| filter.is_empty() || name.contains(&filter))
            .collect();
        let attention = self.managers_needing_attention();
        let status_text = if !self.manager_health_loaded {
            "Loading manager health...".to_string()
        } else if names.is_empty() {
            "No managers enabled".to_string()
        } else if attention == 0 {
            "All managers healthy".to_string()
        } else if attention == 1 {
            "1 manager needs attention".to_string()
        } else {
            format!("{} managers need attention", util::format_count(attention))
        };
        let check_kind = if names.is_empty() {
            ButtonKind::JoinedDisabled
        } else {
            ButtonKind::JoinedStandard
        };
        let toolbar = toolbar("Managers")
            .child(self.filter_box())
            .child(
                div().flex_1().min_w_0().child(
                    truncated_text("managers-status", status_text)
                        .text_size(rems(0.75))
                        .text_color(theme::text_subtle()),
                ),
            )
            .child(toolbar_group(vec![
                group_segment_start(
                    theme::button_with_icon(
                        "managers-check-all",
                        AssetIconName::ScanSearch,
                        "Check all",
                        check_kind,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_check_all_managers(cx);
                    })),
                )
                .into_any_element(),
                group_segment_end(
                    theme::button_with_icon(
                        "managers-refresh",
                        AssetIconName::RefreshCw,
                        "Refresh",
                        ButtonKind::JoinedStandard,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reload_manager_health();
                        this.push_log("Reloaded manager health.".to_string());
                        cx.notify();
                    })),
                )
                .into_any_element(),
            ]));
        let mut list = div()
            .id("managers-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px(px(8.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(theme::GAP_XS);
        if names.is_empty() {
            list = list.child(empty_state(
                IconName::Info,
                "No managers enabled",
                "Enable package managers in Settings > Sources.",
            ));
        } else if rows.is_empty() {
            list = list.child(empty_state(
                IconName::Search,
                "No matching managers",
                "Change the filter to see more managers.",
            ));
        }
        let elevated = pergo_core::base::elevate::is_elevated();
        let running = self.maintenance_running.is_some();
        let wide = self.viewport_width >= 1100.0;
        let mut action_seq = 0usize;
        for (row_index, name) in rows.into_iter().enumerate() {
            let entry = self.manager_health.managers.get(name);
            let state = manager_state(entry);
            let entry = entry.cloned().unwrap_or_default();
            let (badge_text, badge_color) = match state {
                ManagerState::Healthy => ("Healthy".to_string(), theme::synced()),
                ManagerState::Failing(count) => (
                    format!("Failing · {}", util::format_count(count as usize)),
                    theme::danger(),
                ),
                ManagerState::NotFound => ("Not found".to_string(), theme::danger()),
                ManagerState::NotChecked => ("Not checked".to_string(), theme::text_subtle()),
            };
            let last_success_text = match (state, latest_success(&entry)) {
                (ManagerState::NotChecked, _) => "Not checked yet".to_string(),
                (_, Some(at)) => format!("Last success {}", util::timestamp_label(at)),
                (_, None) => "No successful scan yet".to_string(),
            };
            let error_text = match state {
                ManagerState::NotFound => "Not found by the --version probe".to_string(),
                _ => latest_error(&entry)
                    .unwrap_or("No errors recorded")
                    .to_string(),
            };
            let mut detail_parts = vec![
                listing_detail("Updates", &entry.updates),
                listing_detail("Installed", &entry.installed),
            ];
            if let Some(at) = entry.last_maintenance_at {
                detail_parts.push(format!("Last maintenance {}", util::timestamp_label(at)));
            }
            if let Some(error) = &entry.last_maintenance_error {
                detail_parts.push(format!("Maintenance error: {error}"));
            }
            let detail = detail_parts.join("\n");
            let actions = maintenance::manager_actions(name);
            let total_buttons = 1 + actions.len();
            let mut buttons: Vec<AnyElement> = Vec::with_capacity(total_buttons);
            let check_el = row_button(
                ("managers-check", row_index),
                AssetIconName::ScanSearch,
                "Check",
                ButtonKind::JoinedStandard,
                wide,
                Some(format!("Re-check whether {name} is available.")),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.start_manager_check(name, cx);
            }));
            let check_el = if total_buttons == 1 {
                group_segment_end(group_segment_start(check_el))
            } else {
                group_segment_start(check_el)
            };
            buttons.push(check_el.into_any_element());
            for (action_index, action) in actions.iter().enumerate() {
                let blocked_admin = action.needs_admin && !elevated;
                let kind = if blocked_admin || running {
                    ButtonKind::JoinedDisabled
                } else if action.destructive {
                    ButtonKind::JoinedDanger
                } else {
                    ButtonKind::JoinedStandard
                };
                let tip = if blocked_admin {
                    Some(ADMIN_TIP.to_string())
                } else if running {
                    Some("A maintenance action is already running.".to_string())
                } else {
                    Some(action.detail.clone())
                };
                let id = action.id.clone();
                let seq = action_seq;
                action_seq += 1;
                let el = row_button(
                    ("managers-action", seq),
                    action_icon(action),
                    action.label,
                    kind,
                    wide,
                    tip,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_maintenance(&id, cx);
                }));
                let el = if action_index + 1 == actions.len() {
                    group_segment_end(el)
                } else {
                    el
                };
                buttons.push(el.into_any_element());
            }
            list = list.child(
                div()
                    .id(("manager-row", row_index))
                    .min_h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(theme::ROW_PAD_L)
                    .py(theme::GAP_XS)
                    .rounded(theme::R_8)
                    .hover(|s| s.bg(theme::wash()))
                    .tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx))
                    .child(source_icon(name))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme::GAP_XS)
                            .child(
                                truncated_text(("manager-name", row_index), name)
                                    .text_size(rems(0.8125))
                                    .text_color(theme::text()),
                            )
                            .child(
                                truncated_text(
                                    ("manager-meta", row_index),
                                    format!("{last_success_text} · {error_text}"),
                                )
                                .text_size(rems(0.75))
                                .text_color(theme::text_subtle()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(8.))
                            .py(px(2.))
                            .rounded(theme::R_8)
                            .border_1()
                            .border_color(theme::line())
                            .child(
                                div()
                                    .text_size(rems(0.75))
                                    .text_color(badge_color)
                                    .child(badge_text),
                            ),
                    )
                    .child(toolbar_group(buttons)),
            );
        }
        card(toolbar, list)
    }
}

#[cfg(test)]
mod tests {
    use super::{ManagerState, duration_text, manager_state};
    use pergo_core::system::manager_health::{HealthEntry, Listing};

    #[test]
    fn badge_state_follows_saved_health() {
        assert!(matches!(manager_state(None), ManagerState::NotChecked));
        let mut entry = HealthEntry::default();
        assert!(matches!(manager_state(Some(&entry)), ManagerState::Healthy));
        entry.updates.consecutive_failures = 2;
        assert!(matches!(
            manager_state(Some(&entry)),
            ManagerState::Failing(2)
        ));
        entry.installed.consecutive_failures = 5;
        assert!(matches!(
            manager_state(Some(&entry)),
            ManagerState::Failing(5)
        ));
        entry.unavailable = true;
        assert!(matches!(
            manager_state(Some(&entry)),
            ManagerState::NotFound
        ));
        let _ = Listing::Updates;
    }

    #[test]
    fn durations_switch_to_seconds() {
        assert_eq!(duration_text(250), "250 ms");
        assert_eq!(duration_text(1500), "1.5 s");
    }
}
