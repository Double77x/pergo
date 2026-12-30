//! Font picker modal, opened from Settings.

use super::modals::modal_list_height;
use super::{Modal, PergoApp};
use crate::ui::fonts;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{check_slot, truncated_text};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

impl PergoApp {
    /// Display name of the selected font, or the built-in default.
    pub(super) fn current_font(&self) -> String {
        self.config
            .font_family
            .clone()
            .unwrap_or_else(|| theme::DEFAULT_FONT.to_string())
    }

    /// Open the font picker with a fresh system font list.
    pub(super) fn open_fonts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fonts.is_empty() {
            self.fonts = fonts::system_fonts();
        }
        self.font_query.clear();
        self.font_filter.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        self.modal = Some(Modal::Fonts);
        cx.notify();
    }

    pub(super) fn render_fonts(&self, cx: &mut Context<Self>) -> Div {
        let current = self.config.font_family.clone();
        let query = self.font_query.trim().to_ascii_lowercase();
        let mut list = div()
            .id("font-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .py(theme::LIST_INSET);
        let default_active = current.is_none();
        list = list.child(
            div()
                .id("font-default")
                .h(theme::H_ROW)
                .flex_none()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .mx(theme::LIST_INSET)
                .px(theme::LIST_ROW_PAD)
                .rounded(theme::R_8)
                .cursor_pointer()
                .when(default_active, |s| s.bg(theme::list_selection()))
                .hover(|s| {
                    s.bg(if default_active {
                        theme::list_selection()
                    } else {
                        theme::wash()
                    })
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.config.font_family = None;
                    this.config.save();
                    theme::set_font(cx, None);
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(if default_active {
                            theme::text()
                        } else {
                            theme::text_muted()
                        })
                        .child("Default"),
                )
                .child(
                    truncated_text("font-default-label", theme::DEFAULT_FONT)
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(theme::text_subtle()),
                )
                .child(check_slot(default_active)),
        );
        let mut rows = 0usize;
        for (idx, name) in self.fonts.iter().enumerate() {
            if !query.is_empty() && !name.to_ascii_lowercase().contains(&query) {
                continue;
            }
            rows += 1;
            let active = current.as_deref() == Some(name.as_str());
            let font = name.clone();
            let label = name.clone();
            let family = SharedString::from(name.clone());
            list = list.child(
                div()
                    .id(("font", idx))
                    .h(theme::H_ROW)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .mx(theme::LIST_INSET)
                    .px(theme::LIST_ROW_PAD)
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .when(active, |s| s.bg(theme::list_selection()))
                    .hover(|s| {
                        s.bg(if active {
                            theme::list_selection()
                        } else {
                            theme::wash()
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.config.font_family = Some(font.clone());
                        this.config.save();
                        theme::set_font(cx, Some(font.as_str()));
                        cx.notify();
                    }))
                    .child(
                        truncated_text(("font-label", idx), label)
                            .flex_1()
                            .font_family(family)
                            .text_size(px(13.))
                            .text_color(theme::text()),
                    )
                    .child(check_slot(active)),
            );
        }
        if rows == 0 {
            list = list.child(
                div()
                    .px(theme::CARD_PAD)
                    .py(theme::GAP_MD)
                    .text_size(px(13.))
                    .text_color(theme::text_subtle())
                    .child("No fonts match."),
            );
        }
        let search_box = div()
            .h(theme::H_CTL)
            .w_full()
            .flex_none()
            .px(theme::GAP_MD)
            .flex()
            .items_center()
            .rounded(theme::R_8)
            .bg(theme::wash())
            .border_1()
            .border_color(theme::line())
            .child(
                Input::new(&self.font_filter)
                    .appearance(false)
                    .bordered(false)
                    .h_full()
                    .px(px(0.))
                    .cleanable(true)
                    .text_size(px(13.)),
            );
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_MD)
            .w(theme::MODAL_W)
            .max_w_full()
            .max_h_full()
            .p(theme::MODAL_PAD)
            .rounded(theme::R_12)
            .bg(theme::overlay())
            .border_1()
            .border_color(theme::line())
            .shadow(theme::elev_dialog())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(theme::type_title(div()).child("Font"))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme::text_muted())
                    .child("Pick a font. Each row previews it."),
            )
            .child(search_box)
            .child(
                div()
                    // Panel padding, gaps, title, text, search box and
                    // footer take about 192 px around the list.
                    .h(modal_list_height(self.viewport_height, 192.0))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .rounded(theme::R_8)
                    .border_1()
                    .border_color(theme::line())
                    .child(list),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("fonts-back", "Back", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.open_settings_page(
                                    super::settings::SettingsPage::Appearance,
                                    window,
                                    cx,
                                );
                            }),
                        ),
                    )
                    .child(
                        theme::button("fonts-done", "Done", ButtonKind::Primary).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    ),
            )
    }
}
