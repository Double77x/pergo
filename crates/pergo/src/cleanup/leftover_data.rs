//! Fixed rule tables and registry location lists for the leftover scan.
//! The scanner logic lives in [`super::leftover_scan`].

use crate::system::registry::Root;
use std::collections::HashSet;
use std::sync::LazyLock;

/// Words too generic to identify one program. Tokens shorter than four
/// characters are also rejected.
pub const STOP_WORDS: &[&str] = &[
    ".net",
    ".netframework",
    "account",
    "accounts",
    "admin",
    "administrator",
    "adobe",
    "advanced",
    "antivirus",
    "anti-virus",
    "app",
    "apps",
    "appdata",
    "appicon",
    "application",
    "applications",
    "arpcache",
    "audio",
    "authentication",
    "authenticate",
    "auth",
    "backup",
    "backups",
    "browse",
    "browser",
    "boot",
    "button",
    "buttons",
    "cache",
    "cached",
    "center",
    "class",
    "classes",
    "clean",
    "cleaner",
    "client",
    "close",
    "command",
    "commands",
    "common",
    "compact",
    "company",
    "component",
    "components",
    "config",
    "configuration",
    "configure",
    "connection",
    "connections",
    "console",
    "contacts",
    "control panel",
    "controlpanel",
    "control",
    "controls",
    "core",
    "current",
    "data",
    "date",
    "debug",
    "default",
    "defaults",
    "design",
    "designs",
    "desktop",
    "desktops",
    "device",
    "devices",
    "dictionarie",
    "dictionaries",
    "disk",
    "disks",
    "document",
    "documents",
    "domain",
    "domains",
    "downloads",
    "driver",
    "drivers",
    "drivers32",
    "drive",
    "dss",
    "edit",
    "edition",
    "emulator",
    "enterprise",
    "execute",
    "exit",
    "explore",
    "explorer",
    "express",
    "extension",
    "extensions",
    "favorites",
    "file",
    "files",
    "firewall",
    "folder",
    "folders",
    "font",
    "fonts",
    "framework",
    "free",
    "freeware",
    "full",
    "game",
    "games",
    "gateway",
    "gateways",
    "group",
    "hardware",
    "help",
    "host",
    "hosting",
    "hotfix",
    "icon",
    "icons",
    "info",
    "install",
    "installer",
    "installers",
    "interactive",
    "internet",
    "internet explorer",
    "internetexplorer",
    "key",
    "keys",
    "launcher",
    "license",
    "light",
    "links",
    "local",
    "log",
    "logo",
    "logs",
    "main",
    "manager",
    "media",
    "menu",
    "message",
    "messenger",
    "microsoft",
    "mobile",
    "module",
    "modules",
    "monitor",
    "monitors",
    "multimedia",
    "my music",
    "my pictures",
    "my videos",
    "network",
    "networks",
    "object",
    "objects",
    "office",
    "open",
    "option",
    "options",
    "panel",
    "panels",
    "personal",
    "phone",
    "phones",
    "platforms",
    "platform",
    "players",
    "player",
    "plugins",
    "plugin",
    "point",
    "plug-ins",
    "policy",
    "policies",
    "presentation",
    "portable",
    "printers",
    "print",
    "processor",
    "process",
    "products",
    "product",
    "profile",
    "professional",
    "program",
    "profiles",
    "programfiles(x86)",
    "program files (x86)",
    "programfiles",
    "program files",
    "programs",
    "programdata",
    "reader",
    "pcpksp",
    "registration",
    "register",
    "reinstall",
    "registry",
    "remove",
    "remote",
    "reports",
    "report",
    "resources",
    "resource",
    "route",
    "restore",
    "routers",
    "router",
    "rsa",
    "run",
    "samples",
    "sample",
    "script",
    "saved games",
    "searches",
    "scripts",
    "secured",
    "secure",
    "server",
    "security",
    "service",
    "servers",
    "setting",
    "services",
    "setup",
    "settings",
    "shared",
    "share",
    "soft",
    "shell",
    "skin",
    "software",
    "sound",
    "skins",
    "source",
    "sounds",
    "storage",
    "sources",
    "studio",
    "store",
    "styles",
    "style",
    "system",
    "support",
    "systemkeys",
    "systems",
    "technology",
    "technologies",
    "template",
    "temp",
    "time",
    "templates",
    "tools",
    "tool",
    "toolbars",
    "toolbar",
    "unin",
    "trial",
    "uninstal",
    "uninst",
    "uninstaller",
    "uninstall",
    "updates",
    "update",
    "users",
    "user",
    "utilities",
    "util",
    "value",
    "utility",
    "version",
    "values",
    "video",
    "versions",
    "window",
    "videos",
    "winlogon",
    "windows",
    "wizards",
    "wizard",
    "win32",
    "workspace",
    "x86",
    "win64",
    "x64",
    "outlook",
    // Common company suffixes beyond the base list. They are too generic to
    // identify one program safely.
    "corporation",
    "corp",
    "incorporated",
    "limited",
    "gmbh",
    "dxo",
];

