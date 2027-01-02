//! Autorun tab toolbar, table card, and row rendering.

use super::super::table::{
    Column, GroupedRow, source_group_header, table_cells, table_head_scroll_area, table_row,
    table_virtual_scroll_area, virtual_grouped_body, virtual_table_body,
};
use super::super::{PergoApp, workers};
use super::non_empty;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{
    adaptive_button, app_icon, group_segment_end, group_segment_start, selected_pill,
    toolbar_group, truncated_text,
};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::model::{AutorunEntry, AutorunKind};
use pergo_core::base::util;
use pergo_core::system::autorun;
use std::rc::Rc;

impl PergoApp {
    pub(in crate::gui) fn render_autorun_card(&self, cx: &mut Context<Self>) -> Div {
        let cols = self.autorun_columns();
        let scope = self.autorun_scope();
        let widths = self.fitted_widths(&cols, scope);
        let table_width = self.table_width_for(&cols, &widths);
        let idxs = self.autorun_indices();
        let list_empty = idxs.is_empty();
        let state = self.autorun_selection_state(&idxs);
        let selected_count = idxs
            .iter()
            .filter(|&&i| self.autorun.get(i).is_some_and(|e| e.selected))
            .count();
        let toggleable: Vec<&AutorunEntry> = idxs
            .iter()
            .filter_map(|&i| self.autorun.get(i))
            .filter(|e| {
                e.selected && matches!(e.kind, AutorunKind::Service | AutorunKind::ScheduledTask)
            })
            .collect();
        let all_disabled = !toggleable.is_empty()
            && toggleable.iter().all(|e| match e.kind {
                AutorunKind::Service => e.start == Some(4),
                AutorunKind::ScheduledTask => !e.enabled,
                _ => false,
            });
        let has_service = toggleable.iter().any(|e| e.kind == AutorunKind::Service);
        let has_task = toggleable
            .iter()
            .any(|e| e.kind == AutorunKind::ScheduledTask);
        let toggle_noun = match (has_service, has_task) {
            (true, true) => "items",
            (_, true) => "task",
            _ => "service",
        };
        let (toggle_icon, toggle_label) = if all_disabled {
            (
                AssetIconName::Power,
                match toggle_noun {
                    "task" => "Enable task",
                    "service" => "Enable service",
                    _ => "Enable",
                },
            )
        } else {
            (
                AssetIconName::PowerOff,
                match toggle_noun {
                    "task" => "Disable task",
                    "service" => "Disable service",
                    _ => "Disable",
                },
            )
        };
        let removable_count = idxs
            .iter()
            .filter_map(|&i| self.autorun.get(i))
            .filter(|e| e.selected && !autorun::is_system_task(e))
            .count();
        let busy = self.progress_active();
        let title = if self.is_services_view() {
            "Services"
        } else if self.is_tasks_view() {
            "Scheduled tasks"
        } else {
            "Autorun"
        };
        let compact = self.toolbar_compact(1080.0);
        // Header actions ride in one badge group, like the view tools.
        let mut actions: Vec<AnyElement> = Vec::new();
        let services_view = self.is_services_view();
        if services_view {
            actions.push(
                group_segment_start(
                    adaptive_button(
                        "auto-services",
                        AssetIconName::Cog,
                        "Open Services",
                        ButtonKind::JoinedStandard,
                        !compact,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        workers::spawn_shell_open(
                            this.tx.clone(),
                            "Windows Services".to_string(),
                            "services.msc".to_string(),
                            String::new(),
                        );
                        cx.notify();
                    })),
                )
                .into_any_element(),
            );
        }
        let tasks_view = self.is_tasks_view();
        if tasks_view {
            actions.push(
                group_segment_start(
                    adaptive_button(
                        "auto-task-scheduler",
                        AssetIconName::Clock,
                        "Open Task Scheduler",
                        ButtonKind::JoinedStandard,
                        !compact,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        workers::spawn_shell_open(
                            this.tx.clone(),
                            "Task Scheduler".to_string(),
                            "taskschd.msc".to_string(),
                            String::new(),
                        );
                        cx.notify();
                    })),
                )
                .into_any_element(),
            );
        }
        let run_button = adaptive_button(
            "auto-run",
            if busy {
                AssetIconName::ListPlus
            } else {
                AssetIconName::Play
            },
            if busy { "Queue run" } else { "Run" },
            if selected_count == 0 {
                ButtonKind::JoinedDisabled
            } else {
                ButtonKind::JoinedStandard
            },
            !compact,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.run_selected_autorun(cx);
        }));
        // Run leads the group unless an opener button took the first segment.
        let run_button = if services_view || tasks_view {
            run_button
        } else {
            group_segment_start(run_button)
        };
        actions.push(run_button.into_any_element());
        actions.push(
            adaptive_button(
                "auto-toggle",
                if busy {
                    AssetIconName::ListPlus
                } else {
                    toggle_icon
                },
                if busy {
                    if all_disabled {
                        "Queue enable"
                    } else {
                        "Queue disable"
                    }
                } else {
                    toggle_label
                },
                if toggleable.is_empty() {
                    ButtonKind::JoinedDisabled
                } else {
                    ButtonKind::JoinedStandard
                },
                !compact,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_selected_autorun(cx);
            }))
            .into_any_element(),
        );
        actions.push(
            adaptive_button(
                "auto-open",
                AssetIconName::FolderOpen,
                "Open folder",
                if selected_count == 1 {
                    ButtonKind::JoinedStandard
                } else {
                    ButtonKind::JoinedDisabled
                },
                !compact,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if this.selected_autorun().len() == 1 {
                    this.open_selected_autorun_folder();
                    cx.notify();
                }
            }))
            .into_any_element(),
        );
        actions.push(
            group_segment_end(
                adaptive_button(
                    "auto-remove",
                    if busy {
                        AssetIconName::ListPlus
                    } else {
                        AssetIconName::Trash
                    },
                    if busy { "Queue remove" } else { "Remove" },
                    if removable_count == 0 {
                        ButtonKind::JoinedDisabled
                    } else if busy {
                        ButtonKind::JoinedStandard
                    } else {
                        ButtonKind::JoinedDanger
                    },
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.start_autorun_remove(cx);
                })),
            )
            .into_any_element(),
        );
        let toolbar = div()
            .h(theme::H_CARD_HEAD)
            .flex_none()
            .flex()
            .items_center()
            .gap(if compact {
                theme::GAP_SM
            } else {
                theme::GAP_MD
            })
            .px(theme::CARD_PAD)
            .border_b_1()
            .border_color(theme::divider())
            .child(theme::type_card_heading(div()).flex_none().child(title))
            .child(self.filter_box_min(if compact { 64.0 } else { 120.0 }))
            .child(selected_pill(
                format!("{} selected", util::format_count(selected_count)),
                selected_count > 0,
            ))
            .child(toolbar_group(actions))
            .child(toolbar_group(vec![
                adaptive_button(
                    "auto-group-toggle",
                    if self.autorun_grouped {
                        AssetIconName::Ungroup
                    } else {
                        AssetIconName::Group
                    },
                    if self.autorun_grouped {
                        "Ungroup"
                    } else {
                        "Group"
                    },
                    ButtonKind::Quiet,
                    !compact,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.autorun_grouped = !this.autorun_grouped;
                    cx.notify();
                }))
                .into_any_element(),
                self.render_table_columns_button(
                    self.autorun_defaults(),
                    self.autorun_extras(),
                    scope,
                    compact,
                    cx,
                ),
            ]));
        let header = self.render_columns_header(&cols, scope, state, cx);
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
            .child(toolbar);
        if list_empty {
            let empty_list = div()
                .id("auto-list")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.autorun_scroll.vertical)
                .px(px(8.))
                .py(theme::GAP_XS)
                .flex()
                .flex_col();
            let empty_list = if !self.autorun_loaded {
                empty_list.child(crate::ui::widgets::loading_state(
                    "Loading autorun items",
                    "Startup entries, files, and services are listed here.",
                ))
            } else if self.autorun.is_empty() {
                empty_list.child(crate::ui::widgets::empty_state(
                    AssetIconName::Rocket,
                    "No autorun items found",
                    "No startup entries, files, services, or scheduled tasks were detected.",
                ))
            } else {
                empty_list.child(crate::ui::widgets::empty_state(
                    IconName::Search,
                    "No matching items",
                    "Change the filter to see more autorun items.",
                ))
            };
            card.child(table_head_scroll_area(
                "autorun-table-head",
                &self.autorun_scroll,
                header,
            ))
            .child(empty_list)
        } else {
            let row_width = (table_width - 16.0).max(0.0);
            let cols = Rc::new(cols);
            let widths = Rc::new(widths);
            let body = if self.autorun_grouped {
                let grouped = self.grouped_autorun_rows(&idxs);
                virtual_grouped_body(
                    cx,
                    "autorun-rows",
                    &self.autorun_scroll,
                    row_width,
                    grouped,
                    move |app, i, cx| app.render_autorun_row(i, &cols, &widths, cx),
                    |app, row, cx| {
                        let GroupedRow::Header { source, indices } = row else {
                            return Empty.into_any_element();
                        };
                        let label = source.strip_prefix("autorun:").unwrap_or(source);
                        let icon = match label {
                            "Startup file" => AssetIconName::FolderOpen,
                            "Service" => AssetIconName::Cog,
                            "Scheduled task" => AssetIconName::Clock,
                            "Run once" => AssetIconName::FileText,
                            _ => AssetIconName::Boxes,
                        };
                        let selected = indices
                            .iter()
                            .filter(|&&i| app.autorun.get(i).is_some_and(|e| e.selected))
                            .count();
                        let count_label = if selected > 0 {
                            format!(
                                "{} of {}",
                                util::format_count(selected),
                                util::format_count(indices.len())
                            )
                        } else {
                            util::format_count(indices.len())
                        };
                        let check = app.autorun_selection_state(indices);
                        let collapse_key = source.clone();
                        let select_indices = indices.clone();
                        source_group_header(
                            source,
                            label,
                            Icon::new(icon)
                                .size(px(20.))
                                .flex_none()
                                .text_color(theme::text_subtle())
                                .into_any_element(),
                            count_label,
                            app.collapsed.contains(source),
                            Some(check),
                            move |this, cx| {
                                this.toggle_group_collapsed(&collapse_key);
                                cx.notify();
                            },
                            move |this, cx| {
                                let all = select_indices
                                    .iter()
                                    .all(|&i| this.autorun.get(i).is_some_and(|e| e.selected));
                                for &i in &select_indices {
                                    if let Some(e) = this.autorun.get_mut(i) {
                                        e.selected = !all;
                                    }
                                }
                                cx.notify();
                            },
                            cx,
                        )
                        .into_any_element()
                    },
                )
            } else {
                virtual_table_body(
                    cx,
                    "autorun-rows",
                    &self.autorun_scroll,
                    row_width,
                    idxs,
                    move |app, i, cx| app.render_autorun_row(i, &cols, &widths, cx),
                )
            };
            card.child(table_virtual_scroll_area(
                "autorun-table-scroll",
                &self.autorun_scroll,
                div()
                    .w(px(table_width))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(body),
            ))
        }
    }

    fn render_autorun_row(
        &self,
        i: usize,
        cols: &[Column],
        widths: &[f32],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(e) = self.autorun.get(i) else {
            return Empty.into_any_element();
        };
        let selected = e.selected;
        let icon_key = format!("auto|{}", e.id);
        let icon = self.icons.get(&icon_key);
        table_row(("auto-row", i), selected)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(e) = this.autorun.get_mut(i) {
                    e.selected = !e.selected;
                }
                cx.notify();
            }))
            .child(table_cells(
                ("auto-cb", i),
                selected,
                cols,
                widths,
                |col, _| match col {
                    Column::Name => div()
                        .flex()
                        .items_center()
                        .gap(theme::GAP_SM)
                        .w_full()
                        .min_w_0()
                        .child(app_icon(icon))
                        .child(
                            truncated_text(("auto-name", i), e.name.clone())
                                .flex_1()
                                .text_size(rems(0.8125))
                                .text_color(theme::text()),
                        )
                        .into_any_element(),
                    Column::Command => truncated_text(("auto-cmd", i), e.command.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Type => truncated_text(("auto-type", i), e.kind.label().to_string())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Description => {
                        truncated_text(("auto-desc", i), non_empty(&e.description))
                            .text_size(rems(0.8125))
                            .text_color(theme::text_muted())
                            .into_any_element()
                    }
                    Column::Publisher => truncated_text(("auto-pub", i), non_empty(&e.publisher))
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Status => truncated_text(("auto-status", i), non_empty(&e.status))
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .into_any_element(),
                    Column::Account => truncated_text(("auto-account", i), non_empty(&e.account))
                        .text_size(rems(0.8125))
                        .text_color(theme::text_subtle())
                        .into_any_element(),
                    Column::Location => truncated_text(("auto-loc", i), e.location.clone())
                        .text_size(rems(0.75))
                        .text_color(theme::text_subtle())
                        .into_any_element(),
                    Column::Scope => truncated_text(("auto-user", i), e.user.clone())
                        .text_size(rems(0.8125))
                        .text_color(theme::text_subtle())
                        .into_any_element(),
                    Column::Start => truncated_text(
                        ("auto-start", i),
                        if e.kind == AutorunKind::ScheduledTask && !e.trigger.is_empty() {
                            e.trigger.clone()
                        } else {
                            e.start_label()
                        },
                    )
                    .text_size(rems(0.8125))
                    .text_color(theme::text_muted())
                    .into_any_element(),
                    _ => Empty.into_any_element(),
                },
            ))
            .into_any_element()
    }
}
