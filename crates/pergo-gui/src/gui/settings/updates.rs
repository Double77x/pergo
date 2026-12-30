//! Settings Updates page with the update check and recent changelog panel.

use super::{PergoApp, section, toggle_row};
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::section_label;
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::text::TextView;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::sources::update;

/// Number of newest version sections shown in the changelog panel.
const CHANGELOG_VERSIONS: usize = 5;

/// True when text is a `major.minor.patch` version.
fn is_semver(version: &str) -> bool {
    let core = version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()
        .unwrap_or_default();
    let mut parts = core.split('.');
    let numeric = |part: Option<&str>| {
        part.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    };
    numeric(parts.next())
        && numeric(parts.next())
        && numeric(parts.next())
        && parts.next().is_none()
}

/// Keep only the newest version sections from `CHANGELOG.md`.
fn recent_changelog(markdown: &str) -> String {
    let mut sections = Vec::new();
    let mut current: Option<String> = None;
    for line in markdown.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            if let Some(section) = current.take() {
                sections.push(section.trim().to_string());
            }
            let version = heading
                .strip_prefix('[')
                .and_then(|rest| rest.split_once(']'))
                .map(|(version, _)| version);
            if version.is_some_and(is_semver) {
                current = Some(line.to_string());
            }
        } else if let Some(section) = current.as_mut() {
            section.push('\n');
            section.push_str(line);
        }
    }
    if let Some(section) = current.take() {
        sections.push(section.trim().to_string());
    }
    sections
        .into_iter()
        .take(CHANGELOG_VERSIONS)
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl PergoApp {
    /// Ask GitHub Releases for the latest Pergo release.
    pub(super) fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if self.app_update_checking {
            return;
        }
        self.app_update_checking = true;
        self.app_update_error = None;
        update::spawn_check(self.tx.clone());
        cx.notify();
    }

    /// Download the newest release and restart into it.
    pub(in crate::gui) fn start_app_update(&mut self, cx: &mut Context<Self>) {
        if self.app_update_installing {
            return;
        }
        let Some(release) = self
            .app_latest
            .as_ref()
            .filter(|release| update::is_newer(update::CURRENT_VERSION, &release.version))
            .cloned()
        else {
            return;
        };
        self.app_update_installing = true;
        self.push_log(format!(
            "Downloading Pergo {} for the update. The app restarts when it finishes.",
            release.version
        ));
        update::spawn_install(self.tx.clone(), release.sha256.clone());
        cx.notify();
    }

    /// Detail line for a newer release, with its date when known.
    fn release_date_detail(release: &update::AppRelease) -> String {
        if release.date.is_empty() {
            format!("You have {}.", update::CURRENT_VERSION)
        } else {
            format!(
                "Released {}. You have {}.",
                release.date,
                update::CURRENT_VERSION
            )
        }
    }

    pub(super) fn render_settings_updates(&self, cx: &mut Context<Self>) -> Div {
        let current = update::CURRENT_VERSION;
        let newer = self
            .app_latest
            .as_ref()
            .filter(|release| update::is_newer(current, &release.version));
        let mut rows = Vec::new();
        rows.push(
            div()
                .h(theme::H_ROW)
                .flex_none()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .px(theme::LIST_ROW_PAD)
                .border_b_1()
                .border_color(theme::line())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(rems(0.8125))
                        .text_color(theme::text())
                        .child("Version"),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(rems(0.8125))
                        .text_color(theme::text_muted())
                        .child(current),
                )
                .into_any_element(),
        );
        rows.push(
            toggle_row(
                ("upd-startup", 0),
                ("upd-startup-cb", 0),
                "Check for updates at startup",
                "",
                self.config.check_updates_on_start,
                true,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.config.check_updates_on_start = !this.config.check_updates_on_start;
                this.config.save();
                cx.notify();
            }))
            .into_any_element(),
        );
        let (status_title, status_detail) = if self.app_update_checking {
            (
                "Checking for updates...".to_string(),
                "Asking GitHub Releases for the latest version.".to_string(),
            )
        } else if let Some(error) = &self.app_update_error {
            ("Could not check for updates".to_string(), error.clone())
        } else if let Some(release) = &self.app_latest {
            if newer.is_some() {
                (
                    format!("Pergo {} is available", release.version),
                    Self::release_date_detail(release),
                )
            } else {
                (
                    "Pergo is up to date".to_string(),
                    format!("The latest GitHub release is {}.", release.version),
                )
            }
        } else {
            (
                "Update check".to_string(),
                "Check GitHub Releases for a newer version.".to_string(),
            )
        };
        let check_button = if self.app_update_checking {
            theme::button("update-check", "Checking...", ButtonKind::Disabled)
        } else {
            theme::button_with_icon(
                "update-check",
                AssetIconName::RefreshCw,
                "Check for updates",
                ButtonKind::Standard,
            )
            .on_click(cx.listener(|this, _, _, cx| this.check_for_updates(cx)))
        };
        rows.push(
            div()
                .h(theme::H_ROW_TALL)
                .flex_none()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .px(theme::LIST_ROW_PAD)
                .when(newer.is_some(), |s| {
                    s.border_b_1().border_color(theme::line())
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(theme::GAP_XS)
                        .child(
                            div()
                                .text_size(rems(0.8125))
                                .text_color(theme::text())
                                .child(status_title),
                        )
                        .child(
                            div()
                                .text_size(rems(0.75))
                                .text_color(theme::text_muted())
                                .child(status_detail),
                        ),
                )
                .child(check_button)
                .into_any_element(),
        );
        if let Some(release) = newer {
            let release_url = release.url.clone();
            let detail = if self.app_update_installing {
                "Pergo restarts when the download finishes.".to_string()
            } else {
                "Pergo downloads pergo.exe, replaces this file, and restarts.".to_string()
            };
            let update_button = if self.app_update_installing {
                theme::button("update-now", "Downloading...", ButtonKind::Disabled)
            } else {
                theme::button_with_icon(
                    "update-now",
                    AssetIconName::ArrowDownToLine,
                    "Update now",
                    ButtonKind::Primary,
                )
                .on_click(cx.listener(|this, _, _, cx| this.start_app_update(cx)))
            };
            rows.push(
                div()
                    .h(theme::H_ROW_TALL)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(theme::LIST_ROW_PAD)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme::GAP_XS)
                            .child(
                                div()
                                    .text_size(rems(0.8125))
                                    .text_color(theme::text())
                                    .child("Get the update"),
                            )
                            .child(
                                div()
                                    .text_size(rems(0.75))
                                    .text_color(theme::text_muted())
                                    .child(detail),
                            ),
                    )
                    .child(
                        theme::button("update-release", "Open release", ButtonKind::Standard)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.open_url(&release_url);
                                cx.notify();
                            })),
                    )
                    .child(update_button)
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(section("Updates", rows))
            .child(Self::render_changelog_panel(cx))
    }

    /// Markdown panel with the five newest versions, under the Updates rows.
    fn render_changelog_panel(cx: &mut Context<Self>) -> Div {
        let open_url = update::CHANGELOG_URL.to_string();
        let document = TextView::markdown(
            "updates-changelog",
            SharedString::from(recent_changelog(update::CHANGELOG_MD)),
        )
        .w_full()
        .text_size(theme::FS_13);
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_SM)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .child(div().flex_1().min_w_0().child(section_label("Changelog")))
                    .child(
                        theme::button_with_icon(
                            "changelog-open",
                            AssetIconName::Globe,
                            "Open changelog",
                            ButtonKind::Standard,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.open_url(&open_url);
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .rounded(theme::R_8)
                    .border_1()
                    .border_color(theme::line())
                    .bg(theme::wash())
                    .px(theme::CARD_PAD)
                    .py(theme::GAP_MD)
                    .child(document),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::recent_changelog;

    #[test]
    fn recent_changelog_keeps_five_newest_versions() {
        let source = "# Changelog\n\nIntro\n\n## [Unreleased]\n\n- Next\n\n## [2.0.0] - 2026-01-06\n\n- Six\n\n## [1.0.5] - 2026-01-05\n\n- Five\n\n## [1.0.4]\n\n- Four\n\n## [1.0.3]\n\n- Three\n\n## [1.0.2]\n\n- Two\n\n## [1.0.1]\n\n- One\n\n## [0.9.0]\n\n- Old";
        let body = recent_changelog(source);
        assert!(body.starts_with("## [2.0.0] - 2026-01-06\n\n- Six"));
        assert!(body.contains("## [1.0.2]"));
        assert!(!body.contains("## [1.0.1]"));
        assert!(!body.contains("## [0.9.0]"));
        assert!(!body.contains("Unreleased"));
        assert!(!body.contains("Intro"));
    }
}
