//! Find orphaned uninstall registry entries that no longer have a working
//! program behind them. `WinGet` reads the same ARP registry keys, so stale
//! entries show up as installed or upgradable packages there.
//!
//! Detection is deliberately conservative:
//! - system components, update/patch entries, and parent-child entries are skipped,
//! - any referenced path that still exists keeps the entry,
//! - a path on an unavailable drive (for example an offline game drive) or a
//!   network share is never treated as missing,
//! - Windows Installer entries are kept unless `MsiQueryProductStateW` reports
//!   `INSTALLSTATE_UNKNOWN`,
//! - non-MSI entries must have a missing app-owned path outside system folders.
//!
//! This module only reads and classifies. The Tools page backs up and deletes
//! keys after user confirmation.

use crate::base::model::{BrokenEntry, RegistryRef};
use crate::base::util;
use crate::system::registry::{self, RegKey, Root, View};
use crate::system::registry_paths::UNINSTALL_ROOTS;
use std::path::{Component, Path, PathBuf};

struct RawEntry {
    root: Root,
    key_path: String,
    key_name: String,
    display_name: String,
    publisher: String,
    version: String,
    uninstall_string: String,
    quiet_uninstall_string: String,
    display_icon: String,
    install_location: String,
    windows_installer: bool,
    system_component: bool,
    parent_key: bool,
    release_type: String,
}

