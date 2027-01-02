//! The desktop GUI: a GPUI window styled with the default theme tokens.
//!
//! Layout: a 48 px top bar over a translucent Mica or Acrylic backdrop, then a
//! sidebar card, the main work card, and a log card with 8 px gaps. Rows are
//! 32 px high with a rounded wash.

use crate::ui::backdrop;
use crate::ui::theme::{self, ButtonKind};
use crate::ui::themes::ThemeEntry;
use gpui_kit::assets::IconName as AssetIconName;
use gpui_kit::component::input::InputState;
use gpui_kit::component::slider::SliderState;
use gpui_kit::component::{Icon, IconName};
#[allow(clippy::wildcard_imports)]
use gpui_kit::prelude::*;
#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use log_format::LogLine;
use pergo_core::base::config::{Config, DEFAULT_WINDOW_SIZE, MIN_WINDOW_SIZE, fit_window_size};
use pergo_core::base::model::{
    AutorunEntry, BackupEntry, BrokenEntry, CleanItem, FreeSpaceDrive, FreeSpaceTarget,
    InstalledItem, JunkCategory, JunkGroup, LeftoverItem, Package, UnrecoverableItem, WindowInfo,
};
use pergo_core::cleanup::cleaner::CleanKind;
use pergo_core::messages::Mode;
use pergo_core::sources::cache::UninstallRecord;
use pergo_core::sources::catalog::InstallCandidate;
use pergo_core::sources::release::ReleaseInfo;
use pergo_core::sources::runtimes::{
    AvailableSection, RuntimeAction, RuntimeToolState, RuntimeVersion,
};
use pergo_core::sources::update;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;

mod autorun_view;
mod backups_modal;
mod bundle;
mod caches;
mod chrome;
mod column_menu;
mod columns;
mod command_palette;
mod disk_view;
mod font_picker;
mod hidden;
mod history;
mod hunter_modal;
mod install;
mod installed;
mod installed_columns;
mod leftovers;
mod log_format;
mod modals;
mod motion;
mod package_options;
mod package_view;
mod policy;
mod preview;
mod queue_modal;
mod reinstall;
mod retry;
mod runtimes_view;
mod scan;
mod settings;
mod state;
mod table;
mod tools_view;
mod workers;

actions!(
    pergo,
    [
        RefreshView,
        DismissModal,
        ToggleCommandPalette,
        PaletteNext,
        PalettePrevious,
        PaletteConfirm
    ]
);

/// Pick singular or plural text for a count.
pub(super) fn plural(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 { one } else { many }
}

/// Display label for a cleaner kind.
pub(super) fn cleaner_label(kind: CleanKind) -> &'static str {
    match kind {
        CleanKind::Browsers => "Browsers",
        CleanKind::Office => "Office",
        CleanKind::Windows => "Windows",
    }
}

/// One marked item on the Disk usage review modal: its path, its
/// allocated bytes, and why it cannot be recycled when blocked.
#[derive(Clone)]
pub(super) struct DiskReviewItem {
    pub(super) path: PathBuf,
    pub(super) bytes: u64,
    pub(super) blocked: Option<String>,
}

/// Extra view opened from the Updates sidebar. Only one can be active.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum UpdatesExtra {
    Hidden,
}

/// Open modal. One modal opens at a time; pickers open from Settings.
#[derive(Clone)]
pub(super) enum Modal {
    Settings,
    Confirm,
    ClearAppCache,
    ClearUninstalls,
    Uninstall(Package),
    ClearCaches {
        names: Vec<String>,
        groups: Vec<JunkGroup>,
    },
    Install(InstallCandidate),
    UninstallInstalled(Vec<InstalledItem>),
    RepairInstalled(Vec<InstalledItem>),
    /// Import a parsed package bundle, after confirmation.
    BundleImport(Box<pergo_core::base::bundle::Bundle>),
    /// Roll back one History operation to its recorded versions.
    RollbackConfirm(Box<pergo_core::system::history::OperationRecord>),
    /// Remove the selected PATH Doctor findings.
    PathFixConfirm(Vec<pergo_core::system::path_doctor::Finding>),
    /// Ctrl+K command palette.
    CommandPalette,
    LeftoverDelete,
    AutorunRemove(Vec<AutorunEntry>),
    Backups,
    Hunter,
    CleanerConfirm(CleanKind),
    FreeSpaceConfirm,
    UnrecoverableConfirm,
    BrokenEntriesDelete,
    InstallerTypeChanged(Package),
    RuntimeInstall(String),
    RuntimeRemove(Vec<RuntimeVersion>),
    RuntimeManagers,
    DiskUsageReview {
        items: Vec<DiskReviewItem>,
        permanent: bool,
    },
    /// Final confirmation before a permanent Disk usage delete.
    DiskPermanentConfirm(Vec<DiskReviewItem>),
    /// Confirm clearing every operation history record.
    ConfirmClearHistory,
    /// Move one JS global install to another manager, after confirmation.
    SwapManager {
        item: Box<InstalledItem>,
        target: String,
    },
    /// Confirm one destructive manager maintenance action.
    MaintenanceConfirm {
        action_id: String,
    },
    /// Edit per-package install options.
    PackageOptions(Box<package_options::OptionsDraft>),
    /// Offer failed operations that asked for a restart after the next boot.
    RetryAfterRestart(Vec<pergo_core::system::reboot::RetryEntry>),
}

