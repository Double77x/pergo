//! Data types shared by the scanners, workers, and the GUI.

use crate::system::registry::{Root, View};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A package with an available update or a catalog entry.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Package {
    /// Display name.
    pub name: String,
    /// Package identifier used by its manager.
    pub id: String,
    /// Installed version.
    pub current: String,
    /// Newest available version.
    pub available: String,
    /// Manager name, for example `winget`.
    pub source: String,
    /// Selected for batch actions.
    pub selected: bool,
}

/// An installed program read from the Windows uninstall registry keys.
#[derive(Clone, Debug)]
pub struct InstalledProgram {
    /// Display name.
    pub name: String,
    /// Publisher, or an empty string when unknown.
    pub publisher: String,
    /// Installed version.
    pub version: String,
    /// Install date as stored by the installer.
    pub install_date: String,
    /// Estimated size in kilobytes.
    pub size_kb: u64,
    /// Install folder, possibly with environment variables.
    pub install_location: String,
    /// Command that starts the built-in uninstaller.
    pub uninstall_string: String,
    /// Quiet uninstall command, when present.
    pub quiet_uninstall_string: String,
    /// Icon path from the registry, possibly with an `,index` suffix.
    pub display_icon: String,
    /// Website link from the registry.
    pub website: String,
    /// Comment or description from the registry.
    pub comment: String,
    /// Installer type shown in the Installer column.
    pub installer: String,
    /// True for a Microsoft Store (MSIX/Appx) package.
    pub store_app: bool,
    /// Full package name for Microsoft Store apps.
    pub package_full_name: String,
    /// Package family name for Microsoft Store apps.
    pub package_family_name: String,
    /// Full registry path shown to the user, for example `HKLM\...\Uninstall\{GUID}`.
    pub registry_key: String,
    /// Key path under the root hive.
    pub key_path: String,
    /// Root hive that holds the entry.
    pub root: Root,
    /// Registry view of the entry.
    pub view: View,
    /// `All users` or `Current user`.
    pub scope: &'static str,
    /// `64-bit` or `32-bit`.
    pub arch: &'static str,
    /// Windows component flag from the registry.
    pub system_component: bool,
    /// True when Windows Installer owns the product.
    pub windows_installer: bool,
    /// Selected for batch actions.
    pub selected: bool,
}

impl InstalledProgram {
    /// Stable key used to look up the icon of this program.
    pub fn icon_key(&self) -> String {
        if self.store_app {
            self.package_full_name.clone()
        } else {
            self.registry_key.clone()
        }
    }
}

/// Reference to one registry key.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RegistryRef {
    /// Root hive.
    pub root: Root,
    /// Key path under the root hive.
    pub key_path: String,
    /// Registry view.
    pub view: View,
}

impl RegistryRef {
    /// Full registry path such as `HKLM\Software\Vendor\App`.
    pub fn display(&self) -> String {
        format!("{}\\{}", self.root.short(), self.key_path)
    }
}

/// One orphaned or broken uninstall registry entry.
#[derive(Clone, Debug, Default)]
pub struct BrokenEntry {
    /// Display name.
    pub name: String,
    /// Publisher, when present.
    pub publisher: String,
    /// Installed version, when present.
    pub version: String,
    /// Why the entry is treated as broken.
    pub reason: String,
    /// Full registry path shown to the user.
    pub registry_key: String,
    /// Registry key reference for removal.
    pub registry: Option<RegistryRef>,
    /// Selected for removal.
    pub selected: bool,
}

/// One row of the Installed inventory, from any source.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InstalledItem {
    /// Manager name, `programs`, or `ms_store`.
    pub source: String,
    /// Identifier used by its source or manager.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Publisher.
    pub publisher: String,
    /// Installed version.
    pub version: String,
    /// Estimated size in kilobytes.
    pub size_kb: u64,
    /// Install date as stored by the installer.
    pub install_date: String,
    /// Website link.
    pub website: String,
    /// Comment or description.
    pub comment: String,
    /// Installer type.
    pub installer: String,
    /// Icon path from the registry, possibly with an `,index` suffix.
    pub display_icon: String,
    /// Uninstall command.
    pub uninstall_command: String,
    /// Quiet uninstall command.
    pub quiet_uninstall_command: String,
    /// Full registry path or Store package key.
    pub registry_key: String,
    /// Registry key reference for registry rows.
    pub registry_ref: Option<RegistryRef>,
    /// Install folder.
    pub install_location: String,
    /// `All users`, `Current user`, or `Microsoft Store`.
    pub scope: String,
    /// `64-bit`, `32-bit`, `ARM64`, or `Neutral`.
    pub arch: String,
    /// True for a Microsoft Store package.
    pub store_app: bool,
    /// Full package name for Store apps.
    pub package_full_name: String,
    /// Package family name for Store apps.
    pub package_family_name: String,
    /// Windows component flag from the registry.
    pub system_component: bool,
    /// Key used to look up the app icon.
    pub icon_key: String,
    /// Selected for batch actions.
    pub selected: bool,
}

