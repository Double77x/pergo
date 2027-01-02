//! Native Windows file dialogs used by the GUI.

#[allow(clippy::wildcard_imports)]
use gpui_kit::*;
use std::path::PathBuf;

/// Native window handle of the GPUI window.
#[cfg(windows)]
pub fn window_hwnd(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    HasWindowHandle::window_handle(window)
        .ok()
        .and_then(|handle| match handle.as_raw() {
            RawWindowHandle::Win32(win) => Some(win.hwnd.get()),
            _ => None,
        })
}

#[cfg(not(windows))]
pub fn window_hwnd(_window: &Window) -> Option<isize> {
    None
}

/// Native Save dialog for the log file. Returns `None` when cancelled.
#[cfg(windows)]
pub fn save_log_dialog(hwnd: isize) -> Option<PathBuf> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    use windows::core::{PCWSTR, PWSTR};

    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let mut file = vec![0u16; 1024];
    let default_name: Vec<u16> = "pergo-log.log\0".encode_utf16().collect();
    file[..default_name.len()].copy_from_slice(&default_name);
    let filter: Vec<u16> =
        "Log files (*.log)\0*.log\0Text files (*.txt)\0*.txt\0All files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
    let title: Vec<u16> = "Save log\0".encode_utf16().collect();
    let def_ext: Vec<u16> = "log\0".encode_utf16().collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST,
        lpstrDefExt: PCWSTR(def_ext.as_ptr()),
        ..Default::default()
    };
    #[allow(unsafe_code)]
    let ok = unsafe { GetSaveFileNameW(&raw mut ofn).as_bool() };
    if !ok {
        return None;
    }
    path_from_buffer(&file)
}

#[cfg(not(windows))]
pub fn save_log_dialog(_hwnd: isize) -> Option<PathBuf> {
    None
}

/// Native Open dialog for a theme file. Returns `None` when cancelled.
#[cfg(windows)]
pub fn open_theme_dialog(hwnd: isize) -> Option<PathBuf> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    use windows::core::{PCWSTR, PWSTR};

    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let mut file = vec![0u16; 1024];
    let filter: Vec<u16> =
        "Theme files (*.json;*.jsonc)\0*.json;*.jsonc\0JSON files (*.json)\0*.json\0All files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
    let title: Vec<u16> = "Import theme file\0".encode_utf16().collect();
    let def_ext: Vec<u16> = "json\0".encode_utf16().collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST,
        lpstrDefExt: PCWSTR(def_ext.as_ptr()),
        ..Default::default()
    };
    #[allow(unsafe_code)]
    let ok = unsafe { GetOpenFileNameW(&raw mut ofn).as_bool() };
    if !ok {
        return None;
    }
    path_from_buffer(&file)
}

#[cfg(not(windows))]
pub fn open_theme_dialog(_hwnd: isize) -> Option<PathBuf> {
    None
}

/// Native Save dialog for a package bundle file. Returns `None` when
/// cancelled.
#[cfg(windows)]
pub fn save_bundle_dialog(hwnd: isize) -> Option<PathBuf> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    use windows::core::{PCWSTR, PWSTR};

    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let mut file = vec![0u16; 1024];
    let default_name: Vec<u16> = "pergo-bundle.json\0".encode_utf16().collect();
    file[..default_name.len()].copy_from_slice(&default_name);
    let filter: Vec<u16> = "Bundle files (*.json)\0*.json\0All files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "Export bundle\0".encode_utf16().collect();
    let def_ext: Vec<u16> = "json\0".encode_utf16().collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST,
        lpstrDefExt: PCWSTR(def_ext.as_ptr()),
        ..Default::default()
    };
    #[allow(unsafe_code)]
    let ok = unsafe { GetSaveFileNameW(&raw mut ofn).as_bool() };
    if !ok {
        return None;
    }
    path_from_buffer(&file)
}

#[cfg(not(windows))]
pub fn save_bundle_dialog(_hwnd: isize) -> Option<PathBuf> {
    None
}

/// Native Open dialog for a package bundle file. Returns `None` when
/// cancelled.
#[cfg(windows)]
pub fn open_bundle_dialog(hwnd: isize) -> Option<PathBuf> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    use windows::core::{PCWSTR, PWSTR};

    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let mut file = vec![0u16; 1024];
    let filter: Vec<u16> =
        "Bundle files (*.json)\0*.json\0JSON files (*.json)\0*.json\0All files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
    let title: Vec<u16> = "Import bundle\0".encode_utf16().collect();
    let def_ext: Vec<u16> = "json\0".encode_utf16().collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST,
        lpstrDefExt: PCWSTR(def_ext.as_ptr()),
        ..Default::default()
    };
    #[allow(unsafe_code)]
    let ok = unsafe { GetOpenFileNameW(&raw mut ofn).as_bool() };
    if !ok {
        return None;
    }
    path_from_buffer(&file)
}

