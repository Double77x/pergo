//! Settings Sources page: global minimum-release-age policies per manager.
//! Each row shows whether the manager's own global cooldown is active and
//! carries its own days input, so Apply writes that manager's chosen age
//! into its global configuration.

use super::{PergoApp, row_text, section, step_days};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets;
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::input::Input;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::config::MAX_RELEASE_AGE_DAYS;
use pergo_core::messages::AppMsg;
use pergo_core::sources::supply_chain::{self, PolicyState, PolicyStatus};

impl PergoApp {
    /// Cached policy probe results, filled by a background thread kicked
    /// off when the Sources page opens and after each Apply/Remove. Empty
    /// while the probe is still running.
    fn supply_chain_statuses(&self) -> Vec<PolicyStatus> {
        match self.supply_chain_cache.borrow().as_ref() {
            Some(statuses) => statuses.clone(),
            None => Vec::new(),
        }
    }

    /// This row's chosen days, from its input (0 when unset or invalid).
    fn policy_days(&self, idx: usize) -> u32 {
        self.supply_chain_days.get(idx).copied().unwrap_or(0)
    }

    /// Save the per-manager days to the config so the inputs reopen on
    /// the values last set, not the global minimum release age.
    pub(in crate::gui) fn persist_supply_chain_days(&mut self) {
        self.config.supply_chain_days = self.supply_chain_days.clone();
        self.config.save();
    }