impl Default for RawEntry {
    fn default() -> Self {
        Self {
            root: Root::Hklm,
            key_path: String::new(),
            key_name: String::new(),
            display_name: String::new(),
            publisher: String::new(),
            version: String::new(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            display_icon: String::new(),
            install_location: String::new(),
            windows_installer: false,
            system_component: false,
            parent_key: false,
            release_type: String::new(),
        }
    }
}

fn text(key: &RegKey, name: &str) -> String {
    registry::get_string(key, name)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn read_entry(root: Root, base: &str, child_name: &str) -> Option<RawEntry> {
    let key_path = format!("{base}\\{child_name}");
    let child = registry::open(root, &key_path, View::Bit64)?;
    let display_name = text(&child, "DisplayName");
    if display_name.is_empty() {
        return None;
    }
    let parent_key =
        !text(&child, "ParentKeyName").is_empty() || !text(&child, "ParentDisplayName").is_empty();
    Some(RawEntry {
        root,
        key_path,
        key_name: child_name.to_string(),
        display_name,
        publisher: text(&child, "Publisher"),
        version: text(&child, "DisplayVersion"),
        uninstall_string: text(&child, "UninstallString"),
        quiet_uninstall_string: text(&child, "QuietUninstallString"),
        display_icon: text(&child, "DisplayIcon"),
        install_location: text(&child, "InstallLocation"),
        windows_installer: registry::get_dword(&child, "WindowsInstaller") == Some(1),
        system_component: registry::get_dword(&child, "SystemComponent") == Some(1),
        parent_key,
        release_type: text(&child, "ReleaseType"),
    })
}

/// Scan all uninstall registry roots for orphaned entries.
pub fn scan() -> Vec<BrokenEntry> {
    let mut out = Vec::new();
    for def in UNINSTALL_ROOTS {
        let Some(key) = registry::open(def.root, def.path, View::Bit64) else {
            continue;
        };
        for sub in registry::subkeys(&key) {
            let Some(raw) = read_entry(def.root, def.path, &sub) else {
                continue;
            };
            if let Some(entry) = classify_entry(
                &raw,
                &|path| path.exists(),
                &volume_available,
                &msi_is_registered,
            ) {
                out.push(entry);
            }
        }
    }
    out.sort_by(|a, b| {
        util::cmp_ascii_lowercase(&a.name, &b.name)
            .then_with(|| a.registry_key.cmp(&b.registry_key))
    });
    out
}

/// Return a broken entry and its reason list when the entry is dead, or `None`
/// when it is live or cannot be judged safely. `exists`, `volume_available`,
/// and `msi_registered` are injected so tests can use fake data.
fn classify_entry(
    entry: &RawEntry,
    exists: &dyn Fn(&Path) -> bool,
    volume_available: &dyn Fn(&Path) -> bool,
    msi_registered: &dyn Fn(&str) -> bool,
) -> Option<BrokenEntry> {
    if entry.display_name.trim().is_empty()
        || entry.system_component
        || entry.parent_key
        || is_update_release(&entry.release_type)
        || is_update_title(&entry.display_name)
    {
        return None;
    }
    let has_uninstall = !entry.uninstall_string.trim().is_empty()
        || !entry.quiet_uninstall_string.trim().is_empty();
    if !has_uninstall && !entry.windows_installer {
        return None;
    }
    let uninstall_msi = [&entry.uninstall_string, &entry.quiet_uninstall_string]
        .iter()
        .any(|command| command.to_ascii_lowercase().contains("msiexec"));
    let is_msi = entry.windows_installer || uninstall_msi;
    let code = if is_msi {
        msi_product_code(entry)
    } else {
        None
    };
    let mut existing = false;
    let mut unknown_volume = false;
    let mut missing: Vec<(&'static str, PathBuf)> = Vec::new();

    let location = clean_location(&entry.install_location);
    if let Some(path) = location {
        record_path(
            "Install folder",
            &path,
            exists,
            volume_available,
            &mut existing,
            &mut unknown_volume,
            &mut missing,
        );
    }
    if let Some(path) = icon_path(&entry.display_icon) {
        record_path(
            "Display icon",
            &path,
            exists,
            volume_available,
            &mut existing,
            &mut unknown_volume,
            &mut missing,
        );
    }
    for (label, command) in [
        ("Uninstaller", entry.uninstall_string.as_str()),
        ("Quiet uninstaller", entry.quiet_uninstall_string.as_str()),
    ] {
        if let Some(path) = command_path(command) {
            record_path(
                label,
                &path,
                exists,
                volume_available,
                &mut existing,
                &mut unknown_volume,
                &mut missing,
            );
        }
    }
    if existing {
        return None;
    }
    // A disconnected drive or offline volume cannot prove that a program was
    // removed. Keep the entry until the volume is back.
    if unknown_volume {
        return None;
    }

    let mut reasons = Vec::new();
    if let Some(code) = code.as_deref() {
        if msi_registered(code) {
            return None;
        }
        reasons.push(format!("MSI product is not registered: {code}"));
    }
    let missing_owned: Vec<(&'static str, PathBuf)> = missing
        .into_iter()
        .filter(|(_, path)| !is_system_path(path))
        .collect();
    if missing_owned.is_empty() && reasons.is_empty() {
        return None;
    }
    // A non-MSI entry with only system-path references has no reliable evidence.
    if !is_msi && missing_owned.is_empty() {
        return None;
    }
    for (label, path) in missing_owned.into_iter().take(3) {
        reasons.push(format!("{label} is missing: {}", path.display()));
    }
    if reasons.is_empty() {
        return None;
    }
    let registry_ref = RegistryRef {
        root: entry.root,
        key_path: entry.key_path.clone(),
        view: View::Bit64,
    };
    Some(BrokenEntry {
        name: entry.display_name.clone(),
        publisher: entry.publisher.clone(),
        version: entry.version.clone(),
        reason: reasons.join(", "),
        registry_key: registry_ref.display(),
        registry: Some(registry_ref),
        selected: false,
    })
}

fn record_path(
    label: &'static str,
    path: &Path,
    exists: &dyn Fn(&Path) -> bool,
    volume_available: &dyn Fn(&Path) -> bool,
    existing: &mut bool,
    unknown_volume: &mut bool,
    missing: &mut Vec<(&'static str, PathBuf)>,
) {
    if !path.is_absolute() || is_unc(path) {
        return;
    }
    if !volume_available(path) {
        *unknown_volume = true;
        return;
    }
    if exists(path) {
        *existing = true;
    } else {
        missing.push((label, path.to_path_buf()));
    }
}

/// Root of an absolute drive path (`C:\`). Returns `None` for UNC paths and
/// paths without a drive prefix.
fn volume_root(path: &Path) -> Option<PathBuf> {
    if is_unc(path) {
        return None;
    }
    let mut parts = path.components();
    let prefix = parts.next()?;
    let root = parts.next()?;
    if !matches!(prefix, Component::Prefix(_)) || !matches!(root, Component::RootDir) {
        return None;
    }
    let mut out = PathBuf::new();
    out.push(prefix.as_os_str());
    out.push(root.as_os_str());
    Some(out)
}

/// True when the drive that holds `path` exists now. Removable, optical, and
/// network drives that are not mounted return `false`.
fn volume_available(path: &Path) -> bool {
    volume_root(path).is_none_or(|root| root.exists())
}

/// True for update and patch titles that some installers leave behind without
/// a `ReleaseType` value.
fn is_update_title(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    [
        "update for ",
        "security update for ",
        "cumulative update for ",
        "definition update for ",
        "hotfix for ",
        "service pack ",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

fn is_update_release(release_type: &str) -> bool {
    let lower = release_type.to_ascii_lowercase();
    !lower.is_empty()
        && (lower.contains("update") || lower.contains("hotfix") || lower.contains("service pack"))
}

fn clean_location(value: &str) -> Option<PathBuf> {
    let text = value.trim().trim_matches('"').trim();
    if text.is_empty() {
        return None;
    }
    let path = PathBuf::from(util::expand_env(text));
    path.is_absolute().then_some(path)
}

fn icon_path(value: &str) -> Option<PathBuf> {
    let mut text = value.trim().trim_matches('"').trim();
    if text.is_empty() {
        return None;
    }
    if let Some((head, tail)) = text.rsplit_once(',') {
        let tail = tail.trim();
        let digits = tail.strip_prefix('-').unwrap_or(tail);
        if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            text = head.trim().trim_matches('"');
        }
    }
    let path = PathBuf::from(util::expand_env(text));
    path.is_absolute().then_some(path)
}

fn command_path(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    let (exe, _) = util::parse_command_line(command);
    let exe = util::expand_env(exe.trim().trim_matches('"'));
    let path = PathBuf::from(exe.trim());
    if !path.is_absolute() {
        return None;
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(
        stem.as_str(),
        "msiexec"
            | "rundll32"
            | "cmd"
            | "powershell"
            | "wscript"
            | "cscript"
            | "regsvr32"
            | "mshta"
            | "explorer"
    ) {
        return None;
    }
    Some(path)
}

fn is_unc(path: &Path) -> bool {
    path.to_string_lossy().starts_with("\\\\")
}

fn is_system_path(path: &Path) -> bool {
    let lower = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    [
        "\\windows\\system32\\",
        "\\windows\\syswow64\\",
        "\\windows\\winsxs\\",
        "\\windows\\servicing\\",
        "\\windows\\installer\\",
        "\\windows\\windowsapps\\",
        "\\program files\\windowsapps\\",
        "\\program files (x86)\\windowsapps\\",
    ]
    .iter()
    .any(|part| lower.contains(part))
}

fn valid_guid(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('{')?.strip_suffix('}')?;
    let parts: Vec<&str> = inner.split('-').collect();
    if parts.len() != 5 {
        return None;
    }
    let lengths = [8, 4, 4, 4, 12];
    if parts
        .iter()
        .zip(lengths)
        .all(|(part, len)| part.len() == len && part.chars().all(|c| c.is_ascii_hexdigit()))
    {
        Some(text)
    } else {
        None
    }
}

fn msi_product_code(entry: &RawEntry) -> Option<String> {
    if let Some(code) = valid_guid(entry.key_name.trim()) {
        return Some(code.to_string());
    }
    for command in [&entry.uninstall_string, &entry.quiet_uninstall_string] {
        let mut rest = command.as_str();
        while let Some(start) = rest.find('{') {
            let part = &rest[start..];
            if let Some(end) = part.find('}') {
                let candidate = &part[..=end];
                if let Some(code) = valid_guid(candidate) {
                    return Some(code.to_string());
                }
            }
            rest = part.get(1..)?;
        }
    }
    None
}

/// True unless `MsiQueryProductStateW` reports `INSTALLSTATE_UNKNOWN`. Any
/// other state (default, local, source, advertised, or an unexpected return)
/// keeps the entry so an unusual MSI configuration is never deleted.
fn msi_is_registered(code: &str) -> bool {
    use windows::Win32::System::ApplicationInstallationAndServicing::{
        INSTALLSTATE_UNKNOWN, MsiQueryProductStateW,
    };
    use windows::core::PCWSTR;
    let wide = util::wide(code);
    let state = {
        #[allow(unsafe_code)]
        unsafe {
            MsiQueryProductStateW(PCWSTR(wide.as_ptr()))
        }
    };
    state != INSTALLSTATE_UNKNOWN
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(name: &str) -> RawEntry {
        RawEntry {
            root: Root::Hklm,
            key_path: "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\App".to_string(),
            key_name: "App".to_string(),
            display_name: name.to_string(),
            publisher: "Example Corp".to_string(),
            version: "1.0".to_string(),
            ..RawEntry::default()
        }
    }

    /// Classify with every path missing, every drive present, and no MSI
    /// product registered.
    fn classify(entry: &RawEntry) -> Option<BrokenEntry> {
        classify_entry(entry, &|_| false, &|_| true, &|_| false)
    }

    #[test]
    fn flags_non_msi_entry_whose_uninstaller_and_folder_are_missing() {
        let mut entry = raw("Example App");
        entry.uninstall_string = "\"C:\\Program Files\\Example\\unins000.exe\" /S".to_string();
        entry.install_location = "C:\\Program Files\\Example".to_string();
        let Some(found) = classify(&entry) else {
            panic!("expected dead entry");
        };
        assert_eq!(found.name, "Example App");
        assert!(found.reason.contains("Uninstaller is missing"));
        assert!(found.reason.contains("Install folder is missing"));
        assert_eq!(
            found.registry_key,
            "HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\App"
        );
    }

    #[test]
    fn keeps_entry_when_any_referenced_path_exists() {
        let mut entry = raw("Example App");
        entry.uninstall_string = "\"C:\\Program Files\\Example\\unins000.exe\" /S".to_string();
        entry.install_location = "C:\\Program Files\\Example".to_string();
        let exists = |path: &Path| path.ends_with("unins000.exe");
        assert!(classify_entry(&entry, &exists, &|_| true, &|_| false).is_none());
    }

    #[test]
    fn keeps_entry_with_display_icon_or_existing_install_dir() {
        let mut entry = raw("Example App");
        entry.display_icon = "C:\\Program Files\\Example\\app.exe,0".to_string();
        entry.uninstall_string = "\"C:\\Program Files\\Example\\unins000.exe\" /S".to_string();
        let exists = |path: &Path| path.ends_with("app.exe");
        assert!(classify_entry(&entry, &exists, &|_| true, &|_| false).is_none());
        entry.display_icon.clear();
        entry.install_location = "C:\\Program Files\\Example".to_string();
        let exists_dir = |path: &Path| path.ends_with("Example");
        assert!(classify_entry(&entry, &exists_dir, &|_| true, &|_| false).is_none());
    }

    #[test]
    fn skips_system_updates_components_and_parent_entries() {
        let mut entry = raw("App");
        entry.uninstall_string = "\"C:\\Missing\\uninst.exe\"".to_string();
        entry.system_component = true;
        assert!(classify(&entry).is_none());
        entry.system_component = false;
        entry.parent_key = true;
        assert!(classify(&entry).is_none());
        entry.parent_key = false;
        entry.release_type = "Security Update".to_string();
        assert!(classify(&entry).is_none());
        entry.release_type.clear();
        for title in [
            "Security Update for Windows",
            "Update for Microsoft Office",
            "Hotfix for .NET Framework",
            "Service Pack 2",
        ] {
            entry.display_name = title.to_string();
            assert!(classify(&entry).is_none(), "title was not skipped: {title}");
        }
    }

    #[test]
    fn skips_entries_with_no_checkable_paths_or_only_generic_commands() {
        let mut entry = raw("Driver Package");
        entry.uninstall_string = "C:\\Windows\\System32\\rundll32.exe setup.dll".to_string();
        entry.install_location = "C:\\Program Files\\Driver".to_string();
        let exists_system =
            |path: &Path| path.ends_with("rundll32.exe") || path.ends_with("Driver");
        assert!(classify_entry(&entry, &exists_system, &|_| true, &|_| false).is_none());
        entry.uninstall_string.clear();
        entry.install_location.clear();
        entry.display_icon = "C:\\Windows\\System32\\shell32.dll,-1".to_string();
        assert!(classify(&entry).is_none());
        let mut no_uninstall = raw("Incomplete");
        no_uninstall.display_icon = "C:\\Program Files\\Missing\\app.exe".to_string();
        assert!(classify(&no_uninstall).is_none());
    }

    #[test]
    fn skips_entry_whose_install_drive_is_not_connected() {
        let mut entry = raw("Cyberpunk 2077");
        entry.install_location = "D:\\Games [OFFLINE]\\Cyberpunk 2077".to_string();
        entry.display_icon = "D:\\Games [OFFLINE]\\Cyberpunk 2077\\goggame.ico".to_string();
        entry.uninstall_string =
            "\"D:\\Games [OFFLINE]\\Cyberpunk 2077\\unins000.exe\" /S".to_string();
        let drive_missing = |path: &Path| !path.starts_with("D:");
        assert!(classify_entry(&entry, &|_| false, &drive_missing, &|_| false).is_none());
        // Once the drive is back, all missing paths are proof the app is gone.
        assert!(classify(&entry).is_some());
    }

    #[test]
    fn skips_msi_entry_when_a_referenced_drive_is_not_connected() {
        let mut entry = raw("Offline MSI");
        entry.key_name = "{D6E38255-FB12-4724-A6FF-075B43272C66}".to_string();
        entry.windows_installer = true;
        entry.install_location = "D:\\Apps\\Offline".to_string();
        assert!(
            classify_entry(&entry, &|_| false, &|path| !path.starts_with("D:"), &|_| {
                false
            })
            .is_none()
        );
    }

    #[test]
    fn msi_entry_is_dead_when_product_state_is_not_registered() {
        let mut entry = raw("Ghost MSI");
        entry.key_name = "{D6E38255-FB12-4724-A6FF-075B43272C66}".to_string();
        entry.key_path = format!(
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{}",
            entry.key_name
        );
        entry.uninstall_string = "MsiExec.exe /X{D6E38255-FB12-4724-A6FF-075B43272C66}".to_string();
        entry.windows_installer = true;
        let Some(found) = classify(&entry) else {
            panic!("expected dead MSI");
        };
        assert!(found.reason.contains("MSI product is not registered"));
        // A registered or advertised MSI product is never flagged, even when
        // the install folder is empty or the icon cache file was removed.
        assert!(classify_entry(&entry, &|_| false, &|_| true, &|_| true).is_none());
    }

    #[test]
    fn msi_entry_with_existing_install_folder_is_kept() {
        let mut entry = raw("Installed MSI");
        entry.key_name = "{D6E38255-FB12-4724-A6FF-075B43272C66}".to_string();
        entry.windows_installer = true;
        entry.install_location = "C:\\Program Files\\MSIApp".to_string();
        let exists = |path: &Path| path.ends_with("MSIApp");
        assert!(classify_entry(&entry, &exists, &|_| true, &|_| false).is_none());
    }

    #[test]
    fn volume_root_handles_drive_paths_and_ignores_network_paths() {
        assert_eq!(
            volume_root(Path::new("C:\\Program Files\\App")),
            Some(PathBuf::from("C:\\"))
        );
        assert_eq!(volume_root(Path::new("\\\\server\\share\\app")), None);
    }

    #[test]
    fn maps_msi_code_from_command_and_validates_guids() {
        let mut entry = raw("App");
        entry.uninstall_string = "MsiExec.exe /I{D6E38255-FB12-4724-A6FF-075B43272C66}".to_string();
        assert_eq!(
            msi_product_code(&entry).as_deref(),
            Some("{D6E38255-FB12-4724-A6FF-075B43272C66}")
        );
        entry.uninstall_string = "MsiExec.exe /I{not-a-guid}".to_string();
        assert_eq!(msi_product_code(&entry), None);
    }
}
