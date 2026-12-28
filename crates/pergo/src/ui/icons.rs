//! Application icon extraction for table rows.

use crate::base::model::{AutorunEntry, AutorunKind, JunkGroup};
use crate::base::util;
use std::path::{Path, PathBuf};

/// Request the shell Recycle Bin icon instead of a file icon.
const RECYCLE_BIN_ICON: i32 = -2;

/// A request to extract one icon on a background thread.
#[derive(Clone, Debug)]
pub struct IconRequest {
    /// Key under which the PNG bytes are stored in the GUI.
    pub key: String,
    /// File or folder to read the icon from.
    pub path: String,
    /// Icon index. `0` or higher extracts that icon from `path`; `-1` reads a
    /// Store app logo from the folder at `path`; `-2` is the shell Recycle Bin
    /// icon.
    pub index: i32,
}

/// Parse a `DisplayIcon` value such as `"C:\App\app.exe",0` or
/// `C:\App\icon.ico`.
pub fn parse_display_icon(raw: &str) -> Option<(String, i32)> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    let (path, index) = split_icon_index(text).unwrap_or_else(|| (text.to_string(), 0));
    let path = util::expand_env(path.trim().trim_matches('"'));
    if path.is_empty() {
        None
    } else {
        Some((path, index))
    }
}

fn split_icon_index(text: &str) -> Option<(String, i32)> {
    let comma = text.rfind(',')?;
    let suffix = text[comma + 1..].trim();
    let index: i32 = suffix.parse().ok()?;
    let left = text[..comma].trim();
    if left.is_empty() {
        None
    } else {
        Some((left.to_string(), index))
    }
}

fn normalized(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect()
}

/// True for stems that belong to helpers shipped beside the real program:
/// crash reporters, installers, updaters, editors, generic launchers. Their
/// icons (or lack of them) must not stand in for the program's own.
fn is_helper_stem(stem_lower: &str) -> bool {
    const PARTS: &[&str] = &[
        "unins",
        "uninst",
        "setup",
        "install",
        "crash",
        "bugreport",
        "reporter",
        "updater",
        "patcher",
        "redist",
        "vcredist",
        "dxsetup",
        "helper",
        "editor",
        "burner",
    ];
    if PARTS.iter().any(|part| stem_lower.contains(part)) {
        return true;
    }
    // Known helpers whose abbreviated stems betray nothing: BugSplat's crash
    // reporter (`BsSndRpt64.exe` ships beside many games), crash handlers.
    let exact = stem_lower.strip_suffix("64").unwrap_or(stem_lower);
    matches!(
        exact,
        "bssndrpt" | "bugsplat" | "crashpad_handler" | "crashreporter" | "werfault"
    )
}

/// True when the file at `path` is a generic host executable.
fn is_generic_host_path(path: &str) -> bool {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    is_generic_host_stem(&stem)
}

/// True for generic host executables whose icon says nothing about the
/// program (Steam client, MSIEXEC, script hosts).
fn is_generic_host_stem(stem_lower: &str) -> bool {
    is_helper_stem(stem_lower)
        || matches!(
            stem_lower,
            "steam"
                | "msiexec"
                | "rundll32"
                | "cmd"
                | "powershell"
                | "pwsh"
                | "wscript"
                | "cscript"
                | "dotnet"
        )
}

