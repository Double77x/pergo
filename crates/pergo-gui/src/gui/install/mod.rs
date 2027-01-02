//! Install tab: search stores and install new packages.
//!
//! Search state, debounce, per-source result chunks, details loading, and
//! install confirmation live here. Columns, widths, sorting, and resizing
//! are in `columns`; the sidebar, results card, and rows are in `render`.

mod columns;
mod render;

use super::package_options::saved_options_summary;
use super::workers::spawn_job_gui;
use super::{JobKind, Modal, PergoApp, QueuedAction, QueuedKind};
use crate::ui::theme::{self, ButtonKind};
use columns::{InstallColumn, InstallResizeOrigin};
use gpui_kit::component::input::InputState;
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use pergo_core::messages::Mode;
use pergo_core::sources::catalog::{self, InstallCandidate};
use pergo_core::sources::release::{self, ReleaseInfo, info_key};
use std::collections::HashSet;

const TABLE_GAP: f32 = 8.0;
const COL_ACTION: f32 = 72.0;

/// Search and result state for the Install tab.
pub(super) struct InstallState {
    input: Entity<InputState>,
    text: String,
    query: String,
    /// Number of the newest search. Messages for older searches are ignored.
    search_id: u64,
    /// Number of the newest pending keystroke timer.
    debounce_id: u64,
    results: Vec<InstallCandidate>,
    pub(super) searching: bool,
    searched: bool,
    selected: Option<usize>,
    pending: HashSet<String>,
    /// Rows that already asked for full details.
    details_tried: HashSet<String>,
    /// Sources that have not sent their search results yet.
    pending_sources: Vec<String>,
    /// Active sort column and direction (`true` = ascending).
    sort: Option<(InstallColumn, bool)>,
    resize_origin: Option<InstallResizeOrigin>,
}

impl InstallState {
    pub(super) fn new(input: Entity<InputState>) -> Self {
        Self {
            input,
            text: String::new(),
            query: String::new(),
            search_id: 0,
            debounce_id: 0,
            results: Vec::new(),
            searching: false,
            searched: false,
            selected: None,
            pending: HashSet::new(),
            details_tried: HashSet::new(),
            pending_sources: Vec::new(),
            sort: None,
            resize_origin: None,
        }
    }

    pub(super) fn set_text(&mut self, text: &str) {
        self.text = text.to_string();
    }

    /// Clear the selected result when it is this candidate, as happens
    /// when the candidate joins the queue or starts installing.
    pub(super) fn clear_selection_for(&mut self, source: &str, id: &str) {
        if self
            .selected
            .and_then(|idx| self.results.get(idx))
            .is_some_and(|candidate| candidate.source == source && candidate.id == id)
        {
            self.selected = None;
        }
    }
}

impl PergoApp {
    /// The selected search result and whether its details are still loading.
    pub(super) fn install_preview_candidate(&self) -> Option<(&InstallCandidate, bool)> {
        let candidate = self
            .install
            .selected
            .and_then(|idx| self.install.results.get(idx))?;
        let pending = self
            .install
            .pending
            .contains(&info_key(&candidate.source, &candidate.id));
        Some((candidate, pending))
    }

    /// True when the Install tab can start a new search or install.
    pub(super) fn install_ready(&self) -> bool {
        self.mode == Mode::Ready && !self.install.searching
    }

    /// Mark search results that are already present in the installed or
    /// update-scan lists, so their Install button can be greyed out.
    /// Called when candidates arrive and when those lists change; a
    /// result installed during this session is marked by the `Updated`
    /// drain arm instead (the lists drop the row on update/install).
    pub(super) fn mark_installed_candidates(&mut self) {
        if self.install.results.is_empty() {
            return;
        }
        let mut present: HashSet<String> = HashSet::new();
        for item in &self.installed {
            present.insert(info_key(&item.source, &item.id.to_lowercase()));
        }
        for item in &self.installed_raw {
            present.insert(info_key(&item.source, &item.id.to_lowercase()));
        }
        for pkg in &self.packages {
            present.insert(info_key(&pkg.source, &pkg.id.to_lowercase()));
        }
        for candidate in &mut self.install.results {
            if !candidate.installed
                && present.contains(&info_key(&candidate.source, &candidate.id.to_lowercase()))
            {
                candidate.installed = true;
            }
        }
    }

    /// Record one candidate's installed state directly, for outcomes the
    /// list-based marking cannot see (the lists drop the row on update).
    pub(super) fn mark_candidate_installed(&mut self, source: &str, id: &str, installed: bool) {
        if let Some(candidate) = self
            .install
            .results
            .iter_mut()
            .find(|c| c.source == source && c.id.eq_ignore_ascii_case(id))
        {
            candidate.installed = installed;
        }
    }

