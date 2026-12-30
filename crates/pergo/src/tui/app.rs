use crate::base::config::{AutoSelect, Config};
use crate::base::elevate;
use crate::base::model::{CleanItem, InstalledItem, JunkGroup, LeftoverItem, Package};
use crate::base::util;
use crate::cleanup::cleaner::CleanKind;
use crate::managers;
use crate::sources::catalog::InstallCandidate;
use crate::sources::release::ReleaseInfo;
use crate::sources::supply_chain::PolicyStatus;
use std::sync::mpsc::{self, Receiver, Sender};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Scanning,
    Ready,
    Updating,
    Done,
    Settings,
    Confirm,
}

/// State of one package in a running update or uninstall job.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ItemState {
    /// The job has not reached this package yet.
    Pending,
    /// The package is being worked on. The value is its own progress (0.0..=1.0)
    /// when the package manager reports it.
    Running(Option<f32>),
    /// The package finished without errors.
    Done,
    /// The package command failed.
    Failed,
}

#[derive(Debug)]
pub enum AppMsg {
    Managers(Vec<String>),
    Scanning {
        name: String,
        index: usize,
        total: usize,
    },
    Packages(Vec<Package>),
    ScanError(String),
    ScanDone,
    /// Release date and extra metadata for one package.
    ReleaseInfo {
        source: String,
        id: String,
        info: ReleaseInfo,
    },
    /// Results of an Install tab search from one source.
    InstallSearchChunk {
        search_id: u64,
        source: String,
        results: Vec<InstallCandidate>,
        errors: Vec<String>,
    },
    /// End of an Install tab search. Lists sources that timed out.
    InstallSearchDone {
        search_id: u64,
        timed_out: Vec<String>,
    },
    /// Extra details for one Install tab result.
    InstallDetails {
        source: String,
        id: String,
        info: ReleaseInfo,
    },
    InstalledScanning {
        name: String,
        index: usize,
        total: usize,
    },
    /// Rows from one Installed source, after its scan finishes.
    InstalledSource {
        source: String,
        result: Result<Vec<InstalledItem>, String>,
    },
    InstalledScanDone,
    /// A leftover scan started for these target names.
    LeftoversStarted {
        names: Vec<String>,
    },
    /// Leftover scan finished.
    LeftoversDone(Vec<LeftoverItem>),
    /// One leftover item was removed.
    LeftoverDeleted {
        path: String,
        ok: bool,
    },
    /// Leftover removal finished.
    LeftoversDeleteDone {
        ok: usize,
        fail: usize,
    },
    /// Junk scan finished.
    JunkGroups(Vec<JunkGroup>),
    /// Broken registry entry scan finished.
    BrokenEntries(Vec<crate::base::model::BrokenEntry>),
    /// Autorun scan finished.
    AutorunLoaded(Vec<crate::base::model::AutorunEntry>),
    /// Lazily computed installed sizes: ((source, id), size in KB) per row.
    InstalledSizes(Vec<((String, String), u64)>),
    /// Byte and file count for one package manager cache.
    CacheStat {
        name: String,
        bytes: u64,
        files: usize,
    },
    /// Installed theme list loaded from disk.
    Themes(Vec<crate::ui::themes::ThemeEntry>),
    /// Installed font families loaded from DirectWrite.
    Fonts(Vec<String>),
    /// Supply-chain policy probe finished (Settings > Sources).
    SupplyChainProbed(Vec<PolicyStatus>),
    /// A supply-chain Apply/Remove finished on a background thread.
    SupplyChainApplied {
        result: Result<String, String>,
    },
    /// One runtime manager's detection finished (`None` = not present).
    RuntimeToolLoaded {
        tool: &'static str,
        state: Option<crate::sources::runtimes::RuntimeToolState>,
    },
    /// Installable versions fetched for one runtime manager, grouped
    /// into picker sections (Suggested/LTS/Stable/Pre-release, series).
    RuntimeAvailable {
        tool: String,
        sections: Vec<crate::sources::runtimes::AvailableSection>,
    },
    /// A runtime action (install/uninstall/set default) finished.
    RuntimeActionDone {
        label: String,
        result: Result<(), String>,
    },
    /// Cleaner scan finished.
    CleanItems {
        kind: CleanKind,
        items: Vec<CleanItem>,
    },
    /// Cleaner clean finished.
    CleanDone {
        kind: CleanKind,
        removed: usize,
        errors: usize,
    },
    /// Zero Write and Trim finished.
    FreeSpaceDone {
        bytes: u64,
        errors: usize,
    },
    /// Unrecoverable Delete finished.
    UnrecoverableDone {
        ok: usize,
        fail: usize,
    },
    /// In-app Windows tool finished.
    ToolDone {
        name: String,
        ok: bool,
        error: Option<String>,
    },
    /// A shell launch finished on a background thread.
    ShellOpened {
        label: String,
        error: Option<String>,
    },
    /// A batch of extracted icons as `(key, PNG bytes)`.
    ProgramIcons(Vec<(String, Vec<u8>)>),
    UpdateProgress(String),
    /// A package in the running job changed state or reported progress.
    UpdateItem {
        source: String,
        id: String,
        state: ItemState,
    },
    /// A package was updated or uninstalled successfully.
    Updated {
        source: String,
        id: String,
    },
    /// A winget upgrade failed because the new version uses a different
    /// install method. The GUI offers to uninstall and reinstall instead.
    InstallerTypeChanged {
        pkg: Package,
    },
    UpdateFinished {
        ok: usize,
        fail: usize,
    },
    /// Result of checking GitHub Releases for a newer Pergo version.
    AppUpdate(Result<crate::sources::update::AppRelease, String>),
    /// Result of downloading and starting the Pergo self-update.
    AppUpdateInstalled(Result<(), String>),
}

