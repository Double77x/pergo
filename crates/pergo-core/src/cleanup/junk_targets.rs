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

/// Group id of the previous Windows installation (`Windows.old`).
pub(super) const WINDOWS_OLD_ID: &str = "windows-old";

impl TargetDef {
    /// Previous Windows installation data is opt-in: keeping it lets the
    /// user roll back a Windows upgrade, so the scan starts it unselected.
    pub(super) fn selected_by_default(&self) -> bool {
        self.id != WINDOWS_OLD_ID
    }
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

/// Cache folders inside one Electron app root (VS Code and forks,
/// Discord), whose profile files sit directly under the app folder:
/// the Chromium cache set plus `CachedData`.
pub(super) fn electron_cache_roots(app: &Path) -> Vec<PathBuf> {
    let mut roots = chromium_profile_cache_roots(app);
    roots.push(app.join("CachedData"));
    roots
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
        // Windows Setup and upgrade leftovers live beside the Windows folder
        // on the system drive. Removing them needs administrator rights on
        // most systems; an unelevated scan simply sees them as empty or
        // reports errors for protected entries.
        if let Some(drive) = root.parent() {
            let setup_roots = [
                "$WINDOWS.~BT",
                "$WINDOWS.~WS",
                "$WinREAgent",
                "$SysReset",
                "$GetCurrent",
                "ESD",
                "Windows10Upgrade",
            ]
            .into_iter()
            .map(|name| drive.join(name))
            .collect();
            out.push(TargetDef {
                id: "windows-setup-temp",
                name: "Windows setup temp files",
                category: JunkCategory::UpdateCache,
                recycle: false,
                roots: setup_roots,
            });
            out.push(TargetDef {
                id: WINDOWS_OLD_ID,
                name: "Previous Windows installation",
                category: JunkCategory::UpdateCache,
                recycle: false,
                roots: vec![drive.join("Windows.old")],
            });
        }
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
    if let Some(profile) = lookup("USERPROFILE") {
        out.push(TargetDef {
            id: "profile-cache",
            name: "Profile cache (.cache)",
            category: JunkCategory::ProfileCache,
            recycle: false,
            roots: vec![profile.join(".cache")],
        });
    }
    // Developer caches that no package-manager row covers. Each is a
    // regenerable cache by design (rebuilds and re-downloads), never
    // mixed with data folders such as Conda package stores (envs can
    // hardlink into them) or editor workspace storage.
    if let Some(go_cache) =
        lookup("GOCACHE").or_else(|| lookup("LOCALAPPDATA").map(|local| local.join("go-build")))
    {
        out.push(TargetDef {
            id: "go-build-cache",
            name: "Go build cache",
            category: JunkCategory::DevCache,
            recycle: false,
            roots: vec![go_cache],
        });
    }
    if let Some(local) = lookup("LOCALAPPDATA") {
        out.push(TargetDef {
            id: "playwright-cache",
            name: "Playwright browsers",
            category: JunkCategory::DevCache,
            recycle: false,
            roots: vec![
                lookup("PLAYWRIGHT_BROWSERS_PATH").unwrap_or_else(|| local.join("ms-playwright")),
            ],
        });
        out.push(TargetDef {
            id: "cypress-cache",
            name: "Cypress cache",
            category: JunkCategory::DevCache,
            recycle: false,
            roots: vec![local.join("Cypress").join("Cache")],
        });
        out.push(TargetDef {
            id: "poetry-cache",
            name: "Poetry cache",
            category: JunkCategory::DevCache,
            recycle: false,
            roots: vec![local.join("pypoetry").join("Cache")],
        });
        out.push(TargetDef {
            id: "jetbrains-cache",
            name: "JetBrains caches",
            category: JunkCategory::DevCache,
            recycle: false,
            roots: vec![local.join("JetBrains").join("*").join("caches")],
        });
    }
    if let Some(profile) = lookup("USERPROFILE") {
        let gradle_home = lookup("GRADLE_USER_HOME").unwrap_or_else(|| profile.join(".gradle"));
        out.push(TargetDef {
            id: "gradle-cache",
            name: "Gradle cache",
            category: JunkCategory::DevCache,
            recycle: false,
            roots: vec![gradle_home.join("caches")],
        });
        out.push(TargetDef {
            id: "maven-repository",
            name: "Maven repository",
            category: JunkCategory::DevCache,
            recycle: false,
            roots: vec![profile.join(".m2").join("repository")],
        });
        let nuget_packages =
            lookup("NUGET_PACKAGES").unwrap_or_else(|| profile.join(".nuget").join("packages"));
        out.push(TargetDef {
            id: "nuget-packages",
            name: "NuGet packages",
            category: JunkCategory::DevCache,
            recycle: false,
            roots: vec![nuget_packages],
        });
    }
    if let Some(roaming) = lookup("APPDATA") {
        for (id, name, folder) in [
            ("vscode-cache", "VS Code cache", "Code"),
            (
                "vscode-insiders-cache",
                "VS Code Insiders cache",
                "Code - Insiders",
            ),
            ("vscodium-cache", "VSCodium cache", "VSCodium"),
            ("cursor-cache", "Cursor cache", "Cursor"),
            ("windsurf-cache", "Windsurf cache", "Windsurf"),
            ("discord-cache", "Discord cache", "discord"),
        ] {
            out.push(TargetDef {
                id,
                name,
                category: JunkCategory::DevCache,
                recycle: false,
                roots: electron_cache_roots(&roaming.join(folder)),
            });
        }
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
