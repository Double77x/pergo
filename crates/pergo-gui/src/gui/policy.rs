//! Supply chain policy: block upgrades younger than a set number of days.

use super::PergoApp;
use super::settings::{DayStepper, day_stepper_row, step_days};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::config::MAX_RELEASE_AGE_DAYS;
use pergo_core::base::model::Package;
use pergo_core::base::util;
use pergo_core::messages::Mode;
use pergo_core::sources::release::{self, ReleaseInfo, info_key};
use pergo_core::sources::update_rules;

impl PergoApp {
    fn release_age_days(&self, p: &Package) -> Option<i64> {
        let key = info_key(&p.source, &p.id);
        let date = self.package_info.get(&key)?.release_date.as_deref()?;
        release::days_old(date)
    }

    /// True when the available version is younger than the policy allows.
    /// With the policy off this returns false without parsing release dates,
    /// which callers check for every package on every refresh.
    pub(super) fn age_policy_blocked(&self, p: &Package) -> bool {
        self.config.min_release_age_days > 0
            && release::is_too_new(self.release_age_days(p), self.config.min_release_age_days)
    }

    /// True when a package is visible in Updates: no saved rule holds it
    /// and the age policy does not block it.
    pub(in crate::gui) fn is_upgrade_allowed(&self, p: &Package) -> bool {
        update_rules::held_in_config(&self.config, p).is_none() && !self.age_policy_blocked(p)
    }

    /// True when a package is selected and allowed to update.
    pub(in crate::gui) fn is_selected_update(&self, p: &Package) -> bool {
        p.selected && self.is_upgrade_allowed(p)
    }

    /// Upgrades held by a saved Hide, Skip version, or Skip major rule.
    pub(super) fn rule_held_count(&self) -> usize {
        self.packages
            .iter()
            .filter(|p| update_rules::held_in_config(&self.config, p).is_some())
            .count()
    }

    /// Upgrades blocked from updates by the age policy (not by a saved rule).
    pub(super) fn held_upgrade_count(&self) -> usize {
        self.packages
            .iter()
            .filter(|p| {
                update_rules::held_in_config(&self.config, p).is_none()
                    && self.age_policy_blocked(p)
            })
            .count()
    }

    /// Rewrite the ready-state status with the current policy counts.
    pub(super) fn refresh_upgrade_status(&mut self) {
        if self.mode != Mode::Ready {
            return;
        }
        let allowed = self.visible_upgrade_count();
        let skipped = self.rule_held_count();
        let held = self.held_upgrade_count();
        let mut status = format!("{} upgrades available", util::format_count(allowed));
        if skipped > 0 {
            status.push_str(", ");
            status.push_str(&util::format_count(skipped));
            status.push_str(" skipped");
        }
        if held > 0 {
            status.push_str(", ");
            status.push_str(&util::format_count(held));
            status.push_str(" held by age policy");
        }
        status.push('.');
        self.status = status;
    }

    /// Apply release metadata and unselect the row if the policy now blocks
    /// it. The status line refreshes once per drained batch in `drain`, not
    /// per result: a scan delivers many of these in one batch.
    pub(super) fn on_release_info(&mut self, source: &str, id: &str, info: ReleaseInfo) {
        let key = info_key(source, id);
        self.info_pending.remove(&key);
        // Install search results enrich through the same lookup queue, so
        // the same metadata also fills any matching result row.
        self.on_install_details(source, id, &info);
        self.package_info.insert(key, info);
        self.bump_packages_generation();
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
    }

    fn adjust_release_age_policy(&mut self, delta: i32, cx: &mut Context<Self>) {
        let current = self.config.min_release_age_days;
        let next = step_days(current, delta, MAX_RELEASE_AGE_DAYS);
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
        day_stepper_row(
            DayStepper {
                title: "Minimum release age",
                hint_id: "set-age-hint",
                hint: "Hide and block younger upgrades.",
                dec_id: "set-age-dec",
                inc_id: "set-age-inc",
            },
            self.config.min_release_age_days,
            MAX_RELEASE_AGE_DAYS,
            false,
            cx,
            Self::adjust_release_age_policy,
        )
    }
}
