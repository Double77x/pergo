//! Autorun Manager: startup registry entries, Startup folder items, and
//! services.

use crate::base::model::{AutorunEntry, AutorunKind};
use crate::base::util;
use crate::system::backup;
use crate::system::registry::{self, Root, View};
use std::collections::HashSet;
use std::path::Path;

struct RunKey {
    root: Root,
    path: &'static str,
    kind: AutorunKind,
    user: &'static str,
}

const RUN_KEYS: &[RunKey] = &[
    RunKey {
        root: Root::Hkcu,
        path: "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
        kind: AutorunKind::Run,
        user: "Current user",
    },
    RunKey {
        root: Root::Hkcu,
        path: "Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce",
        kind: AutorunKind::RunOnce,
        user: "Current user",
    },
    RunKey {
        root: Root::Hklm,
        path: "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
        kind: AutorunKind::Run,
        user: "All users",
    },
    RunKey {
        root: Root::Hklm,
        path: "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\RunOnce",
        kind: AutorunKind::RunOnce,
        user: "All users",
    },
    RunKey {
        root: Root::Hklm,
        path: "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run",
        kind: AutorunKind::Run,
        user: "All users",
    },
    RunKey {
        root: Root::Hklm,
        path: "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\RunOnce",
        kind: AutorunKind::RunOnce,
        user: "All users",
    },
    RunKey {
        root: Root::Hkcu,
        path: "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run",
        kind: AutorunKind::Run,
        user: "Current user",
    },
    RunKey {
        root: Root::Hkcu,
        path: "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\RunOnce",
        kind: AutorunKind::RunOnce,
        user: "Current user",
    },
];

const SERVICES: &str = "SYSTEM\\CurrentControlSet\\Services";

fn running_processes() -> HashSet<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let mut names = HashSet::new();
    let snapshot = {
        #[allow(unsafe_code)]
        unsafe {
            CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
        }
    };
    let Ok(snapshot) = snapshot else {
        return names;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut ok = {
        #[allow(unsafe_code)]
        unsafe {
            Process32FirstW(snapshot, &raw mut entry).is_ok()
        }
    };
    while ok {
        let len = entry
            .szExeFile
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(entry.szExeFile.len());
        names.insert(String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase());
        ok = {
            #[allow(unsafe_code)]
            unsafe {
                Process32NextW(snapshot, &raw mut entry).is_ok()
            }
        };
    }
    #[allow(unsafe_code)]
    unsafe {
        let _ = CloseHandle(snapshot);
    }
    names
}

fn command_exe(command: &str) -> String {
    let (exe, _) = util::parse_command_line(command);
    let exe = util::expand_env(exe.trim_matches('"'));
    if exe.to_ascii_lowercase().starts_with("\\systemroot\\")
        && let Ok(root) = std::env::var("SystemRoot")
    {
        return format!("{root}{}", &exe["\\systemroot".len()..]);
    }
    exe
}

fn exe_status(exe: &str, running: &HashSet<String>) -> String {
    let path = Path::new(exe);
    if exe.trim().is_empty() || !path.exists() {
        return "Invalid".to_string();
    }
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !file_name.is_empty() && running.contains(&file_name) {
        "Running".to_string()
    } else {
        "Not running".to_string()
    }
}

fn version_info(exe: &str) -> (String, String) {
    if exe.is_empty() || !Path::new(exe).is_file() {
        return (String::new(), String::new());
    }
    let description = util::file_version_string(exe, "FileDescription")
        .or_else(|| util::file_version_string(exe, "ProductName"))
        .unwrap_or_default();
    let publisher = util::file_version_string(exe, "CompanyName").unwrap_or_default();
    (description, publisher)
}

