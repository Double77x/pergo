//! Updates list: empty states, grouped rows, and group headers.

use super::super::columns::Column;
use super::super::{PergoApp, motion};
use crate::ui::theme;
use crate::ui::widgets::source_icon_sized;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::managers;
use pergo_core::messages::Mode;
use std::collections::HashMap;

impl PergoApp {
    /// Bucket indices by source. Known managers come first in manager order;
    /// other sources follow in first-seen order. One pass over `idxs`.
    pub(in crate::gui) fn groups(&self, idxs: &[usize]) -> Vec<(String, Vec<usize>)> {
        let items = self.active();
        let mut buckets: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut order: Vec<&str> = Vec::new();
        for &i in idxs {
            let Some(pkg) = items.get(i) else { continue };
            let source = pkg.source.as_str();
            if !buckets.contains_key(source) {
                order.push(source);
            }
            buckets.entry(source).or_default().push(i);
        }
        let mut groups = Vec::with_capacity(buckets.len());
        for &name in managers::MANAGER_NAMES {
            if let Some(rows) = buckets.remove(name) {
                groups.push((name.to_string(), rows));
            }
        }
        for source in order {
            if let Some(rows) = buckets.remove(source) {
                groups.push((source.to_string(), rows));
            }
        }
        groups
    }

    pub(super) fn render_list(
        &self,
        window: &mut Window,
        idxs: &[usize],
        cols: &[Column],
        widths: &[f32],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let filtering = !self.filter_text.is_empty();
        let mut list = div()
            .id("pkg-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.updates_scroll.vertical)
            .px(px(8.))
            .py(theme::GAP_XS)
            .flex()
            .flex_col();
        if idxs.is_empty() {
            if self.mode == Mode::Scanning {
                list = list.child(crate::ui::widgets::loading_state(
                    "Scanning packages",
                    "Rows appear as each manager finishes.",
                ));
            } else {
                let state = if self.packages.is_empty() {
                    (
                        IconName::Check,
                        "Everything is up to date",
                        "No upgrades were found for the enabled managers.",
                    )
                } else {
                    (
                        IconName::ArrowUp,
                        "No matching packages",
                        "Change the filter to see more upgrades.",
                    )
                };
                list = list.child(crate::ui::widgets::empty_state(state.0, state.1, state.2));
            }
        } else if !self.updates_grouped {
            for &i in idxs {
                list = list.child(self.render_row(i, cols, widths, cx));
            }
        } else {
            for (source, rows) in self.groups(idxs) {
                let collapsed = !filtering && self.collapsed.contains(&source);
                let sample = motion::presence(
                    SharedString::from(format!("group-panel-{source}")),
                    !collapsed,
                    motion::ACCORDION,
                    window,
                    cx,
                );
                list = list.child(self.render_group_header(&source, &rows, collapsed, cx));
                let progress = if sample.should_render() {
                    sample.progress.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                if sample.should_render() && progress > 0.0 {
                    let row_pitch = f32::from(theme::H_ROW) + f32::from(theme::ROW_GAP);
                    let full_height = rows.len() as f32 * row_pitch;
                    let mut body = div()
                        .h(px(full_height * progress))
                        .flex_none()
                        .overflow_hidden()
                        .opacity(progress)
                        .flex()
                        .flex_col();
                    for i in rows {
                        body = body.child(self.render_row(i, cols, widths, cx));
                    }
                    list = list.child(body);
                }
            }
        }
        list.into_any_element()
    }

    fn render_group_header(
        &self,
        source: &str,
        rows: &[usize],
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let count = rows.len();
        let items = self.active();
        let selected = rows
            .iter()
            .filter(|&&i| items.get(i).is_some_and(|p| p.selected))
            .count();
        let state = self.selection_state(rows);
        let key = source.to_string();
        let toggle_rows = rows.to_vec();
        let chevron = if collapsed {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        let count_label = if selected > 0 {
            format!(
                "{} of {}",
                util::format_count(selected),
                util::format_count(count)
            )
        } else {
            util::format_count(count)
        };
        div()
            .id(SharedString::from(format!("group-{source}")))
            .h(theme::H_CARD_HEAD)
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .mt(theme::ROW_GAP)
            .mb(theme::ROW_GAP)
            .pl(theme::ROW_PAD_L)
            .pr(theme::ROW_PAD_R)
            .rounded(theme::R_8)
            .bg(theme::wash())
            .cursor_pointer()
            .hover(|s| s.bg(theme::wash_strong()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed.remove(&key) {
                    this.collapsed.insert(key.clone());
                }
                cx.notify();
            }))
            .child(
                theme::checkbox_state(SharedString::from(format!("group-cb-{source}")), state)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_rows(&toggle_rows);
                        cx.notify();
                    })),
            )
            .child(source_icon_sized(source, 20.0))
            .child(
                div()
                    .text_size(rems(0.8125))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text())
                    .child(source.to_string()),
            )
            .child(
                div()
                    .px(theme::GAP_XS)
                    .rounded(px(999.))
                    .bg(theme::wash_strong())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_size(rems(0.75))
                            .text_color(theme::text_muted())
                            .child(count_label),
                    ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(chevron)
                            .size(px(14.))
                            .text_color(theme::text_muted()),
                    ),
            )
    }
}
