//! What may be recycled from a disk scan, and how a marked path is
//! re-validated at delete time.
//!
//! Rules are adapted from disktree's removal guards to Windows and to
//! Pergo's existing protected-path lists: only paths strictly inside
//! the scanned root, never the root itself, a drive root, a user
//! profile (or a folder containing one), a system tree, another
//! profile, the Recycle Bin folder itself, or a mounted volume.
//! Comparison uses a case-folded guard key, because `C:\WINDOWS` is
//! inside `C:\Windows` as far as Windows is concerned and `\\?\C:\`
//! is `C:\`.
//!
//! At delete time the parent chain is canonicalised and must still
//! resolve under the canonical scan root. A directory swapped for a
//! junction after scanning therefore fails closed instead of
//! redirecting the delete outside the tree the user marked.

use std::path::{Path, PathBuf};

/// The spelling guards compare: `\\?\` removed, slashes unified,
/// trailing separator dropped (except consistency), case folded.
fn guard_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    let text = if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{rest}")
    } else if let Some(rest) = text.strip_prefix("\\\\?\\") {
        rest.to_string()
    } else {
        text
    };
    text.trim_end_matches('\\').to_lowercase()
}

fn is_under(key: &str, prefix: &str) -> bool {
    key.len() > prefix.len()
        && key.starts_with(prefix)
        && key.as_bytes().get(prefix.len()) == Some(&b'\\')
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

fn system_roots() -> Vec<String> {
    let mut roots = Vec::new();
    for var in [
        "WINDIR",
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ] {
        if let Some(value) = std::env::var_os(var) {
            roots.push(guard_key(&PathBuf::from(value)));
        }
    }
    roots
}

/// Why `path` (inside a scan of `root`) must not be recycled, or
/// `None` when recycling it is allowed. Reasons are plain sentences
/// shown in the details pane and the review modal.
pub fn refuse_reason(path: &Path, root: &Path) -> Option<String> {
    let key = guard_key(path);
    let root_key = guard_key(root);
    if key == root_key || key.len() == 2 && key.ends_with(':') {
        return Some("The scanned folder itself cannot be recycled.".to_string());
    }
    if !is_under(&key, &root_key) {
        return Some("Only items inside the scanned folder can be recycled.".to_string());
    }
    if let Some(home) = home_dir() {
        let home_key = guard_key(&home);
        if key == home_key || is_under(&home_key, &key) {
            return Some("This folder contains your profile and cannot be recycled.".to_string());
        }
        if let Some(profiles) = home.parent()
            && guard_key(path.parent()?) == guard_key(profiles)
        {
            return Some("User profiles cannot be recycled from here.".to_string());
        }
    }
    for system in system_roots() {
        if key == system || is_under(&key, &system) {
            return Some(
                "This folder belongs to Windows and cannot be recycled from here. Use the tool that owns it instead."
                    .to_string(),
            );
        }
    }
    let segments: Vec<&str> = key.split('\\').collect();
    if segments
        .get(1)
        .is_some_and(|segment| *segment == "$recycle.bin")
    {
        return Some("Empty the Recycle Bin from the Caches tab.".to_string());
    }
    let file_name = path.file_name()?.to_string_lossy().to_lowercase();
    let at_drive_root = segments.len() == 2;
    if at_drive_root
        && matches!(
            file_name.as_str(),
            "pagefile.sys" | "hiberfile.sys" | "swapfile.sys"
        )
    {
        return Some("Windows keeps this file at the top of the drive. Turn it off in Windows settings instead.".to_string());
    }
    if super::super::leftover::is_protected_path(path) {
        return Some("This location is protected and cannot be recycled.".to_string());
    }
    if is_mount_point(path) {
        return Some(
            "This folder is a mounted drive. Scan the drive itself to work inside it.".to_string(),
        );
    }
    None
}

/// Whether `path` is the root of a mounted volume (a drive letter
/// root or a folder another volume is mounted on).
fn is_mount_point(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use windows::Win32::Storage::FileSystem::GetVolumePathNameW;
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        wide.push(0);
        let mut volume = vec![0u16; 512];
        let ok = {
            #[allow(unsafe_code)]
            unsafe {
                GetVolumePathNameW(windows::core::PCWSTR(wide.as_ptr()), &mut volume).is_ok()
            }
        };
        if !ok {
            return false;
        }
        let used = volume
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(volume.len());
        let volume_path = PathBuf::from(std::ffi::OsString::from_wide(&volume[..used]));
        return guard_key(&volume_path) == guard_key(path);
    }
    #[allow(unreachable_code)]
    false
}