fn scope_static(scope: &str) -> &'static str {
    match scope {
        "Current user" => "Current user",
        "Microsoft Store" => "Microsoft Store",
        _ => "All users",
    }
}

fn arch_static(arch: &str) -> &'static str {
    match arch {
        "32-bit" => "32-bit",
        "ARM64" => "ARM64",
        "Neutral" => "Neutral",
        _ => "64-bit",
    }
}

impl InstalledItem {
    /// Build a row from a registry program or Store package.
    pub fn from_program(p: &InstalledProgram) -> Self {
        let source = if p.store_app { "ms_store" } else { "programs" };
        let id = if p.store_app {
            p.package_family_name.clone()
        } else {
            p.registry_key.clone()
        };
        let registry_ref = (!p.store_app && !p.key_path.is_empty()).then(|| RegistryRef {
            root: p.root,
            key_path: p.key_path.clone(),
            view: p.view,
        });
        Self {
            source: source.to_string(),
            id,
            name: p.name.clone(),
            publisher: p.publisher.clone(),
            version: p.version.clone(),
            size_kb: p.size_kb,
            install_date: p.install_date.clone(),
            website: p.website.clone(),
            comment: p.comment.clone(),
            installer: p.installer.clone(),
            display_icon: p.display_icon.clone(),
            uninstall_command: p.uninstall_string.clone(),
            quiet_uninstall_command: p.quiet_uninstall_string.clone(),
            registry_key: p.registry_key.clone(),
            registry_ref,
            install_location: p.install_location.clone(),
            scope: p.scope.to_string(),
            arch: p.arch.to_string(),
            store_app: p.store_app,
            package_full_name: p.package_full_name.clone(),
            package_family_name: p.package_family_name.clone(),
            system_component: p.system_component,
            icon_key: p.icon_key(),
            selected: p.selected,
        }
    }

    /// Build a minimal row from a package manager package.
    pub fn from_package(pkg: &Package) -> Self {
        Self {
            source: pkg.source.clone(),
            id: pkg.id.clone(),
            name: pkg.name.clone(),
            version: pkg.current.clone(),
            icon_key: format!("{}|{}", pkg.source, pkg.id),
            selected: pkg.selected,
            ..Self::default()
        }
    }

    /// Registry program view used by the cleanup and uninstall helpers.
    pub fn to_program(&self) -> InstalledProgram {
        let (root, key_path, view) = match &self.registry_ref {
            Some(r) => (r.root, r.key_path.clone(), r.view),
            None => (Root::Hkcu, String::new(), View::Bit64),
        };
        let windows_installer = self.installer.eq_ignore_ascii_case("Windows Installer");
        InstalledProgram {
            name: self.name.clone(),
            publisher: self.publisher.clone(),
            version: self.version.clone(),
            install_date: self.install_date.clone(),
            size_kb: self.size_kb,
            install_location: self.install_location.clone(),
            uninstall_string: self.uninstall_command.clone(),
            quiet_uninstall_string: self.quiet_uninstall_command.clone(),
            display_icon: self.display_icon.clone(),
            website: self.website.clone(),
            comment: self.comment.clone(),
            installer: self.installer.clone(),
            store_app: self.store_app,
            package_full_name: self.package_full_name.clone(),
            package_family_name: self.package_family_name.clone(),
            registry_key: self.registry_key.clone(),
            key_path,
            root,
            view,
            scope: scope_static(&self.scope),
            arch: arch_static(&self.arch),
            system_component: self.system_component,
            windows_installer,
            selected: self.selected,
        }
    }
}