#[cfg(not(windows))]
pub fn open_bundle_dialog(_hwnd: isize) -> Option<PathBuf> {
    None
}

#[cfg(windows)]
fn path_from_buffer(file: &[u16]) -> Option<PathBuf> {
    let len = file.iter().position(|&c| c == 0).unwrap_or(file.len());
    if len == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&file[..len])))
}

#[cfg(not(windows))]
fn path_from_buffer(_file: &[u16]) -> Option<PathBuf> {
    None
}

/// Native Open dialog for one or more files. Returns an empty list when
/// cancelled.
#[cfg(windows)]
pub fn open_files_dialog(hwnd: isize) -> Vec<PathBuf> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR,
        OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    use windows::core::{PCWSTR, PWSTR};

    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let mut file = vec![0u16; 32768];
    let filter: Vec<u16> = "All files (*.*)\0*.*\0\0".encode_utf16().collect();
    let title: Vec<u16> = "Select files\0".encode_utf16().collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        Flags: OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_ALLOWMULTISELECT,
        ..Default::default()
    };
    #[allow(unsafe_code)]
    let ok = unsafe { GetOpenFileNameW(&raw mut ofn).as_bool() };
    if !ok {
        return Vec::new();
    }
    parse_multiselect(&file)
}

#[cfg(not(windows))]
pub fn open_files_dialog(_hwnd: isize) -> Vec<PathBuf> {
    Vec::new()
}

fn parse_multiselect(file: &[u16]) -> Vec<PathBuf> {
    let mut parts: Vec<String> = Vec::new();
    let mut start = 0usize;
    while start < file.len() {
        let len = file[start..]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file.len() - start);
        if len == 0 {
            break;
        }
        parts.push(String::from_utf16_lossy(&file[start..start + len]));
        start += len + 1;
    }
    if parts.is_empty() {
        return Vec::new();
    }
    if parts.len() == 1 {
        return vec![PathBuf::from(&parts[0])];
    }
    let dir = PathBuf::from(&parts[0]);
    parts[1..].iter().map(|name| dir.join(name)).collect()
}

/// Native folder picker. Returns `None` when cancelled.
#[cfg(windows)]
pub fn open_folder_dialog(hwnd: isize) -> Option<PathBuf> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, SHBrowseForFolderW,
        SHGetPathFromIDListW,
    };
    use windows::core::{PCWSTR, PWSTR};

    #[allow(unsafe_code)]
    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let result = (|| {
        let hwnd = HWND(hwnd as *mut core::ffi::c_void);
        let mut display = [0u16; 260];
        let title: Vec<u16> = "Select folder\0".encode_utf16().collect();
        let bi = BROWSEINFOW {
            hwndOwner: hwnd,
            pszDisplayName: PWSTR(display.as_mut_ptr()),
            lpszTitle: PCWSTR(title.as_ptr()),
            ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
            lParam: LPARAM(0),
            ..Default::default()
        };
        let pidl = {
            #[allow(unsafe_code)]
            unsafe {
                SHBrowseForFolderW(&raw const bi)
            }
        };
        if pidl.is_null() {
            return None;
        }
        let mut buf = [0u16; 260];
        let ok = {
            #[allow(unsafe_code)]
            unsafe {
                SHGetPathFromIDListW(pidl, &mut buf).as_bool()
            }
        };
        #[allow(unsafe_code)]
        unsafe {
            CoTaskMemFree(Some(pidl.cast()));
        }
        if !ok {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if len == 0 {
            None
        } else {
            Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
        }
    })();
    if init.is_ok() {
        #[allow(unsafe_code)]
        unsafe {
            CoUninitialize();
        }
    }
    result
}

#[cfg(not(windows))]
pub fn open_folder_dialog(_hwnd: isize) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::parse_multiselect;

    #[test]
    fn parses_single_selected_file() {
        let mut buf: Vec<u16> = "C:\\Temp\\one.txt".encode_utf16().collect();
        buf.push(0);
        buf.push(0);
        assert_eq!(parse_multiselect(&buf).len(), 1);
    }

    #[test]
    fn parses_multiple_selected_files() {
        let mut buf: Vec<u16> = "C:\\Temp".encode_utf16().collect();
        buf.push(0);
        buf.extend("one.txt".encode_utf16());
        buf.push(0);
        buf.extend("two.txt".encode_utf16());
        buf.push(0);
        buf.push(0);
        let files = parse_multiselect(&buf);
        assert_eq!(files.len(), 2);
        assert!(files[0].ends_with("one.txt"));
        assert!(files[1].ends_with("two.txt"));
    }
}
