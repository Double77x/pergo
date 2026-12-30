//! Settings Help page: fixed help topics, search filter, and row rendering.

use super::{PergoApp, section};
use crate::ui::theme;
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::Input;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

const HELP_SECTIONS: [(&str, &[(&str, &str)]); 8] = [
    (
        "Updates",
        &[
            (
                "Scan",
                "Pergo scans enabled package managers for upgrades. Rows appear as each manager finishes.",
            ),
            (
                "Select",
                "Click a row or its checkbox to toggle a package. The header checkbox toggles all filtered rows.",
            ),
            (
                "Update",
                "Press Update selected to update packages one at a time and watch the log.",
            ),
            (
                "Logs",
                "The log keeps every action in the session, so queued actions add to it. Each run starts with a coloured marker, a divider, and two blank lines. Errors show in red and finished steps in green. Turn on Auto-save logs in Settings > General to save each session in the logs folder.",
            ),
            (
                "Search",
                "Type in the search box to narrow by name, id, or source.",
            ),
            (
                "Hidden",
                "Right click a package to hide it from updates. Open Hidden in the sidebar to restore it.",
            ),
        ],
    ),
    (
        "Installed",
        &[
            (
                "Sources",
                "Check sources on the left to scan them. Several sources can be checked at once.",
            ),
            (
                "Columns",
                "Use Columns to show optional columns. Drag a column edge to resize it, or click a header to sort.",
            ),
            (
                "Uninstall",
                "Select rows and press Uninstall selected. Pergo runs the uninstaller, then scans for leftovers.",
            ),
            (
                "Actions",
                "Use Scan leftovers to search for remaining files and registry keys. Open location shows the install folder.",
            ),
            (
                "Leftovers later",
                "Programs you uninstall with Pergo stay in Settings under Uninstalled. Scan leftovers later for one program or all of them.",
            ),
        ],
    ),
    (
        "Leftovers",
        &[
            (
                "Scan",
                "After an uninstall, or from Scan leftovers, Pergo checks registry keys, registry values, folders, shortcuts, and package data for the program.",
            ),
            (
                "Delete",
                "Check the items you want to remove. Registry keys and values are backed up first, and files go to the Recycle Bin.",
            ),
            (
                "Back",
                "Use Back to return to the Installed table with the same source checks, filter, sort, and selection.",
            ),
        ],
    ),
    (
        "Autorun",
        &[
            (
                "Filters",
                "Autorun lists Runs and RunOnce registry entries, Startup folder items, and services. Pick a filter on the left.",
            ),
            (
                "Actions",
                "Run starts an entry now. Remove deletes the entry. Open folder shows the entry location.",
            ),
            (
                "Services",
                "In the Services view, toggle a service between enabled and disabled, or open Windows Services.",
            ),
        ],
    ),
    (
        "Caches",
        &[
            (
                "Package caches",
                "Pick a manager cache on the left, or All caches to show every package cache.",
            ),
            (
                "Junk files",
                "Junk rows list temporary files, browser caches, crash dumps, update cache, recent files, thumbnails, prefetch, Recycle Bin, and loose junk files matched by the extension, exclude, and 24-hour last-access rules.",
            ),
            (
                "Clear selected",
                "Check cache and junk rows, then press Clear selected. One job clears them and refreshes sizes.",
            ),
        ],
    ),
    (
        "Tools",
        &[
            (
                "Windows tools",
                "Search the list by tool name or command. Network commands, Check Disk, System File Checker, and DISM tools run in the Pergo log. The repair tools need administrator rights. Use Stop to end them. Other tools open in their own window.",
            ),
            (
                "Cleaners",
                "Browsers, Office, and Windows cleaners scan and clear history and trace items. Press Scan, then Clear selected.",
            ),
            (
                "Zero Write and Trim",
                "Lists local disks and external drives and detects hard disks, SSDs, and flash drives. Hard disks get Zero write: one temporary file overwrites free space with zeros for 1 to 3 passes, keeps 32 MB free, and is deleted when done. SSDs and supported USB drives get Trim, which writes no data and adds very little wear. Flash drives without Trim support cannot be selected. Trim needs administrator rights and is not a secure erase. Existing files are not changed. 1 zero-write pass is enough, and more passes only add time. To erase a whole SSD, use Windows Sanitize or crypto erase on a data disk. Encryption from the start protects free space better.",
            ),
            (
                "Unrecoverable delete",
                "Overwrites files with zeros before deleting them. Files cannot be recovered.",
            ),
            (
                "Hunter mode",
                "Lists open windows. Pick a window to end its process, open its folder, or uninstall the program that owns it.",
            ),
            (
                "Backups",
                "Registry keys are saved as .reg files in the backups folder inside the Pergo data folder. Open Backups to restore or delete a saved key.",
            ),
            (
                "Data folder",
                "Settings > General shows the folder for settings, backups, logs, themes, and cache. It is %APPDATA%\\pergo by default. Change folder moves all files to the new folder.",
            ),
            (
                "Administrator",
                "Pergo asks Windows for administrator rights at startup. Then registry changes and uninstalls work without more prompts. Change this in Settings.",
            ),
            (
                "Command line",
                "pergo --list-program prints installed items as tab separated lines. pergo --help shows all options.",
            ),
        ],
    ),
    (
        "Appearance",
        &[
            (
                "Appearance",
                "Open Settings to change the theme from installed VS Code themes or a theme file, or to pick a font.",
            ),
            (
                "Glass backdrop",
                "Acrylic blurs the windows behind the panels live and uses more GPU. Mica tints with the wallpaper only, with no blur. Glass needs Windows 11 22H2 or later and Windows transparency effects turned on in Settings, Personalization, Colours. On older Windows the panels stay solid, except Windows 10 can use acrylic blur when Acrylic is selected. Glass opacity sets how translucent the panels are over the glass, and 100% is solid. Glass opacity has no effect while the glass backdrop is off. Pick the material and opacity in Settings, Appearance.",
            ),
        ],
    ),
    (
        "Shortcuts",
        &[
            (
                "Refresh",
                "Press Ctrl+R to refresh the current view, like Refresh in the sidebar.",
            ),
            (
                "Close a dialog",
                "Press Esc to close Settings or the open dialog.",
            ),
        ],
    ),
];