/// One action waiting for the current job to finish. Payloads are captured
/// at click time; dispatch runs the same start path as an immediate click.
#[derive(Clone)]
pub(super) struct QueuedAction {
    pub(super) label: String,
    pub(super) kind: QueuedKind,
}

impl QueuedAction {
    /// Expand a bulk action into one entry per item, so a multi-select
    /// queued in one go looks and behaves like queueing each item
    /// independently (individually reorderable and cancellable). Single-item
    /// actions expand to themselves.
    pub(super) fn expand(self) -> Vec<QueuedAction> {
        let label = self.label;
        match self.kind {
            QueuedKind::Update(pkgs) if pkgs.len() > 1 => pkgs
                .into_iter()
                .map(|p| QueuedAction {
                    label: format!("Update {}", p.name),
                    kind: QueuedKind::Update(vec![p]),
                })
                .collect(),
            QueuedKind::UninstallInstalled(items) if items.len() > 1 => items
                .into_iter()
                .map(|it| QueuedAction {
                    label: format!("Uninstall {}", it.name),
                    kind: QueuedKind::UninstallInstalled(vec![it]),
                })
                .collect(),
            QueuedKind::ClearCaches { names, groups } if names.len() + groups.len() > 1 => {
                let mut out: Vec<QueuedAction> = names
                    .into_iter()
                    .map(|name| QueuedAction {
                        label: format!("Clear {name} cache"),
                        kind: QueuedKind::ClearCaches {
                            names: vec![name],
                            groups: Vec::new(),
                        },
                    })
                    .collect();
                out.extend(groups.into_iter().map(|group| QueuedAction {
                    label: format!("Clear {}", group.name),
                    kind: QueuedKind::ClearCaches {
                        names: Vec::new(),
                        groups: vec![group],
                    },
                }));
                out
            }
            QueuedKind::CleanerClean { kind, items } if items.len() > 1 => items
                .into_iter()
                .map(|item| QueuedAction {
                    label: format!("Clean {}", item.name),
                    kind: QueuedKind::CleanerClean {
                        kind,
                        items: vec![item],
                    },
                })
                .collect(),
            QueuedKind::FreeSpace(targets) if targets.len() > 1 => targets
                .into_iter()
                .map(|target| {
                    let label = format!("{} {}", target.method.action_label(), target.root);
                    QueuedAction {
                        label,
                        kind: QueuedKind::FreeSpace(vec![target]),
                    }
                })
                .collect(),
            QueuedKind::LeftoverDelete(items) if items.len() > 1 => items
                .into_iter()
                .map(|item| QueuedAction {
                    label: format!("Delete leftover · {}", item.path),
                    kind: QueuedKind::LeftoverDelete(vec![item]),
                })
                .collect(),
            QueuedKind::UnrecoverableDelete(items) if items.len() > 1 => items
                .into_iter()
                .map(|item| QueuedAction {
                    label: format!("Delete forever · {}", item.path),
                    kind: QueuedKind::UnrecoverableDelete(vec![item]),
                })
                .collect(),
            QueuedKind::DiskDelete { targets, permanent } if targets.len() > 1 => targets
                .into_iter()
                .map(|(path, bytes)| QueuedAction {
                    label: if permanent {
                        format!("Delete {} permanently", path.display())
                    } else {
                        format!("Recycle {}", path.display())
                    },
                    kind: QueuedKind::DiskDelete {
                        targets: vec![(path, bytes)],
                        permanent,
                    },
                })
                .collect(),
            QueuedKind::Runtime {
                tool,
                tool_label,
                action: RuntimeAction::Uninstall(specs),
            } if specs.len() > 1 => specs
                .into_iter()
                .map(|spec| QueuedAction {
                    label: format!("Uninstall {tool_label} {spec}"),
                    kind: QueuedKind::Runtime {
                        tool: tool.clone(),
                        tool_label: tool_label.clone(),
                        action: RuntimeAction::Uninstall(vec![spec]),
                    },
                })
                .collect(),
            kind => vec![QueuedAction { label, kind }],
        }
    }
}

