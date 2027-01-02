//! Single data folder for settings, backups, logs, themes, and cache.
//!
//! The default folder is `%APPDATA%\pergo`. A custom folder can be picked in
//! Settings; its path is saved in `HKCU\Software\Pergo\DataDir`, so no locator
//! file is needed next to the executable. When the custom folder is missing,
//! Pergo falls back to the default folder.
//!
//! A per-invocation override outranks the saved folder: `--data-dir <path>`
//! on the command line, then the `PERGO_DATA_DIR` environment variable. The
//! override is for portable use and for isolated agent/CLI runs; it never
//! writes the registry value.

use crate::system::registry::{self, Root, View};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

/// Registry key and value that save the custom data folder.
const REG_KEY: &str = "Software\\Pergo";
const REG_VALUE: &str = "DataDir";

/// Command-line flag that overrides the data folder for one invocation.
pub const DATA_DIR_FLAG: &str = "--data-dir";

/// Environment variable that overrides the data folder for one invocation.
pub const DATA_DIR_ENV: &str = "PERGO_DATA_DIR";

/// Where the active data folder came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirSource {
    /// The `--data-dir` command-line flag.
    Flag,
    /// The `PERGO_DATA_DIR` environment variable.
    Env,
    /// The saved custom folder (`HKCU\Software\Pergo\DataDir`).
    Registry,
    /// The default folder (`%APPDATA%\pergo`).
    Default,
}

impl DirSource {
    /// Short label for the Settings storage row, e.g. `via --data-dir`.
    pub fn label(self) -> &'static str {
        match self {
            DirSource::Flag => "--data-dir",
            DirSource::Env => "PERGO_DATA_DIR",
            DirSource::Registry => "the saved setting",
            DirSource::Default => "the default folder",
        }
    }

    /// True when a per-invocation override (flag or env var) is in force.
    pub fn is_override(self) -> bool {
        matches!(self, DirSource::Flag | DirSource::Env)
    }
}