/// Information captured before an uninstall so leftover cleanup still works
/// after the uninstall removes the registry entry or package data.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CleanupTarget {
    /// Source the item came from.
    pub source: String,
    /// Display name.
    pub name: String,
    /// Source identifier.
    pub id: String,
    /// Publisher.
    pub publisher: String,
    /// Installed version.
    pub version: String,
    /// Install folders to inspect.
    pub install_locations: Vec<PathBuf>,
    /// Uninstall commands to inspect for executable folders.
    pub uninstall_commands: Vec<String>,
    /// Registry keys that belong to the item.
    pub registry_keys: Vec<RegistryRef>,
    /// Package family name for Store apps.
    pub store_family: Option<String>,
    /// Full package name for Store apps.
    pub store_full_name: Option<String>,
    /// Source-specific folders (scoop apps, choco lib, npm global, and so on).
    pub source_roots: Vec<PathBuf>,
    /// Extra search tokens.
    pub tokens: Vec<String>,
}

/// Kind of an item found by the leftover scanner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftoverKind {
    /// Registry key.
    RegistryKey,
    /// Registry value inside a key.
    RegistryValue,
    /// File system folder.
    Folder,
    /// File system file.
    File,
}

impl LeftoverKind {
    /// Label shown in the leftovers table.
    pub fn label(self) -> &'static str {
        match self {
            Self::RegistryKey => "Registry key",
            Self::RegistryValue => "Registry value",
            Self::Folder => "Folder",
            Self::File => "File",
        }
    }

    /// Sort order between kinds.
    pub fn order(self) -> u8 {
        match self {
            Self::RegistryKey => 0,
            Self::RegistryValue => 1,
            Self::Folder => 2,
            Self::File => 3,
        }
    }
}

/// One item found by the leftover scanner.
#[derive(Clone, Debug)]
pub struct LeftoverItem {
    /// Registry key or file system item.
    pub kind: LeftoverKind,
    /// Full path shown to the user.
    pub path: String,
    /// Extra information such as the item size.
    pub detail: String,
    /// Root hive for registry keys.
    pub root: Option<Root>,
    /// Key path under the root hive for registry keys.
    pub key_path: String,
    /// Value name for a registry value item.
    pub value_name: String,
    /// Registry view for registry keys.
    pub view: View,
    /// Selected for deletion.
    pub selected: bool,
    /// Size in bytes for files and folders.
    pub size: u64,
}

/// Where an autorun entry starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutorunKind {
    /// Registry `Run` key.
    Run,
    /// Registry `RunOnce` key.
    RunOnce,
    /// Startup folder file.
    StartupFile,
    /// Windows service.
    Service,
    /// Scheduled task (Task Scheduler).
    ScheduledTask,
}

impl AutorunKind {
    /// Label shown in the autorun table.
    pub fn label(self) -> &'static str {
        match self {
            Self::Run => "Registry run",
            Self::RunOnce => "Run once",
            Self::StartupFile => "Startup file",
            Self::Service => "Service",
            Self::ScheduledTask => "Scheduled task",
        }
    }
}

/// One startup item shown in the Autorun Manager.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AutorunEntry {
    /// Stable identifier.
    pub id: String,
    /// Entry name.
    pub name: String,
    /// Command, file path, or service image path.
    pub command: String,
    /// Registry key path or startup folder.
    pub location: String,
    /// Entry kind.
    pub kind: AutorunKind,
    /// `All users` or `Current user`.
    pub user: String,
    /// Description shown in the autorun table.
    pub description: String,
    /// Publisher or owner shown in the autorun table.
    pub publisher: String,
    /// Running, stopped, or invalid status.
    pub status: String,
    /// Logon account for services.
    pub account: String,
    /// Root hive for registry entries.
    pub root: Option<Root>,
    /// Registry key path under the root hive.
    pub key_path: String,
    /// Registry value name.
    pub value_name: String,
    /// Registry view.
    pub view: View,
    /// Service key name for services.
    pub service_name: String,
    /// Service start type: 0 boot, 1 system, 2 auto, 3 manual, 4 disabled.
    pub start: Option<u32>,
    /// Scheduled tasks: whether the task is enabled. Unused (`true`) else.
    pub enabled: bool,
    /// Scheduled tasks: short trigger summary (for example `Daily 08:00`).
    pub trigger: String,
    /// Scheduled tasks: next run time label, empty when none is known.
    pub next_run: String,
    /// Scheduled tasks: full task path (`\Folder\Name`) used by `schtasks`.
    pub task_path: String,
    /// Selected for batch actions.
    pub selected: bool,
}