#[derive(Clone)]
pub(super) enum QueuedKind {
    Update(Vec<Package>),
    UninstallPackage(Package),
    UninstallInstalled(Vec<InstalledItem>),
    RepairInstalled(Vec<InstalledItem>),
    InstallBundle(Vec<Package>),
    /// PATH Doctor removal of the selected findings.
    PathFix(Vec<pergo_core::system::path_doctor::Finding>),
    /// History rollback: downgrade packages with transient version pins.
    Rollback {
        packages: Vec<Package>,
        options: Vec<pergo_core::base::package_options::PackageOptions>,
        reinstall: bool,
    },
    ClearCaches {
        names: Vec<String>,
        groups: Vec<JunkGroup>,
    },
    InstallOne(InstallCandidate),
    CleanerClean {
        kind: CleanKind,
        items: Vec<CleanItem>,
    },
    FreeSpace(Vec<FreeSpaceTarget>),
    LeftoverDelete(Vec<LeftoverItem>),
    UnrecoverableDelete(Vec<UnrecoverableItem>),
    Tool(usize),
    /// One runtime manager action (install / uninstall / set default),
    /// captured with its tool so it can wait in the shared queue.
    Runtime {
        tool: String,
        tool_label: String,
        action: RuntimeAction,
    },
    AutorunRun(Vec<AutorunEntry>),
    AutorunRemove(Vec<AutorunEntry>),
    AutorunService {
        entries: Vec<AutorunEntry>,
        enable: bool,
    },
    AutorunTask {
        entries: Vec<AutorunEntry>,
        enable: bool,
    },
    BrokenDelete(Vec<BrokenEntry>),
    /// Remove marked Disk usage items: `(path, allocated bytes)` each.
    /// Recycled to the Recycle Bin by default, permanently when
    /// `permanent` is true (confirmed in its own modal first).
    DiskDelete {
        targets: Vec<(PathBuf, u64)>,
        permanent: bool,
    },
    /// Move one JS global install to another manager at the same version.
    SwapManager {
        item: Box<InstalledItem>,
        target: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum JobKind {
    Upgrade,
    Uninstall,
    Repair,
    Cache,
    ReinstallPnpm,
    Reinstall,
    Install,
    LeftoverDelete,
    Cleaner,
    FreeSpace,
    Unrecoverable,
    Tool,
    Runtime,
    Autorun,
    BrokenDelete,
    DiskDelete,
    DiskDeletePermanent,
    Swap,
    PathFix,
}

impl JobKind {
    /// Present-tense verb for status and log header lines, for example
    /// `Updating`.
    pub(super) fn present_participle(self) -> &'static str {
        match self {
            Self::Upgrade => "Updating",
            Self::Uninstall => "Uninstalling",
            Self::Repair => "Repairing",
            Self::Cache | Self::Cleaner => "Cleaning",
            Self::ReinstallPnpm | Self::Reinstall => "Reinstalling",
            Self::Install => "Installing",
            Self::DiskDelete => "Recycling",
            Self::DiskDeletePermanent
            | Self::LeftoverDelete
            | Self::Unrecoverable
            | Self::BrokenDelete => "Deleting",
            Self::Swap => "Moving",
            Self::FreeSpace | Self::Tool | Self::Runtime | Self::Autorun | Self::PathFix => {
                "Running"
            }
        }
    }
}

/// One package in the running job, with its own progress state.
#[derive(Clone)]
struct JobItem {
    source: String,
    id: String,
    name: String,
    state: pergo_core::messages::ItemState,
}

/// One action running now: its own item list, progress, and resource locks.
struct RunningJob {
    job_id: u64,
    kind: JobKind,
    label: String,
    items: Vec<JobItem>,
    progress: (usize, usize),
    started: Instant,
    resources: state::queue::ResourceSet,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Updates,
    Installed,
    Caches,
    Install,
    DiskUsage,
    Autorun,
    Tools,
    Runtimes,
    History,
}

/// State of the leftover scan view.
#[derive(Default)]
pub(super) struct LeftoverState {
    pub(super) names: Vec<String>,
    /// Icon keys matching `names`, when the scan started from known rows.
    pub(super) icon_keys: Vec<String>,
    pub(super) items: Vec<LeftoverItem>,
    pub(super) scanning: bool,
    pub(super) done: bool,
}

/// State of the Hunter mode picker.
#[derive(Default)]
pub(super) struct HunterState {
    pub(super) windows: Vec<WindowInfo>,
    pub(super) selected: Option<usize>,
}

/// Optional action shown in a toast. Clicking it downloads the newest Pergo
/// release and restarts into it.
#[derive(Clone)]
pub(super) struct ToastAction {
    pub(super) label: &'static str,
}

/// A short message shown in the bottom-right corner.
#[derive(Clone)]
pub(super) struct Toast {
    pub(super) text: String,
    pub(super) id: u64,
    pub(super) open: bool,
    pub(super) action: Option<ToastAction>,
}

/// Sidebar filter for the Autorun Manager.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AutorunFilter {
    All,
    Registry,
    Startup,
    Services,
    Tasks,
}