/// Find the main executable inside an install folder. Preference order:
/// a name-matching exe, then the first non-helper exe whose version info
/// matches the program name, then the first non-helper exe, then any helper
/// exe. Directory entries are classified from their names and `file_type`
/// (no per-entry stat), and each folder scan is capped.
pub fn exe_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    let target = normalized(name);
    let mut main_candidates: Vec<PathBuf> = Vec::new();
    let mut first_helper: Option<PathBuf> = None;
    for base in [dir.to_path_buf(), dir.join("bin"), dir.join("app")] {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut scanned = 0usize;
        for entry in entries.flatten() {
            scanned += 1;
            if scanned > 400 {
                break;
            }
            let fname = entry.file_name();
            let Some(fname) = fname.to_str() else {
                continue;
            };
            let Some(dot) = fname.rfind('.') else {
                continue;
            };
            if !fname[dot + 1..].eq_ignore_ascii_case("exe") {
                continue;
            }
            if !entry.file_type().is_ok_and(|ft| ft.is_file()) {
                continue;
            }
            let stem_lower = fname[..dot].to_ascii_lowercase();
            if !target.is_empty() {
                let norm = normalized(&stem_lower);
                if !norm.is_empty() && (target.contains(&norm) || norm.contains(&target)) {
                    return Some(entry.path());
                }
            }
            let path = entry.path();
            if is_helper_stem(&stem_lower) {
                if first_helper.is_none() {
                    first_helper = Some(path);
                }
            } else if main_candidates.len() < 4 {
                main_candidates.push(path);
            }
        }
    }
    if target.is_empty() {
        return main_candidates.into_iter().next().or(first_helper);
    }
    if main_candidates.len() > 1 {
        for candidate in &main_candidates {
            let path_text = candidate.to_string_lossy();
            for field in ["FileDescription", "ProductName"] {
                if let Some(info) = util::file_version_string(&path_text, field) {
                    let norm = normalized(&info);
                    if !norm.is_empty() && (norm.contains(&target) || target.contains(&norm)) {
                        return Some(candidate.clone());
                    }
                }
            }
        }
    }
    main_candidates.into_iter().next().or(first_helper)
}

fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G'])
}

/// Value of an XML attribute such as `Square44x44Logo="logos\SmallLogo.png"`
/// in manifest text, matched case-insensitively.
fn manifest_attribute(text: &str, attribute: &str) -> Option<String> {
    let start = util::find_ascii_ci(text, attribute)?;
    let rest = text[start + attribute.len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let value = &rest[1..];
    let end = value.find(quote)?;
    Some(value[..end].to_string())
}

/// Logo declared by the package manifest (`AppxManifest.xml`) in `dir`, if
/// any. Xbox installs keep it in `Content\appxmanifest.xml` with logos under
/// `logos\`, which the fixed candidate names below would miss.
fn manifest_logo(dir: &Path) -> Option<Vec<u8>> {
    let entries = std::fs::read_dir(dir).ok()?;
    let manifest = entries.flatten().find_map(|entry| {
        let path = entry.path();
        let is_manifest = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("appxmanifest.xml"));
        is_manifest.then_some(path)
    })?;
    let text = std::fs::read_to_string(manifest).ok()?;
    for attribute in [
        "Square44x44Logo",
        "Square150x150Logo",
        "Wide310x150Logo",
        "Logo",
    ] {
        if let Some(relative) = manifest_attribute(&text, attribute) {
            let path = dir.join(relative.replace('/', "\\"));
            if let Ok(bytes) = std::fs::read(&path)
                && is_png(&bytes)
            {
                return Some(bytes);
            }
        }
    }
    None
}

/// Preference rank for a logo file name (lower is better).
fn logo_rank(lower_name: &str) -> Option<u32> {
    if Path::new(lower_name).extension() != Some(std::ffi::OsStr::new("png"))
        || !lower_name.contains("logo")
    {
        return None;
    }
    Some(if lower_name.contains("square44x44logo.targetsize-48") {
        0
    } else if lower_name.contains("square44x44logo") {
        1
    } else if lower_name.contains("storelogo") {
        2
    } else if lower_name.contains("square150x150logo") {
        3
    } else if lower_name.contains("wide310x150logo") {
        4
    } else if lower_name.contains("smalllogo") {
        5
    } else if lower_name.contains("graphicslogo") {
        6
    } else {
        7
    })
}

fn read_store_logo(dir: &Path) -> Option<Vec<u8>> {
    if let Some(bytes) = manifest_logo(dir) {
        return Some(bytes);
    }
    let mut candidates: Vec<(u32, PathBuf)> = Vec::new();
    for base in [dir.to_path_buf(), dir.join("Assets"), dir.join("logos")] {
        let Ok(entries) = std::fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if let Some(rank) = logo_rank(&name) {
                candidates.push((rank, entry.path()));
            }
        }
    }
    candidates.sort_by_key(|(rank, _)| *rank);
    candidates
        .into_iter()
        .find_map(|(_, path)| std::fs::read(&path).ok().filter(|b| is_png(b)))
}

/// Stable icon cache key for one Installed inventory row.
pub fn item_key(item: &crate::base::model::InstalledItem) -> String {
    if item.icon_key.is_empty() {
        format!("{}|{}", item.source, item.id)
    } else {
        item.icon_key.clone()
    }
}

