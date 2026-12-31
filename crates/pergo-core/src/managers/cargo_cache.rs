//! Cargo cache folder cleanup.
//!
//! Cargo has no cache clean command, so pergo deletes the crate cache
//! folders directly. The Cargo manager backend lives in `cargo.rs`.

use crate::base::cancel;
use crate::base::util;
use std::path::PathBuf;

/// Cargo cache folders: downloaded crates (`registry\cache`) and unpacked
/// crate sources (`registry\src`). The registry `index` folder stays.
pub fn cache_dirs(env: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let home = env("CARGO_HOME").or_else(|| env("USERPROFILE").map(|p| p.join(".cargo")));
    let Some(home) = home else {
        return Vec::new();
    };
    let registry = home.join("registry");
    vec![registry.join("cache"), registry.join("src")]
}

/// Delete the cargo cache folders, sending each step to `out`. Returns
/// `Ok(true)` when there is nothing left to clear.
pub fn clear(out: &mut dyn FnMut(String)) -> Result<bool, String> {
    let dirs = cache_dirs(&|key| util::env_path(key));
    clear_dirs(&dirs, "cargo", out)
}

/// Delete each of `dirs`, sending each step to `out`. Shared with the npx
/// exec cache cleanup, which deletes its folders the same way.
pub(crate) fn clear_dirs(
    dirs: &[PathBuf],
    label: &str,
    out: &mut dyn FnMut(String),
) -> Result<bool, String> {
    let mut removed = 0usize;
    let mut failed = 0usize;
    for dir in dirs {
        if cancel::is_cancelled() {
            return Err("stopped".to_string());
        }
        if !dir.is_dir() {
            continue;
        }
        out(format!("Deleting {}", dir.display()));
        match util::delete_path_permanent(dir) {
            Ok(()) => removed += 1,
            Err(e) if e == "stopped" => return Err(e),
            Err(e) => {
                failed += 1;
                out(format!("    FAIL {e}"));
            }
        }
    }
    if failed > 0 {
        let word = if failed == 1 { "folder" } else { "folders" };
        return Err(format!("{failed} {word} could not be deleted"));
    }
    if removed == 0 {
        out(format!("No {label} cache folders found."));
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{cache_dirs, clear_dirs};
    use crate::base::cancel::{self, TEST_LOCK};
    use std::path::PathBuf;

    #[test]
    fn cache_dirs_use_cargo_home_or_profile() {
        let env = |key: &str| match key {
            "CARGO_HOME" => Some(PathBuf::from(r"D:\cargo")),
            "USERPROFILE" => Some(PathBuf::from(r"C:\Users\A")),
            _ => None,
        };
        assert_eq!(
            cache_dirs(&env),
            vec![
                PathBuf::from(r"D:\cargo\registry\cache"),
                PathBuf::from(r"D:\cargo\registry\src"),
            ]
        );
        let env = |key: &str| match key {
            "USERPROFILE" => Some(PathBuf::from(r"C:\Users\A")),
            _ => None,
        };
        assert_eq!(
            cache_dirs(&env),
            vec![
                PathBuf::from(r"C:\Users\A\.cargo\registry\cache"),
                PathBuf::from(r"C:\Users\A\.cargo\registry\src"),
            ]
        );
        let empty = |_: &str| None;
        assert_eq!(cache_dirs(&empty), Vec::<PathBuf>::new());
    }

    #[test]
    fn clear_dirs_removes_cache_and_src_but_keeps_index() {
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cancel::reset();
        let base = std::env::temp_dir().join(format!("pergo-cargo-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let registry = base.join("registry");
        let crate_cache = registry.join("cache").join("index.crates.io-abc");
        let crate_src = registry
            .join("src")
            .join("index.crates.io-abc")
            .join("serde-1.0.0");
        let index = registry.join("index").join("index.crates.io-abc");
        assert!(std::fs::create_dir_all(&crate_cache).is_ok());
        assert!(std::fs::create_dir_all(&crate_src).is_ok());
        assert!(std::fs::create_dir_all(&index).is_ok());
        assert!(std::fs::write(crate_cache.join("serde-1.0.0.crate"), b"crate").is_ok());
        assert!(std::fs::write(crate_src.join("lib.rs"), b"// src").is_ok());
        assert!(std::fs::write(index.join("config.json"), b"{}").is_ok());

        let dirs = vec![registry.join("cache"), registry.join("src")];
        let mut lines = Vec::new();
        let result = clear_dirs(&dirs, "cargo", &mut |line| lines.push(line));
        assert!(matches!(result, Ok(true)));
        assert!(lines.iter().any(|line| line.starts_with("Deleting ")));
        assert!(!registry.join("cache").exists());
        assert!(!registry.join("src").exists());
        assert!(index.join("config.json").is_file());

        let mut lines = Vec::new();
        let result = clear_dirs(&dirs, "cargo", &mut |line| lines.push(line));
        assert!(matches!(result, Ok(true)));
        assert!(
            lines
                .iter()
                .any(|line| line == "No cargo cache folders found.")
        );
        let _ = std::fs::remove_dir_all(&base);
        cancel::reset();
    }
}
