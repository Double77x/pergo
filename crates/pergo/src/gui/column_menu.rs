//! Shared Columns popover: every column of a view in saved order, with
//! visibility toggles, a toggle-all row, and drag-to-reorder rows.

use super::PergoApp;
use crate::ui::theme;
use crate::ui::widgets::{adaptive_button, section_label};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::Icon;
use gpui_kit::component::popover::{Popover, PopoverState};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

/// One row in the Columns popover.
#[derive(Clone, Copy)]
pub(super) struct ColumnMenuEntry {
    pub(super) key: &'static str,
    pub(super) label: &'static str,
    pub(super) extra: bool,
    pub(super) visible: bool,
}

/// Trigger for the Columns popover, styled as the standard toolbar button.
pub(super) struct ColumnsTrigger {
    id: &'static str,
    show_label: bool,
    selected: bool,
    open: bool,
}

impl gpui_kit::base::Selectable for ColumnsTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl IntoElement for ColumnsTrigger {
    type Element = AnyElement;

    fn into_element(self) -> Self::Element {
        adaptive_button(
            self.id,
            AssetIconName::Columns3,
            "Columns",
            theme::ButtonKind::Quiet,
            self.show_label,
        )
        .when(self.selected || self.open, |s| s.bg(theme::wash_strong()))
        .into_any_element()
    }
}

/// Drag payload for a Columns popover row. The ghost preview follows the
/// cursor via `position`, updated by GPUI on every drag move.
#[derive(Clone)]
struct ColumnDragItem {
    key: &'static str,
    label: String,
    position: Point<Pixels>,
}

impl ColumnDragItem {
    fn at_position(mut self, position: Point<Pixels>) -> Self {
        self.position = position;
        self
    }
}

impl Render for ColumnDragItem {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .pl(self.position.x - px(110.))
            .pt(self.position.y - px(14.))
            .child(
                div()
                    .w(px(220.))
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(theme::R_8)
                    .bg(theme::overlay())
                    .border_1()
                    .border_color(theme::line_strong())
                    .shadow(theme::elev_dialog())
                    .opacity(0.9)
                    .child(
                        Icon::new(AssetIconName::GripVertical)
                            .size(px(14.))
                            .flex_none()
                            .text_color(theme::text_subtle()),
                    )
                    .child(
                        div()
                            .text_size(rems(0.8125))
                            .text_color(theme::text())
                            .child(self.label.clone()),
                    ),
            )
    }
}

/// Identifiers and keys that describe one view's Columns popover.
pub(super) struct ColumnMenuSpec {
    pub(super) popover_id: &'static str,
    pub(super) trigger_id: &'static str,
    pub(super) scope: &'static str,
    pub(super) defaults: Vec<&'static str>,
    pub(super) extras: Vec<&'static str>,
}

