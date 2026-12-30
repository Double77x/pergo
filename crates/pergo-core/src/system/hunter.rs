//! Hunter Mode: find the program behind a visible window, end it, or open its
//! location.

use crate::base::model::{InstalledProgram, WindowInfo};
use crate::base::util;
use std::collections::HashSet;
use std::path::Path;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::BOOL;
use windows::core::PWSTR;

struct EnumCtx {
    items: Vec<WindowInfo>,
    seen_pids: HashSet<u32>,
}

/// List visible top-level windows with the path of their process.
pub fn list_windows() -> Vec<WindowInfo> {
    let mut ctx = EnumCtx {
        items: Vec::new(),
        seen_pids: HashSet::new(),
    };
    {
        #[allow(unsafe_code)]
        unsafe {
            let _ = EnumWindows(Some(enum_window), LPARAM((&raw mut ctx) as isize));
        }
    }
    ctx.items
        .sort_by(|a, b| util::cmp_ascii_lowercase(&a.title, &b.title));
    ctx.items
}

#[allow(unsafe_code)]
unsafe extern "system" fn enum_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    #[allow(unsafe_code)]
    unsafe {
        let ctx = &mut *(lparam.0 as *mut EnumCtx);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return BOOL(1);
        }
        let mut buf = vec![0u16; len as usize + 1];
        let count = GetWindowTextW(hwnd, &mut buf);
        if count <= 0 {
            return BOOL(1);
        }
        let title = String::from_utf16_lossy(&buf[..count as usize]);
        if title.trim().is_empty() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
        if pid == 0 || ctx.seen_pids.contains(&pid) {
            return BOOL(1);
        }
        let Some(exe) = process_path(pid) else {
            return BOOL(1);
        };
        if exe.is_empty() {
            return BOOL(1);
        }
        ctx.seen_pids.insert(pid);
        ctx.items.push(WindowInfo {
            title: title.trim().to_string(),
            pid,
            exe,
        });
    }
    BOOL(1)
}

fn process_path(pid: u32) -> Option<String> {
    let handle = {
        #[allow(unsafe_code)]
        unsafe {
            OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?
        }
    };
    let mut buf = vec![0u16; 1024];
    let mut size = buf.len() as u32;
    let ok = {
        #[allow(unsafe_code)]
        unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &raw mut size,
            )
            .is_ok()
        }
    };
    #[allow(unsafe_code)]
    unsafe {
        let _ = CloseHandle(handle);
    }
    ok.then(|| String::from_utf16_lossy(&buf[..size as usize]))
}

/// End the process that owns a Hunter window.
pub fn kill_process(pid: u32) -> Result<(), String> {
    let handle = {
        #[allow(unsafe_code)]
        unsafe {
            OpenProcess(PROCESS_TERMINATE, false, pid)
        }
    }
    .map_err(|e| format!("could not open the process: {}", e.message()))?;
    let result = {
        #[allow(unsafe_code)]
        unsafe {
            TerminateProcess(handle, 1)
        }
    };
    #[allow(unsafe_code)]
    unsafe {
        let _ = CloseHandle(handle);
    }
    result.map_err(|e| format!("could not end the process: {}", e.message()))
}

/// Reveal the executable of a Hunter window in Explorer.
pub fn open_window_location(exe: &str) -> Result<(), String> {
    util::reveal_file(Path::new(exe))
}

/// Find the installed program that owns an executable path.
pub fn matching_program(exe: &str, programs: &[InstalledProgram]) -> Option<usize> {
    let exe_lower = exe.to_ascii_lowercase();
    for (i, p) in programs.iter().enumerate() {
        let loc =
            util::expand_env(p.install_location.trim().trim_matches('"')).to_ascii_lowercase();
        let loc = loc.trim_end_matches('\\');
        if !loc.is_empty() && exe_lower.starts_with(loc) {
            return Some(i);
        }
    }
    let stem = Path::new(exe)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if stem.len() < 3 {
        return None;
    }
    programs
        .iter()
        .position(|p| p.name.to_ascii_lowercase().contains(&stem))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::registry::{Root, View};

    fn program(name: &str, location: &str) -> InstalledProgram {
        InstalledProgram {
            name: name.to_string(),
            publisher: String::new(),
            version: String::new(),
            install_date: String::new(),
            size_kb: 0,
            install_location: location.to_string(),
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            display_icon: String::new(),
            website: String::new(),
            comment: String::new(),
            installer: String::new(),
            store_app: false,
            package_full_name: String::new(),
            package_family_name: String::new(),
            registry_key: String::new(),
            key_path: String::new(),
            root: Root::Hklm,
            view: View::Bit64,
            scope: "All users",
            arch: "64-bit",
            system_component: false,
            windows_installer: false,
            selected: false,
        }
    }

    #[test]
    fn matches_by_install_folder() {
        let list = vec![program("Notepad", "C:\\Apps\\Notepad")];
        assert_eq!(
            matching_program("C:\\Apps\\Notepad\\notepad.exe", &list),
            Some(0)
        );
    }

    #[test]
    fn matches_by_name_stem() {
        let list = vec![program("Example Viewer", "")];
        assert_eq!(matching_program("C:\\Tools\\viewer.exe", &list), Some(0));
    }
}
