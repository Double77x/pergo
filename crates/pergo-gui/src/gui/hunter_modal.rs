//! Hunter mode modal: pick an open window to find and act on its program.

use super::modals::{modal_list_height, modal_panel, modal_text};
use super::{Modal, PergoApp};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{check_slot, truncated_text};
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::model::{InstalledProgram, WindowInfo};
use pergo_core::system::hunter;

impl PergoApp {
    /// List visible windows and open the Hunter mode modal.
    pub(super) fn open_hunter(&mut self) {
        self.hunter.windows = hunter::list_windows();
        self.hunter.selected = None;
        self.modal = Some(Modal::Hunter);
    }

    fn hunter_selected_window(&self) -> Option<WindowInfo> {
        self.hunter
            .selected
            .and_then(|i| self.hunter.windows.get(i).cloned())
    }

    fn hunter_end_task(&mut self) {
        let Some(window) = self.hunter_selected_window() else {
            return;
        };
        match hunter::kill_process(window.pid) {
            Ok(()) => self.push_log(format!("Ended process {} ({}).", window.title, window.pid)),
            Err(e) => self.log_error(e),
        }
        self.hunter.windows = hunter::list_windows();
        self.hunter.selected = None;
    }

    fn hunter_open_location(&mut self) {
        let Some(window) = self.hunter_selected_window() else {
            return;
        };
        if let Err(e) = hunter::open_window_location(&window.exe) {
            self.log_error(e);
        }
    }

    fn hunter_uninstall(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.hunter_selected_window() else {
            return;
        };
        let programs: Vec<InstalledProgram> = self
            .installed
            .iter()
            .map(pergo_core::base::model::InstalledItem::to_program)
            .collect();
        let Some(index) = hunter::matching_program(&target.exe, &programs) else {
            self.push_log(format!(
                "No installed item matches {}. Use Scan leftovers instead.",
                target.exe
            ));
            cx.notify();
            return;
        };
        let Some(item) = self.installed.get(index).cloned() else {
            return;
        };
        for p in &mut self.installed {
            p.selected = false;
        }
        if let Some(row) = self.installed.get_mut(index) {
            row.selected = true;
        }
        self.modal = None;
        self.tab = super::Tab::Installed;
        self.leftovers_open = false;
        self.source_filter = None;
        self.filter_text.clear();
        self.filter
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.push_log(format!("Hunter mode selected: {}", item.name));
        self.request_uninstall_installed(vec![item], cx);
    }

    pub(super) fn render_hunter(&self, cx: &mut Context<Self>) -> Div {
        let selected = self.hunter.selected.is_some();
        let mut list = div()
            .id("hunter-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .py(theme::LIST_INSET);
        if self.hunter.windows.is_empty() {
            list = list.child(
                div()
                    .px(theme::LIST_ROW_PAD)
                    .py(theme::GAP_MD)
                    .text_size(rems(0.8125))
                    .text_color(theme::text_subtle())
                    .child("No visible windows found."),
            );
        }
        for (idx, window) in self.hunter.windows.iter().enumerate() {
            let active = self.hunter.selected == Some(idx);
            list = list.child(
                div()
                    .id(("hunter-row", idx))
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
                    .hover(move |s| {
                        s.bg(if active {
                            theme::list_selection()
                        } else {
                            theme::wash()
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.hunter.selected = Some(idx);
                        cx.notify();
                    }))
                    .child(
                        truncated_text(("hunter-title", idx), window.title.clone())
                            .flex_1()
                            .text_size(rems(0.8125))
                            .text_color(theme::text()),
                    )
                    .child(
                        truncated_text(("hunter-pid", idx), format!("pid {}", window.pid))
                            .w(px(64.))
                            .flex_none()
                            .text_size(rems(0.75))
                            .text_color(theme::text_subtle()),
                    )
                    .child(check_slot(active)),
            );
        }
        let detail = self
            .hunter_selected_window()
            .map_or_else(String::new, |w| w.exe);
        let panel_cap =
            (self.viewport_height - 2.0 * f32::from(theme::MODAL_MARGIN)).clamp(280.0, 660.0);
        let mut panel = modal_panel("Hunter mode")
            .max_h(px(panel_cap))
            .child(modal_text(
            "Pick an open window to find its program. End a stuck process or uninstall the app.",
        ));
        if !detail.is_empty() {
            panel = panel.child(
                truncated_text("hunter-exe", detail)
                    .text_size(rems(0.75))
                    .font_family("Cascadia Mono")
                    .text_color(theme::text_subtle()),
            );
        }
        let action_kind = |enabled: bool, kind: ButtonKind| {
            if enabled { kind } else { ButtonKind::Disabled }
        };
        panel
            .child(
                div()
                    // Panel padding, gaps, title, text, the executable
                    // line and the footer take about 192 px.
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
                        theme::button("hunter-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme::GAP_SM)
                            .child(
                                theme::button(
                                    "hunter-open",
                                    "Open location",
                                    action_kind(selected, ButtonKind::Standard),
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if this.hunter.selected.is_some() {
                                            this.hunter_open_location();
                                            cx.notify();
                                        }
                                    },
                                )),
                            )
                            .child(
                                theme::button(
                                    "hunter-end",
                                    "End task",
                                    action_kind(selected, ButtonKind::Danger),
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if this.hunter.selected.is_some() {
                                            this.hunter_end_task();
                                            cx.notify();
                                        }
                                    },
                                )),
                            )
                            .child(
                                theme::button(
                                    "hunter-uninstall",
                                    "Uninstall app",
                                    action_kind(selected, ButtonKind::Primary),
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        if this.hunter.selected.is_some() {
                                            this.hunter_uninstall(window, cx);
                                        }
                                    },
                                )),
                            ),
                    ),
            )
    }
}
