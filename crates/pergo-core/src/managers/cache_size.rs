//! Package manager cache folders and their byte/file totals.

use super::command;
use crate::base::{elevate, util};
use std::collections::HashSet;
use std::path::PathBuf;

/// Folders, bytes, and file count of the cache that clearing `name`
/// removes, so callers can both show the totals and open the folder.
pub struct CacheUsage {
    /// Folders checked for this cache, in priority order.
    pub dirs: Vec<PathBuf>,
    /// Total bytes in those folders.
    pub bytes: u64,
    /// Total file count in those folders.
    pub files: usize,
}

/// Measure the cache folders that clearing `name` removes. Unknown managers
/// have no folders and zero totals.
pub fn cache_usage(name: &str) -> CacheUsage {
    use rayon::prelude::*;
    let dirs = cache_dirs(name);
    let mut seen = HashSet::new();
    let unique: Vec<&PathBuf> = dirs.iter().filter(|dir| seen.insert(*dir)).collect();
    let measure = |dir: &PathBuf| util::dir_stats(dir);
    let (bytes, files) = if unique.len() < 2 {
        unique.iter().fold((0u64, 0usize), |(bytes, files), dir| {
            let (part_bytes, part_files) = measure(dir);
            (bytes + part_bytes, files + part_files)
        })
    } else {
        unique
            .par_iter()
            .map(|dir| measure(dir))
            .reduce(|| (0u64, 0usize), |a, b| (a.0 + b.0, a.1 + b.1))
    };
    CacheUsage { dirs, bytes, files }
}

/// Byte and file count of the cache that clearing `name` removes.
/// Unknown managers and missing folders return `(0, 0)`.
pub fn cache_stats(name: &str) -> (u64, usize) {
    let usage = cache_usage(name);
    (usage.bytes, usage.files)
}

fn cache_dirs(name: &str) -> Vec<PathBuf> {
    let env = &|key: &str| util::env_path(key);
    match name {
        "scoop" => scoop_cache_dir(env).into_iter().collect(),
        "choco" => choco_cache_dirs(env, elevate::is_elevated()),
        "npm" => npm_cache_dir(npm_cache_root(env)).into_iter().collect(),
        "npx" => super::npx_cache::cache_dirs_from_root(npm_cache_root(env)),
        "pnpm" => pnpm_cache_dir(cli_path("pnpm", &["cache", "path"]), env)
            .into_iter()
            .collect(),
        "pip" => env("PIP_CACHE_DIR")
            .or_else(|| cli_path("pip", &["cache", "dir"]))
            .or_else(|| local_app_data(env, &["pip", "cache"]))
            .into_iter()
            .collect(),
        "uv" => env("UV_CACHE_DIR")
            .or_else(|| cli_path("uv", &["cache", "dir"]))
            .or_else(|| local_app_data(env, &["uv", "cache"]))
            .into_iter()
            .collect(),
        "yarn" => local_app_data(env, &["Yarn", "Cache"])
            .into_iter()
            .collect(),
        "bun" => env("USERPROFILE")
            .map(|p| p.join(".bun").join("install").join("cache"))
            .into_iter()
            .collect(),
        "dotnet" => local_app_data(env, &["NuGet", "v3-cache"])
            .into_iter()
            .collect(),
        "cargo" => super::cargo_cache::cache_dirs(env),
        _ => Vec::new(),
    }
}

fn local_app_data(env: &dyn Fn(&str) -> Option<PathBuf>, parts: &[&str]) -> Option<PathBuf> {
    let base = env("LOCALAPPDATA")
        .or_else(|| env("USERPROFILE").map(|p| p.join("AppData").join("Local")))?;
    let mut path = base;
    for part in parts {
        path.push(part);
    }
    Some(path)
}

/// npm's cache root: the configured cache folder, from the environment,
/// npm's own config, or the default under `LocalAppData`. Shared by the
/// `_cacache` size and the `_npx` exec cache cleanup beside it.
pub(super) fn npm_cache_root(env: &dyn Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    env("npm_config_cache")
        .or_else(|| cli_path("npm", &["config", "get", "cache"]))
        .or_else(|| local_app_data(env, &["npm-cache"]))
}

/// npm's content cache folder inside its cache root. `npm cache clean --force`
/// deletes only `_cacache`; the `_npx` packages, `_prebuilds`, and `_logs`
/// beside it stay (the `npx` cache row covers those).
fn npm_cache_dir(root: Option<PathBuf>) -> Option<PathBuf> {
    root.map(|root| root.join("_cacache"))
}

