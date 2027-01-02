//! Read installed programs from the Windows uninstall registry keys and run
//! their uninstall commands.
//!
//! `scan_registry` reads the 64-bit and `WOW6432Node` ARP roots for HKLM and
//! HKCU. `resolve_install_location` fills a missing install folder from an
//! existing `DisplayIcon`, uninstaller, `App Paths` target, or PowerShell 7
//! registry entry and rejects system and installer folders. Opening a folder
//! without a recorded location also checks executables on `PATH`.

use crate::base::model::InstalledProgram;
use crate::base::util;
use crate::system::registry::{self, Root, View};
use crate::system::registry_paths::UNINSTALL_ROOTS;
use std::path::{Path, PathBuf};

/// Read installed programs from the registry keys only, sorted by name.
pub fn scan_registry() -> Vec<InstalledProgram> {
    let mut out = Vec::new();
    for def in UNINSTALL_ROOTS {
        let Some(key) = registry::open(def.root, def.path, View::Bit64) else {
            continue;
        };
        for sub in registry::subkeys(&key) {
            let key_path = format!("{}\\{sub}", def.path);
            let Some(child) = registry::open(def.root, &key_path, View::Bit64) else {
                continue;
            };
            // Updates and patches carry ParentKeyName; they are not programs.
            if registry::get_string(&child, "ParentKeyName").is_some_and(|v| !v.trim().is_empty()) {
                continue;
            }
            let name = registry::get_string(&child, "DisplayName")
                .unwrap_or_default()
                .trim()
                .to_string();
            if name.is_empty() {
                continue;
            }
            let registry_key = format!("{}\\{}", def.root.short(), key_path);
            let windows_installer = registry::get_dword(&child, "WindowsInstaller") == Some(1);
            let display_icon = registry::get_string(&child, "DisplayIcon")
                .unwrap_or_default()
                .trim()
                .to_string();
            let uninstall_string = registry::get_string(&child, "UninstallString")
                .unwrap_or_default()
                .trim()
                .to_string();
            let quiet_uninstall_string = registry::get_string(&child, "QuietUninstallString")
                .unwrap_or_default()
                .trim()
                .to_string();
            let raw_location = registry::get_string(&child, "InstallLocation")
                .unwrap_or_default()
                .trim()
                .to_string();
            let version = registry::get_string(&child, "DisplayVersion")
                .unwrap_or_default()
                .trim()
                .to_string();
            let install_location = resolve_install_location(
                &name,
                &raw_location,
                &version,
                &display_icon,
                &uninstall_string,
                &quiet_uninstall_string,
            );
            let website = registry::get_string(&child, "URLInfoAbout")
                .filter(|s| !s.trim().is_empty())
                .or_else(|| registry::get_string(&child, "URLUpdateInfo"))
                .unwrap_or_default()
                .trim()
                .to_string();
            out.push(InstalledProgram {
                name,
                publisher: registry::get_string(&child, "Publisher")
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                version,
                install_date: registry::get_string(&child, "InstallDate")
                    .map_or_default(|date| util::date_label(&date)),
                size_kb: registry::get_dword(&child, "EstimatedSize").map_or(0, u64::from),
                install_location,
                uninstall_string,
                quiet_uninstall_string,
                display_icon,
                website,
                comment: registry::get_string(&child, "Comments")
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                installer: if windows_installer {
                    "Windows Installer".to_string()
                } else {
                    "Third-party".to_string()
                },
                store_app: false,
                package_full_name: String::new(),
                package_family_name: String::new(),
                registry_key,
                key_path,
                root: def.root,
                view: View::Bit64,
                scope: def.scope,
                arch: def.arch,
                system_component: registry::get_dword(&child, "SystemComponent") == Some(1),
                windows_installer,
                selected: false,
            });
        }
    }
    out.sort_by(|a, b| {
        util::cmp_ascii_lowercase(&a.name, &b.name)
            .then_with(|| a.registry_key.cmp(&b.registry_key))
    });
    out
}

