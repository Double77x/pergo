//! Small wrappers around the Windows registry APIs used by the app.

use crate::base::util::wide;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, FILETIME,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    KEY_WRITE, REG_DWORD, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ,
    REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteKeyExW, RegDeleteTreeW, RegDeleteValueW,
    RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegQueryValueExW,
    RegSetValueExW,
};
use windows::core::{PCWSTR, PWSTR};

/// Root registry hive used by the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Root {
    /// Current user hive.
    Hkcu,
    /// Local machine hive.
    Hklm,
}

impl Root {
    /// Win32 handle for this hive.
    pub fn hkey(self) -> HKEY {
        match self {
            Self::Hkcu => HKEY_CURRENT_USER,
            Self::Hklm => HKEY_LOCAL_MACHINE,
        }
    }

    /// Short name used in registry paths and `reg.exe` commands.
    pub fn short(self) -> &'static str {
        match self {
            Self::Hkcu => "HKCU",
            Self::Hklm => "HKLM",
        }
    }
}

/// Registry view for 32-bit and 64-bit keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum View {
    /// Native 64-bit view.
    Bit64,
    /// 32-bit view (`WOW6432Node`). Kept for callers that address 32-bit keys.
    #[allow(dead_code)]
    Bit32,
}

impl View {
    fn flag(self) -> REG_SAM_FLAGS {
        match self {
            Self::Bit64 => KEY_WOW64_64KEY,
            Self::Bit32 => KEY_WOW64_32KEY,
        }
    }
}

/// An open registry key that closes itself.
pub struct RegKey {
    handle: HKEY,
}

impl Drop for RegKey {
    fn drop(&mut self) {
        #[allow(unsafe_code)]
        unsafe {
            let _ = RegCloseKey(self.handle);
        }
    }
}

fn open_key(
    root: Root,
    path: &str,
    view: View,
    access: REG_SAM_FLAGS,
) -> Result<Option<RegKey>, u32> {
    let path = wide(path);
    let mut hkey = HKEY::default();
    let err = {
        #[allow(unsafe_code)]
        unsafe {
            RegOpenKeyExW(
                root.hkey(),
                PCWSTR(path.as_ptr()),
                None,
                access | view.flag(),
                &raw mut hkey,
            )
        }
    };
    if err == ERROR_SUCCESS {
        Ok(Some(RegKey { handle: hkey }))
    } else if err == ERROR_FILE_NOT_FOUND {
        Ok(None)
    } else {
        Err(err.0)
    }
}

/// Open a key for reading. Returns `None` when it does not exist.
pub fn open(root: Root, path: &str, view: View) -> Option<RegKey> {
    open_key(root, path, view, KEY_READ).ok().flatten()
}

/// Last write time of a key as 100ns ticks since 1601, or `None` on failure.
/// Cheap change stamp: any value write updates the key's last write time.
pub fn last_write_time(key: &RegKey) -> Option<u64> {
    let mut file_time = FILETIME::default();
    let err = {
        #[allow(unsafe_code)]
        unsafe {
            RegQueryInfoKeyW(
                key.handle,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                Some(&raw mut file_time),
            )
        }
    };
    if err != ERROR_SUCCESS {
        return None;
    }
    Some((u64::from(file_time.dwHighDateTime) << 32) | u64::from(file_time.dwLowDateTime))
}

/// True when a registry key exists. Missing keys return `Ok(false)`.
pub fn key_exists(root: Root, path: &str, view: View) -> Result<bool, String> {
    open_key(root, path, view, KEY_READ)
        .map(|key| key.is_some())
        .map_err(|code| registry_error("Could not open the registry key", code))
}

/// True when a registry value exists. A missing key or value returns `Ok(false)`.
pub fn value_exists(root: Root, path: &str, name: &str, view: View) -> Result<bool, String> {
    let key = match open_key(root, path, view, KEY_READ) {
        Ok(Some(key)) => key,
        Ok(None) => return Ok(false),
        Err(code) => return Err(registry_error("Could not open the registry key", code)),
    };
    let name_w = wide(name);
    let err = {
        #[allow(unsafe_code)]
        unsafe {
            RegQueryValueExW(key.handle, PCWSTR(name_w.as_ptr()), None, None, None, None)
        }
    };
    if err == ERROR_SUCCESS {
        Ok(true)
    } else if err == ERROR_FILE_NOT_FOUND {
        Ok(false)
    } else {
        Err(registry_error("Could not read the registry value", err.0))
    }
}

fn registry_error(action: &str, code: u32) -> String {
    if code == ERROR_ACCESS_DENIED.0 {
        format!(
            "{action}: access was denied (error {code}). Run as administrator. Some system keys also need ownership."
        )
    } else if code == ERROR_FILE_NOT_FOUND.0 {
        format!("{action}: the item no longer exists (error {code}).")
    } else {
        format!("{action} (error {code}).")
    }
}