impl AutorunEntry {
    /// Human label for the service start type.
    pub fn start_label(&self) -> String {
        match self.start {
            Some(0) => "Boot".to_string(),
            Some(1) => "System".to_string(),
            Some(2) => "Automatic".to_string(),
            Some(3) => "Manual".to_string(),
            Some(4) => "Disabled".to_string(),
            _ => "-".to_string(),
        }
    }
}

/// Category of junk files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum JunkCategory {
    /// Current user temp folder.
    UserTemp,
    /// The user profile's `.cache` folder (XDG-style developer caches).
    ProfileCache,
    /// Developer tool caches outside the package managers.
    DevCache,
    /// Windows temp folder.
    WindowsTemp,
    /// Browser caches.
    BrowserCache,
    /// Crash dumps and Windows Error Reporting files.
    CrashDumps,
    /// Thumbnail and icon caches.
    ExplorerCache,
    /// Recent file shortcuts.
    RecentFiles,
    /// Windows Update download cache.
    UpdateCache,
    /// Graphics shader caches.
    ShaderCache,
    /// Prefetch files.
    Prefetch,
    /// Loose junk files matched by the junk extension rules.
    JunkFiles,
    /// Recycle Bin.
    RecycleBin,
}

impl JunkCategory {
    /// All categories in display order.
    pub const ALL: [Self; 13] = [
        Self::UserTemp,
        Self::ProfileCache,
        Self::DevCache,
        Self::WindowsTemp,
        Self::BrowserCache,
        Self::CrashDumps,
        Self::ExplorerCache,
        Self::RecentFiles,
        Self::UpdateCache,
        Self::ShaderCache,
        Self::Prefetch,
        Self::JunkFiles,
        Self::RecycleBin,
    ];

    /// Category label.
    pub fn label(self) -> &'static str {
        match self {
            Self::UserTemp => "User temp",
            Self::ProfileCache => "Profile cache",
            Self::DevCache => "Developer caches",
            Self::WindowsTemp => "Windows temp",
            Self::BrowserCache => "Browser cache",
            Self::CrashDumps => "Crash dumps",
            Self::ExplorerCache => "Explorer cache",
            Self::RecentFiles => "Recent files",
            Self::UpdateCache => "Update cache",
            Self::ShaderCache => "Shader cache",
            Self::Prefetch => "Prefetch",
            Self::JunkFiles => "Loose junk files",
            Self::RecycleBin => "Recycle bin",
        }
    }
}

/// One row in the Junk Files Cleaner.
#[derive(Clone, Debug)]
pub struct JunkGroup {
    /// Row identifier.
    pub id: String,
    /// Group name, for example `Edge cache`.
    pub name: String,
    /// Category for the sidebar filter.
    pub category: JunkCategory,
    /// Locations or a short description.
    pub detail: String,
    /// Total bytes that can be removed.
    pub size: u64,
    /// Number of files that can be removed.
    pub files: usize,
    /// Target folders or files to clean.
    pub paths: Vec<PathBuf>,
    /// True for the Recycle Bin row.
    pub recycle: bool,
    /// Selected for cleaning.
    pub selected: bool,
}

/// One registry key whose values can be cleared by a cleaner.
#[derive(Clone, Debug)]
pub struct RegValueBatch {
    /// Root hive.
    pub root: Root,
    /// Key path under the root hive.
    pub key_path: String,
    /// Registry view.
    pub view: View,
    /// Value names to delete.
    pub names: Vec<String>,
}

/// What a cleaner does when its item is selected.
#[derive(Clone, Debug)]
pub enum CleanAction {
    /// Clear the contents of folders and delete files.
    DeletePaths(Vec<PathBuf>),
    /// Delete registry values from one or more keys.
    DeleteRegValues(Vec<RegValueBatch>),
    /// Empty the Recycle Bin.
    EmptyRecycleBin,
}