/// Best install folder for a program.
///
/// Order: ARP `InstallLocation`, an existing executable from `DisplayIcon`
/// (with `,N` icon indexes removed), the existing uninstaller folder, a
/// matching `App Paths` entry, then PowerShell 7's `InstalledVersions` folder.
/// `safe_install_dir` keeps relative paths, UNC paths, system folders,
/// installer folders, temp folders, Common Files, and `WindowsApps` out of
/// the result.
fn resolve_install_location(
    name: &str,
    raw_location: &str,
    version: &str,
    display_icon: &str,
    uninstall: &str,
    quiet_uninstall: &str,
) -> String {
    let raw = util::expand_env(raw_location.trim().trim_matches('"'));
    if !raw.is_empty() {
        return raw;
    }
    fallback_install_location(name, version, display_icon, uninstall, quiet_uninstall)
        .map_or_default(|dir| dir.to_string_lossy().into_owned())
}

fn fallback_install_location(
    name: &str,
    version: &str,
    display_icon: &str,
    uninstall: &str,
    quiet_uninstall: &str,
) -> Option<PathBuf> {
    if let Some(dir) = location_from_display_icon(display_icon) {
        return Some(dir);
    }
    for command in [uninstall, quiet_uninstall] {
        if let Some(dir) = location_from_command(command) {
            return Some(dir);
        }
    }
    if let Some(dir) = location_from_app_paths(name) {
        return Some(dir);
    }
    location_from_powershell_core(name, version)
}

/// Fallback install folder for a program whose uninstall entry has no folder.
/// Checks the registry hints and matching executables on `PATH`.
pub fn fallback_program_location(program: &InstalledProgram) -> Option<PathBuf> {
    fallback_install_location(
        &program.name,
        &program.version,
        &program.display_icon,
        &program.uninstall_string,
        &program.quiet_uninstall_string,
    )
    .or_else(|| location_from_path(&program.name))
}

fn safe_install_dir(path: &Path) -> bool {
    if !path.is_absolute() || !path.is_dir() {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name.is_empty() {
        return false;
    }
    let lower = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    let blocked = [
        "\\windows\\",
        "\\windows\\installer",
        "\\installshield installation information",
        "\\package cache",
        "\\temp\\",
        "\\program files\\common files",
        "\\program files (x86)\\common files",
        "\\windowsapps\\",
    ];
    !blocked.iter().any(|part| lower.contains(part))
}

fn folder_of_existing_file(path: &Path) -> Option<PathBuf> {
    let dir = if path.is_dir() {
        path.to_path_buf()
    } else if path.is_file() {
        path.parent()?.to_path_buf()
    } else {
        return None;
    };
    safe_install_dir(&dir).then_some(dir)
}

fn location_from_display_icon(value: &str) -> Option<PathBuf> {
    let mut text = value.trim().trim_matches('"').trim();
    if let Some((head, tail)) = text.rsplit_once(',') {
        let tail = tail.trim();
        let digits = tail.strip_prefix('-').unwrap_or(tail);
        if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            text = head.trim().trim_matches('"');
        }
    }
    if text.is_empty() {
        return None;
    }
    let path = PathBuf::from(util::expand_env(text));
    folder_of_existing_file(&path)
}

fn location_from_command(command: &str) -> Option<PathBuf> {
    let (exe, _) = util::parse_command_line(command.trim());
    let exe = util::expand_env(exe.trim().trim_matches('"'));
    if exe.is_empty() {
        return None;
    }
    let path = Path::new(&exe);
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return None;
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        stem.as_str(),
        "msiexec" | "rundll32" | "cmd" | "powershell" | "wscript" | "cscript"
    ) {
        return None;
    }
    folder_of_existing_file(path)
}

fn compact_key(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect()
}

