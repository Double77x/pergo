//! Settings modal: two-pane layout with General, Sources, Appearance,
//! Updates, Uninstalled, and Help pages. Theme and backdrop actions live in
//! `theme`, General and Sources rows in `general`, and each page renders in
//! its own child module.

use super::{Modal, PergoApp, workers};
use crate::ui::theme as tokens;
use crate::ui::themes;
use crate::ui::widgets::{section_label, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::Icon;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

mod appearance;
mod general;
mod help;
mod supply_chain;
mod theme;
mod uninstalled;
mod updates;

/// Bordered rounded group of settings or help rows under one section label.
pub(super) fn section(label: &'static str, rows: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(tokens::GAP_SM)
        .child(section_label(label))
        .child(
            div()
                .flex()
                .flex_col()
                .rounded(tokens::R_8)
                .border_1()
                .border_color(tokens::line())
                .bg(tokens::wash())
                .overflow_hidden()
                .children(rows),
        )
}

/// Settings pages in the sidebar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SettingsPage {
    #[default]
    General,
    Sources,
    Appearance,
    Updates,
    Uninstalled,
    Help,
}

impl SettingsPage {
    fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Sources => "Sources",
            Self::Appearance => "Appearance",
            Self::Updates => "Updates",
            Self::Uninstalled => "Uninstalled",
            Self::Help => "Help",
        }
    }

    fn icon(self) -> AssetIconName {
        match self {
            Self::General => AssetIconName::SlidersHorizontal,
            Self::Sources => AssetIconName::Boxes,
            Self::Appearance => AssetIconName::Palette,
            Self::Updates => AssetIconName::RefreshCw,
            Self::Uninstalled => AssetIconName::ArchiveRestore,
            Self::Help => AssetIconName::LifeBuoy,
        }
    }
}

const SETTINGS_PAGES: [SettingsPage; 6] = [
    SettingsPage::General,
    SettingsPage::Sources,
    SettingsPage::Appearance,
    SettingsPage::Updates,
    SettingsPage::Uninstalled,
    SettingsPage::Help,
];

