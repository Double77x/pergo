//! Updates tab: list card, toolbar, grouped rows, and shared job cells.

use super::PergoApp;
use super::table::{table_head_scroll_area, table_scroll_area};
use crate::ui::theme;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

mod list;
mod row;
mod toolbar;

impl PergoApp {
    pub(super) fn render_updates_card(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let idxs = self.filtered_indices();
        let cols = self.visible_columns();
        let widths = self.fitted_column_widths(&cols);
        let table_width = Self::updates_table_width(&cols, &widths);
        let header = self.render_table_header(&idxs, &cols, &widths, cx);
        let list = self.render_list(window, &idxs, &cols, &widths, cx);
        let card = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(theme::R_CARD)
            .bg(theme::card())
            .border_1()
            .border_color(theme::card_border())
            .overflow_hidden()
            .child(self.render_toolbar(&idxs, cx));
        if idxs.is_empty() {
            card.child(table_head_scroll_area(
                "updates-table-head",
                &self.updates_scroll,
                header,
            ))
            .child(list)
        } else {
            card.child(table_scroll_area(
                "table-scroll",
                &self.updates_scroll,
                div()
                    .w(px(table_width))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(list),
            ))
        }
    }
}