/// Resolve a Windows indirect string (`@path,-id`, as used for service
/// display names) to its text. Returns the trimmed input unchanged when it
/// is not indirect or the resource cannot be loaded.
fn resolve_indirect(text: &str) -> String {
    use windows::Win32::UI::Shell::SHLoadIndirectString;
    use windows::core::PCWSTR;
    let trimmed = text.trim();
    if !trimmed.starts_with('@') {
        return trimmed.to_string();
    }
    let source = util::wide(trimmed);
    let mut buffer = vec![0u16; 1024];
    let loaded = {
        #[allow(unsafe_code)]
        unsafe {
            SHLoadIndirectString(PCWSTR(source.as_ptr()), &mut buffer, None).is_ok()
        }
    };
    if !loaded {
        return trimmed.to_string();
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let resolved = String::from_utf16_lossy(&buffer[..len]);
    let resolved = resolved.trim();
    if resolved.is_empty() {
        trimmed.to_string()
    } else {
        resolved.to_string()
    }
}

fn service_state(name: &str) -> String {
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatus, SC_MANAGER_CONNECT,
        SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATUS, SERVICE_STOPPED,
    };
    use windows::core::PCWSTR;
    let name_w = util::wide(name);
    let manager = {
        #[allow(unsafe_code)]
        unsafe {
            OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)
        }
    };
    let Ok(manager) = manager else {
        return "Unknown".to_string();
    };
    let service = {
        #[allow(unsafe_code)]
        unsafe {
            OpenServiceW(manager, PCWSTR(name_w.as_ptr()), SERVICE_QUERY_STATUS)
        }
    };
    let Ok(service) = service else {
        #[allow(unsafe_code)]
        unsafe {
            let _ = CloseServiceHandle(manager);
        }
        return "Unknown".to_string();
    };
    let mut status = SERVICE_STATUS::default();
    let ok = {
        #[allow(unsafe_code)]
        unsafe {
            QueryServiceStatus(service, &raw mut status).is_ok()
        }
    };
    #[allow(unsafe_code)]
    unsafe {
        let _ = CloseServiceHandle(service);
        let _ = CloseServiceHandle(manager);
    }
    if !ok {
        return "Unknown".to_string();
    }
    if status.dwCurrentState == SERVICE_RUNNING {
        "Running".to_string()
    } else if status.dwCurrentState == SERVICE_STOPPED {
        "Stopped".to_string()
    } else {
        "Pending".to_string()
    }
}

/// Read all autorun entries, sorted by name.
pub fn scan() -> Vec<AutorunEntry> {
    let running = running_processes();
    let mut out = Vec::new();
    scan_registry(&running, &mut out);
    scan_startup_folders(&running, &mut out);
    scan_services(&running, &mut out);
    out.sort_by(|a, b| util::cmp_ascii_lowercase(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
    out
}

fn scan_registry(running: &HashSet<String>, out: &mut Vec<AutorunEntry>) {
    for def in RUN_KEYS {
        let Some(key) = registry::open(def.root, def.path, View::Bit64) else {
            continue;
        };
        for (value_name, command) in registry::values(&key) {
            if command.trim().is_empty() {
                continue;
            }
            let display_name = if value_name.is_empty() {
                "(Default)".to_string()
            } else {
                value_name.clone()
            };
            let location = format!("{}\\{}", def.root.short(), def.path);
            let exe = command_exe(&command);
            let status = exe_status(&exe, running);
            let (description, publisher) = version_info(&exe);
            out.push(AutorunEntry {
                id: format!("{}|{}|{}", def.root.short(), def.path, value_name),
                name: display_name,
                command: command.trim().to_string(),
                location,
                kind: def.kind,
                user: def.user.to_string(),
                description,
                publisher,
                status,
                account: def.user.to_string(),
                root: Some(def.root),
                key_path: def.path.to_string(),
                value_name,
                view: View::Bit64,
                service_name: String::new(),
                start: None,
                selected: false,
            });
        }
    }
}

fn scan_startup_folders(running: &HashSet<String>, out: &mut Vec<AutorunEntry>) {
    for (var, user) in [("APPDATA", "Current user"), ("PROGRAMDATA", "All users")] {
        let Some(base) = util::env_path(var) else {
            continue;
        };
        let dir = base
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Startup item")
                .to_string();
            let display = path.to_string_lossy().into_owned();
            let status = if path.exists() {
                let file_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if running.contains(&file_name) {
                    "Running".to_string()
                } else {
                    "Not running".to_string()
                }
            } else {
                "Invalid".to_string()
            };
            let (description, publisher) = if path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                version_info(&display)
            } else {
                (String::new(), String::new())
            };
            out.push(AutorunEntry {
                id: format!("file|{display}"),
                name,
                command: display,
                location: dir.to_string_lossy().into_owned(),
                kind: AutorunKind::StartupFile,
                user: user.to_string(),
                description,
                publisher,
                status,
                account: user.to_string(),
                root: None,
                key_path: String::new(),
                value_name: String::new(),
                view: View::Bit64,
                service_name: String::new(),
                start: None,
                selected: false,
            });
        }
    }
}