#[allow(clippy::struct_excessive_bools)]
pub struct App {
    pub packages: Vec<Package>,
    pub cursor: usize,
    pub status: String,
    pub mode: Mode,
    pub log: Vec<String>,
    pub filter: String,
    pub editing_filter: bool,
    pub progress: (usize, usize),
    pub scan_progress: (usize, usize),
    pub scanning_name: String,
    pub managers_found: Vec<String>,
    pub should_quit: bool,
    pub rx: Receiver<AppMsg>,
    pub tx: Sender<AppMsg>,
    pub config: Config,
    pub show_help: bool,
    pub settings_cursor: usize,
    pub confirm_pending: bool,
}

impl App {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let config = Config::load();
        let enabled = config.enabled_managers.clone();
        crate::sources::scan::spawn_update_scan(tx.clone(), enabled);
        Self {
            packages: Vec::new(),
            cursor: 0,
            status: "Detecting package managers and scanning for updates...".to_string(),
            mode: Mode::Scanning,
            log: Vec::new(),
            filter: String::new(),
            editing_filter: false,
            progress: (0, 0),
            scan_progress: (0, 0),
            scanning_name: String::new(),
            managers_found: Vec::new(),
            should_quit: false,
            rx,
            tx,
            config,
            show_help: false,
            settings_cursor: 0,
            confirm_pending: false,
        }
    }

    pub fn handle_msg(&mut self, msg: AppMsg) {
        match msg {
            AppMsg::Managers(m) => self.managers_found = m,
            AppMsg::Scanning { name, index, total } => {
                self.scanning_name = name;
                self.scan_progress = (index, total);
                self.status = format!("Scanned {} ({}/{})...", self.scanning_name, index, total);
            }
            AppMsg::Packages(pkgs) => {
                self.packages.extend(pkgs);
            }
            AppMsg::ScanError(e) => {
                self.log.push(format!("ERR: {e}"));
            }
            AppMsg::ScanDone => {
                if self.config.auto_select == AutoSelect::All {
                    for p in &mut self.packages {
                        p.selected = true;
                    }
                }
                self.mode = Mode::Ready;
                let sel = self.packages.iter().filter(|p| p.selected).count();
                self.status = format!(
                    "{} upgrades available, {} selected. Space=toggle, u=update, a=all, r=refresh, /=filter, s=settings, ?=help, q=quit",
                    self.packages.len(),
                    sel
                );
            }
            AppMsg::UpdateProgress(line) => {
                if let Some(rest) = line.strip_prefix("PROGRESS ")
                    && let Some((a, b)) = rest.split_once('/')
                    && let (Ok(x), Ok(y)) = (a.parse::<usize>(), b.parse::<usize>())
                {
                    self.progress = (x, y);
                }
                self.log.push(line);
            }
            AppMsg::Updated { .. }
            | AppMsg::InstallerTypeChanged { .. }
            | AppMsg::UpdateItem { .. }
            | AppMsg::ReleaseInfo { .. }
            | AppMsg::InstalledScanning { .. }
            | AppMsg::InstalledSource { .. }
            | AppMsg::InstalledScanDone
            | AppMsg::InstallSearchChunk { .. }
            | AppMsg::InstallSearchDone { .. }
            | AppMsg::InstallDetails { .. }
            | AppMsg::LeftoversStarted { .. }
            | AppMsg::LeftoversDone(_)
            | AppMsg::LeftoverDeleted { .. }
            | AppMsg::LeftoversDeleteDone { .. }
            | AppMsg::JunkGroups(_)
            | AppMsg::BrokenEntries(_)
            | AppMsg::AutorunLoaded(_)
            | AppMsg::InstalledSizes(_)
            | AppMsg::CacheStat { .. }
            | AppMsg::Themes(_)
            | AppMsg::Fonts(_)
            | AppMsg::SupplyChainProbed(_)
            | AppMsg::SupplyChainApplied { .. }
            | AppMsg::RuntimeToolLoaded { .. }
            | AppMsg::RuntimeAvailable { .. }
            | AppMsg::RuntimeActionDone { .. }
            | AppMsg::CleanItems { .. }
            | AppMsg::CleanDone { .. }
            | AppMsg::FreeSpaceDone { .. }
            | AppMsg::UnrecoverableDone { .. }
            | AppMsg::ToolDone { .. }
            | AppMsg::ShellOpened { .. }
            | AppMsg::ProgramIcons(_)
            | AppMsg::AppUpdate(_)
            | AppMsg::AppUpdateInstalled(_) => {}
            AppMsg::UpdateFinished { ok, fail } => {
                self.mode = Mode::Done;
                self.status = format!(
                    "Update finished: {ok} ok, {fail} failed. Press r to refresh or q to quit"
                );
            }
        }
    }

    pub fn drain_messages(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            self.handle_msg(m);
        }
    }

    pub fn filtered_indices(&self) -> Vec<usize> {
        if self.filter.is_empty() {
            (0..self.packages.len()).collect()
        } else {
            let f = self.filter.to_lowercase();
            (0..self.packages.len())
                .filter(|&i| {
                    let p = &self.packages[i];
                    p.name.to_lowercase().contains(&f)
                        || p.id.to_lowercase().contains(&f)
                        || p.source.to_lowercase().contains(&f)
                })
                .collect()
        }
    }

    pub fn toggle_current(&mut self) {
        let idxs = self.filtered_indices();
        if let Some(&i) = idxs.get(self.cursor) {
            self.packages[i].selected = !self.packages[i].selected;
        }
        self.refresh_status_counts();
    }

    pub fn toggle_all(&mut self) {
        let idxs = self.filtered_indices();
        let all_sel = !idxs.is_empty() && idxs.iter().all(|&i| self.packages[i].selected);
        for &i in &idxs {
            self.packages[i].selected = !all_sel;
        }
        self.refresh_status_counts();
    }

    pub fn move_cursor(&mut self, delta: isize) {
        let n = self.filtered_indices().len();
        if n == 0 {
            return;
        }
        let new = (self.cursor as isize + delta).clamp(0, n as isize - 1) as usize;
        self.cursor = new;
    }

    pub fn refresh_status_counts(&mut self) {
        if self.mode == Mode::Ready || self.mode == Mode::Done {
            let sel = self.packages.iter().filter(|p| p.selected).count();
            self.status = format!(
                "{} upgrades available, {} selected.",
                self.packages.len(),
                sel
            );
        }
    }

    pub fn start_update(&mut self) {
        if self.mode != Mode::Ready {
            return;
        }
        let selected: Vec<Package> = self
            .packages
            .iter()
            .filter(|p| p.selected)
            .cloned()
            .collect();
        if selected.is_empty() {
            self.status = "No packages selected.".to_string();
            return;
        }
        if self.config.confirm_before_update {
            self.confirm_pending = true;
            self.mode = Mode::Confirm;
            return;
        }
        self.do_update(selected);
    }

    pub fn confirm_update(&mut self) {
        let selected: Vec<Package> = self
            .packages
            .iter()
            .filter(|p| p.selected)
            .cloned()
            .collect();
        self.confirm_pending = false;
        self.do_update(selected);
    }

    pub fn cancel_confirm(&mut self) {
        self.confirm_pending = false;
        self.mode = Mode::Ready;
        self.refresh_status_counts();
    }

    fn do_update(&mut self, selected: Vec<Package>) {
        self.mode = Mode::Updating;
        self.log.clear();
        self.progress = (0, selected.len());
        self.status = format!(
            "Updating {} packages...",
            util::format_count(selected.len())
        );
        spawn_update(selected, self.tx.clone(), self.config.stop_on_error);
    }

    pub fn refresh(&mut self) {
        if self.mode == Mode::Scanning {
            return;
        }
        self.packages.clear();
        self.cursor = 0;
        self.log.clear();
        self.mode = Mode::Scanning;
        self.status = "Refreshing...".to_string();
        let enabled = self.config.enabled_managers.clone();
        crate::sources::scan::spawn_update_scan(self.tx.clone(), enabled);
    }

    // Settings helpers
    pub fn settings_rows(&self) -> Vec<(String, bool)> {
        // returns (label, is_on) for toggleable rows
        let mut rows = Vec::new();
        let all_managers = ["winget", "scoop", "choco", "uv", "npm", "pnpm", "pip"];
        let labels = ["Winget", "Scoop", "Chocolatey", "uv", "npm", "pnpm", "pip"];
        for (m, lab) in all_managers.iter().zip(labels.iter()) {
            rows.push((format!("Manager: {lab}"), self.config.is_manager_enabled(m)));
        }
        rows.push((
            format!(
                "Auto select all on scan: {}",
                if self.config.auto_select == AutoSelect::All {
                    "on"
                } else {
                    "off"
                }
            ),
            self.config.auto_select == AutoSelect::All,
        ));
        rows.push((
            format!(
                "Confirm before update: {}",
                if self.config.confirm_before_update {
                    "on"
                } else {
                    "off"
                }
            ),
            self.config.confirm_before_update,
        ));
        rows.push((
            format!(
                "Stop on first error: {}",
                if self.config.stop_on_error {
                    "on"
                } else {
                    "off"
                }
            ),
            self.config.stop_on_error,
        ));
        rows
    }

    pub fn toggle_setting(&mut self) {
        let idx = self.settings_cursor;
        let all_managers = ["winget", "scoop", "choco", "uv", "npm", "pnpm", "pip"];
        let n_mgr = all_managers.len();
        if idx < n_mgr {
            let name = all_managers[idx];
            if self.config.is_manager_enabled(name) {
                self.config.enabled_managers.retain(|m| m != name);
            } else {
                self.config.enabled_managers.push(name.to_string());
            }
        } else if idx == n_mgr {
            self.config.auto_select = if self.config.auto_select == AutoSelect::All {
                AutoSelect::None
            } else {
                AutoSelect::All
            };
        } else if idx == n_mgr + 1 {
            self.config.confirm_before_update = !self.config.confirm_before_update;
        } else if idx == n_mgr + 2 {
            self.config.stop_on_error = !self.config.stop_on_error;
        }
        self.config.save();
    }

    pub fn open_settings(&mut self) {
        self.mode = Mode::Settings;
        self.settings_cursor = 0;
    }

    pub fn close_settings(&mut self) {
        self.mode = Mode::Ready;
    }
}