fn location_from_powershell_core(name: &str, version: &str) -> Option<PathBuf> {
    if !name.trim().to_ascii_lowercase().starts_with("powershell ") {
        return None;
    }
    let wanted = trim_version_zeros(version);
    if wanted.is_empty() {
        return None;
    }
    let base = "SOFTWARE\\Microsoft\\PowerShellCore\\InstalledVersions";
    let key = registry::open(Root::Hklm, base, View::Bit64)?;
    for sub in registry::subkeys(&key) {
        let Some(entry) = registry::open(Root::Hklm, &format!("{base}\\{sub}"), View::Bit64) else {
            continue;
        };
        let semantic = registry::get_string(&entry, "SemanticVersion").unwrap_or_default();
        if !trim_version_zeros(&semantic).eq_ignore_ascii_case(wanted) {
            continue;
        }
        let raw = registry::get_string(&entry, "InstallLocation")
            .filter(|v| !v.trim().is_empty())
            .or_else(|| registry::get_string(&entry, "InstallDir"))
            .unwrap_or_default();
        let text = util::expand_env(raw.trim().trim_matches('"'));
        if text.is_empty() {
            continue;
        }
        if let Some(dir) = folder_of_existing_file(Path::new(&text)) {
            return Some(dir);
        }
    }
    None
}

fn trim_version_zeros(version: &str) -> &str {
    let mut trimmed = version.trim();
    while let Some(rest) = trimmed.strip_suffix(".0") {
        trimmed = rest;
    }
    trimmed
}

fn location_from_path(name: &str) -> Option<PathBuf> {
    let dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map_or_default(|value| std::env::split_paths(&value).collect());
    location_from_path_dirs(name, &dirs)
}

fn location_from_path_dirs(name: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    let wanted = compact_key(name);
    if wanted.len() < 4 {
        return None;
    }
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file()
                || !path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("");
            if compact_key(stem) != wanted {
                continue;
            }
            if let Some(dir) = folder_of_existing_file(&path) {
                return Some(dir);
            }
        }
    }
    None
}

fn location_from_app_paths(name: &str) -> Option<PathBuf> {
    let wanted = compact_key(name);
    if wanted.len() < 4 {
        return None;
    }
    for (root, base) in [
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
    ] {
        let Some(key) = registry::open(root, base, View::Bit64) else {
            continue;
        };
        for sub in registry::subkeys(&key) {
            let stem = sub.strip_suffix(".exe").unwrap_or(&sub);
            if compact_key(stem) != wanted {
                continue;
            }
            let path = format!("{base}\\{sub}");
            let Some(entry) = registry::open(root, &path, View::Bit64) else {
                continue;
            };
            let value = registry::get_string(&entry, "")
                .filter(|v| !v.trim().is_empty())
                .or_else(|| registry::get_string(&entry, "Path"));
            let Some(value) = value else {
                continue;
            };
            let (exe, _) = util::parse_command_line(value.trim());
            let exe = util::expand_env(exe.trim().trim_matches('"'));
            if let Some(dir) = folder_of_existing_file(Path::new(&exe)) {
                return Some(dir);
            }
        }
    }
    None
}

/// Product code of an MSI program, from the uninstall key or command.
pub fn msi_product_code(program: &InstalledProgram) -> Option<String> {
    let last = program.key_path.rsplit('\\').next().unwrap_or("").trim();
    if last.starts_with('{') && last.ends_with('}') {
        return Some(last.to_string());
    }
    let text = format!(
        "{} {}",
        program.uninstall_string, program.quiet_uninstall_string
    );
    let start = text.find('{')?;
    let end = start + text[start..].find('}')?;
    Some(text[start..=end].to_string())
}