/// One settings row that toggles a checkbox. The full row is clickable.
/// `badge` is an optional muted second column (e.g. the runtime a
/// package manager serves, on the Sources page); empty means no column.
fn toggle_row(
    id: (&'static str, usize),
    checkbox_id: (&'static str, usize),
    label: &'static str,
    badge: &'static str,
    checked: bool,
    divider: bool,
) -> Stateful<Div> {
    let mut row = div()
        .id(id)
        .h(tokens::H_ROW)
        .flex_none()
        .flex()
        .items_center()
        .gap(tokens::GAP_SM)
        .px(tokens::LIST_ROW_PAD)
        .cursor_pointer()
        .hover(|s| s.bg(tokens::wash_strong()))
        .when(divider, |s| s.border_b_1().border_color(tokens::line()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(rems(0.8125))
                .text_color(tokens::text())
                .child(label),
        );
    if !badge.is_empty() {
        row = row.child(
            div()
                .w(px(96.))
                .flex_none()
                .text_right()
                .text_size(rems(0.75))
                .text_color(tokens::text_subtle())
                .child(badge),
        );
    }
    row.child(tokens::checkbox(checkbox_id, checked))
}

/// Clamp a stepped day count to `0..=max`.
pub(super) fn step_days(current: u32, delta: i32, max: u32) -> u32 {
    if delta < 0 {
        current.saturating_sub(delta.unsigned_abs())
    } else {
        current.saturating_add(delta.unsigned_abs()).min(max)
    }
}

/// Text column for a tall settings row: a 13 px title above a subtitle.
pub(super) fn row_text(title: &'static str, subtitle: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(tokens::GAP_XS)
        .child(
            div()
                .line_height(rems(1.125))
                .text_size(rems(0.8125))
                .text_color(tokens::text())
                .child(title),
        )
        .child(subtitle)
}

/// Labels and element IDs for [`day_stepper_row`].
#[derive(Clone, Copy)]
pub(super) struct DayStepper {
    pub(super) title: &'static str,
    pub(super) hint_id: &'static str,
    pub(super) hint: &'static str,
    pub(super) dec_id: &'static str,
    pub(super) inc_id: &'static str,
}

/// Labels and element IDs for [`number_stepper_row`].
#[derive(Clone, Copy)]
pub(super) struct NumberStepper {
    pub(super) title: &'static str,
    pub(super) hint_id: &'static str,
    pub(super) hint: &'static str,
    pub(super) dec_id: &'static str,
    pub(super) inc_id: &'static str,
}

/// Settings row with a numeric stepper: title and hint on the left,
/// `- value +` on the right.
pub(super) fn number_stepper_row(
    stepper: NumberStepper,
    value: String,
    can_dec: bool,
    can_inc: bool,
    divider: bool,
    cx: &mut Context<PergoApp>,
    on_step: fn(&mut PergoApp, i32, &mut Context<PergoApp>),
) -> Div {
    let dec_kind = if can_dec {
        tokens::ButtonKind::Standard
    } else {
        tokens::ButtonKind::Disabled
    };
    let inc_kind = if can_inc {
        tokens::ButtonKind::Standard
    } else {
        tokens::ButtonKind::Disabled
    };
    let NumberStepper {
        title,
        hint_id,
        hint,
        dec_id,
        inc_id,
    } = stepper;
    div()
        .h(tokens::H_ROW_TALL)
        .flex_none()
        .flex()
        .items_center()
        .gap(tokens::GAP_SM)
        .px(tokens::LIST_ROW_PAD)
        .py(tokens::GAP_SM)
        .when(divider, |s| s.border_b_1().border_color(tokens::line()))
        .child(row_text(
            title,
            truncated_text(hint_id, hint)
                .line_height(rems(1.125))
                .text_size(rems(0.75))
                .text_color(tokens::text_subtle()),
        ))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(tokens::GAP_XS)
                .child(tokens::button(dec_id, "-", dec_kind).on_click(cx.listener(
                    move |this, _, _, cx| {
                        on_step(this, -1, cx);
                    },
                )))
                .child(
                    div()
                        .w(px(56.))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .text_size(rems(0.8125))
                        .text_color(tokens::text())
                        .child(value),
                )
                .child(tokens::button(inc_id, "+", inc_kind).on_click(cx.listener(
                    move |this, _, _, cx| {
                        on_step(this, 1, cx);
                    },
                ))),
        )
}

/// Settings row with a day stepper: title and hint on the left, `- value +`
/// on the right.
pub(super) fn day_stepper_row(
    stepper: DayStepper,
    days: u32,
    max_days: u32,
    divider: bool,
    cx: &mut Context<PergoApp>,
    on_step: fn(&mut PergoApp, i32, &mut Context<PergoApp>),
) -> Div {
    let value = match days {
        0 => "Off".to_string(),
        1 => "1 day".to_string(),
        n => format!("{n} days"),
    };
    let mut row = number_stepper_row(
        NumberStepper {
            title: stepper.title,
            hint_id: stepper.hint_id,
            hint: stepper.hint,
            dec_id: stepper.dec_id,
            inc_id: stepper.inc_id,
        },
        value,
        days > 0,
        days < max_days,
        divider,
        cx,
        on_step,
    );
    row = row.text_color(tokens::text_muted());
    row
}

impl PergoApp {
    /// Open Settings on one page; the Appearance page kicks off the theme
    /// scan and re-reads the system light/dark setting.
    pub(super) fn open_settings_page(
        &mut self,
        page: SettingsPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_page = page;
        self.modal = Some(Modal::Settings);
        if page == SettingsPage::Appearance {
            themes::refresh_system_is_light();
            self.apply_effective_palette(window, cx);
            self.sync_glass_input(window, cx);
            if !self.themes_loaded && !self.themes_loading {
                self.themes_loading = true;
                workers::spawn_theme_scan(self.tx.clone());
            }
        }
        if page == SettingsPage::Uninstalled {
            self.uninstalled = pergo_core::sources::cache::load_uninstalled();
            self.uninstalled_query.clear();
            self.uninstalled_filter.update(cx, |state, cx| {
                state.set_value("", window, cx);
            });
            self.load_missing_icons();
        }
        if page == SettingsPage::Sources
            && self.supply_chain_cache.borrow().is_none()
            && !self.supply_chain_probing
        {
            self.supply_chain_probing = true;
            workers::spawn_supply_probe(self.tx.clone());
        }
        if page == SettingsPage::Updates
            && !self.app_update_checking
            && self.app_latest.is_none()
            && self.app_update_error.is_none()
        {
            self.check_for_updates(cx);
        }
        cx.notify();
    }

    /// Settings modal: sidebar navigation with General, Sources, Appearance,
    /// Updates, Uninstalled, and Help pages in one wide panel.
    pub(super) fn render_settings(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let margin = 2.0 * f32::from(tokens::MODAL_MARGIN);
        let width = (self.viewport_width - margin).clamp(620., 920.);
        // Short windows get a shorter panel; the page content scrolls.
        let height = (self.viewport_height - margin).clamp(360., 620.);
        let mut nav = div()
            .w(px(204.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(tokens::GAP_XS)
            .p(tokens::GAP_SM)
            .border_r_1()
            .border_color(tokens::line());
        for (idx, page) in SETTINGS_PAGES.iter().copied().enumerate() {
            let active = self.settings_page == page;
            nav =
                nav.child(
                    div()
                        .id(("settings-nav", idx))
                        .h(tokens::H_ROW)
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(tokens::GAP_SM)
                        .px(tokens::LIST_ROW_PAD)
                        .rounded(tokens::R_8)
                        .cursor_pointer()
                        .when(active, |s| s.bg(tokens::list_selection()))
                        .hover(move |s| {
                            s.bg(if active {
                                tokens::list_selection()
                            } else {
                                tokens::wash()
                            })
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_settings_page(page, window, cx);
                        }))
                        .child(Icon::new(page.icon()).size(px(16.)).flex_none().text_color(
                            if active {
                                tokens::text()
                            } else {
                                tokens::text_muted()
                            },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(rems(0.8125))
                                .text_color(if active {
                                    tokens::text()
                                } else {
                                    tokens::text_muted()
                                })
                                .child(page.label()),
                        ),
                );
        }
        let page = self.settings_page;
        let content = match page {
            SettingsPage::General => self.render_settings_general(cx),
            SettingsPage::Sources => self.render_settings_sources(cx),
            SettingsPage::Appearance => self.render_settings_appearance(window, cx),
            SettingsPage::Updates => self.render_settings_updates(cx),
            SettingsPage::Uninstalled => self.render_settings_uninstalled(cx),
            SettingsPage::Help => self.render_settings_help(),
        };
        div()
            .flex()
            .flex_col()
            .w(px(width))
            .h(px(height))
            .max_w_full()
            .max_h_full()
            .rounded(tokens::R_12)
            .bg(tokens::overlay())
            .border_1()
            .border_color(tokens::line())
            .shadow(tokens::elev_dialog())
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(tokens::H_CARD_HEAD)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(tokens::GAP_SM)
                    .pl(tokens::MODAL_PAD)
                    .border_b_1()
                    .border_color(tokens::line())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(tokens::GAP_SM)
                            .child(
                                div()
                                    .text_size(rems(0.8125))
                                    .text_color(tokens::text_subtle())
                                    .child("Settings"),
                            )
                            .child(
                                div()
                                    .text_size(rems(0.8125))
                                    .text_color(tokens::text_subtle())
                                    .child("/"),
                            )
                            .child(tokens::type_card_heading(div()).child(page.label())),
                    )
                    .child(
                        // Full-height corner target, flush with the panel's
                        // top and right edges (see docs/style.md).
                        div()
                            .id("settings-close")
                            .w(px(46.))
                            .h_full()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(tokens::wash_strong()))
                            .tooltip(move |window, cx| {
                                Tooltip::new("Close settings").build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }))
                            .child(
                                Icon::new(AssetIconName::X)
                                    .size(px(16.))
                                    .flex_none()
                                    .text_color(tokens::text_muted()),
                            ),
                    ),
            )
            .child(
                div().flex_1().min_h_0().flex().child(nav).child(
                    div()
                        .id("settings-content")
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .p(tokens::MODAL_PAD)
                        .child(content),
                ),
            )
    }
}
