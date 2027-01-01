//! Leftover analysis for uninstalled programs.
//!
//! Rules:
//! - Tokens come from the program name, filtered name words, and publisher
//!   words.
//! - Short tokens and common stop words are ignored.
//! - Matching is case-insensitive substring matching with an optional
//!   word-start check.
//! - Known registry and filesystem locations are scanned. Unsafe folders are
//!   skipped.
//! - `Guard` blocks keys, names, folders, and text owned by other installed
//!   programs. `scan_targets` is the entry point used by `leftover`.
//! - Tests inject a fake registry and a temporary filesystem with
//!   `Scan::with_parts`. Production uses `RealRegistry` and `FsRoots`.

use crate::base::model::{CleanupTarget, LeftoverItem};
use crate::base::util;
use crate::system::registry::{self, Root, View};
use guard::{Guard, GuardBase};
use scan::Scan;
use std::path::PathBuf;

mod guard;
mod scan;
#[cfg(test)]
mod tests;
mod tokens;
mod version;

#[cfg(test)]
pub use tokens::Tokens;
pub use tokens::tokens_for_registry;

fn preview(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() > 100 {
        let short: String = trimmed.chars().take(97).collect();
        format!("{short}...")
    } else {
        trimmed.to_string()
    }
}

/// Handle to a registry key opened by the scanner backend.
enum RegHandle {
    Real(registry::RegKey),
    #[cfg(test)]
    Fake(String),
}

/// Registry reads used by the scan. Tests provide an in-memory backend so the
/// full key rules run without touching the real registry.
trait RegistryAccess {
    fn open(&self, root: Root, path: &str, view: View) -> Option<RegHandle>;
    fn subkeys(&self, key: &RegHandle) -> Vec<String>;
    fn values(&self, key: &RegHandle) -> Vec<(String, String)>;
    fn get_string(&self, key: &RegHandle, name: &str) -> Option<String>;
}

struct RealRegistry;

impl RegistryAccess for RealRegistry {
    fn open(&self, root: Root, path: &str, view: View) -> Option<RegHandle> {
        registry::open(root, path, view).map(RegHandle::Real)
    }

    fn subkeys(&self, key: &RegHandle) -> Vec<String> {
        match key {
            RegHandle::Real(key) => registry::subkeys(key),
            #[cfg(test)]
            RegHandle::Fake(_) => Vec::new(),
        }
    }

    fn values(&self, key: &RegHandle) -> Vec<(String, String)> {
        match key {
            RegHandle::Real(key) => registry::values(key),
            #[cfg(test)]
            RegHandle::Fake(_) => Vec::new(),
        }
    }

    fn get_string(&self, key: &RegHandle, name: &str) -> Option<String> {
        match key {
            RegHandle::Real(key) => registry::get_string(key, name),
            #[cfg(test)]
            RegHandle::Fake(_) => None,
        }
    }
}

/// Filesystem roots used by the scanner. Tests pass controlled folders.
#[derive(Default)]
struct FsRoots {
    roaming: Option<PathBuf>,
    program_data: Option<PathBuf>,
    local: Option<PathBuf>,
    user_profile: Option<PathBuf>,
    public: Option<PathBuf>,
    program_files: Vec<PathBuf>,
}

impl FsRoots {
    fn from_env() -> Self {
        let mut program_files = Vec::new();
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(root) = util::env_path(var) {
                program_files.push(root);
            }
        }
        Self {
            roaming: util::env_path("APPDATA"),
            program_data: util::env_path("PROGRAMDATA"),
            local: util::env_path("LOCALAPPDATA"),
            user_profile: util::env_path("USERPROFILE"),
            public: util::env_path("PUBLIC"),
            program_files,
        }
    }
}

fn run_scan(scan: &mut Scan, target: &CleanupTarget) -> Vec<LeftoverItem> {
    scan.push_exact_paths(target);
    scan.scan_store(target);
    if !scan.tokens.is_empty() {
        scan.scan_registry_locations();
        scan.scan_filesystem();
        scan.finish();
    }
    let mut items = std::mem::take(&mut scan.items);
    items.sort_by(|a, b| {
        a.kind
            .order()
            .cmp(&b.kind.order())
            .then_with(|| util::cmp_ascii_lowercase(&a.path, &b.path))
    });
    items
}

/// Scan leftovers for several targets. The installed-program guard base is
/// loaded once and shared; targets are scanned in parallel.
pub fn scan_targets(targets: &[CleanupTarget]) -> Vec<LeftoverItem> {
    if targets.is_empty() {
        return Vec::new();
    }
    let base = GuardBase::load();
    let workers = targets
        .len()
        .min(4)
        .min(std::thread::available_parallelism().map_or(1, std::num::NonZero::get));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (tx, rx) = std::sync::mpsc::channel::<Vec<LeftoverItem>>();
    if workers <= 1 {
        let mut out = Vec::new();
        for target in targets {
            let mut scan = Scan::with_parts(
                target,
                Guard::from_base(&base, target),
                Box::new(RealRegistry),
            );
            out.extend(run_scan(&mut scan, target));
        }
        return out;
    }
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let tx = tx.clone();
            let next = &next;
            let base = &base;
            scope.spawn(move || {
                loop {
                    let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(target) = targets.get(idx) else {
                        break;
                    };
                    let mut scan = Scan::with_parts(
                        target,
                        Guard::from_base(base, target),
                        Box::new(RealRegistry),
                    );
                    let _ = tx.send(run_scan(&mut scan, target));
                }
            });
        }
        drop(tx);
        let mut out = Vec::new();
        for items in rx {
            out.extend(items);
        }
        out
    })
}