/// Help sections and rows that match `query`, ignoring case. An empty query
/// returns every section unchanged. A query that matches a section label
/// keeps all rows of that section.
fn filtered_help_sections(query: &str) -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    let needle = query.trim().to_lowercase();
    let mut out = Vec::new();
    for (label, items) in HELP_SECTIONS {
        let section_matches = !needle.is_empty() && label.to_lowercase().contains(&needle);
        let rows: Vec<(&'static str, &'static str)> = items
            .iter()
            .copied()
            .filter(|(title, detail)| {
                needle.is_empty()
                    || section_matches
                    || title.to_lowercase().contains(&needle)
                    || detail.to_lowercase().contains(&needle)
            })
            .collect();
        if !rows.is_empty() {
            out.push((label, rows));
        }
    }
    out
}

fn help_row(title: &'static str, detail: &'static str, divider: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::GAP_XS)
        .px(theme::LIST_ROW_PAD)
        .py(theme::GAP_SM)
        .when(divider, |s| s.border_b_1().border_color(theme::line()))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::text())
                .child(title),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme::text_muted())
                .child(detail),
        )
}

impl PergoApp {
    fn help_search_box(&self) -> Div {
        div()
            .h(theme::H_CTL)
            .w_full()
            .flex_none()
            .px(theme::GAP_MD)
            .flex()
            .items_center()
            .gap(theme::GAP_SM)
            .rounded(theme::R_8)
            .bg(theme::wash())
            .border_1()
            .border_color(theme::line())
            .child(
                Icon::new(AssetIconName::Search)
                    .size(px(14.))
                    .flex_none()
                    .text_color(theme::text_subtle()),
            )
            .child(
                Input::new(&self.help_filter)
                    .appearance(false)
                    .bordered(false)
                    .h_full()
                    .px(px(0.))
                    .cleanable(true)
                    .text_size(px(13.)),
            )
    }

    pub(super) fn render_settings_help(&self) -> Div {
        let query = self.help_query.trim();
        let mut sections = Vec::new();
        if query.is_empty() {
            sections.push(
                section(
                    "About",
                    vec![
                        div()
                            .flex()
                            .flex_col()
                            .gap(theme::GAP_XS)
                            .px(theme::LIST_ROW_PAD)
                            .py(theme::GAP_SM)
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::text())
                                    .child(format!("Pergo {}", env!("CARGO_PKG_VERSION"))),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(theme::text_muted())
                                    .child(
                                        "Native Windows package updater and cleanup tool for Winget, Scoop, Chocolatey, uv, npm, pnpm, and pip.",
                                    ),
                            )
                            .into_any_element(),
                    ],
                )
                .into_any_element(),
            );
        }
        for (label, items) in filtered_help_sections(query) {
            let mut rows = Vec::new();
            for (idx, (title, detail)) in items.iter().copied().enumerate() {
                rows.push(help_row(title, detail, idx + 1 < items.len()).into_any_element());
            }
            sections.push(section(label, rows).into_any_element());
        }
        let mut page = div()
            .flex()
            .flex_col()
            .gap(theme::GAP_MD)
            .child(self.help_search_box());
        if sections.is_empty() {
            page = page.child(
                div()
                    .px(theme::LIST_ROW_PAD)
                    .py(theme::GAP_MD)
                    .text_size(px(13.))
                    .text_color(theme::text_subtle())
                    .child("No help topics match. Try another word."),
            );
        } else {
            page = page.children(sections);
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::filtered_help_sections;

    #[test]
    fn help_search_filters_by_title_detail_and_section() {
        let all = filtered_help_sections("");
        assert_eq!(all.len(), 8);
        let mica = filtered_help_sections("mica");
        assert_eq!(mica.len(), 1);
        assert_eq!(mica[0].0, "Appearance");
        assert_eq!(mica[0].1.len(), 1);
        assert_eq!(mica[0].1[0].0, "Glass backdrop");
        let junk = filtered_help_sections("crash dumps");
        assert_eq!(junk.len(), 1);
        assert_eq!(junk[0].0, "Caches");
        assert_eq!(junk[0].1.len(), 1);
        assert_eq!(junk[0].1[0].0, "Junk files");
        let section = filtered_help_sections("autorun");
        assert_eq!(section.len(), 1);
        assert_eq!(section[0].0, "Autorun");
        assert_eq!(section[0].1.len(), 3);
        let refresh = filtered_help_sections("ctrl+r");
        assert_eq!(refresh.len(), 1);
        assert_eq!(refresh[0].0, "Shortcuts");
        assert_eq!(refresh[0].1.len(), 1);
        assert_eq!(refresh[0].1[0].0, "Refresh");
        let close = filtered_help_sections("press esc");
        assert_eq!(close.len(), 1);
        assert_eq!(close[0].0, "Shortcuts");
        assert_eq!(close[0].1[0].0, "Close a dialog");
        assert_eq!(filtered_help_sections("zzzz-no-match").len(), 0);
    }
}