fn query_raw(key: &RegKey, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
    let name_w = wide(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut len = 0u32;
    let err = {
        #[allow(unsafe_code)]
        unsafe {
            RegQueryValueExW(
                key.handle,
                PCWSTR(name_w.as_ptr()),
                None,
                Some(&raw mut ty),
                None,
                Some(&raw mut len),
            )
        }
    };
    if err != ERROR_SUCCESS {
        return None;
    }
    let mut data = vec![0u8; len as usize + 2];
    let mut got = data.len() as u32;
    let err = {
        #[allow(unsafe_code)]
        unsafe {
            RegQueryValueExW(
                key.handle,
                PCWSTR(name_w.as_ptr()),
                None,
                Some(&raw mut ty),
                Some(data.as_mut_ptr()),
                Some(&raw mut got),
            )
        }
    };
    if err != ERROR_SUCCESS {
        return None;
    }
    data.truncate(got as usize);
    Some((ty, data))
}

fn utf16_string(data: &[u8]) -> String {
    let units: Vec<u16> = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Read a string value. Returns `None` when missing or not a string.
pub fn get_string(key: &RegKey, name: &str) -> Option<String> {
    get_string_typed(key, name).map(|(text, _)| text)
}

/// Read a string value with its registry type code (`REG_SZ` = 1,
/// `REG_EXPAND_SZ` = 2), so a rewrite can preserve the original type.
/// PATH values are `REG_EXPAND_SZ`; rewriting them as `REG_SZ` would
/// break `%VAR%` expansion.
pub fn get_string_typed(key: &RegKey, name: &str) -> Option<(String, u32)> {
    let (ty, data) = query_raw(key, name)?;
    if ty != REG_SZ && ty != REG_EXPAND_SZ {
        return None;
    }
    Some((utf16_string(&data), ty.0))
}

/// Write a string value, creating the key when it does not exist.
pub fn set_string(
    root: Root,
    path: &str,
    name: &str,
    value: &str,
    view: View,
) -> Result<(), String> {
    set_string_typed(root, path, name, value, view, REG_SZ.0)
}

/// Write a string value with an explicit registry type code (see
/// [`get_string_typed`]), creating the key when it does not exist.
pub fn set_string_typed(
    root: Root,
    path: &str,
    name: &str,
    value: &str,
    view: View,
    value_type: u32,
) -> Result<(), String> {
    let path_w = wide(path);
    let mut hkey = HKEY::default();
    let err = {
        #[allow(unsafe_code)]
        unsafe {
            RegCreateKeyExW(
                root.hkey(),
                PCWSTR(path_w.as_ptr()),
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE | view.flag(),
                None,
                &raw mut hkey,
                None,
            )
        }
    };
    if err != ERROR_SUCCESS {
        return Err(registry_error("Could not create the registry key", err.0));
    }
    let key = RegKey { handle: hkey };
    let name_w = wide(name);
    let value_w = wide(value);
    let value_bytes: Vec<u8> = value_w.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let err = {
        #[allow(unsafe_code)]
        unsafe {
            RegSetValueExW(
                key.handle,
                PCWSTR(name_w.as_ptr()),
                None,
                REG_VALUE_TYPE(value_type),
                Some(value_bytes.as_slice()),
            )
        }
    };
    if err == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(registry_error("Could not write the registry value", err.0))
    }
}

/// Tell running applications that environment variables changed
/// (`WM_SETTINGCHANGE` with lParam `Environment`), so PATH edits apply
/// without a restart.
pub fn broadcast_environment_change() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    let env = wide("Environment");
    let mut result = usize::default();
    #[allow(unsafe_code)]
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(env.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            5000,
            Some(&raw mut result),
        );
    }
}

/// Read a DWORD value.
pub fn get_dword(key: &RegKey, name: &str) -> Option<u32> {
    let (ty, data) = query_raw(key, name)?;
    if ty != REG_DWORD || data.len() < 4 {
        return None;
    }
    Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
}

/// Names of the subkeys of a key.
pub fn subkeys(key: &RegKey) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0u32;
    loop {
        let mut buf = vec![0u16; 256];
        let mut len = buf.len() as u32;
        let err = {
            #[allow(unsafe_code)]
            unsafe {
                RegEnumKeyExW(
                    key.handle,
                    index,
                    Some(PWSTR(buf.as_mut_ptr())),
                    &raw mut len,
                    None,
                    None,
                    None,
                    None,
                )
            }
        };
        if err == ERROR_NO_MORE_ITEMS || err != ERROR_SUCCESS {
            break;
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
        index += 1;
    }
    out
}

