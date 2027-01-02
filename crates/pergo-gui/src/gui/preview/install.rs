//! Install search result preview pane.

use super::super::PergoApp;
use super::super::package_options::saved_options_summary;
use super::{InfoRow, raw_info_row, source_tile, text_block};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{
    empty_state, icon_button, source_color, source_icon, toolbar_group, truncated_text,
};
use gpui_kit::component::IconName;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

impl PergoApp {
    pub(super) fn render_install_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let shell = self.preview_shell();
        let Some((candidate, pending)) = self.install_preview_candidate() else {
            return shell
                .child(empty_state(
                    IconName::Inbox,
                    "Nothing selected",
                    "Select a result to see its details.",
                ))
                .into_any_element();
        };
        let idle = self.install_ready();
        let installing = self.install_job_running();
        let dot = source_color(&candidate.source);
        let installed = candidate.installed;
        let install_candidate = candidate.clone();
        let copy_id = candidate.id.clone();
        let options_name = candidate.name.clone();
        let options_source = candidate.source.clone();
        let options_id = candidate.id.clone();
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme::GAP_SM)
            .child(
                theme::button(
                    "preview-install",
                    if installed { "Installed" } else { "Install" },
                    // Queues behind a running job, like the row button;
                    // disabled while this install is running, and when
                    // the package is already installed.
                    if installed || installing {
                        ButtonKind::Disabled
                    } else if idle {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Standard
                    },
                )
                .when(!installed, |button| {
                    button.on_click(cx.listener(move |this, _, _, cx| {
                        this.request_install(install_candidate.clone(), cx);
                    }))
                }),
            )
            .child(toolbar_group(vec![
                icon_button("preview-copy-id", IconName::Copy, "Copy ID", true)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.copy_to_clipboard(copy_id.clone(), "ID", cx);
                    }))
                    .into_any_element(),
                icon_button("preview-options", IconName::Info, "Package options", true)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_package_options(
                            options_name.clone(),
                            options_source.clone(),
                            options_id.clone(),
                            window,
                            cx,
                        );
                    }))
                    .into_any_element(),
            ]));
        let subtitle = div()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .min_w_0()
            .child(source_icon(&candidate.source))
            .child(
                div()
                    .flex_none()
                    .text_size(theme::FS_12)
                    .text_color(dot)
                    .child(candidate.source.clone()),
            )
            .child(
                truncated_text("preview-id", candidate.id.clone())
                    .flex_1()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_subtle()),
            );
        let header = div()
            .flex()
            .items_start()
            .gap(theme::GAP_MD)
            .child(source_tile(&candidate.source))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme::GAP_XS)
                    .child(
                        div()
                            .text_size(theme::FS_15)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::text())
                            .child(candidate.name.clone()),
                    )
                    .child(subtitle),
            );
        let mut rows = vec![
            raw_info_row(IconName::Info, "Version", &candidate.version, pending),
            raw_info_row(IconName::Inbox, "Source", &candidate.source, pending),
            raw_info_row(
                IconName::FileText,
                "Released",
                &candidate.release_date,
                pending,
            ),
            raw_info_row(IconName::Info, "Created", &candidate.created, pending),
            raw_info_row(
                IconName::ArrowUp,
                "Downloads",
                &candidate.downloads,
                pending,
            ),
            raw_info_row(IconName::Info, "Publisher", &candidate.publisher, pending),
            raw_info_row(
                IconName::FolderOpen,
                "Website",
                &candidate.homepage,
                pending,
            ),
        ];
        if !candidate.deprecated.trim().is_empty() {
            rows.push(InfoRow::plain(
                IconName::Info,
                "Deprecated",
                candidate.deprecated.clone(),
            ));
        } else if candidate.yanked {
            rows.push(InfoRow::plain(
                IconName::Info,
                "Yanked",
                "This version was yanked by the registry",
            ));
        }
        if let Some(summary) = saved_options_summary(
            self.config
                .package_options_for(&candidate.source, &candidate.id),
        ) {
            rows.push(InfoRow::plain(IconName::Info, "Options", summary));
        }
        let mut body = div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(header)
            .child(actions)
            .child(Self::info_block(rows, cx));
        let description = candidate.description.trim();
        if !description.is_empty() {
            body = body.child(text_block("Description", description.to_string()));
        } else if pending {
            body = body.child(theme::type_caption(div()).child("Loading details…"));
        }
        shell
            .child(
                div()
                    .id("preview-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(div().p(theme::CARD_PAD).child(body)),
            )
            .into_any_element()
    }
}
