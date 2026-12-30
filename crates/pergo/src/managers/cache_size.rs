//! Package manager cache folders and their byte/file totals.

use super::command;
use crate::base::{elevate, util};
use std::collections::HashSet;
use std::path::PathBuf;

/// Byte and file count of the cache that clearing `name` removes.
/// Unknown managers and missing folders return `(0, 0)`.
pub fn cache_stats(name: &str) -> (u64, usize) {
    let mut bytes = 0u64;
    let mut files = 0usize;
    let mut seen = HashSet::new();
    for dir in cache_dirs(name) {
        if !seen.insert(dir.clone()) {
            continue;
        }
        let (b, f) = util::dir_stats(&dir);
        bytes += b;
        files += f;
    }
    (bytes, files)
}

fn cache_dirs(name: &str) -> Vec<PathBuf> {
    let env = &|key: &str| util::env_path(key);
    match name {
        "scoop" => scoop_cache_dir(env).into_iter().collect(),
        "choco" => choco_cache_dirs(env, elevate::is_elevated()),
        "npm" => npm_cache_dir(
            env("npm_config_cache")
                .or_else(|| cli_path("npm", &["config", "get", "cache"]))
                .or_else(|| local_app_data(env, &["npm-cache"])),
        )
        .into_iter()
        .collect(),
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

/// npm's content cache folder inside its cache root. `npm cache clean --force`
/// deletes only `_cacache`; the `_npx` packages, `_prebuilds`, and `_logs`
/// beside it stay.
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
    use super::{choco_cache_dirs, npm_cache_dir, parse_cli_path, pnpm_cache_dir};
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