impl AutorunFilter {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Registry => "registry",
            Self::Startup => "startup",
            Self::Services => "services",
            Self::Tasks => "tasks",
        }
    }
}

/// Page shown inside the Tools tab.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolPage {
    Managers,
    WindowsTools,
    Browsers,
    Office,
    Windows,
    FreeSpace,
    Unrecoverable,
    SystemDoctor,
}

/// Section shown on the System Doctor page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SystemDoctorSection {
    /// PATH entries audit.
    #[default]
    Path,
    /// Broken uninstall registry entries.
    Broken,
}

impl ToolPage {
    pub(super) const ALL: [Self; 8] = [
        Self::Managers,
        Self::WindowsTools,
        Self::Browsers,
        Self::Office,
        Self::Windows,
        Self::FreeSpace,
        Self::Unrecoverable,
        Self::SystemDoctor,
    ];

    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Managers => "tool-managers",
            Self::WindowsTools => "tool-windows-tools",
            Self::Browsers => "tool-browsers",
            Self::Office => "tool-office",
            Self::Windows => "tool-windows",
            Self::FreeSpace => "tool-free-space",
            Self::Unrecoverable => "tool-unrecoverable",
            Self::SystemDoctor => "tool-system-doctor",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Managers => "Managers",
            Self::WindowsTools => "Windows tools",
            Self::Browsers => "Browsers cleaner",
            Self::Office => "Office cleaner",
            Self::Windows => "Windows cleaner",
            Self::FreeSpace => "Zero Write and Trim",
            Self::Unrecoverable => "Unrecoverable delete",
            Self::SystemDoctor => "System Doctor",
        }
    }
}

/// Active section of the Caches tab sidebar.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) enum CacheView {
    #[default]
    AllCaches,
    Manager(String),
    Junk(Option<JunkCategory>),
}

/// Cache key for `filtered_indices`: everything the result depends on.
/// `generation` bumps at every package-list mutation site; the lengths,
/// policy values, and saved rules hash are a belt-and-braces check on top.
#[derive(PartialEq)]
pub(super) struct PackagesIndicesKey {
    generation: u64,
    len: usize,
    filter: String,
    source_filter: Option<String>,
    sort: Option<(columns::Column, bool)>,
    min_release_age_days: u32,
    rules_hash: u64,
}