fn spawn_update(selected: Vec<Package>, tx: Sender<AppMsg>, stop_on_error: bool) {
    std::thread::spawn(move || {
        let managers = managers::all_managers();
        let mut ok = 0usize;
        let mut fail = 0usize;
        let total = selected.len();
        // choco needs administrator rights. When Pergo is not elevated, run all
        // choco packages of this job in one elevated helper (one UAC prompt).
        let elevated = elevate::is_elevated();
        let needs_admin = |p: &Package| !elevated && p.source == "choco";
        let mut admin_done = false;
        let mut stopped = false;
        for (i, pkg) in selected.iter().enumerate() {
            if needs_admin(pkg) {
                if admin_done {
                    continue;
                }
                admin_done = true;
                let count = selected[i..].iter().filter(|p| needs_admin(p)).count();
                let _ = tx.send(AppMsg::UpdateProgress(format!(
                    "[{}/{}] Updating {count} choco package(s) with administrator rights",
                    i + 1,
                    total
                )));
                let _ = tx.send(AppMsg::UpdateProgress(
                    "    If Windows asks for permission, choose Yes.".to_string(),
                ));
                let mut log = |line: String| {
                    let _ = tx.send(AppMsg::UpdateProgress(line));
                };
                match elevate::run_batch(&selected, i, "upgrade", stop_on_error, &mut log) {
                    Ok(results) => {
                        if results.len() < count {
                            stopped = true;
                        }
                        for r in &results {
                            if r.ok {
                                ok += 1;
                                let _ = tx.send(AppMsg::Updated {
                                    source: r.source.clone(),
                                    id: r.id.clone(),
                                });
                            } else {
                                fail += 1;
                            }
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(AppMsg::UpdateProgress(format!("    FAIL choco: {e}")));
                        fail += count;
                    }
                }
                if let Some(last) = (i..total).filter(|&k| needs_admin(&selected[k])).max() {
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "PROGRESS {}/{total}",
                        last + 1
                    )));
                }
                if stopped {
                    break;
                }
                continue;
            }
            let _ = tx.send(AppMsg::UpdateProgress(format!(
                "[{}/{}] Updating {} ({}) via {}",
                i + 1,
                total,
                pkg.name,
                pkg.id,
                pkg.source
            )));
            let mgr = managers.iter().find(|m| {
                m.name() == pkg.source || (m.name() == "winget" && pkg.source == "msstore")
            });
            let mut log = |line: String| {
                let _ = tx.send(AppMsg::UpdateProgress(format!("    {line}")));
            };
            let res = match mgr {
                Some(m) => m.upgrade(pkg, &mut log),
                None => Err("manager not found".to_string()),
            };
            match res {
                Ok(()) => {
                    ok += 1;
                    let _ = tx.send(AppMsg::UpdateProgress(format!("    ok: {}", pkg.id)));
                    let _ = tx.send(AppMsg::Updated {
                        source: pkg.source.clone(),
                        id: pkg.id.clone(),
                    });
                }
                Err(e) => {
                    fail += 1;
                    let _ = tx.send(AppMsg::UpdateProgress(format!(
                        "    FAIL {}: {}",
                        pkg.id, e
                    )));
                    if stop_on_error {
                        break;
                    }
                }
            }
            let _ = tx.send(AppMsg::UpdateProgress(format!(
                "PROGRESS {}/{}",
                i + 1,
                total
            )));
        }
        let _ = tx.send(AppMsg::UpdateFinished { ok, fail });
    });
}
