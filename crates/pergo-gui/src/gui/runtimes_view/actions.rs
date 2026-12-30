//! Runtimes actions: install (with its picker modal), uninstall, and
//! set-default. Long-running work goes through the shared job output
//! path on a worker thread; the GUI re-scans when it finishes.

use super::super::modals::{modal_list_height, modal_panel, modal_text};
use super::super::{JobKind, Modal, PergoApp, QueuedAction, QueuedKind, workers};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{check_slot, search_box, truncated_text};
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::messages::Mode;
use pergo_core::sources::catalog::InstallCandidate;
use pergo_core::sources::runtimes::{
    MANAGER_INSTALLS, RuntimeAction, RuntimeVersion, supports_set_default,
};

impl PergoApp {
    /// Open the install-version modal for the selected tool and fetch its
    /// available versions on a background thread.
    pub(super) fn start_runtime_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.runtime_tool_state() else {
            return;
        };
        let tool = state.tool.to_string();
        self.runtime_install_query.clear();
        self.runtime_install_filter
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.runtime_available.clear();
        self.runtime_available_loading = true;
        workers::spawn_runtime_available(self.tx.clone(), tool.clone());
        self.modal = Some(Modal::RuntimeInstall(tool));
        cx.notify();
    }

    fn do_runtime_install(&mut self, cx: &mut Context<Self>) {
        let version = self.runtime_install_query.trim().to_string();
        if version.is_empty() {
            return;
        }
        let Some(state) = self.runtime_tool_state() else {
            return;
        };
        let tool = state.tool.to_string();
        let label = state.label;
        self.modal = None;
        let action_label = format!("Install {label} {version}");
        self.queue_or_run(
            QueuedAction {
                label: action_label,
                kind: QueuedKind::Runtime {
                    tool,
                    tool_label: label.to_string(),
                    action: RuntimeAction::Install(version),
                },
            },
            cx,
        );
    }

    /// Run one runtime action now (the shared queue dispatch target):
    /// streams through the job path like every other job, so Stop, the
    /// progress ticker, and queue sequencing all apply.
    pub(in crate::gui) fn start_runtime_action(
        &mut self,
        tool: String,
        tool_label: &str,
        action: RuntimeAction,
        cx: &mut Context<Self>,
    ) {
        self.prepare_job();
        self.mode = Mode::Updating;
        self.job = JobKind::Runtime;
        self.log_expanded = true;
        self.progress = (0, 1);
        let (status, heading) = match &action {
            RuntimeAction::Install(version) => (
                format!("Installing {tool_label} {version}..."),
                format!("Installing {tool_label} {version}"),
            ),
            RuntimeAction::Uninstall(specs) => {
                let joined = specs.join(", ");
                (
                    format!("Removing {tool_label} {joined}..."),
                    format!(
                        "Removing {} {tool_label} version{}",
                        specs.len(),
                        super::super::plural(specs.len(), "", "s")
                    ),
                )
            }
            RuntimeAction::SetDefault(version) => (
                format!("Setting {tool_label} default to {version}..."),
                format!("Setting {tool_label} default to {version}"),
            ),
        };
        self.status = status;
        self.push_log_run(heading);
        self.runtime_running = Some((tool.clone(), action.clone()));
        workers::spawn_runtime_action(self.tx.clone(), tool, action);
        cx.notify();
    }

    pub(super) fn start_runtime_uninstall(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_runtime_versions();
        if selected.is_empty() {
            self.push_log("Select a runtime version first.".to_string());
            cx.notify();
            return;
        }
        if selected.iter().any(|v| !v.managed) {
            self.push_log("Only runtimes managed by this tool can be removed here.".to_string());
            cx.notify();
            return;
        }
        if self.progress_active() {
            self.do_runtime_uninstall(&selected, cx);
            return;
        }
        if self.config.confirm_before_uninstall {
            self.modal = Some(Modal::RuntimeRemove(selected));
            cx.notify();
        } else {
            self.do_runtime_uninstall(&selected, cx);
        }
    }

    pub(super) fn do_runtime_uninstall(
        &mut self,
        versions: &[RuntimeVersion],
        cx: &mut Context<Self>,
    ) {
        if versions.is_empty() {
            return;
        }
        let Some(state) = self.runtime_tool_state() else {
            return;
        };
        let tool = state.tool.to_string();
        let label = state.label;
        self.modal = None;
        let specs: Vec<String> = versions.iter().map(|v| v.spec.clone()).collect();
        let action_label = if specs.len() == 1 {
            format!("Uninstall {} {}", label, specs[0])
        } else {
            format!(
                "Uninstall {} {} versions",
                label,
                pergo_core::base::util::format_count(specs.len())
            )
        };
        self.queue_or_run(
            QueuedAction {
                label: action_label,
                kind: QueuedKind::Runtime {
                    tool,
                    tool_label: label.to_string(),
                    action: RuntimeAction::Uninstall(specs),
                },
            },
            cx,
        );
    }

    /// Select exactly one version (the context-menu row), clearing the rest.
    pub(super) fn select_runtime_version_only(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(state) = self
            .runtimes
            .iter_mut()
            .find(|t| t.tool == self.runtime_tool)
        {
            for (j, version) in state.versions.iter_mut().enumerate() {
                version.selected = j == idx;
            }
        }
        cx.notify();
    }

    pub(super) fn set_default_selected_runtime(&mut self, cx: &mut Context<Self>) {
        let selected = self.selected_runtime_versions();
        if selected.len() != 1 || !selected[0].managed || selected[0].default {
            cx.notify();
            return;
        }
        let Some(state) = self.runtime_tool_state() else {
            return;
        };
        if !supports_set_default(state.tool) {
            cx.notify();
            return;
        }
        let tool = state.tool.to_string();
        let label = state.label;
        let version = selected[0].clone();
        let action_label = format!("Set {label} default to {}", version.version);
        self.queue_or_run(
            QueuedAction {
                label: action_label,
                kind: QueuedKind::Runtime {
                    tool,
                    tool_label: label.to_string(),
                    action: RuntimeAction::SetDefault(version.spec),
                },
            },
            cx,
        );
    }

    /// Picker modal: a version filter box over the manager's available
    /// versions (preset channel shortcuts first for fnm), one click fills
    /// the box, Install runs it through the job queue.
    pub(in crate::gui) fn render_runtime_install_modal(
        &self,
        tool: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let label = self
            .runtimes
            .iter()
            .find(|s| s.tool == tool)
            .map_or("runtime", |s| s.label);
        let query = self.runtime_install_query.trim().to_lowercase();
        // Filtered sections in source order (Suggested/LTS/Stable/
        // Pre-release, Python series, Channels), each capped so the
        // modal stays light even with fnm's full remote list behind it.
        let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for section in &self.runtime_available {
            let items: Vec<(String, String)> = section
                .items
                .iter()
                .filter(|v| {
                    query.is_empty()
                        || super::super::table::contains_ci(&v.spec, &query)
                        || super::super::table::contains_ci(&v.label, &query)
                })
                .map(|v| (v.spec.clone(), v.label.clone()))
                .collect();
            if !items.is_empty() {
                groups.push((section.title.clone(), items));
            }
        }
        let mut list = div()
            .id("runtime-install-list")
            .h(modal_list_height(self.viewport_height, 280.0))
            .flex_none()
            .flex()
            .flex_col()
            .overflow_y_scrollbar()
            .rounded(theme::R_8)
            .border_1()
            .border_color(theme::line());
        if self.runtime_available_loading && self.runtime_available.is_empty() {
            list = list.child(
                div()
                    .px(theme::CARD_PAD)
                    .py(theme::GAP_MD)
                    .text_size(rems(0.8125))
                    .text_color(theme::text_subtle())
                    .child("Loading available versions…"),
            );
        } else if groups.is_empty() {
            list = list.child(
                div()
                    .px(theme::CARD_PAD)
                    .py(theme::GAP_MD)
                    .text_size(rems(0.8125))
                    .text_color(theme::text_subtle())
                    .child("No versions match. Type a version name to install it anyway."),
            );
        }
        let chosen = self.runtime_install_query.trim().to_string();
        // Cap rows per section, not across the whole list: a global cap
        // lets the first section (LTS history) starve every later one.
        // Typing a filter narrows within sections, which is how specific
        // older versions are reached.
        let mut rendered = 0usize;
        for (title, items) in &groups {
            let cap = match title.as_str() {
                "Suggested" => usize::MAX,
                "Stable" => 40,
                "LTS" | "Pre-release" => 20,
                _ => 25,
            };
            list = list.child(
                div()
                    .flex_none()
                    .px(theme::LIST_ROW_PAD)
                    .py(theme::GAP_XS)
                    .text_size(rems(0.75))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_subtle())
                    .child(title.clone()),
            );
            for (spec, text) in items.iter().take(cap) {
                let idx = rendered;
                rendered += 1;
                let picked = spec.clone();
                list = list.child(
                    div()
                        .id(("rt-avail", idx))
                        .h(theme::H_ROW)
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(theme::GAP_SM)
                        .px(theme::LIST_ROW_PAD)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::wash()))
                        .on_click(cx.listener({
                            let picked = picked.clone();
                            move |this, _, window, cx| {
                                this.runtime_install_query.clone_from(&picked);
                                this.runtime_install_filter.update(cx, |state, cx| {
                                    state.set_value(picked.clone(), window, cx);
                                });
                                cx.notify();
                            }
                        }))
                        .child(
                            truncated_text(("rt-avail-label", idx), text.clone())
                                .flex_1()
                                .text_size(rems(0.8125))
                                .text_color(theme::text()),
                        )
                        .child(crate::ui::widgets::check_slot(spec == &chosen)),
                );
            }
        }
        let install_kind = if chosen.is_empty() {
            ButtonKind::Disabled
        } else {
            ButtonKind::Primary
        };
        let install_label = if self.progress_active() {
            "Queue install"
        } else {
            "Install"
        };
        modal_panel("Install runtime version")
            .child(modal_text(format!(
                "Install a new {label} version. Pick from the list or type a version name."
            )))
            .child(search_box(
                &self.runtime_install_filter,
                !self.runtime_install_query.is_empty(),
            ))
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("rt-install-cancel", "Cancel", ButtonKind::Standard)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        theme::button("rt-install-ok", install_label, install_kind).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.do_runtime_install(cx);
                            }),
                        ),
                    ),
            )
    }

    pub(in crate::gui) fn render_runtime_remove_confirm(
        list: &[RuntimeVersion],
        cx: &mut Context<Self>,
    ) -> Div {
        let count = list.len();
        let body = if count == 1 {
            format!(
                "Remove {}? Projects using it will need another version.",
                list[0].version
            )
        } else {
            format!(
                "Remove {} runtime versions? Projects using them will need another version.",
                pergo_core::base::util::format_count(count)
            )
        };
        let entries = list.to_vec();
        modal_panel("Remove runtimes")
            .child(modal_text(body))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        theme::button("rt-remove-cancel", "Cancel", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::button("rt-remove-ok", "Remove", ButtonKind::Danger).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.do_runtime_uninstall(&entries, cx);
                            }),
                        ),
                    ),
            )
    }

    /// Picker for trusted runtime managers that are not installed yet.
    /// Installing runs through winget via the shared install queue (with
    /// its confirmation), after which the manager appears in the
    /// Runtimes sidebar without a restart.
    pub(in crate::gui) fn render_runtime_managers_modal(&self, cx: &mut Context<Self>) -> Div {
        let mut rows = Vec::new();
        for (idx, mgr) in MANAGER_INSTALLS.iter().enumerate() {
            let detected = self.runtimes.iter().find(|t| t.tool == mgr.tool);
            // Top-aligned rows: the icon and the status sit on the label
            // line, and the blurb wraps to as many lines as it needs
            // (the row grows with it) instead of truncating mid-word.
            let mut row = div()
                .min_h(theme::H_ROW_TALL)
                .flex_none()
                .flex()
                .items_start()
                .gap(theme::GAP_SM)
                .px(theme::LIST_ROW_PAD)
                .py(theme::GAP_SM)
                .when(idx + 1 < MANAGER_INSTALLS.len(), |s| {
                    s.border_b_1().border_color(theme::line())
                })
                .child(
                    div()
                        .w(px(24.))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .pt(px(2.))
                        .child(super::sidebar::runtime_icon(mgr.tool, 16.0)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(theme::GAP_XS)
                        .child(
                            div()
                                .line_height(rems(1.125))
                                .text_size(rems(0.8125))
                                .text_color(theme::text())
                                .child(mgr.label),
                        )
                        .child(
                            div()
                                .text_size(rems(0.75))
                                .text_color(theme::text_subtle())
                                .child(mgr.blurb),
                        ),
                );
            row = if let Some(state) = detected {
                row.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(theme::GAP_XS)
                        .child(check_slot(true))
                        .child(
                            div()
                                .text_size(rems(0.75))
                                .text_color(theme::text_subtle())
                                .child(format!("Installed {}", state.program_version)),
                        ),
                )
            } else {
                let candidate = InstallCandidate {
                    name: mgr.label.to_string(),
                    id: mgr.winget_id.to_string(),
                    source: "winget".to_string(),
                    ..Default::default()
                };
                row.child(
                    theme::button(("rt-mgr-install", idx), "Install", ButtonKind::Standard)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.modal = None;
                            this.request_install(candidate.clone(), cx);
                        })),
                )
            };
            rows.push(row.into_any_element());
        }
        modal_panel("Install runtime managers")
            .child(modal_text(
                "Trusted runtime managers, installed through winget. Once installed they appear in the Runtimes sidebar, ready to manage global runtime installs.",
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .rounded(theme::R_8)
                    .border_1()
                    .border_color(theme::line())
                    .overflow_hidden()
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(
                        theme::button("rt-mgr-close", "Close", ButtonKind::Standard).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.modal = None;
                                cx.notify();
                            }),
                        ),
                    ),
            )
    }
}
