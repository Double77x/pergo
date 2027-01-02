//! Ctrl+K command palette: jump to any tab, Settings page, Tools page,
//! or loaded package row by keyboard. It only navigates and selects —
//! running a command never starts a job, so every destructive action
//! keeps its normal confirmation flow.

use super::modals::{modal_list_height, modal_panel_wide};
use super::settings::SettingsPage;
use super::{Modal, PergoApp, Tab, ToolPage};
use crate::ui::theme;
use crate::ui::widgets::search_box;
use gpui_kit::component::scroll::ScrollableElement as _;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;

/// What running one palette entry does.
#[derive(Clone)]
enum PaletteKind {
    Tab(Tab),
    Settings(SettingsPage),
    ToolPage(ToolPage),
    /// System Doctor page, Broken entries section.
    BrokenEntries,
    Refresh,
    Backups,
    Hunter,
    /// Jump to an Updates row and select it.
    Update {
        source: String,
        id: String,
    },
    /// Jump to an Installed row and select it.
    Installed {
        source: String,
        id: String,
    },
}

/// One palette row: display label, right-side hint, and the keywords
/// (plus label and hint) the query matches against.
#[derive(Clone)]
struct PaletteEntry {
    label: String,
    hint: &'static str,
    keywords: String,
    kind: PaletteKind,
}

/// Maximum rows the palette shows at once.
const PALETTE_CAP: usize = 12;

/// Fixed commands: every tab, Settings page, Tools page, and the shared
/// modal openers. Package rows are appended by the caller.
fn command_entries() -> Vec<PaletteEntry> {
    let mut entries = Vec::new();
    let tabs: [(Tab, &str, &str); 9] = [
        (Tab::Updates, "Updates", "update upgrade packages"),
        (Tab::Installed, "Installed", "installed programs uninstall"),
        (Tab::Caches, "Caches", "cache junk clean"),
        (Tab::Install, "Install", "install search new package"),
        (
            Tab::DiskUsage,
            "Disk usage",
            "disk treemap folder size search files",
        ),
        (Tab::Autorun, "Autorun", "autorun startup services tasks"),
        (Tab::Tools, "Tools", "tools windows cleaners"),
        (
            Tab::Runtimes,
            "Runtimes",
            "runtimes python node rust versions",
        ),
        (Tab::History, "History", "history operations log rollback"),
    ];
    for (tab, label, keywords) in tabs {
        entries.push(PaletteEntry {
            label: label.to_string(),
            hint: "Tab",
            keywords: keywords.to_string(),
            kind: PaletteKind::Tab(tab),
        });
    }
    let pages: [(SettingsPage, &str); 6] = [
        (SettingsPage::General, "General"),
        (SettingsPage::Sources, "Sources"),
        (SettingsPage::Appearance, "Appearance"),
        (SettingsPage::Updates, "Updates"),
        (SettingsPage::Uninstalled, "Uninstalled"),
        (SettingsPage::Help, "Help"),
    ];
    for (page, label) in pages {
        entries.push(PaletteEntry {
            label: format!("Settings: {label}"),
            hint: "Settings",
            keywords: label.to_ascii_lowercase(),
            kind: PaletteKind::Settings(page),
        });
    }
    for page in ToolPage::ALL {
        entries.push(PaletteEntry {
            label: format!("Tools: {}", page.label()),
            hint: "Tools",
            keywords: page.label().to_ascii_lowercase(),
            kind: PaletteKind::ToolPage(page),
        });
    }
    entries.push(PaletteEntry {
        label: "Tools: Broken entries".to_string(),
        hint: "Tools",
        keywords: "broken entries registry uninstall dead system doctor".to_string(),
        kind: PaletteKind::BrokenEntries,
    });
    entries.push(PaletteEntry {
        label: "Refresh current view".to_string(),
        hint: "Action",
        keywords: "refresh rescan reload".to_string(),
        kind: PaletteKind::Refresh,
    });
    entries.push(PaletteEntry {
        label: "Backups".to_string(),
        hint: "Action",
        keywords: "backups registry restore".to_string(),
        kind: PaletteKind::Backups,
    });
    entries.push(PaletteEntry {
        label: "Hunter mode".to_string(),
        hint: "Action",
        keywords: "hunter window process kill".to_string(),
        kind: PaletteKind::Hunter,
    });
    entries
}

/// Query tokens must all appear in `label keywords hint` (case-folded).
/// An empty query matches everything. Pure.
fn palette_matches(entry: &PaletteEntry, query: &str) -> bool {
    let haystack = format!("{} {} {}", entry.label, entry.keywords, entry.hint).to_lowercase();
    query
        .split_whitespace()
        .all(|token| haystack.contains(&token.to_ascii_lowercase()))
}