    pub(super) fn supply_chain_section(&self, cx: &mut Context<Self>) -> Div {
        let statuses = self.supply_chain_statuses();
        let last = statuses.len().saturating_sub(1);
        let mut rows = Vec::new();
        if statuses.is_empty() {
            rows.push(
                div()
                    .px(theme::LIST_ROW_PAD)
                    .py(theme::GAP_MD)
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child("Checking managers…")
                    .into_any_element(),
            );
        }
        for (idx, status) in statuses.iter().enumerate() {
            rows.push(
                self.policy_row(status, idx, idx < last, cx)
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(
                div()
                    .text_size(rems(0.8125))
                    .text_color(theme::text_muted())
                    .child(
                        "Set a cooldown in days per manager, then Apply to write it into that manager's global config, so fresh releases are skipped everywhere, not just in Pergo.",
                    ),
            )
            .child(section("Supply chain", rows))
    }

    fn policy_row(
        &self,
        status: &PolicyStatus,
        idx: usize,
        divider: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let days = self.policy_days(idx);
        let version = status.found_version.as_deref().unwrap_or("");
        let wanted = u64::from(days).saturating_mul(1440);
        let manager = status.def.manager;
        let rechecking = self.supply_chain_rechecking == Some(manager);
        let detail = if rechecking {
            // Only the row being applied/removed re-checks; the rest of
            // the list keeps its probed state and stays put.
            if version.is_empty() {
                "Checking…".to_string()
            } else {
                format!("{version} · Checking…")
            }
        } else {
            match &status.state {
                PolicyState::NotFound => "Not installed".to_string(),
                PolicyState::TooOld => format!(
                    "Found {version}. Needs {} {} or newer",
                    status.def.label, status.def.min_version
                ),
                PolicyState::Unset => {
                    if days == 0 {
                        format!("{version} · off. Enter days to apply one.")
                    } else {
                        format!("{version} · not set")
                    }
                }
                PolicyState::Set(minutes) if days > 0 && *minutes == wanted => {
                    format!("{version} · active, {}", supply_chain::format_age(*minutes))
                }
                PolicyState::Set(minutes) => {
                    format!("{version} · set to {}", supply_chain::format_age(*minutes))
                }
                PolicyState::Other(raw) => {
                    format!("{version} · set to {raw} (a fixed date, not a duration)")
                }
            }
        };
        let detail_text = div()
            .line_height(rems(1.125))
            .text_size(rems(0.75))
            .text_color(theme::text_subtle())
            .child(detail);
        // Inline wait on the one re-checking row: shared spinner beside
        // the text (style principle 24), inside the fixed-height row so
        // nothing shifts.
        let detail_element = if rechecking {
            div()
                .flex()
                .items_center()
                .gap(theme::GAP_XS)
                .child(widgets::loading_spinner(14.0))
                .child(detail_text)
        } else {
            detail_text
        };
        let mut row = div()
            .h(theme::H_ROW_TALL)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::LIST_ROW_PAD)
            .py(theme::GAP_SM)
            .when(divider, |s| s.border_b_1().border_color(theme::line()))
            .child(row_text(status.def.label, detail_element));
        let active =
            matches!(&status.state, PolicyState::Set(minutes) if days > 0 && *minutes == wanted);
        match &status.state {
            PolicyState::NotFound | PolicyState::TooOld => {}
            _ => {
                row = row.child(self.policy_days_controls(idx, cx));
                if active {
                    let kind = if self.supply_chain_busy {
                        ButtonKind::Disabled
                    } else {
                        ButtonKind::Standard
                    };
                    row = row.child(
                        theme::button(("policy-remove", idx), "Remove", kind).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.remove_supply_chain_policy(manager, cx);
                            }),
                        ),
                    );
                } else {
                    let kind = if days == 0 || self.supply_chain_busy {
                        ButtonKind::Disabled
                    } else {
                        ButtonKind::Standard
                    };
                    row = row.child(
                        theme::button(("policy-apply", idx), "Apply", kind).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.apply_supply_chain_policy(manager, idx, cx);
                            },
                        )),
                    );
                }
            }
        }
        row
    }

    /// Stepper and text box for one row's cooldown days, mirroring the
    /// glass-opacity input on the Appearance page.
    fn policy_days_controls(&self, idx: usize, cx: &mut Context<Self>) -> Div {
        let mut controls = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_XS)
            .child(
                theme::button_icon(
                    ("policy-dec", idx),
                    AssetIconName::Minus,
                    ButtonKind::Standard,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.step_supply_chain_days(idx, -1, window, cx);
                })),
            );
        if let Some(input) = self.supply_chain_inputs.get(idx) {
            controls = controls.child(
                div()
                    .w(px(64.))
                    .h(theme::H_CTL_SM)
                    .flex_none()
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .rounded(theme::R_8)
                    .bg(theme::wash())
                    .border_1()
                    .border_color(theme::line())
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(input)
                                .appearance(false)
                                .bordered(false)
                                .h_full()
                                .px(px(0.))
                                .text_size(rems(0.75)),
                        ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(rems(0.75))
                            .text_color(theme::text_subtle())
                            .child("d"),
                    ),
            );
        }
        controls.child(
            theme::button_icon(
                ("policy-inc", idx),
                AssetIconName::Plus,
                ButtonKind::Standard,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.step_supply_chain_days(idx, 1, window, cx);
            })),
        )
    }

    fn step_supply_chain_days(
        &mut self,
        idx: usize,
        delta: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(days) = self.supply_chain_days.get_mut(idx) else {
            return;
        };
        *days = step_days(*days, delta, MAX_RELEASE_AGE_DAYS);
        let text = days.to_string();
        if let Some(input) = self.supply_chain_inputs.get(idx) {
            input.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        self.persist_supply_chain_days();
        cx.notify();
    }

    /// Apply runs the manager's config command (or file edit) on a worker
    /// thread: npm/pnpm config spawns take hundreds of milliseconds and
    /// must never block the UI. The result arrives as
    /// `AppMsg::SupplyChainApplied` with the one re-probed row, which the
    /// GUI swaps in place; the rest of the list is left alone.
    fn apply_supply_chain_policy(
        &mut self,
        manager: &'static str,
        idx: usize,
        cx: &mut Context<Self>,
    ) {
        if self.supply_chain_busy {
            return;
        }
        let days = self.policy_days(idx);
        if days == 0 {
            return;
        }
        // Remember the applied values even if the input's Blur has not
        // fired yet (Apply was clicked while the box still had focus).
        self.persist_supply_chain_days();
        self.supply_chain_busy = true;
        self.supply_chain_rechecking = Some(manager);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = supply_chain::apply(manager, days);
            let status = supply_chain::probe_one(manager);
            let _ = tx.send(AppMsg::SupplyChainApplied {
                manager,
                result,
                status,
            });
        });
        cx.notify();
    }

    fn remove_supply_chain_policy(&mut self, manager: &'static str, cx: &mut Context<Self>) {
        if self.supply_chain_busy {
            return;
        }
        self.supply_chain_busy = true;
        self.supply_chain_rechecking = Some(manager);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = supply_chain::remove(manager);
            let status = supply_chain::probe_one(manager);
            let _ = tx.send(AppMsg::SupplyChainApplied {
                manager,
                result,
                status,
            });
        });
        cx.notify();
    }
}