/// Stable icon cache key for one autorun entry.
pub fn autorun_key(entry: &AutorunEntry) -> String {
    format!("auto|{}", entry.id)
}

/// Build an icon request for one Installed inventory row.
pub fn item_request(item: &crate::base::model::InstalledItem) -> Option<IconRequest> {
    let key = item_key(item);
    if item.store_app {
        let dir = util::expand_env(item.install_location.trim());
        if dir.is_empty() {
            return None;
        }
        return Some(IconRequest {
            key,
            path: dir,
            index: -1,
        });
    }
    if let Some((path, index)) = parse_display_icon(&item.display_icon)
        && Path::new(&path).is_file()
        && !is_generic_host_path(&path)
    {
        return Some(IconRequest { key, path, index });
    }
    let location = util::expand_env(item.install_location.trim().trim_matches('"'));
    if !location.is_empty()
        && let Some(exe) = exe_in_dir(Path::new(&location), &item.name)
    {
        return Some(IconRequest {
            key,
            path: exe.to_string_lossy().into_owned(),
            index: 0,
        });
    }
    let program = item.to_program();
    let cmd = crate::sources::programs::effective_command(&program);
    let (exe, _) = util::parse_command_line(&cmd);
    let exe = util::expand_env(exe.trim_matches('"'));
    if Path::new(&exe).is_file() && !exe.to_ascii_lowercase().ends_with("msiexec.exe") {
        return Some(IconRequest {
            key,
            path: exe,
            index: 0,
        });
    }
    None
}

/// Stable icon cache key for one Caches junk group.
pub fn junk_key(group: &JunkGroup) -> String {
    format!("junk|{}", group.id)
}

/// Candidate executables and DLLs that carry the icon of a cache target.
fn junk_icon_candidates(id: &str, lookup: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let program_files = lookup("ProgramFiles");
    let program_files_x86 = lookup("ProgramFiles(x86)");
    let local = lookup("LOCALAPPDATA");
    let system_root = lookup("SystemRoot");
    let mut out = Vec::new();
    let mut push = |base: Option<PathBuf>, parts: &[&str]| {
        if let Some(mut path) = base {
            for part in parts {
                path.push(part);
            }
            out.push(path);
        }
    };
    match id {
        "edge-cache" => {
            push(
                program_files_x86.clone(),
                &["Microsoft", "Edge", "Application", "msedge.exe"],
            );
            push(
                program_files.clone(),
                &["Microsoft", "Edge", "Application", "msedge.exe"],
            );
            push(
                local.clone(),
                &["Microsoft", "Edge", "Application", "msedge.exe"],
            );
        }
        "chrome-cache" => {
            push(
                program_files.clone(),
                &["Google", "Chrome", "Application", "chrome.exe"],
            );
            push(
                program_files_x86.clone(),
                &["Google", "Chrome", "Application", "chrome.exe"],
            );
            push(
                local.clone(),
                &["Google", "Chrome", "Application", "chrome.exe"],
            );
        }
        "brave-cache" => {
            push(
                program_files.clone(),
                &["BraveSoftware", "Brave-Browser", "Application", "brave.exe"],
            );
            push(
                program_files_x86.clone(),
                &["BraveSoftware", "Brave-Browser", "Application", "brave.exe"],
            );
            push(
                local.clone(),
                &["BraveSoftware", "Brave-Browser", "Application", "brave.exe"],
            );
        }
        "vivaldi-cache" => {
            push(local.clone(), &["Vivaldi", "Application", "vivaldi.exe"]);
            push(
                program_files.clone(),
                &["Vivaldi", "Application", "vivaldi.exe"],
            );
        }
        "firefox-cache-local" | "firefox-cache-roaming" => {
            push(program_files.clone(), &["Mozilla Firefox", "firefox.exe"]);
            push(
                program_files_x86.clone(),
                &["Mozilla Firefox", "firefox.exe"],
            );
            push(local.clone(), &["Mozilla Firefox", "firefox.exe"]);
        }
        "opera-cache" => {
            push(local.clone(), &["Programs", "Opera", "opera.exe"]);
            push(local.clone(), &["Programs", "Opera", "launcher.exe"]);
            push(local.clone(), &["Programs", "Opera GX", "opera.exe"]);
            push(local.clone(), &["Programs", "Opera GX", "launcher.exe"]);
        }
        "windows-update-cache" => {
            push(system_root.clone(), &["System32", "usoclient.exe"]);
            push(system_root.clone(), &["System32", "wuaueng.dll"]);
        }
        "system-dumps" | "crash-dumps" => {
            push(system_root.clone(), &["System32", "WerFault.exe"]);
        }
        "explorer-cache" | "recent-files" => {
            push(system_root.clone(), &["explorer.exe"]);
        }
        "inet-cache" | "low-internet-cache" | "feeds-cache" => {
            push(
                program_files.clone(),
                &["Internet Explorer", "iexplore.exe"],
            );
            push(
                program_files_x86.clone(),
                &["Internet Explorer", "iexplore.exe"],
            );
            push(
                program_files_x86.clone(),
                &["Microsoft", "Edge", "Application", "msedge.exe"],
            );
        }
        "shader-cache" => {
            push(system_root.clone(), &["System32", "dxdiag.exe"]);
        }
        _ => {}
    }
    out
}