/// Command line used to uninstall a program.
pub fn effective_command(program: &InstalledProgram) -> String {
    let uninstall = program.uninstall_string.trim();
    let quiet = program.quiet_uninstall_string.trim();
    let lower = uninstall.to_ascii_lowercase();
    if (program.windows_installer || lower.contains("msiexec"))
        && let Some(code) = msi_product_code(program)
    {
        return format!("msiexec.exe /x {code}");
    }
    if uninstall.is_empty() {
        quiet.to_string()
    } else {
        uninstall.to_string()
    }
}

/// Run one command line hidden and wait for it, falling back to
/// `cmd.exe /C` when the executable cannot be started directly (batch
/// shims and friends). Shared by uninstall and repair.
fn run_command_line(
    cmdline: &str,
    out: &mut dyn FnMut(String),
) -> Result<std::process::ExitStatus, String> {
    out(format!("Command: {cmdline}"));
    let (exe, args) = util::parse_command_line(cmdline);
    let direct = if exe.is_empty() {
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "empty executable",
        ))
    } else {
        util::hidden_command(&exe).args(&args).status()
    };
    match direct {
        Ok(status) => Ok(status),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            out(format!("Running through cmd.exe: {cmdline}"));
            util::hidden_command("cmd.exe")
                .arg("/C")
                .arg(cmdline)
                .status()
                .map_err(|e| format!("could not start the command: {e}"))
        }
        Err(e) => Err(format!("could not start the command: {e}")),
    }
}

/// Run the built-in uninstaller of a program and wait for it to finish.
pub fn uninstall_program(
    program: &InstalledProgram,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    if program.store_app {
        return crate::sources::store::uninstall(program, out);
    }
    let cmdline = effective_command(program);
    if cmdline.trim().is_empty() {
        return Err("This program has no uninstall command.".to_string());
    }
    let status = run_command_line(&cmdline, out)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "the uninstaller exited with code {}",
            status.code().unwrap_or(-1)
        ))
    }
}

/// MSI repair command (`msiexec.exe /f {product}`) for a program, when it
/// is Windows Installer-backed. `None` for everything else, including
/// Store apps.
pub fn repair_command(program: &InstalledProgram) -> Option<String> {
    if program.store_app {
        return None;
    }
    let lower = program.uninstall_string.to_ascii_lowercase();
    if !(program.windows_installer || lower.contains("msiexec")) {
        return None;
    }
    let code = msi_product_code(program)?;
    Some(format!("msiexec.exe /f {code}"))
}

/// How an `msiexec` repair exit code should be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepairOutcome {
    /// Exit code 0.
    Success,
    /// 3010/1641: success, but Windows needs a restart to finish.
    RestartRequired,
    /// 1618: another Windows Installer operation is running.
    Busy,
    /// Any other code (kept for the error message).
    Failed(i32),
}

/// Classify an `msiexec` repair exit code. Pure.
pub fn repair_outcome(code: Option<i32>) -> RepairOutcome {
    match code {
        Some(0) => RepairOutcome::Success,
        Some(3010 | 1641) => RepairOutcome::RestartRequired,
        Some(1618) => RepairOutcome::Busy,
        other => RepairOutcome::Failed(other.unwrap_or(-1)),
    }
}

/// Repair a Windows Installer program and wait for it to finish.
/// A busy installer (1618) waits out the running transaction and retries
/// once; restart-required codes count as success with a note.
pub fn repair_program(
    program: &InstalledProgram,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    let Some(cmdline) = repair_command(program) else {
        return Err("Repair is only available for Windows Installer programs.".to_string());
    };
    for attempt in 0..2 {
        let status = run_command_line(&cmdline, out)?;
        match repair_outcome(status.code()) {
            RepairOutcome::Success => return Ok(()),
            RepairOutcome::RestartRequired => {
                out("Repair succeeded; Windows needs a restart to finish.".to_string());
                return Ok(());
            }
            RepairOutcome::Busy if attempt == 0 => {
                out(
                    "Another Windows Installer operation is running; waiting for it to finish..."
                        .to_string(),
                );
                if !crate::managers::winget::wait_for_windows_installer(
                    crate::managers::winget::MSI_BUSY_WAIT,
                ) {
                    return Err(
                        "Windows Installer is still busy after waiting. Try again later."
                            .to_string(),
                    );
                }
            }
            RepairOutcome::Busy => {
                return Err("Windows Installer is still busy. Try again later.".to_string());
            }
            RepairOutcome::Failed(code) => {
                return Err(format!("the repair exited with code {code}"));
            }
        }
    }
    Ok(())
}