/// String values of a key as `(name, data)` pairs.
pub fn values(key: &RegKey) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut index = 0u32;
    loop {
        let mut name_buf = vec![0u16; 512];
        let mut name_len = name_buf.len() as u32;
        let mut ty = 0u32;
        let mut data_len = 0u32;
        let err = {
            #[allow(unsafe_code)]
            unsafe {
                RegEnumValueW(
                    key.handle,
                    index,
                    Some(PWSTR(name_buf.as_mut_ptr())),
                    &raw mut name_len,
                    None,
                    Some(&raw mut ty),
                    None,
                    Some(&raw mut data_len),
                )
            }
        };
        if err == ERROR_NO_MORE_ITEMS || err != ERROR_SUCCESS {
            break;
        }
        let current = index;
        index += 1;
        if ty != REG_SZ.0 && ty != REG_EXPAND_SZ.0 {
            continue;
        }
        let mut data = vec![0u8; data_len as usize + 2];
        let mut got = data.len() as u32;
        let mut name_len_again = name_buf.len() as u32;
        let err = {
            #[allow(unsafe_code)]
            unsafe {
                RegEnumValueW(
                    key.handle,
                    current,
                    Some(PWSTR(name_buf.as_mut_ptr())),
                    &raw mut name_len_again,
                    None,
                    Some(&raw mut ty),
                    Some(data.as_mut_ptr()),
                    Some(&raw mut got),
                )
            }
        };
        if err != ERROR_SUCCESS {
            continue;
        }
        data.truncate(got as usize);
        let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
        out.push((name, utf16_string(&data)));
    }
    out
}

/// Delete a key and all of its subkeys. A key that is already gone is success.
pub fn delete_key(root: Root, path: &str, view: View) -> Result<(), String> {
    if !key_exists(root, path, view)? {
        return Ok(());
    }
    let path_w = wide(path);
    let hk = root.hkey();
    let tree_result = {
        #[allow(unsafe_code)]
        unsafe {
            RegDeleteTreeW(hk, PCWSTR(path_w.as_ptr()))
        }
    };
    if tree_result == ERROR_SUCCESS || tree_result == ERROR_FILE_NOT_FOUND {
        let key_result = {
            #[allow(unsafe_code)]
            unsafe {
                RegDeleteKeyExW(hk, PCWSTR(path_w.as_ptr()), view.flag().0, None)
            }
        };
        if key_result == ERROR_SUCCESS || key_result == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        return Err(registry_error(
            "Could not delete the registry key",
            key_result.0,
        ));
    }
    if !key_exists(root, path, view)? {
        return Ok(());
    }
    Err(registry_error(
        "Could not delete the registry key's subkeys",
        tree_result.0,
    ))
}

/// Delete one value from a key. A missing key or value is success.
pub fn delete_value(root: Root, path: &str, name: &str, view: View) -> Result<(), String> {
    let key = match open_key(root, path, view, KEY_WRITE) {
        Ok(Some(key)) => key,
        Ok(None) => return Ok(()),
        Err(code) => return Err(registry_error("Could not open the registry key", code)),
    };
    let name_w = wide(name);
    let err = {
        #[allow(unsafe_code)]
        unsafe {
            RegDeleteValueW(key.handle, PCWSTR(name_w.as_ptr()))
        }
    };
    if err == ERROR_SUCCESS || err == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(registry_error("Could not remove the registry value", err.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_utf16_values() {
        let data = "Hello\0"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>();
        assert_eq!(utf16_string(&data), "Hello");
    }

    #[test]
    fn root_names_match_reg_exe() {
        assert_eq!(Root::Hkcu.short(), "HKCU");
        assert_eq!(Root::Hklm.short(), "HKLM");
    }

    #[test]
    fn writes_reads_and_removes_a_string_value() {
        let path = format!(
            "Software\\PergoTestString_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        assert!(
            set_string(
                Root::Hkcu,
                &path,
                "DataDir",
                r"C:\Temp\pergo data",
                View::Bit64
            )
            .is_ok()
        );
        let value =
            open(Root::Hkcu, &path, View::Bit64).and_then(|key| get_string(&key, "DataDir"));
        assert_eq!(value.as_deref(), Some(r"C:\Temp\pergo data"));
        assert!(delete_value(Root::Hkcu, &path, "DataDir", View::Bit64).is_ok());
        assert_eq!(
            value_exists(Root::Hkcu, &path, "DataDir", View::Bit64),
            Ok(false)
        );
        let _ = delete_key(Root::Hkcu, &path, View::Bit64);
    }

    #[test]
    fn deleting_missing_items_is_success() {
        let path = format!(
            "Software\\PergoTestMissingKey_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        assert!(delete_key(Root::Hkcu, &path, View::Bit64).is_ok());
        assert!(delete_value(Root::Hkcu, &path, "Missing", View::Bit64).is_ok());
        assert_eq!(key_exists(Root::Hkcu, &path, View::Bit64), Ok(false));
        assert_eq!(
            value_exists(Root::Hkcu, &path, "Missing", View::Bit64),
            Ok(false)
        );
    }
}