fn scan_services(running: &HashSet<String>, out: &mut Vec<AutorunEntry>) {
    let Some(key) = registry::open(Root::Hklm, SERVICES, View::Bit64) else {
        return;
    };
    for name in registry::subkeys(&key) {
        let path = format!("{SERVICES}\\{name}");
        let Some(child) = registry::open(Root::Hklm, &path, View::Bit64) else {
            continue;
        };
        let Some(image) = registry::get_string(&child, "ImagePath") else {
            continue;
        };
        if image.trim().is_empty() {
            continue;
        }
        let display = registry::get_string(&child, "DisplayName")
            .filter(|s| !s.trim().is_empty())
            .map_or_else(
                || name.clone(),
                |raw| {
                    let resolved = resolve_indirect(&raw);
                    // An unresolved indirect string is worse than the key name.
                    if resolved.starts_with('@') {
                        name.clone()
                    } else {
                        resolved
                    }
                },
            );
        let exe = command_exe(&image);
        let (_, publisher) = version_info(&exe);
        let status = service_state(&name);
        if status == "Unknown" && !Path::new(&exe).exists() {
            // Keep the entry; many services use driver paths we cannot check.
        }
        let _ = running;
        out.push(AutorunEntry {
            id: format!("svc|{name}"),
            name: display.trim().to_string(),
            command: image.trim().to_string(),
            location: format!("HKLM\\{path}"),
            kind: AutorunKind::Service,
            user: "All users".to_string(),
            description: {
                let resolved = resolve_indirect(
                    &registry::get_string(&child, "Description").unwrap_or_default(),
                );
                if resolved.starts_with('@') {
                    String::new()
                } else {
                    resolved
                }
            },
            publisher,
            status,
            account: registry::get_string(&child, "ObjectName")
                .unwrap_or_else(|| "LocalSystem".to_string())
                .trim()
                .to_string(),
            root: Some(Root::Hklm),
            key_path: path,
            value_name: String::new(),
            view: View::Bit64,
            service_name: name,
            start: registry::get_dword(&child, "Start"),
            selected: false,
        });
    }
}

/// Run an autorun entry now.
pub fn run_entry(entry: &AutorunEntry, out: &mut dyn FnMut(String)) -> Result<(), String> {
    match entry.kind {
        AutorunKind::Run | AutorunKind::RunOnce => {
            out(format!("Running: {}", entry.command));
            util::spawn_command_line(&entry.command)
        }
        AutorunKind::StartupFile => {
            out(format!("Opening: {}", entry.command));
            util::shell_open_async(&entry.command, "");
            Ok(())
        }
        AutorunKind::Service => {
            let name = entry.service_name.as_str();
            out(format!("Starting service: {name}"));
            util::run_hidden("sc.exe", &["start", name])
        }
    }
}

