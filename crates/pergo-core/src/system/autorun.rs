//! Autorun Manager: startup registry entries, Startup folder items, and
//! services.

use super::autorun_cache::AutorunCache;
use crate::base::model::{AutorunEntry, AutorunKind};
use crate::base::util;
use crate::system::backup;
use crate::system::registry::{self, Root, View};
use std::collections::{BTreeMap, HashMap, HashSet};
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

/// One open Service Control Manager handle, reused across a service scan.
struct ServiceManager(windows::Win32::System::Services::SC_HANDLE);

impl ServiceManager {
    fn open() -> Option<Self> {
        use windows::Win32::System::Services::{OpenSCManagerW, SC_MANAGER_CONNECT};
        use windows::core::PCWSTR;
        let manager = {
            #[allow(unsafe_code)]
            unsafe {
                OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)
            }
        };
        manager.ok().map(Self)
    }

    fn state(&self, name: &str) -> String {
        use windows::Win32::System::Services::{
            CloseServiceHandle, OpenServiceW, QueryServiceStatus, SERVICE_QUERY_STATUS,
            SERVICE_RUNNING, SERVICE_STATUS, SERVICE_STOPPED,
        };
        use windows::core::PCWSTR;
        let name_w = util::wide(name);
        let service = {
            #[allow(unsafe_code)]
            unsafe {
                OpenServiceW(self.0, PCWSTR(name_w.as_ptr()), SERVICE_QUERY_STATUS)
            }
        };
        let Ok(service) = service else {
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
}

impl Drop for ServiceManager {
    fn drop(&mut self) {
        use windows::Win32::System::Services::CloseServiceHandle;
        #[allow(unsafe_code)]
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

/// Read all autorun entries, sorted by name.
pub fn scan() -> Vec<AutorunEntry> {
    scan_impl(false)
}

/// Light autorun snapshot for installer-change diffs: same entries, but
/// skips the per-file versioninfo reads and per-service SCM state queries
/// (the slow parts). Identity fields (`id`, name, command, location,
/// kind, start, enabled) match a full scan exactly.
pub fn scan_light() -> Vec<AutorunEntry> {
    scan_impl(true)
}

fn scan_impl(light: bool) -> Vec<AutorunEntry> {
    let running = running_processes();
    let mut out = Vec::new();
    scan_registry(&running, &mut out, light);
    scan_startup_folders(&running, &mut out, light);
    scan_services(&running, &mut out, light);
    scan_tasks(&mut out);
    out.sort_by(|a, b| util::cmp_ascii_lowercase(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
    out
}

/// Smart scan for the GUI: reuse unchanged service rows (matched by
/// registry key last-write time) and task rows (matched by task XML
/// fingerprint), while always rescanning fast registry and startup entries.
/// With `force`, or when `cached` is `None`, every row is rebuilt. Returns
/// a snapshot ready to save so the next load can reuse it.
pub fn scan_snapshot(cached: Option<&AutorunCache>, force: bool) -> AutorunCache {
    let cached = if force { None } else { cached };
    let running = running_processes();
    let mut out = Vec::new();
    scan_registry(&running, &mut out, false);
    scan_startup_folders(&running, &mut out, false);
    let mut service_stamps = BTreeMap::new();
    scan_services_smart(&running, cached, &mut out, &mut service_stamps);
    let mut task_stamps = BTreeMap::new();
    scan_tasks_smart(cached, &mut out, &mut task_stamps);
    out.sort_by(|a, b| util::cmp_ascii_lowercase(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
    AutorunCache::new(out, service_stamps, task_stamps)
}

/// Compare two autorun snapshots (`scan_light` output) and describe what
/// changed, one log line per change: `+` added, `-` removed, `~` changed
/// (command/location/start/enabled/name). Status-only flips are noise and
/// ignored. Capped at 50 lines plus an overflow note. Pure.
pub fn diff_snapshots(before: &[AutorunEntry], after: &[AutorunEntry]) -> Vec<String> {
    use std::collections::HashMap;
    let clip = |text: &str| -> String {
        let trimmed = text.trim();
        if trimmed.chars().count() > 120 {
            let short: String = trimmed.chars().take(117).collect();
            format!("{short}...")
        } else {
            trimmed.to_string()
        }
    };
    let before_by_id: HashMap<&str, &AutorunEntry> =
        before.iter().map(|e| (e.id.as_str(), e)).collect();
    let after_ids: HashSet<&str> = after.iter().map(|e| e.id.as_str()).collect();
    let mut lines = Vec::new();
    for entry in after {
        match before_by_id.get(entry.id.as_str()) {
            None => lines.push(format!(
                "Installer change: + {} \"{}\" ({})",
                entry.kind.label(),
                entry.name,
                clip(&entry.command)
            )),
            Some(prev) => {
                let mut changed: Vec<&str> = Vec::new();
                if prev.name != entry.name {
                    changed.push("name");
                }
                if prev.command != entry.command {
                    changed.push("command");
                }
                if prev.location != entry.location {
                    changed.push("location");
                }
                if prev.kind != entry.kind {
                    changed.push("type");
                }
                if prev.start != entry.start {
                    changed.push("start");
                }
                if prev.enabled != entry.enabled {
                    changed.push("enabled");
                }
                if !changed.is_empty() {
                    lines.push(format!(
                        "Installer change: ~ {} \"{}\" changed ({})",
                        entry.kind.label(),
                        entry.name,
                        changed.join(", ")
                    ));
                }
            }
        }
    }
    for entry in before {
        if !after_ids.contains(entry.id.as_str()) {
            lines.push(format!(
                "Installer change: - {} \"{}\" ({})",
                entry.kind.label(),
                entry.name,
                clip(&entry.command)
            ));
        }
    }
    if lines.len() > 50 {
        let extra = lines.len() - 50;
        lines.truncate(50);
        lines.push(format!("Installer change: ...and {extra} more"));
    }
    lines
}

fn scan_registry(running: &HashSet<String>, out: &mut Vec<AutorunEntry>, light: bool) {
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
            let (description, publisher) = if light {
                (String::new(), String::new())
            } else {
                version_info(&exe)
            };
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
                enabled: true,
                trigger: String::new(),
                next_run: String::new(),
                task_path: String::new(),
                selected: false,
            });
        }
    }
}

fn scan_startup_folders(running: &HashSet<String>, out: &mut Vec<AutorunEntry>, light: bool) {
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
            let (description, publisher) = if light {
                (String::new(), String::new())
            } else if path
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
                enabled: true,
                trigger: String::new(),
                next_run: String::new(),
                task_path: String::new(),
                selected: false,
            });
        }
    }
}