/// Filter `entries` by `query`, capped at `cap` rows. Pure.
fn filter_palette<'a>(
    entries: &'a [PaletteEntry],
    query: &str,
    cap: usize,
) -> Vec<&'a PaletteEntry> {
    entries
        .iter()
        .filter(|entry| palette_matches(entry, query))
        .take(cap)
        .collect()
}

/// Clamp a selected index into a list of `len` rows (0 when empty). Pure.
fn clamp_index(index: usize, len: usize) -> usize {
    if len == 0 { 0 } else { index.min(len - 1) }
}

impl PergoApp {
    /// All palette entries: fixed commands plus package rows matching the
    /// current query (bounded, so typing stays cheap on long lists).
    fn palette_entries(&self) -> Vec<PaletteEntry> {
        let mut entries = command_entries();
        let tokens: Vec<String> = self
            .palette_query
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();
        let matches_query = |name: &str, id: &str, source: &str| {
            tokens.iter().all(|token| {
                name.to_lowercase().contains(token)
                    || id.to_lowercase().contains(token)
                    || source.to_lowercase().contains(token)
            })
        };
        let mut updates = 0usize;
        for pkg in &self.packages {
            if updates >= 6 {
                break;
            }
            if matches_query(&pkg.name, &pkg.id, &pkg.source) {
                updates += 1;
                entries.push(PaletteEntry {
                    label: format!("Update: {} ({})", pkg.name, pkg.id),
                    hint: "Updates",
                    keywords: format!("{} {} {}", pkg.name, pkg.id, pkg.source).to_lowercase(),
                    kind: PaletteKind::Update {
                        source: pkg.source.clone(),
                        id: pkg.id.clone(),
                    },
                });
            }
        }
        let mut installed = 0usize;
        for item in &self.installed {
            if installed >= 6 {
                break;
            }
            if matches_query(&item.name, &item.id, &item.source) {
                installed += 1;
                entries.push(PaletteEntry {
                    label: format!("Installed: {} ({})", item.name, item.id),
                    hint: "Installed",
                    keywords: format!("{} {} {}", item.name, item.id, item.source).to_lowercase(),
                    kind: PaletteKind::Installed {
                        source: item.source.clone(),
                        id: item.id.clone(),
                    },
                });
            }
        }
        entries
    }

    fn palette_visible(&self) -> Vec<PaletteEntry> {
        let entries = self.palette_entries();
        filter_palette(&entries, &self.palette_query, PALETTE_CAP)
            .into_iter()
            .cloned()
            .collect()
    }

    fn palette_is_open(&self) -> bool {
        matches!(self.modal, Some(Modal::CommandPalette))
    }

    /// Ctrl+K: open the palette, or close it when already open. Ignored
    /// while any other modal is up.
    pub(in crate::gui) fn toggle_command_palette(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &self.modal {
            None => {
                self.palette_query.clear();
                self.palette_index = 0;
                let input = self.palette_input.clone();
                input.update(cx, |state, cx| state.set_value("", window, cx));
                self.modal = Some(Modal::CommandPalette);
                let handle = self.palette_input.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
                cx.notify();
            }
            Some(Modal::CommandPalette) => {
                self.modal = None;
                cx.notify();
            }
            Some(_) => {}
        }
    }

    pub(in crate::gui) fn palette_move(&mut self, delta: i32, cx: &mut Context<Self>) {
        if !self.palette_is_open() {
            return;
        }
        let len = self.palette_visible().len();
        if len == 0 {
            return;
        }
        let index = clamp_index(self.palette_index, len);
        self.palette_index = if delta > 0 {
            (index + 1).min(len - 1)
        } else {
            index.saturating_sub(1)
        };
        cx.notify();
    }