/// Open the install folder of a program in Explorer. If the recorded folder
/// is gone from its drive, check the same path on the other mounted drives
/// before reporting an error.
pub fn open_install_location(program: &InstalledProgram) -> Result<(), String> {
    let mut loc = util::expand_env(program.install_location.trim().trim_matches('"'));
    if loc.is_empty() {
        loc = fallback_program_location(program)
            .map_or_default(|dir| dir.to_string_lossy().into_owned());
    }
    if loc.is_empty() {
        return Err("No install location is set for this program.".to_string());
    }
    let path = Path::new(&loc);
    let target = util::find_across_drives(path, &util::drive_letters(), Path::is_dir)
        .unwrap_or_else(|| path.to_path_buf());
    util::open_folder(&target).map_err(|e| format!("{e} ({loc})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str, uninstall: &str, msi: bool, key: &str) -> InstalledProgram {
        InstalledProgram {
            name: name.to_string(),
            publisher: String::new(),
            version: String::new(),
            install_date: String::new(),
            size_kb: 0,
            install_location: String::new(),
            uninstall_string: uninstall.to_string(),
            quiet_uninstall_string: String::new(),
            display_icon: String::new(),
            website: String::new(),
            comment: String::new(),
            installer: String::new(),
            store_app: false,
            package_full_name: String::new(),
            package_family_name: String::new(),
            registry_key: key.to_string(),
            key_path: key.to_string(),
            root: Root::Hklm,
            view: View::Bit64,
            scope: "All users",
            arch: "64-bit",
            system_component: false,
            windows_installer: msi,
            selected: false,
        }
    }

    fn temp_install_dir(tag: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("pergo-programs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            std::fs::create_dir_all(&dir).is_ok(),
            "create temp test dir"
        );
        dir
    }

    #[test]
    fn resolves_location_from_display_icon_and_uninstaller() {
        let dir = temp_install_dir("icon");
        let app = dir.join("Example.exe");
        let uninst = dir.join("unins000.exe");
        assert!(std::fs::write(&app, b"").is_ok(), "write app");
        assert!(std::fs::write(&uninst, b"").is_ok(), "write uninstaller");
        let icon = format!("{},0", app.display());
        assert_eq!(location_from_display_icon(&icon), Some(dir.clone()));
        let command = format!("\"{}\" /S", uninst.display());
        assert_eq!(location_from_command(&command), Some(dir.clone()));
        assert_eq!(
            resolve_install_location("Example", "", "", "", &command, ""),
            dir.to_string_lossy()
        );
        assert_eq!(
            resolve_install_location("Example", "D:\\Custom\\Dir", "", "", &command, ""),
            "D:\\Custom\\Dir"
        );
        assert!(location_from_command("MsiExec.exe /X{1234}").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ignores_installshield_uninstaller_location() {
        let root = temp_install_dir("is");
        let dir = root
            .join("InstallShield Installation Information")
            .join("{GUID}");
        assert!(
            std::fs::create_dir_all(&dir).is_ok(),
            "create installshield dir"
        );
        let setup = dir.join("setup.exe");
        assert!(std::fs::write(&setup, b"").is_ok(), "write setup");
        let command = format!("\"{}\" -run", setup.display());
        assert!(location_from_command(&command).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn uses_msi_uninstall_command() {
        let p = sample(
            "App",
            "MsiExec.exe /I{12345678-1234-1234-1234-123456789012}",
            true,
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{12345678-1234-1234-1234-123456789012}",
        );
        assert_eq!(
            effective_command(&p),
            "msiexec.exe /x {12345678-1234-1234-1234-123456789012}"
        );
    }

    #[test]
    fn builds_msi_repair_command_only_for_msi_programs() {
        let guid = "{12345678-1234-1234-1234-123456789012}";
        let msi = sample(
            "App",
            "MsiExec.exe /I{12345678-1234-1234-1234-123456789012}",
            true,
            &format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{guid}"),
        );
        assert_eq!(repair_command(&msi), Some(format!("msiexec.exe /f {guid}")));

        // GUID only in the uninstall string, flag off but msiexec present.
        let from_string = sample(
            "App",
            "MsiExec.exe /X{12345678-1234-1234-1234-123456789012}",
            false,
            "SOFTWARE\\Uninstall\\App",
        );
        assert_eq!(
            repair_command(&from_string),
            Some(format!("msiexec.exe /f {guid}"))
        );

        // Plain EXE program: nothing to repair through MSI.
        let exe = sample(
            "App",
            "\"C:\\App\\uninst.exe\"",
            false,
            "SOFTWARE\\Uninstall\\App",
        );
        assert_eq!(repair_command(&exe), None);

        // MSI flag but no product code anywhere.
        let no_code = sample(
            "App",
            "MsiExec.exe /quiet",
            true,
            "SOFTWARE\\Uninstall\\App",
        );
        assert_eq!(repair_command(&no_code), None);

        // Store apps never repair through msiexec.
        let mut store = msi.clone();
        store.store_app = true;
        assert_eq!(repair_command(&store), None);
    }

    #[test]
    fn classifies_repair_exit_codes() {
        assert_eq!(repair_outcome(Some(0)), RepairOutcome::Success);
        assert_eq!(repair_outcome(Some(3010)), RepairOutcome::RestartRequired);
        assert_eq!(repair_outcome(Some(1641)), RepairOutcome::RestartRequired);
        assert_eq!(repair_outcome(Some(1618)), RepairOutcome::Busy);
        assert_eq!(repair_outcome(Some(1603)), RepairOutcome::Failed(1603));
        assert_eq!(repair_outcome(None), RepairOutcome::Failed(-1));
    }

    #[test]
    fn falls_back_to_quiet_command() {
        let mut p = sample("App", "", false, "SOFTWARE\\Uninstall\\App");
        p.quiet_uninstall_string = "\"C:\\App\\uninst.exe\" /S".to_string();
        assert_eq!(effective_command(&p), "\"C:\\App\\uninst.exe\" /S");
    }

    #[test]
    fn resolves_location_from_path_executable() {
        let dir = temp_install_dir("path");
        let app = dir.join("oh-my-posh.exe");
        assert!(std::fs::write(&app, b"").is_ok(), "write app");
        assert_eq!(
            location_from_path_dirs(
                "Oh My Posh",
                &[PathBuf::from(r"C:\pergo-missing-path"), dir.clone()]
            ),
            Some(dir.clone())
        );
        assert!(location_from_path_dirs("Unrelated Tool", std::slice::from_ref(&dir)).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trims_trailing_zero_versions() {
        assert_eq!(trim_version_zeros("7.6.11.0"), "7.6.11");
        assert_eq!(trim_version_zeros("7.7.1"), "7.7.1");
        assert_eq!(trim_version_zeros(" 7.6.0.0 "), "7.6");
        assert_eq!(trim_version_zeros(""), "");
    }

    #[test]
    fn keeps_plain_uninstall_command() {
        let p = sample(
            "App",
            "\"C:\\App\\uninst.exe\" /S",
            false,
            "SOFTWARE\\Uninstall\\App",
        );
        assert_eq!(effective_command(&p), "\"C:\\App\\uninst.exe\" /S");
    }
}