/// One row in a history or trace cleaner.
#[derive(Clone, Debug)]
pub struct CleanItem {
    /// Stable identifier.
    pub id: String,
    /// Row name.
    pub name: String,
    /// Short description.
    pub detail: String,
    /// Size in bytes of removable files.
    pub size: u64,
    /// Number of files or registry values found.
    pub files: usize,
    /// Selected for cleaning.
    pub selected: bool,
    /// Action used to clean the item.
    pub action: CleanAction,
}

/// Type of storage behind a drive in Zero Write and Trim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    /// Hard disk drive.
    Hdd,
    /// Solid-state drive or flash storage.
    SolidState,
    /// Windows did not report a seek penalty, so the type is unknown.
    Unknown,
}

impl DriveKind {
    /// Label shown in the Zero Write and Trim drive list.
    pub fn label(self, removable: bool) -> &'static str {
        match self {
            Self::Hdd => "Hard disk",
            Self::SolidState if removable => "USB flash or SSD",
            Self::SolidState => "SSD",
            Self::Unknown => "Unknown drive",
        }
    }
}

/// Free-space action for one drive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeSpaceMethod {
    /// Overwrite free space with zeros for one to three passes.
    ZeroWrite {
        /// Number of zero-write passes.
        passes: u8,
    },
    /// Send Trim or UNMAP hints for free space.
    Trim,
}

impl FreeSpaceMethod {
    /// Name of the action, such as `Zero write` or `Trim`.
    pub fn action_label(self) -> &'static str {
        match self {
            Self::ZeroWrite { .. } => "Zero write",
            Self::Trim => "Trim",
        }
    }

    /// Short label with passes for zero write.
    pub fn label(self) -> String {
        match self {
            Self::ZeroWrite { passes: 1 } => "Zero write · 1 pass".to_string(),
            Self::ZeroWrite { passes } => format!("Zero write · {passes} passes"),
            Self::Trim => "Trim".to_string(),
        }
    }
}

/// One local drive shown in Zero Write and Trim.
#[derive(Clone, Debug)]
pub struct FreeSpaceDrive {
    /// Drive root such as `C:\`.
    pub root: String,
    /// Free space in bytes.
    pub free_bytes: u64,
    /// Total size in bytes.
    pub total_bytes: u64,
    /// True for removable drives such as USB sticks and external drives.
    pub removable: bool,
    /// Detected drive type.
    pub kind: DriveKind,
    /// True when Windows reports Trim support for this drive and file system.
    pub trim_supported: bool,
    /// Selected for a free-space action.
    pub selected: bool,
}

/// One drive action queued for Zero Write and Trim.
#[derive(Clone, Debug)]
pub struct FreeSpaceTarget {
    /// Drive root such as `C:\`.
    pub root: String,
    /// Action to run on the drive.
    pub method: FreeSpaceMethod,
    /// True for removable drives, used for the zero-write time estimate.
    pub removable: bool,
}

/// One file or folder queued for unrecoverable delete.
#[derive(Clone, Debug)]
pub struct UnrecoverableItem {
    /// Full path.
    pub path: String,
    /// Size in bytes.
    pub size: u64,
    /// True for a folder.
    pub is_dir: bool,
}

/// A visible top-level window for Hunter Mode.
#[derive(Clone, Debug)]
pub struct WindowInfo {
    /// Window title.
    pub title: String,
    /// Process id that owns the window.
    pub pid: u32,
    /// Full path of the process executable.
    pub exe: String,
}

/// A theme that can be chosen in Settings. Defined here so worker messages
/// can carry theme lists without depending on the GUI crate.
#[derive(Clone, Debug)]
pub struct ThemeEntry {
    /// Display name from the theme file or extension label.
    pub name: String,
    /// Where the theme comes from, for example `Imported theme`.
    pub detail: String,
    /// Theme JSON file on disk.
    pub path: PathBuf,
    /// VS Code `uiTheme` (`vs`, `vs-dark`, `hc-black`, `hc-light`) from the
    /// contributing extension's `package.json`, when known. VS Code uses it
    /// to select default colours for keys the theme file does not define.
    pub kind: Option<String>,
    /// (ground, signal) colours for the picker card, when read.
    pub swatch: Option<(u32, u32)>,
}

/// A saved registry backup.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupEntry {
    /// Label such as the program or key name.
    pub name: String,
    /// Original registry key path.
    pub source: String,
    /// Backup file name inside the backup folder.
    pub file: String,
    /// Creation time in Unix seconds.
    pub created_at: u64,
}