    /// True while a package install from this tab is running. Only then
    /// does search pause: a new search would clear the results list that
    /// shows the running install. Searches during any other job (updates,
    /// uninstalls, cache clears) run straight away; they only query the
    /// managers, and install actions queue behind the running job.
    pub(super) fn install_job_running(&self) -> bool {
        self.running_jobs
            .iter()
            .any(|job| job.kind == JobKind::Install)
    }
}

impl PergoApp {
    /// Run a search 400 ms after typing stops.
    pub(super) fn on_install_text_changed(&mut self, text: &str, cx: &mut Context<Self>) {
        self.install.set_text(text);
        self.install.debounce_id += 1;
        let id = self.install.debounce_id;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.install.debounce_id != id
                    || this.tab != super::Tab::Install
                    || this.install_job_running()
                {
                    return;
                }
                let query = this.install.text.trim();
                if query.is_empty() {
                    // Clearing the text (the box's clear button, or deleting
                    // it all) empties the results and cancels any search
                    // still in flight, like an empty manual search.
                    this.install.search_id += 1;
                    this.install.results.clear();
                    this.install.selected = None;
                    this.install.pending.clear();
                    this.install.details_tried.clear();
                    this.install.pending_sources.clear();
                    this.install.searching = false;
                    this.install.searched = false;
                    this.install.query.clear();
                    cx.notify();
                    return;
                }
                if query == this.install.query && (this.install.searching || this.install.searched)
                {
                    return;
                }
                this.run_install_search(cx);
            });
        })
        .detach();
    }

    pub(super) fn run_install_search(&mut self, cx: &mut Context<Self>) {
        if self.install_job_running() {
            return;
        }
        let query = self.install.text.trim().to_string();
        // Start a new search even when an older one is still running.
        self.install.debounce_id += 1;
        self.install.search_id += 1;
        self.install.results.clear();
        self.install.selected = None;
        self.install.pending.clear();
        self.install.details_tried.clear();
        self.install.pending_sources.clear();
        if query.is_empty() {
            self.install.searching = false;
            self.install.searched = false;
            self.install.query.clear();
            cx.notify();
            return;
        }
        self.install.query.clone_from(&query);
        self.install.searching = true;
        self.install.searched = false;
        self.install.pending_sources = catalog::search_sources(&self.config.enabled_managers);
        self.source_filter = None;
        self.push_log(format!("Searching for \"{query}\"..."));
        catalog::spawn_search(
            self.tx.clone(),
            self.install.search_id,
            query,
            self.config.enabled_managers.clone(),
        );
        cx.notify();
    }

    pub(super) fn on_install_search_chunk(
        &mut self,
        search_id: u64,
        source: &str,
        results: Vec<InstallCandidate>,
        errors: Vec<String>,
    ) {
        if search_id != self.install.search_id {
            return;
        }
        let found = results.len();
        self.push_log(format!(
            "{source}: {} {} from search",
            pergo_core::base::util::format_count(found),
            super::plural(found, "result", "results")
        ));
        self.install.pending_sources.retain(|s| s != source);
        let mut lookup = Vec::new();
        for candidate in results {
            let seen = self
                .install
                .results
                .iter()
                .any(|c| c.source == candidate.source && c.id == candidate.id);
            if seen {
                continue;
            }
            // Enrich results in the background, like the Updates scan, so
            // downloads and dates fill in without clicking every row.
            // Results arrive merged via `on_release_info`.
            if candidate.needs_details()
                && self
                    .install
                    .details_tried
                    .insert(info_key(&candidate.source, &candidate.id))
            {
                lookup.push(candidate.to_package());
            }
            self.install.results.push(candidate);
        }
        if !lookup.is_empty() {
            release::spawn_lookup(self.tx.clone(), lookup);
        }
        self.mark_installed_candidates();
        if !errors.is_empty() {
            for error in errors {
                self.push_log(format!("ERR: {error}"));
            }
        }
    }

    pub(super) fn on_install_search_done(&mut self, search_id: u64, timed_out: &[String]) {
        if search_id != self.install.search_id {
            return;
        }
        self.install.searching = false;
        self.install.searched = true;
        self.install.pending_sources.clear();
        if !timed_out.is_empty() {
            for source in timed_out {
                self.push_log(format!("ERR: {source}: search timed out"));
            }
        }
        let total = self.install.results.len();
        self.push_log(format!(
            "Search finished: {} {} for \"{}\".",
            pergo_core::base::util::format_count(total),
            super::plural(total, "result", "results"),
            self.install.query
        ));
    }

    pub(super) fn on_install_details(&mut self, source: &str, id: &str, info: &ReleaseInfo) {
        self.install.pending.remove(&info_key(source, id));
        if let Some(candidate) = self
            .install
            .results
            .iter_mut()
            .find(|c| c.source == source && c.id == id)
        {
            candidate.merge_details(info);
        }
    }

    fn select_install_result(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(candidate) = self.install.results.get(idx).cloned() else {
            return;
        };
        self.install.selected = Some(idx);
        let key = info_key(&candidate.source, &candidate.id);
        if candidate.needs_details() && self.install.details_tried.insert(key.clone()) {
            self.install.pending.insert(key.clone());
            let accepted = catalog::spawn_details(
                self.tx.clone(),
                candidate.source,
                candidate.id,
                candidate.version,
            );
            if !accepted {
                // No lookup is running for this row: clear the loading
                // state so reselecting it can try again.
                self.install.pending.remove(&key);
                self.install.details_tried.remove(&key);
            }
        }
        cx.notify();
    }

    pub(super) fn request_install(&mut self, candidate: InstallCandidate, cx: &mut Context<Self>) {
        if self.queue_busy() {
            let label = format!("Install {} ({})", candidate.name, candidate.source);
            self.queue_or_run(
                QueuedAction {
                    label,
                    kind: QueuedKind::InstallOne(candidate),
                },
                cx,
            );
            return;
        }
        self.modal = Some(Modal::Install(candidate));
        cx.notify();
    }

    pub(super) fn do_install(&mut self, candidate: &InstallCandidate, cx: &mut Context<Self>) {
        if self.queue_busy() {
            let label = format!("Install {} ({})", candidate.name, candidate.source);
            self.queue_or_run(
                QueuedAction {
                    label,
                    kind: QueuedKind::InstallOne(candidate.clone()),
                },
                cx,
            );
            return;
        }
        self.start_install_candidate(candidate, cx);
    }

    /// Start an install from the dispatcher (no queue check, so a queued
    /// install never re-queues itself while another job runs).
    pub(super) fn start_install_candidate(
        &mut self,
        candidate: &InstallCandidate,
        cx: &mut Context<Self>,
    ) {
        self.install
            .clear_selection_for(&candidate.source, &candidate.id);
        let pkg = candidate.to_package();
        let name = pkg.name.clone();
        self.status = format!("Installing {name}...");
        let items = Self::package_job_items(std::slice::from_ref(&pkg));
        let job_id =
            self.begin_running_job(JobKind::Install, format!("Installing {name}"), items, 1);
        self.push_log_run(format!("Installing {name}"));
        spawn_job_gui(
            vec![pkg],
            JobKind::Install,
            self.tx.clone(),
            false,
            None,
            Vec::new(),
            job_id,
        );
        cx.notify();
    }

    pub(super) fn render_install_confirm(
        &self,
        candidate: &InstallCandidate,
        cx: &mut Context<Self>,
    ) -> Div {
        let candidate = candidate.clone();
        let saved = self
            .config
            .package_options_for(&candidate.source, &candidate.id);
        let version = saved
            .and_then(|options| options.version.clone())
            .filter(|version| !version.trim().is_empty())
            .unwrap_or_else(|| {
                if candidate.version.trim().is_empty() {
                    "latest".to_string()
                } else {
                    candidate.version.clone()
                }
            });
        let options_summary = saved_options_summary(saved);
        let admin_note = if candidate.source == "choco" {
            " Windows may ask for administrator permission."
        } else {
            ""
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(theme::GAP_MD)
            .w(theme::MODAL_W)
            .max_w_full()
            .max_h_full()
            .p(theme::MODAL_PAD)
            .rounded(theme::R_12)
            .bg(theme::overlay())
            .border_1()
            .border_color(theme::line())
            .shadow(theme::elev_dialog())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(theme::type_title(div()).child("Install package"))
            .child(
                div()
                    .text_size(rems(0.8125))
                    .text_color(theme::text_muted())
                    .child(format!(
                        "Install {} ({}) version {version} via {}?{admin_note}",
                        candidate.name, candidate.id, candidate.source
                    )),
            );
        if let Some(summary) = options_summary {
            panel = panel.child(
                div()
                    .text_size(rems(0.8125))
                    .text_color(theme::text_muted())
                    .child(format!("Options: {summary}")),
            );
        }
        let options_name = candidate.name.clone();
        let options_source = candidate.source.clone();
        let options_id = candidate.id.clone();
        panel.child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    theme::button("install-options", "Options...", ButtonKind::Standard).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.open_package_options(
                                options_name.clone(),
                                options_source.clone(),
                                options_id.clone(),
                                window,
                                cx,
                            );
                        }),
                    ),
                )
                .child(
                    theme::button("install-cancel", "Cancel", ButtonKind::Standard).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    theme::button("install-ok", "Install", ButtonKind::Primary).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.modal = None;
                            this.do_install(&candidate, cx);
                            cx.notify();
                        }),
                    ),
                ),
        )
    }
}