/// Re-validate a marked path just before recycling it. Returns the
/// path to act on (canonical parent plus the final component's own
/// name, so a link itself is recycled, never its target), or the
/// reason it must now be left alone.
pub fn validate_at_delete(path: &Path, root: &Path) -> Result<PathBuf, String> {
    if let Some(reason) = refuse_reason(path, root) {
        return Err(reason);
    }
    let canonical_root = root
        .canonicalize()
        .map_err(|error| format!("the scanned folder is no longer available: {error}"))?;
    let parent = path
        .parent()
        .ok_or_else(|| "this item has no parent folder".to_string())?;
    let canonical_parent = parent
        .canonicalize()
        .map_err(|_| format!("{} no longer exists and was left alone", path.display()))?;
    if !canonical_parent.starts_with(&canonical_root) {
        return Err(format!(
            "{} now points outside the scanned folder and was left alone",
            path.display()
        ));
    }
    let file_name = path
        .file_name()
        .ok_or_else(|| "this item has no file name".to_string())?;
    Ok(canonical_parent.join(file_name))
}

/// Whether `meta` describes a symlink, junction or mount point: a
/// reparse point that a permanent delete must leave alone rather than
/// follow across a volume boundary.
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

#[allow(clippy::permissions_set_readonly_false)]
fn clear_readonly(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    let mut perms = meta.permissions();
    if perms.readonly() {
        perms.set_readonly(false);
        std::fs::set_permissions(path, perms)?;
    }
    Ok(())
}

/// Recursively delete `path` permanently without crossing into a link,
/// junction or mounted folder. Reparse points are refused and left alone
/// (never followed), so a mounted volume inside the tree is safe; the
/// caller reports the item as failed when any part was left behind.
fn remove_tree(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|error| format!("could not delete {}: {error}", path.display()))?;
    if is_reparse_point(&meta) {
        return Err(format!(
            "{} is a link or mounted folder and was left alone",
            path.display()
        ));
    }
    if meta.is_dir() {
        let mut first_error: Option<String> = None;
        let entries = std::fs::read_dir(path)
            .map_err(|error| format!("could not read {}: {error}", path.display()))?;
        for entry in entries {
            match entry {
                Ok(entry) => {
                    if let Err(error) = remove_tree(&entry.path())
                        && first_error.is_none()
                    {
                        first_error = Some(error);
                    }
                }
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(format!("could not read {}: {error}", path.display()));
                    }
                }
            }
        }
        if let Err(error) = std::fs::remove_dir(path)
            && !(clear_readonly(path).is_ok() && std::fs::remove_dir(path).is_ok())
            && first_error.is_none()
        {
            first_error = Some(format!("could not delete {}: {error}", path.display()));
        }
        first_error.map_or(Ok(()), Err)
    } else {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(first) => {
                if clear_readonly(path).is_ok() && std::fs::remove_file(path).is_ok() {
                    Ok(())
                } else {
                    Err(format!("could not delete {}: {first}", path.display()))
                }
            }
        }
    }
}

/// Delete `path` permanently, never following reparse points (symlinks,
/// junctions, mounted folders). Used by the Disk usage permanent-delete
/// mode after [`validate_at_delete`]; the caller confirms with the user
/// first because this cannot be undone.
pub fn delete_permanent(path: &Path) -> Result<(), String> {
    remove_tree(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn refuses_the_scan_root_and_outside_paths() {
        let root = Path::new(r"C:\Users\Dan\Downloads");
        assert!(refuse_reason(root, root).is_some());
        assert!(refuse_reason(Path::new(r"C:\Users\Dan\Pictures\x.bin"), root).is_some());
        assert!(refuse_reason(Path::new(r"C:\"), Path::new(r"C:\")).is_some());
    }

    #[test]
    fn refuses_windows_case_insensitively() {
        let reason = refuse_reason(Path::new(r"c:\windows\system32\drivers"), Path::new(r"C:\"));
        assert!(reason.is_some(), "expected a refusal");
    }

    #[test]
    fn allows_ordinary_profile_content() {
        let root = Path::new(r"C:\Users\Dan\Downloads");
        assert_eq!(
            refuse_reason(Path::new(r"C:\Users\Dan\Downloads\old.zip"), root),
            None
        );
    }

    #[test]
    fn refuses_profile_directories() {
        let profiles = Path::new(r"C:\Users");
        let other = profiles.join("SomebodyElse");
        // Root above the profiles folder: the other profile is a
        // direct child of the profiles folder and must be refused.
        assert!(refuse_reason(&other, profiles).is_some());
    }

    #[test]
    fn refuses_recycle_bin_and_pagefiles_at_drive_root() {
        let root = Path::new(r"C:\");
        assert!(refuse_reason(Path::new(r"C:\$Recycle.Bin\x"), root).is_some());
        assert!(refuse_reason(Path::new(r"C:\pagefile.sys"), root).is_some());
    }

    #[test]
    fn permanent_delete_removes_files_and_folders() {
        let base = Path::new("target")
            .join("test-disk-guard")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&base);
        let _ = std::fs::create_dir_all(base.join("folder/nested"));
        let _ = std::fs::write(base.join("folder/nested/file.bin"), vec![b'x'; 1024]);
        let _ = std::fs::write(base.join("loose.txt"), b"bye");
        if let Err(error) = delete_permanent(&base.join("folder")) {
            panic!("delete folder: {error}");
        }
        if let Err(error) = delete_permanent(&base.join("loose.txt")) {
            panic!("delete file: {error}");
        }
        assert!(!base.join("folder").exists());
        assert!(!base.join("loose.txt").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