/// Build the shared Columns popover for one view.
pub(super) fn render_columns_popover(
    spec: ColumnMenuSpec,
    entries: Vec<ColumnMenuEntry>,
    show_label: bool,
    app: WeakEntity<PergoApp>,
) -> AnyElement {
    let ColumnMenuSpec {
        popover_id,
        trigger_id,
        scope,
        defaults,
        extras,
    } = spec;
    let selected = entries.iter().any(|e| !e.visible || e.extra);
    let all_visible = entries.iter().all(|e| e.visible);
    let column_count = entries.len();
    Popover::new(popover_id)
        .anchor(Anchor::TopRight)
        .trigger(ColumnsTrigger {
            id: trigger_id,
            show_label,
            selected,
            open: false,
        })
        .content(move |_state: &mut PopoverState, _window, cx| {
            let mut content = div()
                .flex()
                .flex_col()
                .gap(theme::GAP_XS)
                .min_w(px(232.))
                .child(div().pb(px(4.)).child(section_label("Columns")));
            let all_entity = app.clone();
            let all_defaults = defaults.clone();
            let all_extras = extras.clone();
            let show_all = !all_visible;
            content = content.child(
                div()
                    .id("col-menu-all")
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(theme::GAP_SM)
                    .py(px(4.))
                    .min_h(px(26.))
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::wash()))
                    .on_click(move |_, _, cx| {
                        let _ = all_entity.update(cx, |this, cx| {
                            this.toggle_all_columns_menu(
                                scope,
                                &all_defaults,
                                &all_extras,
                                show_all,
                                cx,
                            );
                        });
                    })
                    .child(theme::checkbox("col-menu-all-cb", all_visible))
                    .child(
                        div()
                            .text_size(rems(0.8125))
                            .text_color(theme::text())
                            .child("All columns"),
                    ),
            );
            content = content.child(div().h(px(1.)).bg(theme::divider()));
            for i in 0..column_count {
                let Some(entry) = entries.get(i).copied() else {
                    continue;
                };
                let row_entity = app.clone();
                let drag_entity = app.clone();
                let drop_entity = app.clone();
                let drop_defaults = defaults.clone();
                let drop_extras = extras.clone();
                let key = entry.key;
                let extra = entry.extra;
                let visible = entry.visible;
                let drag_over = app.upgrade().is_some_and(|entity| {
                    entity
                        .read(cx)
                        .column_drag_over
                        .is_some_and(|(idx, _)| idx == i)
                });
                content = content.child(
                    div()
                        .id(SharedString::from(format!("col-opt-{scope}-{}", entry.key)))
                        .relative()
                        .flex()
                        .items_center()
                        .gap(theme::GAP_SM)
                        .pl(theme::GAP_SM)
                        .pr(px(4.))
                        .min_h(px(26.))
                        .rounded(theme::R_8)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::wash()))
                        .on_click(move |_, _, cx| {
                            let _ = row_entity.update(cx, |this, cx| {
                                this.toggle_column_menu_item(scope, key, extra, !visible, cx);
                            });
                        })
                        .on_drag(
                            ColumnDragItem {
                                key,
                                label: entry.label.to_string(),
                                position: Point::default(),
                            },
                            |drag, position, _, cx| cx.new(|_| drag.clone().at_position(position)),
                        )
                        .on_drag_move::<ColumnDragItem>(move |e, _, cx| {
                            // on_drag_move runs on every row for each drag move,
                            // so only the row under the pointer is the target.
                            if !e.bounds.contains(&e.event.position) {
                                return;
                            }
                            // The row being dragged cannot move before itself.
                            if e.drag(cx).key == key {
                                return;
                            }
                            let _ = drag_entity.update(cx, |this, cx| {
                                this.set_column_drag_over(i, cx);
                            });
                        })
                        .on_drop(move |dragged: &ColumnDragItem, _, cx| {
                            let _ = drop_entity.update(cx, |this, cx| {
                                this.move_column_before_menu(
                                    scope,
                                    &drop_defaults,
                                    &drop_extras,
                                    dragged.key,
                                    key,
                                    cx,
                                );
                            });
                        })
                        .child(theme::checkbox(
                            SharedString::from(format!("col-cb-{scope}-{}", entry.key)),
                            visible,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(rems(0.8125))
                                .text_color(theme::text())
                                .child(entry.label),
                        )
                        .child(
                            div().flex_none().flex().items_center().cursor_move().child(
                                Icon::new(AssetIconName::GripVertical)
                                    .size(px(14.))
                                    .flex_none()
                                    .text_color(theme::text_subtle()),
                            ),
                        )
                        .when(drag_over, |row| {
                            row.child(
                                div()
                                    .absolute()
                                    .top(px(0.))
                                    .left(px(4.))
                                    .right(px(4.))
                                    .h(px(2.))
                                    .rounded(px(1.))
                                    .bg(theme::signal()),
                            )
                        }),
                );
            }
            content
        })
        .into_any_element()
}

impl PergoApp {
    /// Toggle one column in the Columns popover.
    pub(super) fn toggle_column_menu_item(
        &mut self,
        scope: &'static str,
        key: &'static str,
        extra: bool,
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        self.config.set_column_visible(scope, key, visible, extra);
        self.config.save();
        cx.notify();
    }

    /// Toggle every column on or off from the Columns popover.
    pub(super) fn toggle_all_columns_menu(
        &mut self,
        scope: &'static str,
        defaults: &[&str],
        extras: &[&str],
        visible: bool,
        cx: &mut Context<Self>,
    ) {
        self.config
            .toggle_all_columns(scope, defaults, extras, visible);
        self.config.save();
        cx.notify();
    }

    /// Move a column before `target` in the Columns popover (drag-and-drop).
    pub(super) fn move_column_before_menu(
        &mut self,
        scope: &'static str,
        defaults: &[&str],
        extras: &[&str],
        key: &'static str,
        target: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.column_drag_over = None;
        self.config
            .move_column_before(scope, defaults, extras, key, target);
        self.config.save();
        cx.notify();
    }

    /// Mark popover row `idx` as the current drop target, expiring the
    /// insertion indicator shortly after the drag stops moving over rows
    /// (drop cancelled outside the popover never fires a drop handler).
    pub(super) fn set_column_drag_over(&mut self, idx: usize, cx: &mut Context<Self>) {
        if self
            .column_drag_over
            .is_some_and(|(current, _)| current == idx)
        {
            return;
        }
        let token = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        self.column_drag_over = Some((idx, token));
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(300))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.column_drag_over == Some((idx, token)) {
                    this.column_drag_over = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}
