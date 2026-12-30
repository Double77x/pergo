//! Shared registry roots for installed-program entries.

use crate::system::registry::Root;

/// One uninstall (Add/Remove Programs) registry root and its row labels.
pub struct UninstallRoot {
    /// Hive that holds the root.
    pub root: Root,
    /// Registry path of the root key.
    pub path: &'static str,
    /// Scope label for rows from this root.
    pub scope: &'static str,
    /// Architecture label for rows from this root.
    pub arch: &'static str,
}

/// The 64-bit and `WOW6432Node` uninstall roots for HKLM and HKCU.
pub const UNINSTALL_ROOTS: &[UninstallRoot] = &[
    UninstallRoot {
        root: Root::Hklm,
        path: "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        scope: "All users",
        arch: "64-bit",
    },
    UninstallRoot {
        root: Root::Hklm,
        path: "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        scope: "All users",
        arch: "32-bit",
    },
    UninstallRoot {
        root: Root::Hkcu,
        path: "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        scope: "Current user",
        arch: "64-bit",
    },
    UninstallRoot {
        root: Root::Hkcu,
        path: "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        scope: "Current user",
        arch: "32-bit",
    },
];