static STOP_WORD_SET: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| STOP_WORDS.iter().copied().collect());

/// True when `word` (already lowercase) is in the stop-word table.
pub fn is_stop_word(word: &str) -> bool {
    STOP_WORD_SET.contains(word)
}

/// Publisher words ignored as search tokens.
pub const PUBLISHER_BLACKLIST: &[&str] = &[
    "adobe",
    "outlook",
    "dss",
    "keys",
    "pcpksp",
    "rsa",
    "systemkeys",
];

/// Folder name parts treated as unsafe during leftover scans.
pub const UNSAFE_FOLDER_PARTS: &[&str] = &[
    "\\internet explorer",
    "\\microsoft shared",
    "\\microsoft\\internet explorer\\quick launch",
    "\\microsoft\\windows sidebar\\gadgets",
    "\\microsoft\\windows virtual pc\\virtual applications",
    "\\microsoft\\windowsapps",
    "\\temp",
    "\\virtualstore\\program files (x86)",
    "\\windows nt",
    "\\windows sidebar\\gadgets",
    "\\windowsapps",
    "\\windowspowershell",
    "\\common files",
    "\\windows defender",
    "\\package cache",
    "\\packages",
    "\\winsxs",
];

/// Top-level SOFTWARE subkeys the scanner never descends into.
pub const SKIP_SOFTWARE_TOP: &[&str] = &[
    "microsoft",
    "windows",
    "classes",
    "policies",
    "clients",
    "registeredapplications",
    "wow6432node",
    "intel",
];

/// Top-level Classes subkeys the scanner skips.
pub const SKIP_CLASSES_TOP: &[&str] = &[
    "clsid",
    "typelib",
    "interface",
    "appid",
    "local settings",
    "installer",
    "extensions",
    "wow6432node",
    "systemfileassociations",
    "mime",
    "media type",
    "packagedcom",
];

/// App Paths roots scanned for subkeys and values.
pub const APP_PATH_ROOTS: &[(Root, &str)] = &[
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\App Paths",
    ),
];

/// Registry keys scanned for matching subkeys and values.
pub const SUBKEY_SCAN_ROOTS: &[(Root, &str)] = &[
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\MenuOrder\\Start Menu2\\Programs",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Management\\ARPCache",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\App Management\\ARPCache",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Shared Tools\\MSConfig\\startupreg",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\WOW6432Node\\Microsoft\\Shared Tools\\MSConfig\\startupreg",
    ),
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FeatureUsage",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Print\\Printers",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows NT\\CurrentVersion\\Print\\Printers",
    ),
    (Root::Hklm, "SYSTEM\\CurrentControlSet\\Services"),
];