/// Remove an autorun entry. Registry keys are backed up first when enabled.
pub fn remove_entry(
    entry: &AutorunEntry,
    backup_enabled: bool,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    match entry.kind {
        AutorunKind::Run | AutorunKind::RunOnce => {
            let Some(root) = entry.root else {
                return Err("The startup entry has no registry root.".to_string());
            };
            if backup_enabled {
                let backup = backup::create_registry_backup(&entry.location, &entry.name)?;
                out(format!("Backup: {}", backup.file));
            }
            registry::delete_value(root, &entry.key_path, &entry.value_name, entry.view)
        }
        AutorunKind::StartupFile => {
            out(format!("Moving to Recycle Bin: {}", entry.command));
            util::recycle_path(Path::new(&entry.command))
        }
        AutorunKind::Service => {
            if backup_enabled {
                let backup = backup::create_registry_backup(&entry.location, &entry.name)?;
                out(format!("Backup: {}", backup.file));
            }
            let name = entry.service_name.as_str();
            out(format!("Deleting service: {name}"));
            util::run_hidden("sc.exe", &["delete", name])
        }
    }
}

/// Disable or re-enable a service (manual start when enabled).
pub fn set_service_enabled(
    entry: &AutorunEntry,
    enabled: bool,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    if entry.kind != AutorunKind::Service {
        return Err("Only services can be enabled or disabled.".to_string());
    }
    let name = entry.service_name.as_str();
    let state = if enabled { "demand" } else { "disabled" };
    out(format!("Setting service {name} to {state} start"));
    util::run_hidden("sc.exe", &["config", name, "start=", state])?;
    out(format!("Service {name} updated."));
    Ok(())
}

/// Open the folder that contains the entry's executable.
pub fn open_entry_folder(entry: &AutorunEntry) -> Result<(), String> {
    let file = match entry.kind {
        AutorunKind::StartupFile => entry.command.clone(),
        AutorunKind::Run | AutorunKind::RunOnce | AutorunKind::Service => {
            command_exe(&entry.command)
        }
    };
    let path = Path::new(&file);
    let folder = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| format!("No folder for {}", entry.command))?
    };
    util::open_folder(&folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(start: Option<u32>) -> AutorunEntry {
        AutorunEntry {
            id: "svc|test".to_string(),
            name: "Test".to_string(),
            command: "C:\\test.exe".to_string(),
            location: "HKLM\\SYSTEM\\CurrentControlSet\\Services\\test".to_string(),
            kind: AutorunKind::Service,
            user: "All users".to_string(),
            description: String::new(),
            publisher: String::new(),
            status: "Stopped".to_string(),
            account: "LocalSystem".to_string(),
            root: Some(Root::Hklm),
            key_path: "SYSTEM\\CurrentControlSet\\Services\\test".to_string(),
            value_name: String::new(),
            view: View::Bit64,
            service_name: "test".to_string(),
            start,
            selected: false,
        }
    }

    #[test]
    fn labels_service_states() {
        assert_eq!(service(Some(2)).start_label(), "Automatic");
        assert_eq!(service(Some(4)).start_label(), "Disabled");
        assert_eq!(service(None).start_label(), "-");
    }

    #[test]
    fn indirect_strings_resolve_and_pass_through() {
        assert_eq!(resolve_indirect("  Plain name  "), "Plain name");
        let resolved = resolve_indirect(r"@%SystemRoot%\system32\appinfo.dll,-100");
        assert!(!resolved.starts_with('@'), "resolved: {resolved}");
        assert_ne!(resolved, "");
        // A missing DLL leaves the input unchanged so callers can fall back.
        assert_eq!(
            resolve_indirect(r"@C:\nope\missing.dll,-1"),
            r"@C:\nope\missing.dll,-1"
        );
    }

    #[test]
    fn status_marks_missing_exe_invalid() {
        let running = HashSet::new();
        assert_eq!(
            exe_status("C:\\definitely\\missing\\example_test_app.exe", &running),
            "Invalid"
        );
    }
}
