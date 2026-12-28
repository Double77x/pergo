//! Attach the CLI modes of the windowed executable to a console.
//!
//! The binary uses the Windows GUI subsystem so the desktop app never shows a
//! terminal window. `--list` and `--tui` need a console, so they attach to the
//! parent console and reconnect any missing standard handles.

#[cfg(windows)]
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_CHAR,
    FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType, OPEN_EXISTING,
};
#[cfg(windows)]
use windows::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AllocConsole, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE,
    STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};
#[cfg(windows)]
use windows::core::PCWSTR;

/// Attach to the parent console and reconnect missing standard handles.
#[cfg(windows)]
pub fn attach_parent() {
    let attached = {
        #[allow(unsafe_code)]
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS).is_ok()
        }
    };
    if !attached
        && ![STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
            .into_iter()
            .any(has_valid_handle)
    {
        #[allow(unsafe_code)]
        unsafe {
            let _ = AllocConsole();
        }
    }
    reconnect(STD_OUTPUT_HANDLE, "CONOUT$", GENERIC_WRITE.0);
    reconnect(STD_ERROR_HANDLE, "CONOUT$", GENERIC_WRITE.0);
    reconnect(STD_INPUT_HANDLE, "CONIN$", GENERIC_READ.0 | GENERIC_WRITE.0);
}

#[cfg(windows)]
fn has_valid_handle(std: STD_HANDLE) -> bool {
    #[allow(unsafe_code)]
    unsafe {
        GetStdHandle(std).is_ok_and(|handle| {
            let kind = GetFileType(handle);
            kind == FILE_TYPE_CHAR || kind == FILE_TYPE_DISK || kind == FILE_TYPE_PIPE
        })
    }
}

#[cfg(windows)]
fn reconnect(std: STD_HANDLE, name: &str, access: u32) {
    if has_valid_handle(std) {
        return;
    }
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let created = {
        #[allow(unsafe_code)]
        unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
    };
    if let Ok(handle) = created {
        #[allow(unsafe_code)]
        unsafe {
            let _ = SetStdHandle(std, handle);
        }
    }
}

#[cfg(not(windows))]
pub fn attach_parent() {}