/// Files and folders that live in the data folder.
const DATA_ITEMS: [&str; 13] = [
    "pergo.config.json",
    "backups",
    "logs",
    "themes",
    "cache.json",
    "release-cache.json",
    "autorun-cache.json",
    "disk-cache",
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

/// Per-invocation override folder from `--data-dir`, set before the first
/// [`dir`] call (see [`init_from_args`]).
static OVERRIDE: LazyLock<Mutex<Option<PathBuf>>> = LazyLock::new(|| Mutex::new(None));

/// How the cached folder was resolved; set on first resolution.
static DIR_SOURCE: LazyLock<Mutex<Option<DirSource>>> = LazyLock::new(|| Mutex::new(None));

fn override_slot() -> Option<PathBuf> {
    OVERRIDE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

fn set_source(source: DirSource) {
    let mut slot = DIR_SOURCE.lock().unwrap_or_else(PoisonError::into_inner);
    *slot = Some(source);
}

fn cached_source() -> Option<DirSource> {
    DIR_SOURCE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .to_owned()
}

/// Folder from the `PERGO_DATA_DIR` environment variable, when set.
fn env_override() -> Option<PathBuf> {
    let value = std::env::var_os(DATA_DIR_ENV)?;
    let text = value.to_string_lossy();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// Pick the active data folder. Precedence: flag override, env override,
/// saved registry folder (only when it exists), default. The third result
/// flags a stale registry value (saved folder missing and no override in
/// force) so the caller can delete it, matching the historical behaviour.
/// Pure: existence is passed in, nothing touches the registry or disk.
fn resolve_data_dir(
    flag: Option<PathBuf>,
    env: Option<PathBuf>,
    registry: Option<PathBuf>,
    registry_exists: bool,
    default: &Path,
) -> (PathBuf, DirSource, bool) {
    if let Some(path) = flag {
        return (path, DirSource::Flag, false);
    }
    if let Some(path) = env {
        return (path, DirSource::Env, false);
    }
    match registry {
        Some(path) if registry_exists => (path, DirSource::Registry, false),
        Some(_) => (default.to_path_buf(), DirSource::Default, true),
        None => (default.to_path_buf(), DirSource::Default, false),
    }
}

/// Set the per-invocation `--data-dir` override. Call before the first
/// [`dir`] call; also seeds the cache so later calls keep the override.
pub fn set_override(path: PathBuf) {
    {
        let mut slot = OVERRIDE.lock().unwrap_or_else(PoisonError::into_inner);
        *slot = Some(path.clone());
    }
    set_source(DirSource::Flag);
    set_cached_dir(path);
}

/// The override folder in force (flag slot, else env var), if any.
pub fn override_path() -> Option<PathBuf> {
    override_slot().or_else(env_override)
}

/// True when a per-invocation override (flag or env var) fixes the folder.
pub fn override_active() -> bool {
    override_slot().is_some()
        || env_override().is_some()
        || cached_source().is_some_and(DirSource::is_override)
}

/// Where the active data folder came from. Read after [`dir`] so the cached
/// resolution is visible; before that it reports the pending override.
pub fn dir_source() -> DirSource {
    if let Some(source) = cached_source() {
        return source;
    }
    if override_slot().is_some() {
        return DirSource::Flag;
    }
    if env_override().is_some() {
        return DirSource::Env;
    }
    if registry_custom().is_some() {
        return DirSource::Registry;
    }
    DirSource::Default
}

/// Remove every `--data-dir` occurrence (`--data-dir <path>` or
/// `--data-dir=<path>`) from `args` and return the absolutized folder from
/// the first one. Later occurrences are dropped so the flag can never leak
/// into agent-mode arguments. A missing or empty value is an error.
pub fn take_data_dir_arg(args: &mut Vec<String>) -> Result<Option<PathBuf>, String> {
    let prefix = format!("{DATA_DIR_FLAG}=");
    let mut found: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].clone();
        if arg == DATA_DIR_FLAG {
            let value = args.get(i + 1).filter(|v| !v.starts_with("--"));
            let Some(value) = value else {
                return Err(format!("{DATA_DIR_FLAG} needs a folder path."));
            };
            if value.trim().is_empty() {
                return Err(format!("{DATA_DIR_FLAG} needs a folder path."));
            }
            if found.is_none() {
                found = Some(value.clone());
            }
            args.remove(i);
            args.remove(i);
        } else if let Some(value) = arg.strip_prefix(&prefix) {
            if value.trim().is_empty() {
                return Err(format!("{DATA_DIR_FLAG} needs a folder path."));
            }
            if found.is_none() {
                found = Some(value.to_string());
            }
            args.remove(i);
        } else {
            i += 1;
        }
    }
    match found {
        None => Ok(None),
        Some(value) => {
            let path = PathBuf::from(value);
            std::path::absolute(&path)
                .map(Some)
                .map_err(|e| format!("could not resolve the {DATA_DIR_FLAG} path: {e}"))
        }
    }
}

/// Parse `--data-dir` from the process arguments at startup: strip the
/// flag, export it as `PERGO_DATA_DIR` so elevated and child copies inherit
/// it, and install it as the override. Call before any other dispatch.
pub fn init_from_args(args: &mut Vec<String>) -> Result<Option<PathBuf>, String> {
    let Some(path) = take_data_dir_arg(args)? else {
        return Ok(None);
    };
    // Safe here: startup, before any worker thread starts.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var(DATA_DIR_ENV, &path);
    }
    set_override(path.clone());
    Ok(Some(path))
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

/// Data folder for this session: the `--data-dir`/env override when given,
/// else the saved custom folder when it exists, else the default folder.
pub fn dir() -> PathBuf {
    if let Some(path) = cached_dir() {
        return path;
    }
    let registry = registry_custom();
    let registry_exists = registry.as_ref().is_some_and(|p| p.is_dir());
    let (path, source, stale_registry) = resolve_data_dir(
        override_slot(),
        env_override(),
        registry,
        registry_exists,
        &default_dir(),
    );
    if stale_registry {
        // The saved custom folder is gone: forget it and use the default.
        let _ = registry::delete_value(Root::Hkcu, REG_KEY, REG_VALUE, View::Bit64);
    }
    if source.is_override() {
        // A fresh override folder behaves like a fresh install folder.
        let _ = fs::create_dir_all(&path);
    }
    set_source(source);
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
    set_source(if same_path(target, &default_dir()) {
        DirSource::Default
    } else {
        DirSource::Registry
    });
    set_cached_dir(target.to_path_buf());
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{DirSource, is_inside, move_items, resolve_data_dir, same_path, take_data_dir_arg};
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
        assert!(std::fs::create_dir_all(old.join("disk-cache")).is_ok());
        for (path, body) in [
            (old.join("pergo.config.json"), "{}"),
            (old.join("cache.json"), "[]"),
            (old.join("release-cache.json"), "{}"),
            (old.join("autorun-cache.json"), "{}"),
            (old.join("disk-cache").join("c.bin"), "snapshot"),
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
        assert_eq!(moved, Ok(13));
        assert!(target.join("pergo.config.json").is_file());
        assert!(target.join("autorun-cache.json").is_file());
        assert!(target.join("disk-cache").join("c.bin").is_file());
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
    fn resolution_prefers_flag_then_env_then_registry_then_default() {
        let default = Path::new(r"C:\AppData\pergo");
        let flag = Some(PathBuf::from(r"C:\flag"));
        let env = Some(PathBuf::from(r"C:\env"));
        let registry = Some(PathBuf::from(r"C:\saved"));

        let (path, source, stale) =
            resolve_data_dir(flag.clone(), env.clone(), registry.clone(), true, default);
        assert_eq!(path, PathBuf::from(r"C:\flag"));
        assert_eq!(source, DirSource::Flag);
        assert!(!stale);

        let (path, source, stale) =
            resolve_data_dir(None, env.clone(), registry.clone(), true, default);
        assert_eq!(path, PathBuf::from(r"C:\env"));
        assert_eq!(source, DirSource::Env);
        assert!(!stale);

        let (path, source, stale) = resolve_data_dir(None, None, registry.clone(), true, default);
        assert_eq!(path, PathBuf::from(r"C:\saved"));
        assert_eq!(source, DirSource::Registry);
        assert!(!stale);

        let (path, source, stale) = resolve_data_dir(None, None, None, false, default);
        assert_eq!(path, default.to_path_buf());
        assert_eq!(source, DirSource::Default);
        assert!(!stale);
    }

    #[test]
    fn resolution_only_flags_stale_registry_without_an_override() {
        let default = Path::new(r"C:\AppData\pergo");
        let registry = Some(PathBuf::from(r"C:\gone"));

        // Saved folder missing, no override: fall back and forget the value.
        let (path, source, stale) = resolve_data_dir(None, None, registry.clone(), false, default);
        assert_eq!(path, default.to_path_buf());
        assert_eq!(source, DirSource::Default);
        assert!(stale);

        // With an override the stale value is left alone for later sessions.
        let (_, source, stale) = resolve_data_dir(
            Some(PathBuf::from(r"C:\flag")),
            None,
            registry,
            false,
            default,
        );
        assert_eq!(source, DirSource::Flag);
        assert!(!stale);
    }

    #[test]
    fn take_data_dir_arg_strips_space_and_equals_forms() {
        let mut args = vec![
            "pergo".to_string(),
            "--data-dir".to_string(),
            r"C:\data".to_string(),
            "agent".to_string(),
            "updates".to_string(),
        ];
        let taken = take_data_dir_arg(&mut args);
        assert_eq!(taken.ok().flatten(), Some(PathBuf::from(r"C:\data")));
        assert_eq!(args.get(1).map(String::as_str), Some("agent"));

        let mut args = vec![
            "pergo".to_string(),
            r"--data-dir=C:\other".to_string(),
            "--list".to_string(),
        ];
        let taken = take_data_dir_arg(&mut args);
        assert_eq!(taken.ok().flatten(), Some(PathBuf::from(r"C:\other")));
        assert_eq!(args.get(1).map(String::as_str), Some("--list"));
    }

    #[test]
    fn take_data_dir_arg_first_wins_and_removes_duplicates() {
        let mut args = vec![
            "pergo".to_string(),
            r"--data-dir=C:\one".to_string(),
            "--data-dir".to_string(),
            r"C:\two".to_string(),
        ];
        let taken = take_data_dir_arg(&mut args);
        assert_eq!(taken.ok().flatten(), Some(PathBuf::from(r"C:\one")));
        assert_eq!(args, vec!["pergo".to_string()]);
    }

    #[test]
    fn take_data_dir_arg_rejects_missing_and_empty_values() {
        let mut args = vec!["pergo".to_string(), "--data-dir".to_string()];
        assert!(take_data_dir_arg(&mut args).is_err());

        let mut args = vec![
            "pergo".to_string(),
            "--data-dir".to_string(),
            "--list".to_string(),
        ];
        assert!(take_data_dir_arg(&mut args).is_err());

        let mut args = vec!["pergo".to_string(), "--data-dir=".to_string()];
        assert!(take_data_dir_arg(&mut args).is_err());

        let mut args = vec!["pergo".to_string(), "--list".to_string()];
        assert_eq!(take_data_dir_arg(&mut args).ok().flatten(), None);
        assert_eq!(args.len(), 2);
    }

    #[test]
    fn take_data_dir_arg_absolutizes_relative_paths() {
        let mut args = vec![
            "pergo".to_string(),
            "--data-dir".to_string(),
            "relative-data".to_string(),
        ];
        let taken = take_data_dir_arg(&mut args).ok().flatten();
        let Some(path) = taken else {
            panic!("relative --data-dir must resolve");
        };
        assert!(path.is_absolute());
        assert!(path.ends_with("relative-data"));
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
