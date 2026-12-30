//! Fixed junk file locations. Environment roots are expanded here so the
//! scanner in [`super::junk`] only works with resolved paths.

use crate::base::model::JunkCategory;
use crate::base::util;
use std::path::{Path, PathBuf};

/// One junk group definition with its resolved root paths.
pub(super) struct TargetDef {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) category: JunkCategory,
    pub(super) recycle: bool,
    pub(super) roots: Vec<PathBuf>,
}

/// Cache folders inside one Chromium profile root, including `History Provider
/// Cache`, shader caches, and the Service Worker script cache.
pub(super) fn chromium_profile_cache_roots(profile: &Path) -> Vec<PathBuf> {
    vec![
        profile.join("Cache").join("Cache_Data"),
        profile.join("Code Cache"),
        profile.join("GPUCache"),
        profile.join("Media Cache"),
        profile.join("History Provider Cache"),
        profile.join("Service Worker").join("CacheStorage"),
        profile.join("Service Worker").join("ScriptCache"),
        profile.join("ShaderCache"),
        profile.join("GrShaderCache"),
        profile.join("GraphiteDawnCache"),
    ]
}

pub(super) fn browser_cache_roots(local: &Path, vendor: &[&str]) -> Vec<PathBuf> {
    let mut user_data = local.to_path_buf();
    for part in vendor {
        user_data.push(part);
    }
    user_data.push("User Data");
    let profile = user_data.join("*");
    let mut roots = chromium_profile_cache_roots(&profile);
    roots.push(user_data.join("GrShaderCache"));
    roots.push(user_data.join("ShaderCache"));
    roots.push(user_data.join("GraphiteDawnCache"));
    roots
}

pub(super) fn targets() -> Vec<TargetDef> {
    targets_with(&util::env_path)
}