/// Build an icon request for one Caches junk group. Browser caches use the
/// browser icon, system caches use their Windows tool icon, other folder
/// caches use the folder icon, and the Recycle Bin uses the shell icon.
/// Unknown groups return `None`, so the row keeps the broom fallback.
pub fn junk_request(group: &JunkGroup) -> Option<IconRequest> {
    let key = junk_key(group);
    if group.id == "recycle-bin" {
        return Some(IconRequest {
            key,
            path: String::new(),
            index: RECYCLE_BIN_ICON,
        });
    }
    if group.id == "junk-extensions" {
        return None;
    }
    if let Some(path) = junk_icon_candidates(&group.id, &util::env_path)
        .into_iter()
        .find(|path| path.is_file())
    {
        return Some(IconRequest {
            key,
            path: path.to_string_lossy().into_owned(),
            index: 0,
        });
    }
    let folder = group
        .paths
        .iter()
        .find(|path| path.is_dir())
        .map(|path| path.to_string_lossy().into_owned())?;
    Some(IconRequest {
        key,
        path: folder,
        index: 0,
    })
}

/// Build an icon request for one autorun entry.
pub fn autorun_request(entry: &AutorunEntry) -> Option<IconRequest> {
    let mut path = match entry.kind {
        AutorunKind::StartupFile => entry.command.clone(),
        AutorunKind::Run | AutorunKind::RunOnce | AutorunKind::Service => {
            let (exe, _) = util::parse_command_line(&entry.command);
            util::expand_env(exe.trim_matches('"'))
        }
    };
    if path.to_ascii_lowercase().starts_with("\\systemroot\\")
        && let Ok(root) = std::env::var("SystemRoot")
    {
        path = format!("{root}{}", &path["\\systemroot".len()..]);
    }
    if path.trim().is_empty() {
        return None;
    }
    Some(IconRequest {
        key: autorun_key(entry),
        path,
        index: 0,
    })
}

/// Folder holding cached icon PNGs, next to the installed-list cache.
fn icon_cache_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join("pergo").join("icons"))
}

/// Stable cache file for one icon key (FNV-1a 64-bit, hex). The version
/// prefix invalidates icons cached by older search logic (which could hold
/// a helper exe's icon), at the cost of one re-extraction per icon.
fn icon_cache_file(key: &str, extension: &str) -> Option<PathBuf> {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in b"v2:".iter().copied().chain(key.bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Some(icon_cache_dir()?.join(format!("{hash:016x}.{extension}")))
}

/// How long a failed icon lookup stays cached before it is retried.
const NEGATIVE_ICON_TTL: std::time::Duration = std::time::Duration::from_hours(24 * 7);

/// True when `key` failed to produce an icon recently (see
/// [`store_negative_icon`]); probing is skipped until the marker ages out.
pub fn icon_cache_negative(key: &str) -> bool {
    let Some(path) = icon_cache_file(key, "none") else {
        return false;
    };
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age < NEGATIVE_ICON_TTL))
}

/// Remember that `key` produced no icon, so later launches skip the search.
pub fn store_negative_icon(key: &str) {
    let Some(path) = icon_cache_file(key, "none") else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, b"");
}

/// Cached PNG bytes for `key`, when a previous run extracted this icon.
pub fn cached_icon_png(key: &str) -> Option<Vec<u8>> {
    let bytes = std::fs::read(icon_cache_file(key, "png")?).ok()?;
    is_png(&bytes).then_some(bytes)
}