    /// Enter in the palette: run the selected entry.
    pub(in crate::gui) fn palette_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.palette_is_open() {
            return;
        }
        let visible = self.palette_visible();
        let Some(entry) = visible.get(clamp_index(self.palette_index, visible.len())) else {
            return;
        };
        let kind = entry.kind.clone();
        self.modal = None;
        self.run_palette_kind(kind, window, cx);
        cx.notify();
    }

    fn run_palette_kind(&mut self, kind: PaletteKind, window: &mut Window, cx: &mut Context<Self>) {
        match kind {
            PaletteKind::Tab(tab) => self.set_tab(tab, cx),
            PaletteKind::Settings(page) => self.open_settings_page(page, window, cx),
            PaletteKind::ToolPage(page) => {
                self.set_tab(Tab::Tools, cx);
                if page == ToolPage::SystemDoctor {
                    self.system_section = super::SystemDoctorSection::Path;
                }
                self.ensure_tool_page(page);
            }
            PaletteKind::BrokenEntries => {
                self.set_tab(Tab::Tools, cx);
                self.system_section = super::SystemDoctorSection::Broken;
                self.ensure_tool_page(ToolPage::SystemDoctor);
            }
            PaletteKind::Refresh => self.refresh(cx),
            PaletteKind::Backups => self.open_backups(),
            PaletteKind::Hunter => self.open_hunter(),
            PaletteKind::Update { source, id } => {
                self.set_tab(Tab::Updates, cx);
                for pkg in &mut self.packages {
                    pkg.selected = pkg.source == source && pkg.id == id;
                }
                self.bump_packages_generation();
            }
            PaletteKind::Installed { source, id } => {
                self.set_tab(Tab::Installed, cx);
                for item in &mut self.installed {
                    item.selected = item.source == source && item.id == id;
                }
                self.bump_installed_generation();
            }
        }
    }

    pub(super) fn render_command_palette(&self, cx: &mut Context<Self>) -> Div {
        let visible = self.palette_visible();
        let selected = clamp_index(self.palette_index, visible.len());
        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .gap(theme::GAP_XS)
            .overflow_y_scrollbar()
            .h(modal_list_height(self.viewport_height, 244.0));
        if visible.is_empty() {
            list = list.child(
                div()
                    .px(theme::LIST_ROW_PAD)
                    .py(theme::GAP_SM)
                    .text_size(theme::FS_13)
                    .text_color(theme::text_subtle())
                    .child("No matching commands."),
            );
        }
        for (idx, entry) in visible.iter().enumerate() {
            let is_selected = idx == selected;
            let kind = entry.kind.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("palette-row-{idx}")))
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .px(theme::LIST_ROW_PAD)
                    .py(theme::GAP_XS)
                    .rounded(theme::R_8)
                    .cursor_pointer()
                    .when(is_selected, |s| s.bg(theme::list_selection()))
                    .hover(|s| s.bg(theme::wash()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.modal = None;
                        this.run_palette_kind(kind.clone(), window, cx);
                        cx.notify();
                    }))
                    .child(
                        crate::ui::widgets::truncated_text(
                            SharedString::from(format!("palette-label-{idx}")),
                            entry.label.clone(),
                        )
                        .flex_1()
                        .text_size(theme::FS_13)
                        .text_color(theme::text()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(theme::FS_12)
                            .text_color(theme::text_subtle())
                            .child(entry.hint),
                    ),
            );
        }
        modal_panel_wide("Command palette")
            .child(search_box(
                &self.palette_input,
                !self.palette_query.is_empty(),
            ))
            .child(list)
            .child(
                div()
                    .text_size(theme::FS_12)
                    .text_color(theme::text_subtle())
                    .child("↑↓ navigate · Enter run · Esc close"),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        PaletteEntry, PaletteKind, clamp_index, command_entries, filter_palette, palette_matches,
    };

    #[test]
    fn palette_filter_matches_all_tokens_case_insensitively() {
        let entries = command_entries();
        let hits = filter_palette(&entries, "disk usage", 12);
        assert!(hits.iter().any(|e| e.label == "Disk usage"));
        let hits = filter_palette(&entries, "SETTINGS appearance", 12);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].label, "Settings: Appearance");
        // Token order does not matter; unmatched tokens exclude.
        assert_eq!(filter_palette(&entries, "appearance settings", 12).len(), 1);
        assert!(filter_palette(&entries, "zzz-no-match", 12).is_empty());
        assert_eq!(filter_palette(&entries, "", 3).len(), 3);
    }

    #[test]
    fn palette_matches_uses_keywords_and_hint() {
        let entry = PaletteEntry {
            label: "Installed".to_string(),
            hint: "Tab",
            keywords: "uninstall programs".to_string(),
            kind: PaletteKind::Tab(super::super::Tab::Installed),
        };
        assert!(palette_matches(&entry, "UNINSTALL"));
        assert!(palette_matches(&entry, "tab"));
        assert!(!palette_matches(&entry, "rollback"));
    }

    #[test]
    fn palette_index_clamps_without_wrapping() {
        assert_eq!(clamp_index(0, 0), 0);
        assert_eq!(clamp_index(9, 0), 0);
        assert_eq!(clamp_index(9, 4), 3);
        assert_eq!(clamp_index(2, 4), 2);
    }
}
