//! Single data folder for settings, backups, logs, themes, and cache.
//!
//! The default folder is `%APPDATA%\pergo`. A custom folder can be picked in
//! Settings; its path is saved in `HKCU\Software\Pergo\DataDir`, so no locator
//! file is needed next to the executable. When the custom folder is missing,
//! Pergo falls back to the default folder.

use crate::system::registry::{self, Root, View};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

/// Registry key and value that save the custom data folder.
const REG_KEY: &str = "Software\\Pergo";
const REG_VALUE: &str = "DataDir";

/// Files and folders that live in the data folder.
const DATA_ITEMS: [&str; 11] = [
    "pergo.config.json",
    "backups",
    "logs",
    "themes",
    "cache.json",
    "release-cache.json",
    "uninstalled.json",
    "history.json",
    "manager-health.json",
    "retry-after-restart.json",
    "icons",
];

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Default data folder: `%APPDATA%\pergo`, or the exe folder when `APPDATA`
/// is not set.
pub fn default_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .filter(|value| !value.is_empty())
        .map_or_else(exe_dir, |base| PathBuf::from(base).join("pergo"))
}

static DIR_CACHE: LazyLock<Mutex<Option<PathBuf>>> = LazyLock::new(|| Mutex::new(None));

fn cached_dir() -> Option<PathBuf> {
    DIR_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn set_cached_dir(path: PathBuf) {
    let mut cache = DIR_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    *cache = Some(path);
}

fn registry_custom() -> Option<PathBuf> {
    let key = registry::open(Root::Hkcu, REG_KEY, View::Bit64)?;
    let value = registry::get_string(&key, REG_VALUE)?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// Data folder for this session: the saved custom folder when it exists,
/// else the default folder.
pub fn dir() -> PathBuf {
    if let Some(path) = cached_dir() {
        return path;
    }
    let path = if let Some(custom) = registry_custom() {
        if custom.is_dir() {
            custom
        } else {
            // The custom folder is gone: fall back to the default folder.
            let _ = registry::delete_value(Root::Hkcu, REG_KEY, REG_VALUE, View::Bit64);
            default_dir()
        }
    } else {
        default_dir()
    };
    set_cached_dir(path.clone());
    path
}

/// True when the active data folder is not the default folder.
pub fn is_custom() -> bool {
    !same_path(&dir(), &default_dir())
}

fn normalized(path: &Path) -> String {
    path.to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_lowercase()
}

/// True when both paths name the same folder (case-insensitive, as on Windows).
pub fn same_path(a: &Path, b: &Path) -> bool {
    normalized(a) == normalized(b)
}

fn is_inside(child: &Path, parent: &Path) -> bool {
    let parent = normalized(parent);
    let child = normalized(child);
    !parent.is_empty()
        && (child.starts_with(&format!("{parent}\\")) || child.starts_with(&format!("{parent}/")))
}

fn copy_path(from: &Path, to: &Path) -> std::io::Result<()> {
    if fs::symlink_metadata(from)?.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_path(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(from, to)?;
        Ok(())
    }
}

fn remove_path(path: &Path) -> std::io::Result<()> {
    if fs::symlink_metadata(path)?.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// Move a file or folder. Falls back to copy and delete across drives.
fn move_path(from: &Path, to: &Path) -> std::io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    copy_path(from, to)?;
    remove_path(from)
}

fn move_items(old: &Path, target: &Path) -> Result<Vec<&'static str>, String> {
    let items: Vec<&'static str> = DATA_ITEMS
        .iter()
        .copied()
        .filter(|name| old.join(name).exists())
        .collect();
    for name in &items {
        if target.join(name).exists() {
            return Err(format!(
                "That folder already has an item named {name}. Pick an empty folder."
            ));
        }
    }
    let mut moved = Vec::new();
    for name in &items {
        if let Err(e) = move_path(&old.join(name), &target.join(name)) {
            for done in moved.iter().rev() {
                let _ = move_path(&target.join(done), &old.join(done));
            }
            return Err(format!("Could not move {name}: {e}"));
        }
        moved.push(*name);
    }
    Ok(moved)
}

fn rollback(old: &Path, target: &Path, moved: &[&'static str]) {
    for done in moved.iter().rev() {
        let _ = move_path(&target.join(done), &old.join(done));
    }
}

fn save_dir_setting(target: &Path) -> Result<(), String> {
    if same_path(target, &default_dir()) {
        registry::delete_value(Root::Hkcu, REG_KEY, REG_VALUE, View::Bit64)
    } else {
        registry::set_string(
            Root::Hkcu,
            REG_KEY,
            REG_VALUE,
            &target.to_string_lossy(),
            View::Bit64,
        )
    }
}

/// Move all Pergo data files from the current data folder to `target` and
/// make it the active data folder. Returns `false` when `target` is already
/// the active folder.
pub fn move_to(target: &Path) -> Result<bool, String> {
    let old = dir();
    if same_path(&old, target) {
        return Ok(false);
    }
    if is_inside(target, &old) {
        return Err("Pick a folder outside the current data folder.".to_string());
    }
    fs::create_dir_all(target).map_err(|e| format!("Could not create the folder: {e}"))?;
    let moved = move_items(&old, target)?;
    if let Err(e) = save_dir_setting(target) {
        rollback(&old, target, &moved);
        return Err(e);
    }
    let _ = fs::remove_dir(&old);
    set_cached_dir(target.to_path_buf());
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{is_inside, move_items, same_path};
    use std::path::{Path, PathBuf};

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pergo-storage-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn moves_all_data_items_and_keeps_nested_files() {
        let root = temp_dir("move");
        let old = root.join("old");
        let target = root.join("new");
        assert!(std::fs::create_dir_all(old.join("backups")).is_ok());
        assert!(std::fs::create_dir_all(old.join("logs")).is_ok());
        assert!(std::fs::create_dir_all(old.join("themes")).is_ok());
        assert!(std::fs::create_dir_all(old.join("icons")).is_ok());
        for (path, body) in [
            (old.join("pergo.config.json"), "{}"),
            (old.join("cache.json"), "[]"),
            (old.join("release-cache.json"), "{}"),
            (old.join("uninstalled.json"), "{}"),
            (old.join("history.json"), "{}"),
            (old.join("manager-health.json"), "{}"),
            (old.join("retry-after-restart.json"), "{}"),
            (old.join("backups").join("a.reg"), "reg"),
            (old.join("logs").join("session.log"), "log"),
            (old.join("themes").join("theme.json"), "{}"),
            (old.join("icons").join("x.png"), "png"),
        ] {
            assert!(std::fs::write(path, body).is_ok());
        }
        assert!(std::fs::create_dir_all(&target).is_ok());
        let moved = move_items(&old, &target).map(|v| v.len());
        assert_eq!(moved, Ok(11));
        assert!(target.join("pergo.config.json").is_file());
        assert!(target.join("history.json").is_file());
        assert!(target.join("manager-health.json").is_file());
        assert!(target.join("retry-after-restart.json").is_file());
        assert!(target.join("backups").join("a.reg").is_file());
        assert!(target.join("logs").join("session.log").is_file());
        assert!(target.join("themes").join("theme.json").is_file());
        assert!(target.join("icons").join("x.png").is_file());
        assert!(!old.join("pergo.config.json").exists());
        assert!(!old.join("backups").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_target_with_existing_item_and_moves_nothing() {
        let root = temp_dir("conflict");
        let old = root.join("old");
        let target = root.join("new");
        assert!(std::fs::create_dir_all(&old).is_ok());
        assert!(std::fs::create_dir_all(&target).is_ok());
        assert!(std::fs::write(old.join("pergo.config.json"), "{}").is_ok());
        assert!(std::fs::write(old.join("cache.json"), "[]").is_ok());
        assert!(std::fs::write(target.join("cache.json"), "old").is_ok());
        assert!(move_items(&old, &target).is_err());
        assert!(old.join("pergo.config.json").is_file());
        assert!(old.join("cache.json").is_file());
        assert!(target.join("cache.json").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn path_checks_ignore_case_and_trailing_separators() {
        assert!(same_path(
            Path::new(r"C:\Data\Pergo"),
            Path::new(r"c:\data\pergo\")
        ));
        assert!(!same_path(Path::new(r"C:\Data"), Path::new(r"C:\Data2")));
        assert!(is_inside(
            Path::new(r"C:\Data\pergo\sub"),
            Path::new(r"C:\Data\pergo")
        ));
        assert!(!is_inside(
            Path::new(r"C:\Data\pergo2"),
            Path::new(r"C:\Data\pergo")
        ));
    }
}