pub struct PergoApp {
    packages: Vec<Package>,
    /// Bumped whenever the package list or its policy inputs change;
    /// part of the `filtered_indices` cache key.
    packages_generation: u64,
    /// Memoized `filtered_indices` result for the current key.
    filtered_packages_cache: std::cell::RefCell<Option<(PackagesIndicesKey, Vec<usize>)>>,
    tab: Tab,
    installed: Vec<InstalledItem>,
    installed_raw: Vec<InstalledItem>,
    /// Installed sidebar filter: show only rows installed more than once.
    installed_duplicates_only: bool,
    /// `source|id` keys of deduped rows in a duplicate group, recomputed
    /// with every dedupe refresh.
    installed_duplicate_keys: std::collections::HashSet<String>,
    installed_cached: bool,
    installed_loaded: bool,
    installed_scanning: bool,
    installed_rescan: bool,
    installed_progress: (usize, usize),
    installed_scanning_name: String,
    /// Bumped whenever the installed list contents change; part of the
    /// `installed_indices` cache key.
    installed_generation: u64,
    /// Memoized `installed_indices` result for the current key, so the
    /// filter/sort over thousands of rows runs once per change, not
    /// several times per frame.
    installed_indices_cache:
        std::cell::RefCell<Option<(installed::InstalledIndicesKey, Vec<usize>)>>,
    status: String,
    mode: Mode,
    /// Visible log lines, capped for rendering.
    log: Vec<LogLine>,
    /// Every log line of this session, for Copy log, Save log, and auto-save.
    session_log: Vec<LogLine>,
    /// Session log file path while auto-save is on.
    auto_log_path: Option<std::path::PathBuf>,
    /// Buffered writer for the session log file while auto-save is on.
    auto_log_file: Option<std::io::BufWriter<std::fs::File>>,
    /// Last installed-list dedupe during a scan, debouncing per-source runs.
    last_dedupe: Option<Instant>,
    filter: Entity<InputState>,
    filter_text: String,
    managers_found: Vec<String>,
    rx: Receiver<pergo_core::messages::AppMsg>,
    tx: Sender<pergo_core::messages::AppMsg>,
    config: Config,
    viewport_width: f32,
    /// Last rendered window height, for sizing modals to the window.
    viewport_height: f32,
    scan_progress: (usize, usize),
    scanning_name: String,
    progress: (usize, usize),
    job_items: Vec<JobItem>,
    running_jobs: Vec<RunningJob>,
    next_job_id: u64,
    /// Locks of the action being dispatched right now.
    dispatch_resources: Option<state::queue::ResourceSet>,
    collapsed: HashSet<String>,
    /// Row currently hovered during a Columns popover drag: (row index,
    /// token) for the insertion indicator and its expiry timer.
    column_drag_over: Option<(usize, u64)>,
    /// Whether each list groups rows by source (Updates, Installed, Install).
    updates_grouped: bool,
    installed_grouped: bool,
    install_grouped: bool,
    caches_grouped: bool,
    autorun_grouped: bool,
    cache_selected: HashSet<String>,
    cache_view: CacheView,
    source_filter: Option<String>,
    junk: Vec<JunkGroup>,
    junk_scanned: bool,
    cache_stats: HashMap<String, (u64, usize)>,
    cache_dirs: HashMap<String, Vec<PathBuf>>,
    cache_stats_in_flight: usize,
    cache_stats_loaded: bool,
    cache_stats_rescan: bool,
    updates_extra: Option<UpdatesExtra>,
    /// History rows loaded from disk; refreshed when dirty and opened.
    history_loaded: bool,
    history_records: Vec<pergo_core::system::history::OperationRecord>,
    history_dirty: bool,
    retry_entries: Vec<pergo_core::system::reboot::RetryEntry>,
    retry_prompt_pending: bool,
    history_expanded: HashSet<u64>,
    history_sort: Option<(history::HistoryColumn, bool)>,
    /// Programs uninstalled through Pergo, newest first.
    uninstalled: Vec<UninstallRecord>,
    log_scroll: ScrollHandle,
    /// Auto-scroll the log to the newest line. Paused while the user reads
    /// above the bottom; resumes on scroll-back-to-bottom or via the
    /// floating button. One state for the one log card, in every view.
    log_follow: bool,
    updates_scroll: table::TableScroll,
    installed_scroll: table::TableScroll,
    leftovers_scroll: table::TableScroll,
    hidden_scroll: table::TableScroll,
    autorun_scroll: table::TableScroll,
    runtimes_scroll: table::TableScroll,
    caches_scroll: table::TableScroll,
    install_scroll: table::TableScroll,
    log_focus: FocusHandle,
    log_copied: bool,
    log_expanded: bool,
    /// Log panel fills the whole body area, hiding the main content.
    log_fullscreen: bool,
    toast: Option<Toast>,
    toast_seq: u64,
    /// Latest Pergo release from the startup or manual update check.
    app_latest: Option<update::AppRelease>,
    /// True while the update check runs.
    app_update_checking: bool,
    /// Error from the last update check.
    app_update_error: Option<String>,
    /// True while the update downloads and restarts into the new exe.
    app_update_installing: bool,
    /// Version already announced in an update toast this session.
    app_notified_version: Option<String>,
    job: JobKind,
    modal: Option<Modal>,
    settings_page: settings::SettingsPage,
    fonts: Vec<String>,
    fonts_loading: bool,
    font_filter: Entity<InputState>,
    font_query: String,
    /// Ctrl+K palette search input and selection cursor.
    palette_input: Entity<InputState>,
    palette_query: String,
    palette_index: usize,
    /// Font picker accordion expanded on the Appearance settings page.
    font_expanded: bool,
    /// Font size slider state (percent of the default text size).
    font_size_slider: Entity<SliderState>,
    /// Editable percent field beside the font size slider.
    font_scale_input: Entity<InputState>,
    themes: Vec<ThemeEntry>,
    themes_loading: bool,
    themes_loaded: bool,
    theme_name: String,
    theme_error: Option<String>,
    glass_input: Entity<InputState>,
    backdrop: backdrop::BackdropState,
    theme_filter: Entity<InputState>,
    theme_query: String,
    help_filter: Entity<InputState>,
    help_query: String,
    uninstalled_filter: Entity<InputState>,
    uninstalled_query: String,
    package_info: HashMap<String, ReleaseInfo>,
    supply_chain_cache:
        std::cell::RefCell<Option<Vec<pergo_core::sources::supply_chain::PolicyStatus>>>,
    /// Per-manager cooldown days in the Settings supply-chain inputs,
    /// parallel to `sources::supply_chain::POLICIES`.
    supply_chain_inputs: Vec<Entity<InputState>>,
    supply_chain_days: Vec<u32>,
    supply_chain_probing: bool,
    supply_chain_busy: bool,
    /// Manager whose row is applying/re-checking after an Apply/Remove,
    /// so only that row shows a checking state.
    supply_chain_rechecking: Option<&'static str>,
    data_moving: bool,
    info_pending: HashSet<String>,
    resize_origin: Option<columns::ResizeOrigin>,
    sort: Option<(columns::Column, bool)>,
    view_resize: Option<table::ResizeOrigin>,
    view_sort: Option<(table::Column, bool)>,
    install: install::InstallState,
    icons: HashMap<String, Arc<Image>>,
    icons_requested: HashSet<String>,
    /// Installed size computations currently running, keyed by (source, id).
    size_in_flight: HashSet<(String, String)>,
    /// Rows whose size fill was already attempted for the current list, so
    /// a computed zero is not recomputed every render.
    size_attempted: HashSet<(String, String)>,
    /// Actions waiting for the current job to finish, shown in the queue panel.
    queue: Vec<QueuedAction>,
    /// When true, queued actions do not start automatically.
    queue_paused: bool,
    /// Packages waiting for an install method prompt, in failure order.
    installer_type_changed: Vec<Package>,
    /// True when an install method prompt paused the queue itself, so
    /// resolving the last prompt may resume it.
    installer_auto_paused: bool,
    /// True when duration samples changed since the config was last saved.
    durations_dirty: bool,
    /// Start of the current job step (last `PROGRESS x/y` change).
    step_started: Option<Instant>,
    /// Start of the currently running job item and its (source, id) key.
    item_started: Option<Instant>,
    item_key: Option<(String, String)>,
    /// Updates-scan timing: scan start and last finish-message time. Sources
    /// run in parallel, so intervals between finish messages are the step
    /// unit for estimation.
    upd_scan_started: Option<Instant>,
    upd_step_started: Option<Instant>,
    /// Installed-scan timing, mirroring the updates-scan fields.
    inst_scan_started: Option<Instant>,
    inst_step_started: Option<Instant>,
    leftovers_open: bool,
    leftovers: LeftoverState,
    hunter: HunterState,
    backups: Vec<BackupEntry>,
    autorun: Vec<AutorunEntry>,
    autorun_filter: AutorunFilter,
    autorun_loaded: bool,
    runtimes: Vec<RuntimeToolState>,
    runtimes_loaded: bool,
    runtimes_loading: bool,
    runtimes_pending: usize,
    runtime_tool: String,
    runtime_install_filter: Entity<InputState>,
    runtime_install_query: String,
    runtime_available: Vec<AvailableSection>,
    runtime_available_loading: bool,
    /// The runtime action currently running through the shared queue, if
    /// any (`Mode::Updating` + `JobKind::Runtime` carry the busy state).
    runtime_running: Option<(String, RuntimeAction)>,
    tool_page: ToolPage,
    /// Active section of the System Doctor page.
    system_section: SystemDoctorSection,
    browser_items: Vec<CleanItem>,
    browser_scanned: bool,
    office_items: Vec<CleanItem>,
    office_scanned: bool,
    windows_items: Vec<CleanItem>,
    windows_scanned: bool,
    free_space_drives: Vec<FreeSpaceDrive>,
    free_space_scanned: bool,
    free_space_passes: u8,
    unrecoverable: Vec<UnrecoverableItem>,
    broken_entries: Vec<BrokenEntry>,
    broken_scanned: bool,
    /// PATH Doctor findings from the last scan.
    path_findings: Vec<pergo_core::system::path_doctor::Finding>,
    /// PATH Doctor findings checked for removal.
    path_selected: std::collections::HashSet<pergo_core::system::path_doctor::Finding>,
    path_loaded: bool,
    broken_scanning: bool,
    /// Saved manager health shown on Tools > Managers.
    manager_health: pergo_core::system::manager_health::ManagerHealth,
    manager_health_loaded: bool,
    /// Maintenance action id while a maintenance command runs.
    maintenance_running: Option<String>,
    cleaner_job: Option<CleanKind>,
    /// Disk usage tab state (scan, navigation, marks).
    disk: disk_view::DiskUsageState,
    /// Keyboard focus handle for the Disk usage treemap canvas.
    disk_focus: FocusHandle,
    preview_index: usize,
    stop_requested: bool,
    busy: Option<String>,
    /// Start of the current lightweight scan (`busy`), for its progress pulse.
    busy_started: Option<Instant>,
    /// Debounce token for saving the main window size after a resize.
    window_size_seq: u64,
    /// True when the saved window size changed and is not written yet.
    window_size_dirty: bool,
    _subscriptions: Vec<Subscription>,
}

