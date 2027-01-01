//! Window chrome: top bar with the eight tabs, body layout, Updates sidebar,
//! and the shared log card.
//!
//! Layout lives here. The top bar is in `topbar`, the sidebar in `sidebar`,
//! and the log card in `log`.

mod log;
mod sidebar;
mod topbar;

use super::{PergoApp, Tab, UpdatesExtra, motion};
use crate::ui::theme;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

impl PergoApp {
    pub(super) fn render_body(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // Fullscreen log takes the main column only: the sidebar and the
        // top tab row stay put.
        // Sidebar width animates between the labelled card and the icon
        // rail. Presence is sampled open-on-collapsed so the default
        // expanded sidebar does not animate on startup. Rows swap to
        // their rail form past the midpoint of the collapse.
        let collapsed = self.config.sidebar_collapsed;
        let sample = motion::presence("sidebar-collapse", collapsed, motion::PANEL, window, cx);
        let collapse_p = sample.progress.clamp(0.0, 1.0);
        let full_w = f32::from(theme::SIDEBAR_W);
        let rail_w = f32::from(theme::SIDEBAR_RAIL_W);
        let sidebar_width = full_w - (full_w - rail_w) * collapse_p;
        let rail = collapsed && collapse_p > 0.5;
        let mut column = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(theme::CARD_GAP);
        if self.log_fullscreen {
            column = column.child(self.render_log(window, cx));
        } else {
            column = column
                .child(self.render_main_card(window, cx))
                .child(self.render_log(window, cx));
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .gap(theme::CARD_GAP)
            .px(theme::CARD_GAP)
            .pb(theme::CARD_GAP)
            .child(self.render_sidebar(sidebar_width, rail, cx))
            .child(column)
    }

    fn render_main_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let card = self.render_list_card(window, cx);
        if let Some(preview) = self.render_details_panel(window, cx) {
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .child(card)
                .child(preview)
        } else {
            card
        }
    }

    fn render_list_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.leftovers_open {
            return self.render_leftovers_card(cx);
        }
        match self.tab {
            Tab::Updates => match self.updates_extra {
                Some(UpdatesExtra::History) => self.render_history_card(cx),
                Some(UpdatesExtra::Hidden) => self.render_hidden_card(cx),
                None => self.render_updates_card(window, cx),
            },
            Tab::Installed => self.render_installed_card(cx),
            Tab::Install => self.render_install_card(cx),
            Tab::Caches => self.render_cache_card(cx),
            Tab::DiskUsage => self.render_disk_card(window, cx),
            Tab::Autorun => self.render_autorun_card(cx),
            Tab::Tools => self.render_tools_card(cx),
            Tab::Runtimes => self.render_runtimes_card(cx),
        }
    }
}