/// pnpm's metadata cache folder. `pnpm cache path` reports it; older pnpm
/// versions keep it at `%LOCALAPPDATA%\pnpm-cache`.
fn pnpm_cache_dir(cli: Option<PathBuf>, env: &dyn Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    cli.or_else(|| local_app_data(env, &["pnpm-cache"]))
}

fn scoop_cache_dir(env: &dyn Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let root = env("SCOOP").or_else(|| env("USERPROFILE").map(|p| p.join("scoop")))?;
    Some(root.join("cache"))
}

/// Chocolatey keeps separate HTTP caches for the current user and the system.
/// `choco cache remove` always clears the user cache and clears the system
/// cache only from an elevated process.
fn choco_cache_dirs(env: &dyn Fn(&str) -> Option<PathBuf>, elevated: bool) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(profile) = env("USERPROFILE") {
        dirs.push(profile.join(".chocolatey").join("http-cache"));
    }
    if elevated && let Some(program_data) = env("PROGRAMDATA").or_else(|| env("ProgramData")) {
        dirs.push(program_data.join("ChocolateyHttpCache"));
    }
    dirs
}

fn cli_path(program: &str, args: &[&str]) -> Option<PathBuf> {
    let out = command(program).args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_cli_path(&String::from_utf8_lossy(&out.stdout))
}

fn parse_cli_path(text: &str) -> Option<PathBuf> {
    text.lines()
        .rev()
        .map(str::trim)
        .map(|line| line.trim_matches('"'))
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .find(|path| path.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::{choco_cache_dirs, npm_cache_dir, npm_cache_root, parse_cli_path, pnpm_cache_dir};
    use std::path::PathBuf;

    #[test]
    fn parses_last_absolute_path_from_cli_output() {
        let text = "warning: config loaded\r\nC:\\Users\\A\\AppData\\Local\\npm-cache\r\n\r\n";
        assert_eq!(
            parse_cli_path(text),
            Some(PathBuf::from(r"C:\Users\A\AppData\Local\npm-cache"))
        );
        assert_eq!(parse_cli_path("not installed"), None);
    }

    #[test]
    fn npm_cache_root_prefers_the_configured_cache() {
        let env = |key: &str| match key {
            "npm_config_cache" => Some(PathBuf::from(r"D:\npm-cache")),
            _ => None,
        };
        assert_eq!(npm_cache_root(&env), Some(PathBuf::from(r"D:\npm-cache")));
    }

    #[test]
    fn cacache_is_the_only_npm_cache_folder() {
        assert_eq!(npm_cache_dir(None), None);
        assert_eq!(
            npm_cache_dir(Some(PathBuf::from(r"C:\Users\A\AppData\Local\npm-cache"))),
            Some(PathBuf::from(
                r"C:\Users\A\AppData\Local\npm-cache\_cacache"
            ))
        );
    }

    #[test]
    fn prefers_cli_cache_path_with_local_fallback() {
        let env = |key: &str| match key {
            "LOCALAPPDATA" => Some(PathBuf::from(r"C:\Users\A\AppData\Local")),
            _ => None,
        };
        assert_eq!(
            pnpm_cache_dir(Some(PathBuf::from(r"D:\pnpm-cache")), &env),
            Some(PathBuf::from(r"D:\pnpm-cache"))
        );
        assert_eq!(
            pnpm_cache_dir(None, &env),
            Some(PathBuf::from(r"C:\Users\A\AppData\Local\pnpm-cache"))
        );
    }

    #[test]
    fn unknown_cache_has_no_folders_or_totals() {
        let usage = super::cache_usage("not-a-manager");
        assert_eq!(usage.dirs, Vec::<PathBuf>::new());
        assert_eq!((usage.bytes, usage.files), (0, 0));
    }

    #[test]
    fn choco_cache_dirs_follow_elevation_and_env() {
        let env = |key: &str| match key {
            "USERPROFILE" => Some(PathBuf::from(r"C:\Users\A")),
            "PROGRAMDATA" => Some(PathBuf::from(r"C:\ProgramData")),
            _ => None,
        };
        assert_eq!(
            choco_cache_dirs(&env, false),
            vec![PathBuf::from(r"C:\Users\A\.chocolatey\http-cache")]
        );
        assert_eq!(
            choco_cache_dirs(&env, true),
            vec![
                PathBuf::from(r"C:\Users\A\.chocolatey\http-cache"),
                PathBuf::from(r"C:\ProgramData\ChocolateyHttpCache"),
            ]
        );
    }
}