/// Open the main window. Called from `main` for default (GUI) mode.
pub fn run() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-r", RefreshView, None),
                KeyBinding::new("escape", DismissModal, None),
                KeyBinding::new("ctrl-k", ToggleCommandPalette, None),
                KeyBinding::new("down", PaletteNext, None),
                KeyBinding::new("up", PalettePrevious, None),
                KeyBinding::new("enter", PaletteConfirm, None),
            ]);
            // Global action handlers run even when no element has focus. A root
            // element handler is skipped when the focus path starts above it.
            let app_slot: Rc<RefCell<Option<WeakEntity<PergoApp>>>> = Rc::new(RefCell::new(None));
            let refresh_slot = Rc::clone(&app_slot);
            cx.on_action(move |_: &RefreshView, cx: &mut App| {
                let app = refresh_slot.borrow().clone();
                if let Some(app) = app {
                    let _ = app.update(cx, PergoApp::refresh_shortcut);
                }
            });
            let dismiss_slot = Rc::clone(&app_slot);
            cx.on_action(move |_: &DismissModal, cx: &mut App| {
                let app = dismiss_slot.borrow().clone();
                let Some(weak) = app else {
                    return;
                };
                cx.defer(move |cx| {
                    let Some(app) = weak.upgrade() else {
                        return;
                    };
                    let _ = cx.with_window(app.entity_id(), |window, cx| {
                        app.update(cx, |this, cx| this.dismiss_modal(window, cx));
                    });
                });
            });
            // Command palette keys. Next/Previous only move the cursor
            // while the palette is open; Confirm and Toggle need the
            // window (focus and Settings page opens), so they defer like
            // DismissModal. Enter/arrow bindings are inert otherwise:
            // the handlers check the open modal first.
            let palette_slot = Rc::clone(&app_slot);
            cx.on_action(move |_: &ToggleCommandPalette, cx: &mut App| {
                let app = palette_slot.borrow().clone();
                let Some(weak) = app else { return };
                cx.defer(move |cx| {
                    let Some(app) = weak.upgrade() else { return };
                    let _ = cx.with_window(app.entity_id(), |window, cx| {
                        app.update(cx, |this, cx| this.toggle_command_palette(window, cx));
                    });
                });
            });
            let palette_next_slot = Rc::clone(&app_slot);
            cx.on_action(move |_: &PaletteNext, cx: &mut App| {
                let app = palette_next_slot.borrow().clone();
                if let Some(app) = app {
                    let _ = app.update(cx, |this, cx| this.palette_move(1, cx));
                }
            });
            let palette_prev_slot = Rc::clone(&app_slot);
            cx.on_action(move |_: &PalettePrevious, cx: &mut App| {
                let app = palette_prev_slot.borrow().clone();
                if let Some(app) = app {
                    let _ = app.update(cx, |this, cx| this.palette_move(-1, cx));
                }
            });
            let palette_confirm_slot = Rc::clone(&app_slot);
            cx.on_action(move |_: &PaletteConfirm, cx: &mut App| {
                let app = palette_confirm_slot.borrow().clone();
                let Some(weak) = app else { return };
                cx.defer(move |cx| {
                    let Some(app) = weak.upgrade() else { return };
                    let _ = cx.with_window(app.entity_id(), |window, cx| {
                        app.update(cx, |this, cx| this.palette_confirm(window, cx));
                    });
                });
            });
            let config = Config::load();
            let desired = config.saved_window_size().unwrap_or(DEFAULT_WINDOW_SIZE);
            // On a small display, shrink toward a share of the usable area
            // instead of filling the whole screen (see `fit_window_size`).
            let visible = cx.primary_display().map(|display| {
                let size = display.visible_bounds().size;
                [f32::from(size.width), f32::from(size.height)]
            });
            let [window_width, window_height] = match visible {
                Some(visible) => fit_window_size(desired, visible),
                None => desired,
            };
            theme::apply(cx);
            theme::set_font(cx, config.font_family.as_deref());
            // Pick the window appearance for the material this PC can draw.
            // Unsupported systems start opaque instead of flashing transparent.
            let initial_backdrop = backdrop::effective_mode(config.backdrop);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(window_width), px(window_height)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Pergo".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_decorations: Some(WindowDecorations::Client),
                window_min_size: Some(size(px(MIN_WINDOW_SIZE[0]), px(MIN_WINDOW_SIZE[1]))),
                // Non-opaque appearances let GPUI clear to transparent so the
                // backdrop shows through; `PergoApp` applies the DWM material.
                window_background: initial_backdrop.window_background(),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                // `TitlebarOptions.title` is not applied as the Win32 window
                // text in client-decorations mode, so set it explicitly or
                // the taskbar falls back to showing "pergo.exe".
                window.set_window_title("Pergo");
                window.activate_window();
                let app = cx.new(|cx| PergoApp::new(window, cx));
                *app_slot.borrow_mut() = Some(app.downgrade());
                app
            })
            .detach_and_log_err(cx);
        });
}

