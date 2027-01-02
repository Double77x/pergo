//! Tools tab views: sidebar, Windows tools, and Broken entries.

use super::super::{PergoApp, SystemDoctorSection, ToolPage};
use super::{card, toolbar};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{
    adaptive_button, group_segment_end, group_segment_start, queue_badge_slot, rail_row,
    toolbar_group, truncated_text,
};
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::base::util;
use pergo_core::cleanup::cleaner::CleanKind;
use pergo_core::system::tools::{self, TOOLS};

impl PergoApp {
    fn tool_sidebar_row(
        &self,
        page: ToolPage,
        icon: AssetIconName,
        count: String,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.tool_page == page;
        if rail {
            return rail_row(
                SharedString::from(format!("side-{}", page.key())),
                format!("{} · {}", page.label(), count),
                active,
                Icon::new(icon)
                    .size(px(14.))
                    .flex_none()
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::text_subtle()
                    })
                    .into_any_element(),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.ensure_tool_page(page);
                cx.notify();
            }));
        }
        div()
            .id(SharedString::from(format!("side-{}", page.key())))
            .h(px(30.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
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
                this.ensure_tool_page(page);
                cx.notify();
            }))
            .child(
                Icon::new(icon)
                    .size(px(14.))
                    .flex_none()
                    .text_color(if active {
                        theme::text()
                    } else {
                        theme::text_subtle()
                    }),
            )
            .child(
                truncated_text(
                    SharedString::from(format!("tool-side-label-{}", page.key())),
                    page.label(),
                )
                .flex_1()
                .text_size(rems(0.8125))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active {
                    theme::text()
                } else {
                    theme::text_muted()
                }),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(rems(0.75))
                    .text_color(theme::text_subtle())
                    .child(count),
            )
    }

    pub(in crate::gui) fn render_tools_sidebar(
        &self,
        width: f32,
        rail: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = div()
            .id("tools-side-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .px(px(8.))
            .py(px(8.));
        for page in ToolPage::ALL {
            let count = match page {
                ToolPage::Managers => {
                    if self.manager_health_loaded {
                        util::format_count(self.managers_needing_attention())
                    } else {
                        "-".to_string()
                    }
                }
                ToolPage::WindowsTools => util::format_count(TOOLS.len()),
                ToolPage::Browsers => {
                    if self.browser_scanned {
                        util::format_count(self.browser_items.len())
                    } else {
                        "-".to_string()
                    }
                }
                ToolPage::Office => {
                    if self.office_scanned {
                        util::format_count(self.office_items.len())
                    } else {
                        "-".to_string()
                    }
                }
                ToolPage::Windows => {
                    if self.windows_scanned {
                        util::format_count(self.windows_items.len())
                    } else {
                        "-".to_string()
                    }
                }
                ToolPage::FreeSpace => {
                    if self.free_space_scanned {
                        util::format_count(self.free_space_drives.len())
                    } else {
                        "-".to_string()
                    }
                }
                ToolPage::Unrecoverable => util::format_count(self.unrecoverable.len()),
                ToolPage::SystemDoctor => {
                    if self.path_loaded || self.broken_scanned {
                        util::format_count(self.path_findings.len() + self.broken_entries.len())
                    } else {
                        "-".to_string()
                    }
                }
            };
            let icon = match page {
                ToolPage::Managers => AssetIconName::Boxes,
                ToolPage::WindowsTools => AssetIconName::Wrench,
                ToolPage::Browsers => AssetIconName::Globe,
                ToolPage::Office => AssetIconName::FileText,
                ToolPage::Windows => AssetIconName::Monitor,
                ToolPage::FreeSpace => AssetIconName::Eraser,
                ToolPage::Unrecoverable => AssetIconName::Trash,
                ToolPage::SystemDoctor => AssetIconName::Activity,
            };
            list = list.child(self.tool_sidebar_row(page, icon, count, rail, cx));
        }
        div()
            .w(px(width))
            .flex_none()
            .flex()
            .flex_col()
            .rounded(theme::R_CARD)
            .bg(theme::card())
            .border_1()
            .border_color(theme::card_border())
            .overflow_hidden()
            .child(Self::sidebar_header("Tools", rail, cx))
            .child(list)
            .child(self.render_sidebar_footer(Vec::new(), true, rail, cx))
    }

    pub(in crate::gui) fn render_tools_card(&self, cx: &mut Context<Self>) -> Div {
        match self.tool_page {
            ToolPage::Managers => self.render_managers(cx),
            ToolPage::WindowsTools => self.render_windows_tools(cx),
            ToolPage::Browsers => self.render_cleaner(
                cx,
                CleanKind::Browsers,
                "Browsers cleaner",
                "Scan for history, cookies, cache, sessions, and form data.",
            ),
            ToolPage::Office => self.render_cleaner(
                cx,
                CleanKind::Office,
                "Office cleaner",
                "Scan for Microsoft Office recent document lists.",
            ),
            ToolPage::Windows => self.render_cleaner(
                cx,
                CleanKind::Windows,
                "Windows cleaner",
                "Scan for Windows history and recent lists.",
            ),
            ToolPage::FreeSpace => self.render_free_space(cx),
            ToolPage::Unrecoverable => self.render_unrecoverable(cx),
            ToolPage::SystemDoctor => self.render_system_doctor(cx),
        }
    }

    fn render_windows_tools(&self, cx: &mut Context<Self>) -> Div {
        let filter = self.filter_text.trim();
        let idxs: Vec<usize> = TOOLS
            .iter()
            .enumerate()
            .filter(|(_, tool)| tools::matches(tool, filter))
            .map(|(i, _)| i)
            .collect();
        let count = if filter.is_empty() {
            util::format_count(TOOLS.len())
        } else {
            format!(
                "{} of {}",
                util::format_count(idxs.len()),
                util::format_count(TOOLS.len())
            )
        };
        let toolbar = toolbar("Windows tools").child(self.filter_box()).child(
            div()
                .flex_none()
                .text_size(rems(0.75))
                .text_color(theme::text_subtle())
                .child(count),
        );
        let mut list = div()
            .id("tools-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px(px(8.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(theme::GAP_XS);
        if idxs.is_empty() {
            list = list.child(crate::ui::widgets::empty_state(
                IconName::Search,
                "No matching tools",
                "Change the search to see more Windows tools.",
            ));
        }
        for i in idxs {
            let Some(tool) = TOOLS.get(i) else {
                continue;
            };
            list = list.child(
                div()
                    .id(("tool-row", i))
                    .min_h(theme::H_ROW)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_MD)
                    .px(theme::ROW_PAD_L)
                    .py(theme::GAP_XS)
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::wash()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.launch_tool(i, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme::GAP_XS)
                            .child(
                                truncated_text(("tool-name", i), tool.name)
                                    .text_size(rems(0.8125))
                                    .text_color(theme::text()),
                            )
                            .child(
                                truncated_text(("tool-detail", i), tool.detail)
                                    .text_size(rems(0.75))
                                    .text_color(theme::text_subtle()),
                            ),
                    )
                    .child(theme::button(
                        ("tool-open", i),
                        if tool.run_in_app { "Run" } else { "Open" },
                        ButtonKind::Standard,
                    )),
            );
        }
        card(toolbar, list)
    }

    /// System Doctor page: PATH entries and broken uninstall entries
    /// share one page (both are dangling-reference audits with the same
    /// scan-select-remove flow). Scans stay lazy per section.
    fn render_system_doctor(&self, cx: &mut Context<Self>) -> Div {
        let on_path = self.system_section == SystemDoctorSection::Path;
        let bar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_MD)
            .px(theme::CARD_PAD)
            .py(theme::GAP_SM)
            .child(toolbar_group(vec![
                group_segment_start(
                    adaptive_button(
                        "sysdoc-path",
                        AssetIconName::Activity,
                        "PATH entries",
                        ButtonKind::Quiet,
                        true,
                    )
                    .when(on_path, |button| button.bg(theme::wash_strong()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.system_section = SystemDoctorSection::Path;
                        if !this.path_loaded {
                            this.start_path_scan();
                        }
                        cx.notify();
                    })),
                )
                .into_any_element(),
                group_segment_end(
                    adaptive_button(
                        "sysdoc-broken",
                        AssetIconName::Wrench,
                        "Broken entries",
                        ButtonKind::Quiet,
                        true,
                    )
                    .when(!on_path, |button| button.bg(theme::wash_strong()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.system_section = SystemDoctorSection::Broken;
                        if !this.broken_scanned && !this.broken_scanning {
                            this.start_broken_scan();
                        }
                        cx.notify();
                    })),
                )
                .into_any_element(),
            ]));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(theme::ROW_GAP)
            .child(bar)
            .child(if on_path {
                self.render_path_doctor(cx)
            } else {
                self.render_broken_entries(cx)
            })
    }

    fn render_broken_entries(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.queue_busy();
        let selected = self
            .broken_entries
            .iter()
            .filter(|entry| entry.selected)
            .count();

        let idxs = self.broken_entry_indices();
        let all_selected = !idxs.is_empty()
            && idxs.iter().all(|&i| {
                self.broken_entries
                    .get(i)
                    .is_some_and(|entry| entry.selected)
            });
        let toolbar = toolbar("Broken entries")
            .child(self.filter_box())
            .child(toolbar_group(vec![
                group_segment_start(
                    theme::button_with_icon(
                        "broken-scan",
                        AssetIconName::ScanSearch,
                        "Scan",
                        // Read-only scan: a running job does not disable it;
                        // another lightweight scan does.
                        if self.busy.is_some() {
                            ButtonKind::JoinedDisabled
                        } else {
                            ButtonKind::JoinedStandard
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_broken_scan();
                        cx.notify();
                    })),
                )
                .into_any_element(),
                group_segment_end(
                    theme::button_with_icon(
                        "broken-remove",
                        if busy {
                            AssetIconName::ListPlus
                        } else {
                            AssetIconName::Trash
                        },
                        if busy {
                            "Queue remove"
                        } else {
                            "Remove selected"
                        },
                        if selected == 0 {
                            ButtonKind::JoinedDisabled
                        } else if busy {
                            ButtonKind::JoinedStandard
                        } else {
                            ButtonKind::JoinedDanger
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_broken_entry_delete(cx);
                    })),
                )
                .into_any_element(),
            ]))
            .child(toolbar_group(vec![
                theme::button_with_icon(
                    "broken-toggle-all",
                    AssetIconName::SquareCheck,
                    if all_selected {
                        "Clear all"
                    } else {
                        "Select all"
                    },
                    if idxs.is_empty() {
                        ButtonKind::QuietDisabled
                    } else {
                        ButtonKind::Quiet
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_all_broken_entries();
                    cx.notify();
                }))
                .into_any_element(),
            ]));
        let mut list = div()
            .id("broken-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .px(px(8.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(theme::ROW_GAP);
        if self.broken_scanning {
            list = list.child(crate::ui::widgets::loading_state(
                "Scanning broken entries",
                "Uninstall entries are checked for missing programs and MSI products.",
            ));
        } else if !self.broken_scanned {
            list = list.child(crate::ui::widgets::empty_state(
                IconName::Search,
                "Ready to scan",
                "Press Scan to check uninstall entries for missing programs and MSI products.",
            ));
        } else if self.broken_entries.is_empty() {
            list = list.child(crate::ui::widgets::empty_state(
                IconName::Check,
                "No broken entries found",
                "Every uninstall entry points to files or an MSI product that still exists.",
            ));
        } else if idxs.is_empty() {
            list = list.child(crate::ui::widgets::empty_state(
                IconName::Search,
                "No matching entries",
                "Change the filter to see more broken entries.",
            ));
        } else {
            for i in idxs {
                let Some(entry) = self.broken_entries.get(i) else {
                    continue;
                };
                let selected = entry.selected;
                let queue_position = self.queue_position_broken(&entry.registry_key);
                let meta = if entry.publisher.is_empty() && entry.version.is_empty() {
                    entry.registry_key.clone()
                } else if entry.publisher.is_empty() {
                    format!("Version {} · {}", entry.version, entry.registry_key)
                } else if entry.version.is_empty() {
                    format!("{} · {}", entry.publisher, entry.registry_key)
                } else {
                    format!(
                        "{} {} · {}",
                        entry.publisher, entry.version, entry.registry_key
                    )
                };
                list = list.child(
                    div()
                        .id(("broken-row", i))
                        .min_h(px(48.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(theme::GAP_SM)
                        .px(theme::ROW_PAD_L)
                        .rounded(theme::R_8)
                        .cursor_pointer()
                        .when(selected, |s| s.bg(theme::list_selection()))
                        .hover(move |s| {
                            s.bg(if selected {
                                theme::list_selection()
                            } else {
                                theme::wash()
                            })
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(entry) = this.broken_entries.get_mut(i) {
                                entry.selected = !entry.selected;
                            }
                            cx.notify();
                        }))
                        .child(theme::checkbox(("broken-cb", i), selected))
                        .child(queue_badge_slot(queue_position, self.queue_paused))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(theme::GAP_XS)
                                .child(
                                    truncated_text(("broken-name", i), entry.name.clone())
                                        .text_size(rems(0.8125))
                                        .text_color(theme::text()),
                                )
                                .child(
                                    truncated_text(
                                        ("broken-reason", i),
                                        format!("{} · {}", entry.reason, meta),
                                    )
                                    .text_size(rems(0.75))
                                    .text_color(theme::text_subtle()),
                                ),
                        ),
                );
            }
        }
        card(toolbar, list)
    }
}