fn service_entry(
    child: &registry::RegKey,
    name: &str,
    path: &str,
    running: &HashSet<String>,
    light: bool,
    manager: Option<&ServiceManager>,
) -> Option<AutorunEntry> {
    let image = registry::get_string(child, "ImagePath")?;
    if image.trim().is_empty() {
        return None;
    }
    let display = registry::get_string(child, "DisplayName")
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || name.to_string(),
            |raw| {
                let resolved = resolve_indirect(&raw);
                // An unresolved indirect string is worse than the key name.
                if resolved.starts_with('@') {
                    name.to_string()
                } else {
                    resolved
                }
            },
        );
    let exe = command_exe(&image);
    let (_, publisher) = if light {
        (String::new(), String::new())
    } else {
        version_info(&exe)
    };
    let status = if light {
        exe_status(&exe, running)
    } else {
        manager.map_or_else(|| "Unknown".to_string(), |manager| manager.state(name))
    };
    Some(AutorunEntry {
        id: format!("svc|{name}"),
        name: display.trim().to_string(),
        command: image.trim().to_string(),
        location: format!("HKLM\\{path}"),
        kind: AutorunKind::Service,
        user: "All users".to_string(),
        description: {
            let resolved =
                resolve_indirect(&registry::get_string(child, "Description").unwrap_or_default());
            if resolved.starts_with('@') {
                String::new()
            } else {
                resolved
            }
        },
        publisher,
        status,
        account: registry::get_string(child, "ObjectName")
            .unwrap_or_else(|| "LocalSystem".to_string())
            .trim()
            .to_string(),
        root: Some(Root::Hklm),
        key_path: path.to_string(),
        value_name: String::new(),
        view: View::Bit64,
        service_name: name.to_string(),
        start: registry::get_dword(child, "Start"),
        enabled: true,
        trigger: String::new(),
        next_run: String::new(),
        task_path: String::new(),
        selected: false,
    })
}