/// Store PNG bytes under `key` for the next run. Best effort.
pub fn store_icon_png(key: &str, bytes: &[u8]) {
    use std::io::Write as _;
    let Some(path) = icon_cache_file(key, "png") else {
        return;
    };
    if let Some(negative) = icon_cache_file(key, "none") {
        let _ = std::fs::remove_file(negative);
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok((temp, mut file)) = util::atomic_temp_file(&path) else {
        return;
    };
    if file.write_all(bytes).is_ok() {
        let _ = util::commit_atomic_file(&temp, &path);
    }
}

/// Convert one icon request to PNG bytes. Returns `None` when no icon is found.
pub fn load_icon_png(request: &IconRequest) -> Option<Vec<u8>> {
    if request.index == RECYCLE_BIN_ICON {
        return recycle_bin_icon_png();
    }
    if request.index < 0 {
        let dir = Path::new(&request.path);
        if let Some(bytes) = read_store_logo(dir) {
            return Some(bytes);
        }
        let exe = exe_in_dir(dir, "")?;
        return extract_exe_icon_png(&exe.to_string_lossy(), 0);
    }
    if request.path.to_ascii_lowercase().ends_with(".png") {
        let bytes = std::fs::read(&request.path).ok()?;
        return is_png(&bytes).then_some(bytes);
    }
    extract_exe_icon_png(&request.path, request.index)
}

#[cfg(windows)]
fn recycle_bin_icon_png() -> Option<Vec<u8>> {
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{
        FOLDERID_RecycleBinFolder, ILFree, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_PIDL,
        SHGetFileInfoW, SHGetKnownFolderIDList,
    };
    use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
    use windows::core::PCWSTR;
    let folder_id = FOLDERID_RecycleBinFolder;
    let pidl = {
        #[allow(unsafe_code)]
        unsafe {
            SHGetKnownFolderIDList(&raw const folder_id, 0, None)
        }
    }
    .ok()?;
    let mut info = SHFILEINFOW::default();
    let result = {
        #[allow(unsafe_code)]
        unsafe {
            SHGetFileInfoW(
                PCWSTR(pidl.cast()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&raw mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_PIDL | SHGFI_ICON | SHGFI_LARGEICON,
            )
        }
    };
    {
        #[allow(unsafe_code)]
        unsafe {
            ILFree(Some(pidl.cast()));
        }
    }
    if result == 0 || info.hIcon.is_invalid() {
        return None;
    }
    let png = hicon_to_png(info.hIcon);
    {
        #[allow(unsafe_code)]
        unsafe {
            let _ = DestroyIcon(info.hIcon);
        }
    }
    png
}

#[cfg(not(windows))]
fn recycle_bin_icon_png() -> Option<Vec<u8>> {
    None
}

fn extract_exe_icon_png(path: &str, index: i32) -> Option<Vec<u8>> {
    let hicon = load_hicon(path, index)?;
    let result = hicon_to_png(hicon);
    #[allow(unsafe_code)]
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(hicon);
    }
    result
}

#[cfg(windows)]
fn load_hicon(path: &str, index: i32) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{
        ExtractIconExW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW,
    };
    use windows::Win32::UI::WindowsAndMessaging::HICON;
    use windows::core::PCWSTR;
    let wide = util::wide(path);
    if index >= 0 {
        let mut large = HICON::default();
        let count = {
            #[allow(unsafe_code)]
            unsafe {
                ExtractIconExW(PCWSTR(wide.as_ptr()), index, Some(&raw mut large), None, 1)
            }
        };
        if count > 0 && !large.is_invalid() {
            return Some(large);
        }
    }
    let mut info = SHFILEINFOW::default();
    let result = {
        #[allow(unsafe_code)]
        unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(0),
                Some(&raw mut info),
                std::mem::size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            )
        }
    };
    (result != 0 && !info.hIcon.is_invalid()).then_some(info.hIcon)
}

#[cfg(not(windows))]
fn load_hicon(_path: &str, _index: i32) -> Option<()> {
    None
}