/// Registry keys scanned for matching values only.
pub const VALUE_SCAN_ROOTS: &[(Root, &str)] = &[
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
    ),
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunOnce",
    ),
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunServices",
    ),
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunServicesOnce",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunOnce",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunServices",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunServicesOnce",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\RunOnce",
    ),
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer\\Run",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer\\Run",
    ),
    (Root::Hklm, "SOFTWARE\\RegisteredApplications"),
    (Root::Hklm, "SOFTWARE\\WOW6432Node\\RegisteredApplications"),
    (
        Root::Hkcu,
        "SOFTWARE\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\MuiCache",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\MuiCache",
    ),
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\ShellNoRoam\\MUICache",
    ),
    (Root::Hkcu, "SOFTWARE\\Microsoft\\Windows\\Shell\\MuiCache"),
    (Root::Hkcu, "SOFTWARE\\Microsoft\\Windows\\HTML Help"),
    (Root::Hklm, "SOFTWARE\\Microsoft\\Windows\\HTML Help"),
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers",
    ),
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Compatibility Assistant\\Persisted",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\UFH\\SHC",
    ),
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\UFH\\SHC",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\UFH\\ARP",
    ),
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\UFH\\ARP",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\SharedDLLs",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\SharedDLLs",
    ),
    (Root::Hklm, "SOFTWARE\\Clients"),
    (Root::Hklm, "SOFTWARE\\WOW6432Node\\Clients"),
];

/// Registry trees scanned for matching values, two levels deep.
pub const VALUE_TREE_ROOTS: &[(Root, &str)] = &[
    (Root::Hklm, "SOFTWARE\\Clients"),
    (Root::Hklm, "SOFTWARE\\WOW6432Node\\Clients"),
    (
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\MenuOrder\\Start Menu2\\Programs",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Shared Tools\\MSConfig\\startupreg",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Management\\ARPCache",
    ),
    (
        Root::Hklm,
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\App Management\\ARPCache",
    ),
];

/// Providers and class roots scanned for leftover keys.
pub const CLASSES_ROOTS: &[(Root, &str)] = &[
    (Root::Hkcu, "SOFTWARE\\Classes"),
    (Root::Hklm, "SOFTWARE\\Classes"),
    (Root::Hklm, "SOFTWARE\\WOW6432Node\\Classes"),
];

/// Top-level SOFTWARE roots walked for leftover keys.
pub const SOFTWARE_ROOTS: &[(Root, &str)] = &[
    (Root::Hkcu, "SOFTWARE"),
    (Root::Hklm, "SOFTWARE"),
    (Root::Hklm, "SOFTWARE\\WOW6432Node"),
];

/// Store app package registry roots (relative to HKCU).
pub const STORE_PACKAGE_KEY_ROOTS: &[&str] = &[
    "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages",
    "Software\\Classes\\ActivatableClasses\\Package",
];

/// Store app data registry base; append the package name.
pub const STORE_SYSTEM_APP_DATA_BASE: &str = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\SystemAppData";

/// Folder names skipped under the Start Menu and app data folders.
pub const FS_SKIP_START_MENU: &[&str] = &["microsoft", "windows", "packages", "temp"];

/// Folder names skipped under `ProgramData`.
pub const FS_SKIP_PROGRAM_DATA: &[&str] =
    &["microsoft", "packages", "package cache", "windows defender"];

/// Folder names skipped under `LocalAppData`.
pub const FS_SKIP_LOCAL: &[&str] = &["microsoft", "packages", "temp", "programs"];

/// Folder names skipped under `LocalLow`.
pub const FS_SKIP_LOCAL_LOW: &[&str] = &["microsoft"];

/// Folder names skipped under `Program Files`.
pub const FS_SKIP_PROGRAM_FILES: &[&str] = &[
    "common files",
    "internet explorer",
    "windowsapps",
    "windows defender",
];

/// True when `name` matches an entry in `list`, ignoring ASCII case.
pub fn list_contains_ignore_ascii_case(list: &[&str], name: &str) -> bool {
    list.iter().any(|item| item.eq_ignore_ascii_case(name))
}
