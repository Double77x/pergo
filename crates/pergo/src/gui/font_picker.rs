//! Font picker accordion for the Appearance settings page: the Font row
//! expands to reveal the search box and the font list inline, instead of
//! opening a separate modal over Settings.

use super::PergoApp;
use crate::ui::theme;
use crate::ui::widgets::{check_slot, search_box, truncated_text};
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

    /// Expand or collapse the font picker, loading the system font list
    /// the first time it opens.
    pub(super) fn toggle_font_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.font_expanded = !self.font_expanded;
        if self.font_expanded {
            if self.fonts.is_empty() && !self.fonts_loading {
                self.fonts_loading = true;
                super::workers::spawn_font_scan(self.tx.clone());
            }
            self.font_query.clear();
            self.font_filter.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn render_font_picker(&self, cx: &mut Context<Self>) -> Div {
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
                        .text_size(rems(0.8125))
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
                        .text_size(rems(0.75))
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
                            .text_size(rems(0.8125))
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
                    .text_size(rems(0.8125))
                    .text_color(theme::text_subtle())
                    .child(if self.fonts_loading {
                        "Loading fonts…"
                    } else {
                        "No fonts match."
                    }),
            );
        }
        let search_box = search_box(&self.font_filter, !self.font_query.is_empty());
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_MD)
            .child(
                div()
                    .text_size(rems(0.75))
                    .text_color(theme::text_muted())
                    .child("Pick a font. Each row previews it."),
            )
            .child(search_box)
            .child(
                div()
                    .h(theme::MODAL_LIST_H)
                    .flex_none()
                    .flex()
                    .flex_col()
                    .rounded(theme::R_8)
                    .border_1()
                    .border_color(theme::line())
                    .bg(theme::card())
                    .child(list),
            )
    }
}
