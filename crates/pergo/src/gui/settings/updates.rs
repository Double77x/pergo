//! Settings Updates and Changelog pages.

use super::{PergoApp, section, toggle_row};
use crate::sources::update;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::widgets::{loading_spinner, section_label, truncated_text};
use gpui_kit::assets::IconName as AssetIconName;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

/// Turn one line of GitHub release notes into plain text for the changelog.
fn clean_note_line(line: &str) -> String {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix('#') {
        return rest.trim_start_matches('#').trim().to_string();
    }
    if let Some(rest) = line.strip_prefix("* ").or_else(|| line.strip_prefix("- ")) {
        return format!("· {}", rest.trim());
    }
    line.to_string()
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

    /// Load recent releases from GitHub Releases for the changelog.
    pub(super) fn load_changelog(&mut self, cx: &mut Context<Self>) {
        if self.app_releases_loading {
            return;
        }
        self.app_releases_loading = true;
        self.app_releases_error = None;
        update::spawn_changelog(self.tx.clone());
        cx.notify();
    }

    /// Open a web link in the default browser and log a failure.
    fn open_url(&mut self, url: &str) {
        if let Err(e) = crate::base::util::shell_open(url, "") {
            self.push_log(format!("    FAIL {e}"));
        }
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
                        .text_size(px(13.))
                        .text_color(theme::text())
                        .child("Version"),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(13.))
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
                                .text_size(px(13.))
                                .text_color(theme::text())
                                .child(status_title),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::text_muted())
                                .child(status_detail),
                        ),
                )
                .child(check_button)
                .into_any_element(),
        );
        if let Some(release) = newer {
            let release_url = release.url.clone();
            let download_url = update::DOWNLOAD_URL.to_string();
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
                                    .text_size(px(13.))
                                    .text_color(theme::text())
                                    .child("Get the update"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(theme::text_muted())
                                    .child(
                                        "Download pergo.exe and replace the file in its folder.",
                                    ),
                            ),
                    )
                    .child(
                        theme::button("update-release", "Open release", ButtonKind::Standard)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_url(&release_url);
                                cx.notify();
                            })),
                    )
                    .child(
                        theme::button_with_icon(
                            "update-download",
                            AssetIconName::ArrowDownToLine,
                            "Download update",
                            ButtonKind::Primary,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_url(&download_url);
                            cx.notify();
                        })),
                    )
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(theme::GAP_LG)
            .child(section("Updates", rows))
    }

    pub(super) fn render_settings_changelog(&self, cx: &mut Context<Self>) -> Div {
        let open_url = update::RELEASES_URL.to_string();
        let refresh = if self.app_releases_loading {
            theme::button("changelog-refresh", "Loading...", ButtonKind::Disabled)
        } else {
            theme::button_with_icon(
                "changelog-refresh",
                AssetIconName::RefreshCw,
                "Refresh",
                ButtonKind::Standard,
            )
            .on_click(cx.listener(|this, _, _, cx| this.load_changelog(cx)))
        };
        let mut page = div().flex().flex_col().gap(theme::GAP_MD).child(
            div()
                .flex()
                .items_center()
                .gap(theme::GAP_SM)
                .child(div().flex_1().min_w_0().child(section_label("Changelog")))
                .child(
                    theme::button_with_icon(
                        "changelog-open",
                        AssetIconName::Globe,
                        "Open releases",
                        ButtonKind::Standard,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_url(&open_url);
                        cx.notify();
                    })),
                )
                .child(refresh),
        );
        if self.app_releases_loading && self.app_releases.is_empty() {
            page = page.child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(theme::LIST_ROW_PAD)
                    .py(theme::GAP_MD)
                    .child(loading_spinner(14.0))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(theme::text_subtle())
                            .child("Loading releases from GitHub..."),
                    ),
            );
        } else if self.app_releases.is_empty() {
            let message = match &self.app_releases_error {
                Some(error) => format!("Could not load releases from GitHub. {error}"),
                None if self.app_releases_loaded => "No releases found on GitHub.".to_string(),
                None => "Releases load from GitHub.".to_string(),
            };
            page = page.child(
                div()
                    .px(theme::LIST_ROW_PAD)
                    .py(theme::GAP_MD)
                    .text_size(px(13.))
                    .text_color(theme::text_subtle())
                    .child(message),
            );
        } else {
            if let Some(error) = &self.app_releases_error {
                page = page.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::danger())
                        .child(format!("Refresh failed: {error}")),
                );
            }
            for release in &self.app_releases {
                page = page.child(Self::release_card(release));
            }
        }
        page
    }

    /// One release card for the Changelog settings page.
    fn release_card(release: &update::AppRelease) -> Div {
        let heading = if release.title.trim().is_empty() {
            release.tag.clone()
        } else {
            release.title.clone()
        };
        let mut notes = div().flex().flex_col().gap(theme::GAP_XS);
        let lines: Vec<&str> = release
            .notes
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if lines.is_empty() {
            notes = notes.child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::text_muted())
                    .child("No release notes."),
            );
        } else {
            for line in lines {
                notes = notes.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::text_muted())
                        .child(clean_note_line(line)),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .rounded(theme::R_8)
            .border_1()
            .border_color(theme::line())
            .bg(theme::wash())
            .overflow_hidden()
            .child(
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
                        truncated_text(
                            SharedString::from(format!("release-title-{}", release.tag)),
                            heading,
                        )
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::text()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(theme::text_subtle())
                            .child(release.date.clone()),
                    ),
            )
            .child(div().px(theme::LIST_ROW_PAD).py(theme::GAP_SM).child(notes))
    }
}

#[cfg(test)]
mod tests {
    use super::clean_note_line;

    #[test]
    fn release_note_lines_strip_markdown_markers() {
        assert_eq!(clean_note_line("## What's Changed"), "What's Changed");
        assert_eq!(clean_note_line("* Added updates"), "· Added updates");
        assert_eq!(clean_note_line("- Fixed a bug"), "· Fixed a bug");
        assert_eq!(clean_note_line("Plain text"), "Plain text");
    }
}
