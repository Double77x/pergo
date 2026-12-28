//! Supply chain policy: block upgrades younger than a set number of days.

use super::PergoApp;
use crate::base::config::MAX_RELEASE_AGE_DAYS;
use crate::base::model::Package;
use crate::base::util;
use crate::sources::release::{self, ReleaseInfo, info_key};
use crate::tui::app::Mode;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::truncated_text;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

impl PergoApp {
    fn release_age_days(&self, p: &Package) -> Option<i64> {
        let key = info_key(&p.source, &p.id);
        let date = self.package_info.get(&key)?.release_date.as_deref()?;
        release::days_old(date)
    }

    /// True when the available version is younger than the policy allows.
    pub(super) fn age_policy_blocked(&self, p: &Package) -> bool {
        release::is_too_new(self.release_age_days(p), self.config.min_release_age_days)
    }

    /// True when a package is visible in Updates and not held by the age policy.
    pub(in crate::gui) fn is_upgrade_allowed(&self, p: &Package) -> bool {
        !self.config.is_hidden(&p.source, &p.id) && !self.age_policy_blocked(p)
    }

    /// True when a package is selected and allowed to update.
    pub(in crate::gui) fn is_selected_update(&self, p: &Package) -> bool {
        p.selected && self.is_upgrade_allowed(p)
    }

    /// Upgrades hidden or blocked from updates by the age policy.
    pub(super) fn held_upgrade_count(&self) -> usize {
        self.packages
            .iter()
            .filter(|p| !self.config.is_hidden(&p.source, &p.id) && self.age_policy_blocked(p))
            .count()
    }

    /// Rewrite the ready-state status with the current policy counts.
    pub(super) fn refresh_upgrade_status(&mut self) {
        if self.mode != Mode::Ready {
            return;
        }
        let allowed = self.visible_upgrade_count();
        let held = self.held_upgrade_count();
        self.status = if held > 0 {
            format!(
                "{} upgrades available, {} held by age policy.",
                util::format_count(allowed),
                util::format_count(held)
            )
        } else {
            format!("{} upgrades available.", util::format_count(allowed))
        };
    }

    /// Apply release metadata and unselect the row if the policy now blocks it.
    pub(super) fn on_release_info(&mut self, source: &str, id: &str, info: ReleaseInfo) {
        let key = info_key(source, id);
        self.info_pending.remove(&key);
        self.package_info.insert(key, info);
        if self.config.min_release_age_days > 0
            && let Some(idx) = self
                .packages
                .iter()
                .position(|p| p.source == source && p.id == id)
            && self.packages[idx].selected
            && self.age_policy_blocked(&self.packages[idx])
        {
            self.packages[idx].selected = false;
        }
        self.refresh_upgrade_status();
    }

    fn adjust_release_age_policy(&mut self, delta: i32, cx: &mut Context<Self>) {
        let current = self.config.min_release_age_days;
        let next = if delta < 0 {
            current.saturating_sub(delta.unsigned_abs())
        } else {
            current
                .saturating_add(delta.unsigned_abs())
                .min(MAX_RELEASE_AGE_DAYS)
        };
        if next == current {
            return;
        }
        self.config.min_release_age_days = next;
        self.config.save();
        let blocked: Vec<usize> = self
            .packages
            .iter()
            .enumerate()
            .filter(|(_, p)| self.age_policy_blocked(p))
            .map(|(i, _)| i)
            .collect();
        for i in blocked {
            self.packages[i].selected = false;
        }
        self.refresh_upgrade_status();
        cx.notify();
    }

    /// Settings row with the minimum release age stepper.
    pub(super) fn render_age_policy_row(&self, cx: &mut Context<Self>) -> Div {
        let days = self.config.min_release_age_days;
        let value = match days {
            0 => "Off".to_string(),
            1 => "1 day".to_string(),
            n => format!("{n} days"),
        };
        let dec_kind = if days > 0 {
            ButtonKind::Standard
        } else {
            ButtonKind::Disabled
        };
        let inc_kind = if days < MAX_RELEASE_AGE_DAYS {
            ButtonKind::Standard
        } else {
            ButtonKind::Disabled
        };
        div()
            .h(theme::H_ROW_TALL)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::LIST_ROW_PAD)
            .py(theme::GAP_SM)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme::GAP_XS)
                    .child(
                        div()
                            .line_height(px(18.))
                            .text_size(px(13.))
                            .text_color(theme::text())
                            .child("Minimum release age"),
                    )
                    .child(
                        truncated_text("set-age-hint", "Hide and block younger upgrades.")
                            .line_height(px(18.))
                            .text_size(px(12.))
                            .text_color(theme::text_subtle()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::GAP_XS)
                    .child(
                        theme::button("set-age-dec", "-", dec_kind).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.adjust_release_age_policy(-1, cx);
                            },
                        )),
                    )
                    .child(
                        div()
                            .w(px(56.))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .text_size(px(13.))
                            .text_color(if days == 0 {
                                theme::text_muted()
                            } else {
                                theme::text()
                            })
                            .child(value),
                    )
                    .child(
                        theme::button("set-age-inc", "+", inc_kind).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.adjust_release_age_policy(1, cx);
                            },
                        )),
                    ),
            )
    }
}