pub(super) fn targets_with(lookup: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<TargetDef> {
    let mut out = Vec::new();
    if let Some(temp) = lookup("TEMP") {
        out.push(TargetDef {
            id: "user-temp",
            name: "User temp files",
            category: JunkCategory::UserTemp,
            recycle: false,
            roots: vec![temp],
        });
    }
    if let Some(root) = lookup("SystemRoot") {
        out.push(TargetDef {
            id: "windows-temp",
            name: "Windows temp files",
            category: JunkCategory::WindowsTemp,
            recycle: false,
            roots: vec![root.join("Temp")],
        });
        out.push(TargetDef {
            id: "windows-update-cache",
            name: "Windows Update cache",
            category: JunkCategory::UpdateCache,
            recycle: false,
            roots: vec![root.join("SoftwareDistribution").join("Download")],
        });
        out.push(TargetDef {
            id: "prefetch",
            name: "Prefetch files",
            category: JunkCategory::Prefetch,
            recycle: false,
            roots: vec![root.join("Prefetch")],
        });
        // Known memory dump locations. Only fixed system dump folders are
        // scanned; drive roots are never traversed.
        let mut dumps = vec![root.join("Minidump")];
        if root.join("MEMORY.DMP").is_file() {
            dumps.push(root.join("MEMORY.DMP"));
        }
        dumps.push(root.join("LiveKernelReports"));
        out.push(TargetDef {
            id: "system-dumps",
            name: "System memory dumps",
            category: JunkCategory::CrashDumps,
            recycle: false,
            roots: dumps,
        });
    }
    if let Some(local) = lookup("LOCALAPPDATA") {
        out.push(TargetDef {
            id: "edge-cache",
            name: "Edge cache",
            category: JunkCategory::BrowserCache,
            recycle: false,
            roots: browser_cache_roots(&local, &["Microsoft", "Edge"]),
        });
        out.push(TargetDef {
            id: "chrome-cache",
            name: "Chrome cache",
            category: JunkCategory::BrowserCache,
            recycle: false,
            roots: browser_cache_roots(&local, &["Google", "Chrome"]),
        });
        out.push(TargetDef {
            id: "brave-cache",
            name: "Brave cache",
            category: JunkCategory::BrowserCache,
            recycle: false,
            roots: browser_cache_roots(&local, &["BraveSoftware", "Brave-Browser"]),
        });
        out.push(TargetDef {
            id: "vivaldi-cache",
            name: "Vivaldi cache",
            category: JunkCategory::BrowserCache,
            recycle: false,
            roots: browser_cache_roots(&local, &["Vivaldi"]),
        });
        out.push(TargetDef {
            id: "inet-cache",
            name: "Windows internet cache",
            category: JunkCategory::BrowserCache,
            recycle: false,
            roots: vec![local.join("Microsoft").join("Windows").join("INetCache")],
        });
        out.push(TargetDef {
            id: "feeds-cache",
            name: "Windows feeds cache",
            category: JunkCategory::BrowserCache,
            recycle: false,
            roots: vec![local.join("Microsoft").join("Feeds Cache")],
        });
        out.push(TargetDef {
            id: "shader-cache",
            name: "Graphics shader cache",
            category: JunkCategory::ShaderCache,
            recycle: false,
            roots: vec![
                local.join("D3DSCache"),
                local.join("NVIDIA").join("DXCache"),
                local.join("NVIDIA").join("GLCache"),
                local.join("AMD").join("DxCache"),
                local.join("Intel").join("ShaderCache"),
            ],
        });
        out.push(TargetDef {
            id: "firefox-cache-local",
            name: "Firefox cache",
            category: JunkCategory::BrowserCache,
            recycle: false,
            roots: vec![
                local
                    .join("Mozilla")
                    .join("Firefox")
                    .join("Profiles")
                    .join("*")
                    .join("cache2"),
            ],
        });
        let mut crash = vec![
            local.join("CrashDumps"),
            local
                .join("Microsoft")
                .join("Windows")
                .join("WER")
                .join("ReportArchive"),
            local
                .join("Microsoft")
                .join("Windows")
                .join("WER")
                .join("ReportQueue"),
            local
                .join("Microsoft")
                .join("Windows")
                .join("WER")
                .join("Temp"),
        ];
        if let Some(program_data) = lookup("PROGRAMDATA") {
            let wer = program_data.join("Microsoft").join("Windows").join("WER");
            crash.push(wer.join("ReportArchive"));
            crash.push(wer.join("ReportQueue"));
            crash.push(wer.join("Temp"));
        }
        out.push(TargetDef {
            id: "crash-dumps",
            name: "Crash dumps and error reports",
            category: JunkCategory::CrashDumps,
            recycle: false,
            roots: crash,
        });
        let explorer = local.join("Microsoft").join("Windows").join("Explorer");
        out.push(TargetDef {
            id: "explorer-cache",
            name: "Thumbnail and icon cache",
            category: JunkCategory::ExplorerCache,
            recycle: false,
            roots: vec![
                explorer.join("thumbcache_*.db"),
                explorer.join("iconcache_*.db"),
            ],
        });
        if let Some(profile) = lookup("USERPROFILE") {
            out.push(TargetDef {
                id: "low-internet-cache",
                name: "Internet Explorer DOM store",
                category: JunkCategory::BrowserCache,
                recycle: false,
                roots: vec![
                    profile
                        .join("AppData")
                        .join("LocalLow")
                        .join("Microsoft")
                        .join("Internet Explorer")
                        .join("DOMStore"),
                ],
            });
        }
    }
    if let Some(roaming) = lookup("APPDATA") {
        out.push(TargetDef {
            id: "firefox-cache-roaming",
            name: "Firefox startup cache",
            category: JunkCategory::BrowserCache,
            recycle: false,
            roots: vec![
                roaming
                    .join("Mozilla")
                    .join("Firefox")
                    .join("Profiles")
                    .join("*")
                    .join("startupCache"),
            ],
        });
        out.push(TargetDef {
            id: "recent-files",
            name: "Recent files",
            category: JunkCategory::RecentFiles,
            recycle: false,
            roots: vec![roaming.join("Microsoft").join("Windows").join("Recent")],
        });
        let mut opera_roots =
            chromium_profile_cache_roots(&roaming.join("Opera Software").join("Opera Stable"));
        opera_roots.extend(chromium_profile_cache_roots(
            &roaming.join("Opera Software").join("Opera GX Stable"),
        ));
        out.push(TargetDef {
            id: "opera-cache",
            name: "Opera cache",
            category: JunkCategory::BrowserCache,
            recycle: false,
            roots: opera_roots,
        });
    }
    out.push(TargetDef {
        id: "recycle-bin",
        name: "Recycle bin",
        category: JunkCategory::RecycleBin,
        recycle: true,
        roots: Vec::new(),
    });
    out
}