fn scan_services(running: &HashSet<String>, out: &mut Vec<AutorunEntry>, light: bool) {
    let Some(key) = registry::open(Root::Hklm, SERVICES, View::Bit64) else {
        return;
    };
    let manager = ServiceManager::open();
    for name in registry::subkeys(&key) {
        let path = format!("{SERVICES}\\{name}");
        let Some(child) = registry::open(Root::Hklm, &path, View::Bit64) else {
            continue;
        };
        if let Some(entry) = service_entry(&child, &name, &path, running, light, manager.as_ref()) {
            out.push(entry);
        }
    }
}

/// Change stamp comparison: reuse only when both stamps exist and match.
fn stamp_matches(now: Option<u64>, before: Option<u64>) -> bool {
    matches!((now, before), (Some(now), Some(before)) if now == before)
}

fn scan_services_smart(
    running: &HashSet<String>,
    cached: Option<&AutorunCache>,
    out: &mut Vec<AutorunEntry>,
    stamps: &mut BTreeMap<String, u64>,
) {
    let Some(key) = registry::open(Root::Hklm, SERVICES, View::Bit64) else {
        return;
    };
    let manager = ServiceManager::open();
    let cached_entries: HashMap<&str, &AutorunEntry> = cached.map_or_default(|cache| {
        cache
            .entries
            .iter()
            .filter(|entry| entry.kind == AutorunKind::Service)
            .map(|entry| (entry.service_name.as_str(), entry))
            .collect()
    });
    for name in registry::subkeys(&key) {
        let path = format!("{SERVICES}\\{name}");
        let Some(child) = registry::open(Root::Hklm, &path, View::Bit64) else {
            continue;
        };
        let stamp = registry::last_write_time(&child);
        if let Some(stamp) = stamp {
            stamps.insert(name.clone(), stamp);
        }
        let reusable = if stamp_matches(
            stamp,
            cached.and_then(|cache| cache.service_stamps.get(&name).copied()),
        ) {
            cached_entries.get(name.as_str()).copied()
        } else {
            None
        };
        if let Some(previous) = reusable {
            let mut entry = previous.clone();
            entry.selected = false;
            entry.status = manager
                .as_ref()
                .map_or_else(|| "Unknown".to_string(), |manager| manager.state(&name));
            out.push(entry);
            continue;
        }
        if let Some(entry) = service_entry(&child, &name, &path, running, false, manager.as_ref()) {
            out.push(entry);
        }
    }
}

/// True when a task path belongs to Windows itself (`\Microsoft\...`).
/// Such tasks are listed but never removed from Pergo.
pub fn is_system_task_path(path: &str) -> bool {
    path.to_ascii_lowercase().starts_with("\\microsoft\\")
}

/// True when the entry is a Windows-provided scheduled task.
pub fn is_system_task(entry: &AutorunEntry) -> bool {
    entry.kind == AutorunKind::ScheduledTask && is_system_task_path(&entry.task_path)
}

/// Short label for one Task Scheduler trigger type code.
fn trigger_type_label(code: i32) -> &'static str {
    match code {
        1 => "Boot",
        2 => "Logon",
        3 => "Time",
        4 => "Daily",
        5 => "Weekly",
        6 => "Monthly",
        _ => "Trigger",
    }
}