#[cfg(windows)]
fn hicon_to_png(hicon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, GetDIBits, GetObjectW, HGDIOBJ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};
    let mut info = ICONINFO::default();
    let got_info = {
        #[allow(unsafe_code)]
        unsafe {
            GetIconInfo(hicon, &raw mut info).is_ok()
        }
    };
    if !got_info {
        return None;
    }
    let result = (|| {
        let mut bmp = BITMAP::default();
        let got = {
            #[allow(unsafe_code)]
            unsafe {
                GetObjectW(
                    HGDIOBJ(info.hbmColor.0),
                    std::mem::size_of::<BITMAP>() as i32,
                    Some((&raw mut bmp).cast()),
                )
            }
        };
        if got == 0 || bmp.bmWidth <= 0 || bmp.bmHeight == 0 {
            return None;
        }
        let width = bmp.bmWidth as u32;
        let height = bmp.bmHeight.unsigned_abs();
        let dc = {
            #[allow(unsafe_code)]
            unsafe {
                CreateCompatibleDC(None)
            }
        };
        if dc.is_invalid() {
            return None;
        }
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let lines = {
            #[allow(unsafe_code)]
            unsafe {
                GetDIBits(
                    dc,
                    info.hbmColor,
                    0,
                    height,
                    Some(pixels.as_mut_ptr().cast()),
                    &raw mut bi,
                    DIB_RGB_COLORS,
                )
            }
        };
        let has_alpha = lines > 0 && pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
        if lines > 0 && !has_alpha && !info.hbmMask.is_invalid() {
            let row_bytes = width.div_ceil(32) * 4;
            let mut mask_bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32),
                    biPlanes: 1,
                    biBitCount: 1,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut mask = vec![0u8; (row_bytes * height) as usize];
            let mask_lines = {
                #[allow(unsafe_code)]
                unsafe {
                    GetDIBits(
                        dc,
                        info.hbmMask,
                        0,
                        height,
                        Some(mask.as_mut_ptr().cast()),
                        &raw mut mask_bi,
                        DIB_RGB_COLORS,
                    )
                }
            };
            if mask_lines > 0 {
                for y in 0..height {
                    for x in 0..width {
                        let bit = (mask[(y * row_bytes + x / 8) as usize] >> (7 - (x % 8))) & 1;
                        let offset = ((y * width + x) * 4 + 3) as usize;
                        pixels[offset] = if bit == 1 { 0 } else { 255 };
                    }
                }
            }
        }
        {
            #[allow(unsafe_code)]
            unsafe {
                let _ = DeleteDC(dc);
            }
        }
        if lines == 0 {
            return None;
        }
        for px in pixels.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().ok()?;
            writer.write_image_data(&pixels).ok()?;
        }
        Some(out)
    })();
    #[allow(unsafe_code)]
    unsafe {
        if !info.hbmColor.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(info.hbmColor.0));
        }
        if !info.hbmMask.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(info.hbmMask.0));
        }
    }
    result
}

