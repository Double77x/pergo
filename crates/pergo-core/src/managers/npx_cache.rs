//! npx exec cache cleanup.
//!
//! `npm cache clean` deletes only `_cacache`; the ephemeral packages
//! `npx` downloads into `_npx` stay, along with `_prebuilds` and
//! `_logs` beside it. There is no npm command for them, so pergo, like
//! the cargo cache, deletes those folders itself.

use std::path::PathBuf;

/// Folders beside npm's `_cacache` that `npm cache clean` leaves behind:
/// downloaded `npx` packages, node-gyp prebuilds, and npm debug logs.
pub fn cache_dirs_from_root(root: Option<PathBuf>) -> Vec<PathBuf> {
    match root {
        Some(root) => vec![
            root.join("_npx"),
            root.join("_prebuilds"),
            root.join("_logs"),
        ],
        None => Vec::new(),
    }
}

/// Delete the npx exec cache folders, sending each step to `out`. Returns
/// `Ok(true)` when there is nothing left to clear.
pub fn clear(out: &mut dyn FnMut(String)) -> Result<bool, String> {
    let root = super::cache_size::npm_cache_root(&|key| crate::base::util::env_path(key));
    let dirs = cache_dirs_from_root(root);
    super::cargo_cache::clear_dirs(&dirs, "npx", out)
}

#[cfg(test)]
mod tests {
    use super::cache_dirs_from_root;
    use std::path::PathBuf;

    #[test]
    fn cache_dirs_sit_beside_cacache_under_the_npm_root() {
        assert_eq!(
            cache_dirs_from_root(Some(PathBuf::from(r"C:\Users\A\AppData\Local\npm-cache"))),
            vec![
                PathBuf::from(r"C:\Users\A\AppData\Local\npm-cache\_npx"),
                PathBuf::from(r"C:\Users\A\AppData\Local\npm-cache\_prebuilds"),
                PathBuf::from(r"C:\Users\A\AppData\Local\npm-cache\_logs"),
            ]
        );
        assert_eq!(cache_dirs_from_root(None), Vec::<PathBuf>::new());
    }
}