/// One-line trigger summary from `(type code, start boundary)` pairs,
/// for example `Daily 2026-01-01; Logon`. Pure.
fn format_triggers(triggers: &[(i32, String)]) -> String {
    triggers
        .iter()
        .map(|(code, start)| {
            let label = trigger_type_label(*code);
            let day = start.split('T').next().unwrap_or("");
            if day.is_empty() {
                label.to_string()
            } else {
                format!("{label} {day}")
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Label for an OLE `DATE` (days since 1899-12-30), empty when unset.
fn ole_date_label(date: f64) -> String {
    if !date.is_finite() || date <= 0.0 {
        return String::new();
    }
    let unix = ((date - 25569.0) * 86400.0) as i64;
    if unix <= 0 {
        return String::new();
    }
    util::timestamp_label(unix as u64)
}

/// Raw scheduled-task data from COM enumeration, before mapping to
/// `AutorunEntry` rows.
struct TaskInfo {
    path: String,
    name: String,
    folder: String,
    state: String,
    enabled: bool,
    account: String,
    description: String,
    command: String,
    trigger: String,
    next_run: String,
}

fn task_entry(task: TaskInfo) -> AutorunEntry {
    let exe = command_exe(&task.command);
    let (_, publisher) = version_info(&exe);
    let status = if task.enabled {
        task.state.clone()
    } else {
        "Disabled".to_string()
    };
    AutorunEntry {
        id: format!("task|{}", task.path),
        name: task.name,
        command: task.command,
        location: task.folder,
        kind: AutorunKind::ScheduledTask,
        user: if is_system_task_path(&task.path) {
            "All users".to_string()
        } else {
            "Current user".to_string()
        },
        description: task.description,
        publisher,
        status,
        account: task.account,
        root: None,
        key_path: String::new(),
        value_name: String::new(),
        view: View::Bit64,
        service_name: String::new(),
        start: None,
        enabled: task.enabled,
        trigger: task.trigger,
        next_run: task.next_run,
        task_path: task.path,
        selected: false,
    }
}

fn scan_tasks(out: &mut Vec<AutorunEntry>) {
    for task in enumerate_tasks() {
        out.push(task_entry(task));
    }
}

fn task_status_label(code: i32) -> &'static str {
    // _TASK_STATE codes: 0 unknown, 1 disabled, 2 running, 3 queued,
    // 4 ready, 5 hidden.
    match code {
        1 => "Disabled",
        2 => "Running",
        3 => "Queued",
        4 => "Ready",
        5 => "Hidden",
        _ => "Unknown",
    }
}

fn task_xml_hash(task: &windows::Win32::System::TaskScheduler::IRegisteredTask) -> Option<u64> {
    let xml = {
        #[allow(unsafe_code)]
        unsafe {
            task.Xml()
        }
    }
    .ok()?;
    Some(util::fnv1a64(xml.to_string().as_bytes()))
}

fn scan_tasks_smart(
    cached: Option<&AutorunCache>,
    out: &mut Vec<AutorunEntry>,
    stamps: &mut BTreeMap<String, u64>,
) {
    let cached_entries: HashMap<&str, &AutorunEntry> = cached.map_or_default(|cache| {
        cache
            .entries
            .iter()
            .filter(|entry| entry.kind == AutorunKind::ScheduledTask)
            .map(|entry| (entry.task_path.as_str(), entry))
            .collect()
    });
    for_each_registered_task(|task| {
        let Some(path) = {
            #[allow(unsafe_code)]
            unsafe {
                task.Path()
            }
        }
        .ok()
        .map(|value| value.to_string()) else {
            return;
        };
        let hash = task_xml_hash(task);
        let reusable = if stamp_matches(
            hash,
            cached.and_then(|cache| cache.task_stamps.get(&path).copied()),
        ) {
            cached_entries.get(path.as_str()).copied()
        } else {
            None
        };
        if let Some(previous) = reusable {
            let mut entry = previous.clone();
            entry.selected = false;
            let enabled = {
                #[allow(unsafe_code)]
                unsafe {
                    task.Enabled()
                }
            }
            .map_or(true, |value| value.0 != 0);
            let state_code = {
                #[allow(unsafe_code)]
                unsafe {
                    task.State()
                }
            }
            .map_or(-1, |state| state.0);
            entry.enabled = enabled;
            entry.status = if enabled {
                task_status_label(state_code).to_string()
            } else {
                "Disabled".to_string()
            };
            entry.next_run = {
                #[allow(unsafe_code)]
                unsafe {
                    task.NextRunTime()
                }
            }
            .map_or_else(|_| String::new(), ole_date_label);
            if let Some(hash) = hash {
                stamps.insert(path, hash);
            }
            out.push(entry);
            return;
        }
        if let Some(info) = task_info(task) {
            let path = info.path.clone();
            out.push(task_entry(info));
            if let Some(hash) = hash {
                stamps.insert(path, hash);
            }
        }
    });
}

/// Enumerate every scheduled task (including hidden ones) through COM.
/// Enumeration is best-effort: any COM failure yields an empty list and
/// the rest of the autorun scan still applies. Mutations go through
/// `schtasks.exe` instead, which keeps this unsafe surface read-only.
/// Read an out-param `BSTR` from a COM getter. Empty on any failure.
fn com_bstr(call: impl FnOnce(*mut windows::core::BSTR) -> windows::core::Result<()>) -> String {
    let mut out = windows::core::BSTR::default();
    let result = call(&raw mut out);
    if result.is_ok() {
        out.to_string()
    } else {
        String::new()
    }
}

/// Read an out-param count from a COM collection. Zero on any failure.
fn com_count(call: impl FnOnce(*mut i32) -> windows::core::Result<()>) -> i32 {
    let mut count = 0i32;
    let result = call(&raw mut count);
    if result.is_ok() { count } else { 0 }
}

fn for_each_registered_task(
    mut visit: impl FnMut(&windows::Win32::System::TaskScheduler::IRegisteredTask),
) {
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::System::TaskScheduler::TaskScheduler;
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::IUnknown;

    // This scan runs on a dedicated worker thread, so initializing its
    // apartment here cannot disturb the UI thread's.
    let hr = {
        #[allow(unsafe_code)]
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
        }
    };
    let owns_apartment = hr.is_ok();
    let result = (|| -> Result<(), String> {
        let service: windows::Win32::System::TaskScheduler::ITaskService = {
            #[allow(unsafe_code)]
            unsafe {
                CoCreateInstance(&TaskScheduler, None::<&IUnknown>, CLSCTX_INPROC_SERVER)
            }
        }
        .map_err(|e| e.to_string())?;
        let empty = VARIANT::default();
        {
            #[allow(unsafe_code)]
            unsafe {
                service.Connect(&empty, &empty, &empty, &empty)
            }
        }
        .map_err(|e| e.to_string())?;
        let root = {
            #[allow(unsafe_code)]
            unsafe {
                service.GetFolder(&windows::core::BSTR::from("\\"))
            }
        }
        .map_err(|e| e.to_string())?;
        walk_task_folder(&root, &mut visit);
        Ok(())
    })();
    if owns_apartment {
        #[allow(unsafe_code)]
        unsafe {
            CoUninitialize();
        }
    }
    let _ = result;
}

fn enumerate_tasks() -> Vec<TaskInfo> {
    let mut out = Vec::new();
    for_each_registered_task(|task| {
        if let Some(info) = task_info(task) {
            out.push(info);
        }
    });
    out
}

fn walk_task_folder(
    folder: &windows::Win32::System::TaskScheduler::ITaskFolder,
    visit: &mut impl FnMut(&windows::Win32::System::TaskScheduler::IRegisteredTask),
) {
    use windows::Win32::System::Variant::VARIANT;
    // TASK_ENUM_HIDDEN (1): include hidden tasks in the enumeration.
    let tasks = {
        #[allow(unsafe_code)]
        unsafe {
            folder.GetTasks(1)
        }
    };
    if let Ok(tasks) = tasks {
        let count = {
            #[allow(unsafe_code)]
            unsafe {
                tasks.Count()
            }
        }
        .unwrap_or(0);
        for index in 1..=count {
            let task = {
                #[allow(unsafe_code)]
                unsafe {
                    tasks.get_Item(&VARIANT::from(index))
                }
            };
            if let Ok(task) = task {
                visit(&task);
            }
        }
    }
    // Hidden folders need the enum-hidden flag; fall back to plain
    // enumeration when the service rejects it.
    let folders = {
        #[allow(unsafe_code)]
        unsafe {
            folder.GetFolders(1)
        }
    }
    .or_else(|_| {
        #[allow(unsafe_code)]
        unsafe {
            folder.GetFolders(0)
        }
    });
    if let Ok(folders) = folders {
        let count = {
            #[allow(unsafe_code)]
            unsafe {
                folders.Count()
            }
        }
        .unwrap_or(0);
        for index in 1..=count {
            let sub = {
                #[allow(unsafe_code)]
                unsafe {
                    folders.get_Item(&VARIANT::from(index))
                }
            };
            if let Ok(sub) = sub {
                walk_task_folder(&sub, visit);
            }
        }
    }
}

fn task_info(task: &windows::Win32::System::TaskScheduler::IRegisteredTask) -> Option<TaskInfo> {
    use windows::Win32::System::TaskScheduler::{IExecAction, TASK_TRIGGER_TYPE2};
    use windows::core::Interface;

    let path = {
        #[allow(unsafe_code)]
        unsafe {
            task.Path()
        }
    }
    .ok()?
    .to_string();
    let name = {
        #[allow(unsafe_code)]
        unsafe {
            task.Name()
        }
    }
    .ok()
    .map(|s| s.to_string())
    .filter(|s| !s.trim().is_empty())
    .unwrap_or_else(|| {
        path.rsplit('\\')
            .next()
            .unwrap_or(path.as_str())
            .to_string()
    });
    let folder = match path.rfind('\\') {
        Some(0) | None => "\\".to_string(),
        Some(pos) => path[..pos].to_string(),
    };
    let state_code = {
        #[allow(unsafe_code)]
        unsafe {
            task.State()
        }
    }
    .map_or(-1, |s| s.0);
    let state = task_status_label(state_code).to_string();
    let next_run = {
        #[allow(unsafe_code)]
        unsafe {
            task.NextRunTime()
        }
    }
    .map_or_else(|_| String::new(), ole_date_label);
    let enabled = {
        #[allow(unsafe_code)]
        unsafe {
            task.Enabled()
        }
    }
    .map_or(true, |v| v.0 != 0);
    let definition = {
        #[allow(unsafe_code)]
        unsafe {
            task.Definition()
        }
    }
    .ok();
    let account = definition
        .as_ref()
        .and_then(|d| {
            #[allow(unsafe_code)]
            unsafe { d.Principal() }.ok()
        })
        .map_or_default(|principal| {
            com_bstr(|out| {
                #[allow(unsafe_code)]
                unsafe {
                    principal.UserId(out)
                }
            })
        });
    let description = definition
        .as_ref()
        .and_then(|d| {
            #[allow(unsafe_code)]
            unsafe { d.RegistrationInfo() }.ok()
        })
        .map_or_default(|info| {
            com_bstr(|out| {
                #[allow(unsafe_code)]
                unsafe {
                    info.Description(out)
                }
            })
        });
    let trigger = definition
        .as_ref()
        .and_then(|d| {
            #[allow(unsafe_code)]
            unsafe { d.Triggers() }.ok()
        })
        .map_or_default(|triggers| {
            let count = com_count(|out| {
                #[allow(unsafe_code)]
                unsafe {
                    triggers.Count(out)
                }
            });
            let mut list = Vec::new();
            for index in 1..=count {
                let trigger = {
                    #[allow(unsafe_code)]
                    unsafe {
                        triggers.get_Item(index)
                    }
                };
                if let Ok(trigger) = trigger {
                    let mut kind = TASK_TRIGGER_TYPE2::default();
                    let kind_result = {
                        #[allow(unsafe_code)]
                        unsafe {
                            trigger.Type(&raw mut kind)
                        }
                    };
                    let code = if kind_result.is_ok() { kind.0 } else { -1 };
                    let start = com_bstr(|out| {
                        #[allow(unsafe_code)]
                        unsafe {
                            trigger.StartBoundary(out)
                        }
                    });
                    list.push((code, start));
                }
            }
            format_triggers(&list)
        });
    let command = definition
        .as_ref()
        .and_then(|d| {
            #[allow(unsafe_code)]
            unsafe { d.Actions() }.ok()
        })
        .map_or_default(|actions| {
            let count = com_count(|out| {
                #[allow(unsafe_code)]
                unsafe {
                    actions.Count(out)
                }
            });
            let mut parts = Vec::new();
            for index in 1..=count {
                let action = {
                    #[allow(unsafe_code)]
                    unsafe {
                        actions.get_Item(index)
                    }
                };
                if let Ok(action) = action
                    && let Ok(exec) = action.cast::<IExecAction>()
                {
                    let exe = com_bstr(|out| {
                        #[allow(unsafe_code)]
                        unsafe {
                            exec.Path(out)
                        }
                    });
                    let args = com_bstr(|out| {
                        #[allow(unsafe_code)]
                        unsafe {
                            exec.Arguments(out)
                        }
                    });
                    let joined = format!("{exe} {args}").trim().to_string();
                    if !joined.is_empty() {
                        parts.push(joined);
                    }
                }
            }
            parts.join("; ")
        });
    Some(TaskInfo {
        path,
        name,
        folder,
        state,
        enabled,
        account,
        description,
        command,
        trigger,
        next_run,
    })
}

/// Decode console output that may be UTF-16LE: `schtasks /XML` writes
/// UTF-16LE (with a BOM when redirected), everything else here is UTF-8.
/// Pure.
fn decode_console_text(bytes: &[u8]) -> String {
    let le_bom = bytes.starts_with(&[0xFF, 0xFE]);
    let looks_utf16 = bytes.len() >= 2 && bytes[0] != 0 && bytes[1] == 0;
    if le_bom || looks_utf16 {
        let body = if le_bom { &bytes[2..] } else { bytes };
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

/// XML of one scheduled task, exported by `schtasks` for backup.
fn task_xml(task_path: &str) -> Result<String, String> {
    let output = util::hidden_command("schtasks.exe")
        .args(["/Query", "/TN", task_path, "/XML"])
        .output()
        .map_err(|e| format!("could not start schtasks: {e}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if detail.is_empty() {
            format!(
                "schtasks failed with exit code {}",
                output.status.code().unwrap_or(-1)
            )
        } else {
            detail
        });
    }
    Ok(decode_console_text(&output.stdout))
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
        AutorunKind::ScheduledTask => {
            out(format!("Running task: {}", entry.task_path));
            util::run_hidden("schtasks.exe", &["/Run", "/TN", &entry.task_path])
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
        AutorunKind::ScheduledTask => {
            if is_system_task(entry) {
                return Err(
                    "Windows-provided scheduled tasks cannot be removed from Pergo.".to_string(),
                );
            }
            if backup_enabled {
                let xml = task_xml(&entry.task_path)?;
                let backup =
                    backup::create_text_backup(&entry.name, &entry.task_path, "xml", &xml)?;
                out(format!("Backup: {}", backup.file));
            }
            out(format!("Deleting task: {}", entry.task_path));
            util::run_hidden("schtasks.exe", &["/Delete", "/TN", &entry.task_path, "/F"])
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

/// Enable or disable a scheduled task.
pub fn set_task_enabled(
    entry: &AutorunEntry,
    enabled: bool,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    if entry.kind != AutorunKind::ScheduledTask {
        return Err("Only scheduled tasks can be enabled or disabled.".to_string());
    }
    let flag = if enabled { "/Enable" } else { "/Disable" };
    out(format!("Setting task {} to {flag}", entry.task_path));
    util::run_hidden("schtasks.exe", &["/Change", "/TN", &entry.task_path, flag])?;
    out(format!("Task {} updated.", entry.task_path));
    Ok(())
}

/// Open the folder that contains the entry's executable.
pub fn open_entry_folder(entry: &AutorunEntry) -> Result<(), String> {
    let file = match entry.kind {
        AutorunKind::StartupFile => entry.command.clone(),
        AutorunKind::Run
        | AutorunKind::RunOnce
        | AutorunKind::Service
        | AutorunKind::ScheduledTask => command_exe(&entry.command),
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

    #[test]
    fn change_stamps_reuse_only_when_both_exist_and_match() {
        assert!(stamp_matches(Some(7), Some(7)));
        assert!(!stamp_matches(Some(7), Some(8)));
        assert!(!stamp_matches(None, Some(7)));
        assert!(!stamp_matches(Some(7), None));
        assert!(!stamp_matches(None, None));
    }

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
            enabled: true,
            trigger: String::new(),
            next_run: String::new(),
            task_path: String::new(),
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
    fn system_task_paths_are_recognised() {
        assert!(is_system_task_path(
            "\\Microsoft\\Windows\\UpdateOrchestrator\\Schedule Scan"
        ));
        assert!(is_system_task_path(
            "\\MICROSOFT\\Windows\\Defrag\\ScheduledDefrag"
        ));
        assert!(!is_system_task_path("\\GoogleUpdateTaskMachineUA"));
        assert!(!is_system_task_path("\\MicrosoftEdgeUpdateTaskMachineUA"));
    }

    #[test]
    fn formats_task_triggers_and_ole_dates() {
        let triggers = vec![
            (4, "2026-01-01T08:00:00".to_string()),
            (2, String::new()),
            (99, "2026-02-01T00:00:00".to_string()),
        ];
        assert_eq!(
            format_triggers(&triggers),
            "Daily 2026-01-01; Logon; Trigger 2026-02-01"
        );
        assert_eq!(format_triggers(&[]), "");
        // OLE DATE for 2026-01-01 (25569 days from 1899-12-30 to epoch).
        assert_eq!(ole_date_label(46023.0), "2026-01-01 00:00");
        assert_eq!(ole_date_label(0.0), "");
    }

    #[test]
    fn console_text_decodes_utf16_and_utf8() {
        let mut utf16: Vec<u8> = vec![0xFF, 0xFE];
        for unit in "<?xml?>".encode_utf16() {
            utf16.extend(unit.to_le_bytes());
        }
        assert_eq!(decode_console_text(&utf16), "<?xml?>");
        assert_eq!(decode_console_text(b"plain text"), "plain text");
        assert_eq!(decode_console_text(&[]), "");
    }

    fn entry(id: &str, kind: AutorunKind, name: &str, command: &str) -> AutorunEntry {
        AutorunEntry {
            id: id.to_string(),
            name: name.to_string(),
            command: command.to_string(),
            location: "loc".to_string(),
            kind,
            user: "Current user".to_string(),
            description: String::new(),
            publisher: String::new(),
            status: "Ready".to_string(),
            account: String::new(),
            root: None,
            key_path: String::new(),
            value_name: String::new(),
            view: View::Bit64,
            service_name: String::new(),
            start: None,
            enabled: true,
            trigger: String::new(),
            next_run: String::new(),
            task_path: String::new(),
            selected: false,
        }
    }

    #[test]
    fn diff_reports_added_removed_and_changed_only() {
        let before = vec![
            entry("svc|a", AutorunKind::Service, "A", "C:\\a.exe"),
            entry("svc|b", AutorunKind::Service, "B", "C:\\b.exe"),
            entry("svc|c", AutorunKind::Service, "C", "C:\\c.exe"),
        ];
        let mut changed = entry("svc|b", AutorunKind::Service, "B", "C:\\b2.exe");
        changed.status = "Running".to_string(); // status-only would be ignored
        let mut status_only = entry("svc|c", AutorunKind::Service, "C", "C:\\c.exe");
        status_only.status = "Stopped".to_string();
        let after = vec![
            entry("svc|d", AutorunKind::Service, "D", "C:\\d.exe"),
            changed,
            status_only,
        ];
        let lines = diff_snapshots(&before, &after);
        assert_eq!(lines.len(), 3, "lines: {lines:?}");
        assert!(lines.iter().any(|l| l.contains("+ Service \"D\"")));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("~ Service \"B\" changed (command)"))
        );
        assert!(lines.iter().any(|l| l.contains("- Service \"A\"")));
        assert!(!lines.iter().any(|l| l.contains("\"C\"")));
    }

    #[test]
    fn diff_caps_at_fifty_lines() {
        let before: Vec<AutorunEntry> = Vec::new();
        let after: Vec<AutorunEntry> = (0..60)
            .map(|i| {
                entry(
                    &format!("svc|{i}"),
                    AutorunKind::Service,
                    &format!("S{i}"),
                    "x",
                )
            })
            .collect();
        let lines = diff_snapshots(&before, &after);
        assert_eq!(lines.len(), 51);
        assert!(lines[50].contains("and 10 more"));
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