#[cfg(not(windows))]
fn hicon_to_png(_hicon: ()) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::{IconRequest, load_icon_png, normalized, parse_display_icon};

    #[test]
    fn parses_display_icon_with_index() {
        let parsed = parse_display_icon("\"C:\\Program Files\\App, Inc\\app.exe\",2");
        assert_eq!(
            parsed,
            Some(("C:\\Program Files\\App, Inc\\app.exe".to_string(), 2))
        );
    }

    #[test]
    fn parses_plain_icon_path() {
        let parsed = parse_display_icon("C:\\App\\icon.ico");
        assert_eq!(parsed, Some(("C:\\App\\icon.ico".to_string(), 0)));
    }

    #[test]
    fn rejects_empty_icon() {
        assert_eq!(parse_display_icon("   "), None);
    }

    #[test]
    fn normalizes_names_for_matching() {
        assert_eq!(normalized("Visual Studio Code"), "visualstudiocode");
    }

    #[cfg(windows)]
    #[test]
    fn extracts_png_icon_from_shell_dll() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let request = IconRequest {
            key: "test".to_string(),
            path: format!("{root}\\System32\\shell32.dll"),
            index: 0,
        };
        let png = load_icon_png(&request);
        assert!(png.is_some_and(|bytes| bytes.starts_with(&[0x89, b'P', b'N', b'G'])));
    }

    #[cfg(windows)]
    #[test]
    fn loads_recycle_bin_shell_icon() {
        let request = IconRequest {
            key: "junk|recycle-bin".to_string(),
            path: String::new(),
            index: -2,
        };
        let png = load_icon_png(&request);
        assert!(png.is_some_and(|bytes| bytes.starts_with(&[0x89, b'P', b'N', b'G'])));
    }

    #[test]
    fn cache_groups_pick_app_icons_and_keep_broom_fallback() {
        use super::{junk_icon_candidates, junk_key, junk_request};
        use crate::base::model::{JunkCategory, JunkGroup};
        use std::path::{Path, PathBuf};
        let env = |key: &str| match key {
            "ProgramFiles" => Some(PathBuf::from(r"C:\PF")),
            "ProgramFiles(x86)" => Some(PathBuf::from(r"C:\PF86")),
            "LOCALAPPDATA" => Some(PathBuf::from(r"C:\Local")),
            "SystemRoot" => Some(PathBuf::from(r"C:\Win")),
            _ => None,
        };
        let edge = junk_icon_candidates("edge-cache", &env);
        assert_eq!(
            edge.first().map(PathBuf::as_path),
            Some(Path::new(r"C:\PF86\Microsoft\Edge\Application\msedge.exe"))
        );
        let firefox = junk_icon_candidates("firefox-cache-roaming", &env);
        assert!(firefox.first().is_some_and(|path| {
            path.to_string_lossy()
                .ends_with(r"Mozilla Firefox\firefox.exe")
        }));
        let update = junk_icon_candidates("windows-update-cache", &env);
        assert_eq!(
            update.first().map(PathBuf::as_path),
            Some(Path::new(r"C:\Win\System32\usoclient.exe"))
        );
        let group = |id: &str| JunkGroup {
            id: id.to_string(),
            name: id.to_string(),
            category: JunkCategory::UserTemp,
            detail: String::new(),
            size: 0,
            files: 0,
            paths: Vec::new(),
            recycle: false,
            selected: false,
        };
        assert!(junk_request(&group("junk-extensions")).is_none());
        let key = junk_key(&group("recycle-bin"));
        let recycle = junk_request(&group("recycle-bin"));
        assert_eq!(
            recycle
                .as_ref()
                .map(|request| (request.key.as_str(), request.index)),
            Some((key.as_str(), -2))
        );
    }

    fn temp_icon_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pergo-icons-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            std::fs::create_dir_all(&dir).is_ok(),
            "create icon test dir"
        );
        dir
    }

    #[test]
    fn exe_in_dir_skips_helper_exes_and_matches_by_name() {
        use super::exe_in_dir;
        let dir = temp_icon_dir("exe");
        for name in ["BsSndRpt.exe", "RelicCardinal.exe", "gamelaunchhelper.exe"] {
            assert!(std::fs::write(dir.join(name), b"").is_ok(), "write {name}");
        }
        // No name target: first non-helper exe wins over crash reporters.
        assert_eq!(
            exe_in_dir(&dir, "")
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
            Some("RelicCardinal.exe".to_string())
        );
        // Name match beats everything.
        assert!(std::fs::write(dir.join("AgeOfEmpiresIV.exe"), b"").is_ok());
        assert_eq!(
            exe_in_dir(&dir, "Age of Empires IV")
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())),
            Some("AgeOfEmpiresIV.exe".to_string())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_logo_comes_from_the_manifest() {
        use super::read_store_logo;
        let dir = temp_icon_dir("logo");
        let logos = dir.join("logos");
        assert!(std::fs::create_dir_all(&logos).is_ok(), "create logos dir");
        let png = b"\x89PNG\r\n\x1a\nfake";
        assert!(std::fs::write(logos.join("SmallLogo.png"), png).is_ok());
        assert!(std::fs::write(logos.join("GraphicsLogo.png"), b"other").is_ok());
        assert!(
            std::fs::write(
                dir.join("appxmanifest.xml"),
                r#"<Package><Applications><Application Id="Game"><uap:VisualElements Square44x44Logo="logos\SmallLogo.png" Square150x150Logo="logos\GraphicsLogo.png"/></Application></Applications></Package>"#,
            )
            .is_ok(),
            "write manifest"
        );
        assert_eq!(read_store_logo(&dir), Some(png.to_vec()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generic_hosts_are_not_display_icons() {
        use super::is_generic_host_path;
        assert!(is_generic_host_path(r"C:\Steam\steam.exe"));
        assert!(is_generic_host_path(r"C:\Windows\System32\msiexec.exe"));
        assert!(!is_generic_host_path(r"D:\Games\AoE4\RelicCardinal.exe"));
    }
}