impl Render for PergoApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.viewport_width = f32::from(window.bounds().size.width);
        self.viewport_height = f32::from(window.bounds().size.height);
        self.ensure_size_fill();
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::frame())
            .child(self.render_top_bar(window, cx))
            .child(self.render_body(window, cx));
        if let Some(modal) = self.modal.clone() {
            root = root.child(self.render_modal(modal, window, cx));
        }
        if let Some(toast) = self.toast.clone() {
            let sample = motion::presence(
                SharedString::from(format!("toast-{}", toast.id)),
                toast.open,
                motion::TOAST,
                window,
                cx,
            );
            if sample.should_render() {
                let toast_id = toast.id;
                let is_update = toast.action.is_some();
                let mut content = div()
                    .flex()
                    .items_center()
                    .gap(theme::GAP_SM)
                    .child(
                        Icon::new(if is_update {
                            IconName::Info
                        } else {
                            IconName::Check
                        })
                        .size(px(14.))
                        .text_color(if is_update {
                            theme::signal()
                        } else {
                            theme::synced()
                        }),
                    )
                    .child(
                        div()
                            .text_size(theme::FS_13)
                            .text_color(theme::text())
                            .child(toast.text.clone()),
                    );
                if let Some(action) = toast.action.clone() {
                    content = content.child(
                        theme::button_with_icon(
                            SharedString::from(format!("toast-action-{toast_id}")),
                            AssetIconName::ArrowDownToLine,
                            action.label,
                            ButtonKind::Primary,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(toast) = this.toast.as_mut()
                                && toast.id == toast_id
                            {
                                toast.open = false;
                            }
                            this.start_app_update(cx);
                            cx.notify();
                        })),
                    );
                }
                root = root.child(motion::toast_element(sample.progress, content));
            } else {
                self.toast = None;
            }
        }
        root
    }
}
