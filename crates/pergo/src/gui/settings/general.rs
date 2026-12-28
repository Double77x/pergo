//! Settings General and Sources pages.

use super::{Modal, PergoApp, section, toggle_row};
use crate::base::config::AutoSelect;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::truncated_text;
use gpui_kit::assets::IconName as AssetIconName;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

impl PergoApp {
    pub(super) fn render_settings_sources(&self, cx: &mut Context<Self>) -> Div {
        const MANAGERS: [(&str, &str); 9] = [
            ("winget", "Winget"),
            ("scoop", "Scoop"),
            ("choco", "Chocolatey"),
            ("npm", "npm"),
            ("pnpm", "pnpm"),
            ("pip", "pip"),
            ("uv", "uv"),
            ("programs", "EXE installs"),
            ("ms_store", "MS Store"),
        ];
        let mut manager_rows = Vec::new();
        for (idx, (key, label)) in MANAGERS.into_iter().enumerate() {
            let checked = self.config.is_manager_enabled(key);
            manager_rows.push(
                toggle_row(
                    ("mgr", idx),
                    ("mgr-cb", idx),
                    label,
                    checked,
                    idx + 1 < MANAGERS.len(),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_manager(key);
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme::text_muted())
                    .child(
                        "Enabled sources are scanned for updates and the Installed list. Changes apply on the next scan.",
                    ),
            )
            .child(section("Managers", manager_rows))
    }

    pub(super) fn render_settings_general(&self, cx: &mut Context<Self>) -> Div {
        let mut behavior_rows = Vec::new();
        let behaviors = [
            (
                "auto",
                "Auto select all on scan",
                self.config.auto_select == AutoSelect::All,
            ),
            (
                "confirm",
                "Confirm before update",
                self.config.confirm_before_update,
            ),
            ("stop", "Stop on first error", self.config.stop_on_error),
            (
                "confirm_uninstall",
                "Confirm before uninstall and delete",
                self.config.confirm_before_uninstall,
            ),
            (
                "backup",
                "Back up registry keys before delete",
                self.config.backup_before_delete,
            ),
            (
                "system",
                "Show system components",
                self.config.show_system_components,
            ),
            (
                "admin",
                "Run as administrator at startup",
                self.config.run_as_admin,
            ),
        ];
        for (idx, (key, label, checked)) in behaviors.into_iter().enumerate() {
            behavior_rows.push(
                toggle_row(("beh", idx), ("beh-cb", idx), label, checked, true)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_behavior(key);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            if key == "backup" {
                behavior_rows.push(
                    self.render_backup_retention_row(true, cx)
                        .into_any_element(),
                );
            }
        }
        behavior_rows.push(self.render_age_policy_row(cx).into_any_element());
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(section("Behavior", behavior_rows))
            .child(section(
                "Cache",
                vec![Self::render_cache_settings_row(cx).into_any_element()],
            ))
    }

    /// Settings row for Pergo's own caches: where they live, a button to
    /// open the folder in Explorer, and a button to clear them.
    fn render_cache_settings_row(cx: &mut Context<Self>) -> Div {
        let folder = crate::sources::cache::dir();
        let folder_text = folder.to_string_lossy().into_owned();
        div()
            .h(theme::H_ROW_TALL)
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .px(theme::LIST_ROW_PAD)
            .py(theme::GAP_SM)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme::GAP_XS)
                    .child(
                        div()
                            .line_height(px(18.))
                            .text_size(px(13.))
                            .text_color(theme::text())
                            .child("Pergo cache"),
                    )
                    .child(
                        theme::type_mono(truncated_text("set-cache-path", folder_text))
                            .line_height(px(18.))
                            .text_size(px(12.))
                            .text_color(theme::text_subtle()),
                    ),
            )
            .child(
                theme::button_with_icon(
                    "set-cache-open",
                    AssetIconName::FolderOpen,
                    "Open folder",
                    ButtonKind::Standard,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let _ = std::fs::create_dir_all(&folder);
                    match crate::base::util::open_folder(&folder) {
                        Ok(()) => this.push_log(format!(
                            "Opened the Pergo cache folder: {}",
                            folder.display()
                        )),
                        Err(e) => this.push_log(format!("    FAIL {e}")),
                    }
                    cx.notify();
                })),
            )
            .child(
                theme::button_with_icon(
                    "set-cache-clear",
                    AssetIconName::Trash,
                    "Clear cache",
                    ButtonKind::Danger,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.modal = Some(Modal::ClearAppCache);
                    cx.notify();
                })),
            )
    }
}
