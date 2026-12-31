//! Runtime version managers for the Runtimes tab: rustup, the Python
//! Install Manager (`py`), and fnm. Each tool is driven through its own
//! CLI; Pergo never edits PATH or the manager's config files itself.
//!
//! What "set default" means differs per tool and is reported honestly:
//! rustup and fnm have an explicit default command, while the Python
//! Install Manager picks its default (newest managed runtime) itself
//! and exposes no command to change it, so its rows carry a badge only.

use crate::managers::{command, curl_json, json_slice, run_checked};
use serde_json::Value;
use std::collections::HashMap;
use std::io::Read as _;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

/// Per-command timeout for detection probes. A manager CLI that hangs
/// (a prompt nobody can answer, a slow self-update) must degrade to
/// “not detected” instead of wedging the whole scan forever.
const DETECT_TIMEOUT: Duration = Duration::from_secs(8);
/// Timeout for remote version listings, which fetch registry indexes.
const REMOTE_TIMEOUT: Duration = Duration::from_secs(30);

/// One installed runtime version under a version manager.
#[derive(Clone, Debug, Default)]
pub struct RuntimeVersion {
    /// Display text for the version column.
    pub version: String,
    /// Command argument that identifies this version to the manager
    /// (toolchain name, `PyManager` tag, fnm version). May differ from the
    /// display text, e.g. `PyManager`'s `3.14-64` tag vs version `3.14.6`.
    pub spec: String,
    /// Secondary detail: managed-by company, toolchain host suffix,
    /// fnm aliases, or similar.
    pub detail: String,
    /// Release date `YYYY-MM-DD` when the manager's ecosystem publishes
    /// one (Node's dist index, python.org's FTP listings, rust dist
    /// manifests); empty when no source dates the version.
    pub released: String,
    /// Project or release-notes URL for the row's website action.
    pub website: String,
    /// Install location on disk when the manager reports one.
    pub location: String,
    /// Newer version available to update to, when known and newer than
    /// this install; empty when this is the latest or unknown.
    pub available: String,
    pub default: bool,
    /// False for runtimes the manager can see but does not manage
    /// (`PyManager`'s found installs): listed, but not actionable.
    pub managed: bool,
    pub selected: bool,
}

/// Detection and installed versions for one runtime manager.
#[derive(Clone, Debug)]
pub struct RuntimeToolState {
    pub tool: &'static str,
    pub label: &'static str,
    pub program_version: String,
    pub versions: Vec<RuntimeVersion>,
    /// fnm only: no `fnm env` hook in either PowerShell profile, so
    /// “Set default” cannot affect new shells yet.
    pub fnm_hook_missing: bool,
}

/// One installable version from a manager's remote list.
#[derive(Clone, Debug, Default)]
pub struct RuntimeAvailableVersion {
    /// Argument to pass to the manager's install command.
    pub spec: String,
    pub label: String,
}

/// A titled group of installable versions for the picker modal:
/// Suggested / LTS / Stable / Pre-release for Node, per-series groups
/// for Python, Channels for rustup. Groups are prefiltered to this
/// machine (architecture variants the machine cannot use are dropped).
#[derive(Clone, Debug, Default)]
pub struct AvailableSection {
    pub title: String,
    pub items: Vec<RuntimeAvailableVersion>,
}

/// An action to run for one runtime manager. Long actions stream their
/// output to the log through the shared job machinery.
#[derive(Clone, Debug)]
pub enum RuntimeAction {
    Install(String),
    Uninstall(Vec<String>),
    SetDefault(String),
}

impl RuntimeAction {
    /// Short verb phrase for log lines, e.g. `Install 3.13`.
    pub fn label(&self) -> String {
        match self {
            RuntimeAction::Install(version) => format!("Install {version}"),
            RuntimeAction::Uninstall(versions) => {
                format!("Uninstall {}", versions.join(", "))
            }
            RuntimeAction::SetDefault(version) => format!("Set default {version}"),
        }
    }
}

/// Every runtime manager the Runtimes tab knows, in display order.
pub const TOOL_IDS: [&str; 6] = ["rustup", "pymanager", "uvpython", "pyenv", "fnm", "nvm"];

/// A runtime manager offered for one-click install through winget from
/// the Runtimes sidebar.
pub struct ManagerInstall {
    pub tool: &'static str,
    pub label: &'static str,
    pub winget_id: &'static str,
    pub blurb: &'static str,
}

/// The trusted runtime managers the Runtimes tab can manage, with the
/// winget package that installs each one.
pub const MANAGER_INSTALLS: &[ManagerInstall] = &[
    ManagerInstall {
        tool: "rustup",
        label: "Rust (rustup)",
        winget_id: "Rustlang.Rustup",
        blurb: "Rust toolchains: stable, beta, nightly, and pinned versions.",
    },
    ManagerInstall {
        tool: "pymanager",
        label: "Python (Install Manager)",
        winget_id: "Python.PythonInstallManager",
        blurb: "Official Python Install Manager: CPython versions by tag.",
    },
    ManagerInstall {
        tool: "fnm",
        label: "Node (fnm)",
        winget_id: "Schniz.fnm",
        blurb: "Node.js versions: install, set default, and uninstall.",
    },
    ManagerInstall {
        tool: "uvpython",
        label: "Python (uv)",
        winget_id: "astral-sh.uv",
        blurb: "uv-managed CPython installs, pinned per user with uv itself.",
    },
    ManagerInstall {
        tool: "nvm",
        label: "Node (nvm-windows)",
        winget_id: "CoreyButler.NVMforWindows",
        blurb: "Node.js versions switched by symlink. Needs an elevated shell.",
    },
];

fn find_in_dirs(name: &str, dirs: &[PathBuf]) -> bool {
    dirs.iter().any(|dir| {
        [
            format!("{name}.exe"),
            format!("{name}.cmd"),
            name.to_string(),
        ]
        .iter()
        .any(|file| dir.join(file).is_file())
    })
}

/// Resolve how to invoke a tool's program. The bare name wins when it is
/// on PATH; otherwise the tool's well-known install locations are tried,
/// so a manager installed moments ago (winget updated the registry PATH,
/// not this process's environment) is usable in the same session.
pub fn program_for(tool: &str) -> String {
    let bare = match tool {
        "rustup" => "rustup",
        "pymanager" => "py",
        "uvpython" => "uv",
        "pyenv" => "pyenv",
        "fnm" => "fnm",
        "nvm" => "nvm",
        _ => return tool.to_string(),
    };
    let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map_or_else(Vec::new, |path| std::env::split_paths(&path).collect());
    if find_in_dirs(bare, &path_dirs) {
        return bare.to_string();
    }
    for candidate in fallback_paths(tool) {
        if candidate.is_file() {
            return candidate.display().to_string();
        }
    }
    bare.to_string()
}

fn fallback_paths(tool: &str) -> Vec<PathBuf> {
    let home = crate::base::util::env_path("USERPROFILE");
    let local_app_data = crate::base::util::env_path("LOCALAPPDATA");
    match tool {
        "rustup" => {
            let cargo_home = crate::base::util::env_path("CARGO_HOME")
                .or_else(|| home.as_ref().map(|h| h.join(".cargo")));
            let rustup_home = crate::base::util::env_path("RUSTUP_HOME")
                .or_else(|| home.as_ref().map(|h| h.join(".rustup")));
            let mut paths = Vec::new();
            if let Some(dir) = cargo_home {
                paths.push(dir.join("bin").join("rustup.exe"));
            }
            if let Some(dir) = rustup_home {
                paths.push(dir.join("bin").join("rustup.exe"));
            }
            paths
        }
        "pymanager" => {
            let mut paths = Vec::new();
            if let Some(base) = &local_app_data {
                paths.push(base.join("Microsoft").join("WindowsApps").join("py.exe"));
                paths.push(
                    base.join("Programs")
                        .join("Python")
                        .join("Launcher")
                        .join("py.exe"),
                );
            }
            paths
        }
        "uvpython" => {
            let mut paths = Vec::new();
            if let Some(home) = &home {
                paths.push(home.join(".local").join("bin").join("uv.exe"));
                paths.push(home.join(".cargo").join("bin").join("uv.exe"));
            }
            paths
        }
        "pyenv" => {
            let pyenv_home = crate::base::util::env_path("PYENV_HOME")
                .or_else(|| home.as_ref().map(|h| h.join(".pyenv").join("pyenv-win")));
            match pyenv_home {
                Some(dir) => vec![dir.join("bin").join("pyenv.bat")],
                None => Vec::new(),
            }
        }
        "nvm" => {
            let nvm_home = crate::base::util::env_path("NVM_HOME")
                .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData\nvm"));
            vec![nvm_home.join("nvm.exe")]
        }
        "fnm" => {
            let mut paths = Vec::new();
            if let Some(base) = &local_app_data {
                paths.push(
                    base.join("Microsoft")
                        .join("WinGet")
                        .join("Links")
                        .join("fnm.exe"),
                );
                let packages = base.join("Microsoft").join("WinGet").join("Packages");
                if let Ok(entries) = std::fs::read_dir(&packages) {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if name.starts_with("Schniz.fnm_") {
                            paths.push(entry.path().join("fnm.exe"));
                        }
                    }
                }
            }
            paths
        }
        _ => Vec::new(),
    }
}

/// Detect one runtime manager (by id) with its installed versions:
/// `Some` only when the manager's program answers. Runs the manager's
/// CLI with stdin closed and a timeout; callers run this on background
/// threads, one per tool, so a slow tool delays only itself.
pub fn detect_tool(tool: &str) -> Option<RuntimeToolState> {
    match tool {
        "rustup" => detect_rustup(),
        "pymanager" => detect_pymanager(),
        "uvpython" => detect_uvpython(),
        "pyenv" => detect_pyenv(),
        "fnm" => detect_fnm(),
        "nvm" => detect_nvm(),
        _ => None,
    }
}

/// Run a probe command with stdin closed (never an interactive prompt)
/// and a hard deadline; stdout is drained on a reader thread so a full
/// pipe cannot deadlock the wait.
fn run_output(program: &str, args: &[&str], timeout: Duration) -> Option<String> {
    let mut child = command(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = reader.join().ok()?;
                return status
                    .success()
                    .then(|| String::from_utf8_lossy(&bytes).into_owned());
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
            Err(_) => {
                let _ = child.kill();
                let _ = reader.join();
                return None;
            }
        }
    }
}

/// First semver-looking token in a `--version` output.
fn version_token(text: &str) -> Option<String> {
    for token in text.split_whitespace() {
        let token = token.trim_matches(|c: char| c == 'v' || c == '(' || c == ')');
        let version: String = token
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if version.contains('.') && version.starts_with(|c: char| c.is_ascii_digit()) {
            return Some(version.trim_end_matches('.').to_string());
        }
    }
    None
}

fn detect_rustup() -> Option<RuntimeToolState> {
    let program = program_for("rustup");
    let version = version_token(&run_output(&program, &["--version"], DETECT_TIMEOUT)?)?;
    let list = run_output(&program, &["toolchain", "list"], DETECT_TIMEOUT).unwrap_or_default();
    let mut versions = parse_rustup_list(&list);
    // Dates and the latest-stable manifest fetch in parallel: each is a
    // network round trip, and sequential stalls would stretch a scan
    // toward a minute for no reason.
    let mut channels: Vec<String> = Vec::new();
    for version in &versions {
        let channel = rust_channel(&version.spec).to_string();
        if !channels.contains(&channel) {
            channels.push(channel);
        }
    }
    let (latest_stable, dates): (String, HashMap<String, String>) = std::thread::scope(|scope| {
        let latest = scope.spawn(latest_rust_stable);
        let mut handles = Vec::new();
        for channel in &channels {
            handles.push((
                channel.clone(),
                scope.spawn(move || rust_release_date(channel)),
            ));
        }
        let latest_stable = latest.join().unwrap_or_default();
        let dates = handles
            .into_iter()
            .filter_map(|(channel, handle)| handle.join().ok().map(|date| (channel, date)))
            .collect();
        (latest_stable, dates)
    });
    for version in &mut versions {
        version.website = "https://www.rust-lang.org".to_string();
        version.location = rustup_toolchain_dir(&version.spec);
        let channel = rust_channel(&version.spec);
        version.released = dates.get(channel).cloned().unwrap_or_default();
        // Update-to-latest only has meaning for stable and pinned
        // version toolchains; beta/nightly/custom always float.
        if matches!(channel, "stable") || channel.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            let installed = run_output(
                &program,
                &["run", &version.spec, "rustc", "--version"],
                DETECT_TIMEOUT,
            )
            .as_deref()
            .and_then(version_token)
            .unwrap_or_default();
            if !installed.is_empty()
                && !latest_stable.is_empty()
                && version_key(&installed) < version_key(&latest_stable)
            {
                version.available.clone_from(&latest_stable);
            }
        }
    }
    Some(RuntimeToolState {
        tool: "rustup",
        label: "Rust (rustup)",
        program_version: version,
        versions,
        fnm_hook_missing: false,
    })
}

/// Latest stable rustc version from the stable channel manifest's
/// `[pkg.rustc]` version. Empty when the manifest cannot be fetched.
fn latest_rust_stable() -> String {
    let Some(toml) =
        crate::managers::curl_text("https://static.rust-lang.org/dist/channel-rust-stable.toml")
    else {
        return String::new();
    };
    manifest_rustc_version(&toml)
}

fn manifest_rustc_version(toml: &str) -> String {
    let mut in_rustc = false;
    for line in toml.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_rustc = trimmed == "[pkg.rustc]";
            continue;
        }
        if in_rustc
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim() == "version"
        {
            return value.trim().trim_matches('"').to_string();
        }
    }
    String::new()
}

/// Channel part of a toolchain name: `stable` from
/// `stable-x86_64-pc-windows-msvc`, `1.85.0` from `1.85.0-x86_64-...`.
fn rust_channel(toolchain: &str) -> &str {
    toolchain.split('-').next().unwrap_or(toolchain)
}

/// Release date of a rustup channel from its dist manifest's
/// `Last-Modified` header (the manifest is regenerated at release).
/// Rolling channels (stable/beta/nightly) report their current build.
fn rust_release_date(channel: &str) -> String {
    let url = format!("https://static.rust-lang.org/dist/channel-rust-{channel}.toml");
    let headers = run_output(
        "curl.exe",
        &["-sI", "--max-time", "15", &url],
        REMOTE_TIMEOUT,
    )
    .unwrap_or_default();
    headers
        .lines()
        .find_map(|line| {
            // Match the header name case-insensitively, but parse the
            // value from the original line: month names are capitalized.
            if line.to_lowercase().starts_with("last-modified:") {
                let value = line.split_once(':').map_or("", |(_, v)| v.trim());
                Some(parse_http_date(value))
            } else {
                None
            }
        })
        .unwrap_or_default()
}

/// Parse an HTTP `Last-Modified` date (`Thu, 20 Feb 2025 17:05:49 GMT`)
/// to `YYYY-MM-DD`.
fn parse_http_date(value: &str) -> String {
    let mut parts = value.split_whitespace();
    let _weekday = parts.next();
    let (Some(day), Some(month), Some(year)) = (parts.next(), parts.next(), parts.next()) else {
        return String::new();
    };
    let Some(month_number) = month_number(month) else {
        return String::new();
    };
    let day: u32 = day.parse().unwrap_or(0);
    if day == 0 || day > 31 || year.len() != 4 {
        return String::new();
    }
    format!("{year}-{month_number:02}-{day:02}")
}

/// On-disk toolchain folder for a rustup toolchain name, when present.
fn rustup_toolchain_dir(name: &str) -> String {
    let root = crate::base::util::env_path("RUSTUP_HOME")
        .or_else(|| crate::base::util::env_path("USERPROFILE").map(|p| p.join(".rustup")));
    match root {
        Some(root) => {
            let dir = root.join("toolchains").join(name);
            if dir.is_dir() {
                dir.display().to_string()
            } else {
                String::new()
            }
        }
        None => String::new(),
    }
}

/// Parse `rustup toolchain list` output: one toolchain per line, flags in
/// trailing parentheses, e.g. `stable-x86_64-pc-windows-msvc (active, default)`.
fn parse_rustup_list(text: &str) -> Vec<RuntimeVersion> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let name = match line.split_whitespace().next() {
            Some(name) => name.to_string(),
            None => continue,
        };
        // Display the channel (`stable`, `1.85.0`) as the version and
        // the host triple as the detail; commands keep the full name.
        let (channel, host) = match name.split_once('-') {
            Some((channel, host)) => (channel.to_string(), host.to_string()),
            None => (name.clone(), String::new()),
        };
        out.push(RuntimeVersion {
            version: channel,
            spec: name,
            detail: host,
            default: line.contains("(default)") || line.contains(", default)"),
            managed: true,
            ..Default::default()
        });
    }
    out
}

fn detect_pymanager() -> Option<RuntimeToolState> {
    let program = program_for("pymanager");
    let help = run_output(&program, &["help"], DETECT_TIMEOUT)?;
    if !help.to_lowercase().contains("installation manager") {
        return None;
    }
    let version = help
        .lines()
        .find_map(|line| {
            let lower = line.to_lowercase();
            let pos = lower.find("installation manager")?;
            version_token(&line[pos + "installation manager".len()..])
        })
        .unwrap_or_default();
    let list = run_output(&program, &["list", "--format=json"], DETECT_TIMEOUT).unwrap_or_default();
    let mut versions = parse_py_list_json(&list);
    apply_python_release_dates(&mut versions, &list);
    Some(RuntimeToolState {
        tool: "pymanager",
        label: "Python (Install Manager)",
        program_version: version,
        versions,
        fnm_hook_missing: false,
    })
}

/// Fill release dates for Python rows of every manager from their
/// python.org FTP directory listings (manager listings carry no dates):
/// one fetch per distinct version directory. Versions `PyManager`
/// downloaded as `PythonCore` date by the exact package file from its
/// index URL; every other row (unmanaged `PyManager` finds, uv-managed
/// and pyenv-win installs) falls back to the version's Windows amd64
/// installer row in the same directory, since they are all `CPython`
/// releases of that version.
fn apply_python_release_dates(versions: &mut [RuntimeVersion], list_text: &str) {
    let exact_urls = pythoncore_urls(list_text);
    let mut needed: Vec<String> = Vec::new();
    for version in versions.iter() {
        if version.released.is_empty()
            && version
                .version
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
            && !needed.contains(&version.version)
        {
            needed.push(version.version.clone());
        }
    }
    if needed.is_empty() {
        return;
    }
    // Fetch the directory listings concurrently: sequentially, a slow
    // python.org stretches detection by one full curl timeout per
    // distinct version.
    let dates: HashMap<String, String> = std::thread::scope(|scope| {
        let handles: Vec<_> = needed
            .into_iter()
            .map(|version| {
                let exact_url = exact_urls.get(&version).cloned();
                scope.spawn(move || {
                    let date = match exact_url {
                        Some(url) => match url.rsplit_once('/') {
                            Some((dir, file)) => crate::managers::curl_text(&format!("{dir}/"))
                                .map_or_else(String::new, |html| ftp_listing_date(&html, file)),
                            None => String::new(),
                        },
                        None => crate::managers::curl_text(&format!(
                            "https://www.python.org/ftp/python/{version}/"
                        ))
                        .map_or_else(String::new, |html| ftp_dir_date(&html, &version)),
                    };
                    (version, date)
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    });
    for version in versions.iter_mut() {
        if let Some(date) = dates.get(&version.version)
            && !date.is_empty()
        {
            version.released.clone_from(date);
        }
    }
}

/// Exact python.org package URLs by version from `py list --format=json`
/// items of the `PythonCore` company. Unmanaged finds carry no URL, so
/// their versions are absent here and take the directory fallback.
fn pythoncore_urls(list_text: &str) -> HashMap<String, String> {
    let mut by_version: HashMap<String, String> = HashMap::new();
    let Ok(value) = serde_json::from_str::<Value>(json_slice(list_text, '{', '}')) else {
        return by_version;
    };
    let Some(items) = value.get("versions").and_then(Value::as_array) else {
        return by_version;
    };
    for item in items {
        if item.get("company").and_then(Value::as_str) != Some("PythonCore") {
            continue;
        }
        let (Some(version), Some(url)) = (
            item.get("sort-version").and_then(Value::as_str),
            item.get("url").and_then(Value::as_str),
        ) else {
            continue;
        };
        if !url.starts_with("https://www.python.org/ftp/python/") {
            continue;
        }
        by_version
            .entry(version.to_string())
            .or_insert_with(|| url.to_string());
    }
    by_version
}

/// Release date of a `CPython` version from its python.org directory
/// listing, dated by the Windows amd64 installer row (falling back to
/// the plain installer and the embeddable zip for very old releases).
fn ftp_dir_date(html: &str, version: &str) -> String {
    for candidate in [
        format!("python-{version}-amd64.exe"),
        format!("python-{version}.exe"),
        format!("python-{version}-embeddable-amd64.zip"),
    ] {
        let date = ftp_listing_date(html, &candidate);
        if !date.is_empty() {
            return date;
        }
    }
    String::new()
}

/// Date (`DD-Mon-YYYY` in the listing) of one file row in a python.org
/// FTP directory listing, formatted as `YYYY-MM-DD`.
fn ftp_listing_date(html: &str, filename: &str) -> String {
    let anchored = format!(">{filename}<");
    let pos = html.find(&anchored).or_else(|| html.find(filename));
    let Some(pos) = pos else {
        return String::new();
    };
    let bytes = &html.as_bytes()[pos..];
    for i in 0..bytes.len().saturating_sub(10) {
        if bytes[i].is_ascii_digit()
            && bytes[i + 1].is_ascii_digit()
            && bytes[i + 2] == b'-'
            && bytes[i + 3].is_ascii_alphabetic()
            && bytes[i + 4].is_ascii_alphabetic()
            && bytes[i + 5].is_ascii_alphabetic()
            && bytes[i + 6] == b'-'
            && bytes[i + 7..i + 11].iter().all(u8::is_ascii_digit)
        {
            let day = std::str::from_utf8(&bytes[i..i + 2]).unwrap_or("");
            let month = std::str::from_utf8(&bytes[i + 3..i + 6]).unwrap_or("");
            let year = std::str::from_utf8(&bytes[i + 7..i + 11]).unwrap_or("");
            if let Some(month) = month_number(month) {
                return format!("{year}-{month:02}-{day}");
            }
        }
        if i > 400 {
            break;
        }
    }
    String::new()
}

fn month_number(name: &str) -> Option<u32> {
    Some(match name {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    })
}

/// Parse `py list --format=json`: a `versions` array where each entry has
/// `sort-version`, `tag`, `company`, `display-name`, optional `default`
/// and `unmanaged` markers.
fn parse_py_list_json(text: &str) -> Vec<RuntimeVersion> {
    let Ok(value) = serde_json::from_str::<Value>(json_slice(text, '{', '}')) else {
        return Vec::new();
    };
    let Some(items) = value.get("versions").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(version) = item.get("sort-version").and_then(Value::as_str) else {
            continue;
        };
        let company = item.get("company").and_then(Value::as_str).unwrap_or("");
        let tag = item.get("tag").and_then(Value::as_str).unwrap_or("");
        let spec = py_install_arg(company, tag);
        let detail = item
            .get("display-name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map_or_else(|| spec.clone(), str::to_string);
        // `unmanaged` is a numeric flag (1) in real PyManager output,
        // not a boolean; read both forms or every found runtime looks
        // managed and `py uninstall` silently leaves them in place.
        let managed = !json_truthy(item.get("unmanaged"));
        let detail = if managed {
            detail
        } else {
            format!("{detail} · not managed by PyManager")
        };
        out.push(RuntimeVersion {
            version: version.to_string(),
            spec,
            detail,
            website: match company {
                "PythonCore" => "https://www.python.org".to_string(),
                "Astral" => "https://github.com/astral-sh/uv".to_string(),
                _ => String::new(),
            },
            location: item
                .get("prefix")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            default: json_truthy(item.get("default")),
            managed,
            ..Default::default()
        });
    }
    out
}

/// Truthy JSON flag in either boolean or numeric form.
fn json_truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().is_some_and(|v| v != 0),
        _ => false,
    }
}

/// Install/uninstall argument for a `PyManager` runtime: plain tag for
/// `PythonCore`, `Company\Tag` for anything else.
fn py_install_arg(company: &str, tag: &str) -> String {
    if company.is_empty() || company == "PythonCore" {
        tag.to_string()
    } else {
        format!("{company}\\{tag}")
    }
}

fn detect_fnm() -> Option<RuntimeToolState> {
    let program = program_for("fnm");
    let version = version_token(&run_output(&program, &["--version"], DETECT_TIMEOUT)?)?;
    let list = run_output(&program, &["list"], DETECT_TIMEOUT).unwrap_or_default();
    let mut versions = parse_fnm_list(&list);
    // Release dates and LTS codenames come from Node's dist index; a
    // failed fetch just leaves those cells blank.
    if let Some(index) = curl_json("https://nodejs.org/dist/index.json") {
        apply_node_index(&mut versions, &index);
    }
    Some(RuntimeToolState {
        tool: "fnm",
        label: "Node (fnm)",
        program_version: version,
        versions,
        fnm_hook_missing: fnm_hook_missing(),
    })
}

fn detect_uvpython() -> Option<RuntimeToolState> {
    let program = program_for("uvpython");
    let version = version_token(&run_output(&program, &["--version"], DETECT_TIMEOUT)?)?;
    let list = run_output(
        &program,
        &["python", "list", "--only-installed"],
        DETECT_TIMEOUT,
    )
    .unwrap_or_default();
    let mut versions = parse_uv_installed(&list);
    // The global pin is the closest thing uv has to a default: it makes
    // bare `python` invocations outside projects pick that version.
    let pin = run_output(&program, &["python", "pin", "--global"], DETECT_TIMEOUT)
        .and_then(|text| version_token(&text))
        .unwrap_or_default();
    if !pin.is_empty() {
        for version in &mut versions {
            if version.version == pin || version.version.starts_with(&format!("{pin}.")) {
                version.default = true;
            }
        }
    }
    apply_python_release_dates(&mut versions, "");
    Some(RuntimeToolState {
        tool: "uvpython",
        label: "Python (uv)",
        program_version: version,
        versions,
        fnm_hook_missing: false,
    })
}

/// Parse `uv python list --only-installed` output, keeping only
/// uv-managed downloads (paths under `uv\python\`): the same version
/// otherwise appears once per shim that resolves to it. Lines look like
/// `cpython-3.14.11-windows-x86_64-none  C:\...\uv\python\...\python.exe`.
fn parse_uv_installed(text: &str) -> Vec<RuntimeVersion> {
    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some((token, path)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let path = path.trim();
        if !path.to_lowercase().contains("\\uv\\python\\") {
            continue;
        }
        let Some(version) = token.split('-').nth(1) else {
            continue;
        };
        let version = version.split('+').next().unwrap_or(version);
        if version.is_empty() || seen.contains(&version.to_string()) {
            continue;
        }
        seen.push(version.to_string());
        let implementation = token.split('-').next().unwrap_or("").to_string();
        let platform = token
            .split('-')
            .skip(2)
            .filter(|part| *part != "none")
            .collect::<Vec<_>>()
            .join("-");
        out.push(RuntimeVersion {
            version: version.to_string(),
            spec: version.to_string(),
            detail: format!("{implementation} · {platform}"),
            website: "https://github.com/astral-sh/uv".to_string(),
            location: path.to_string(),
            managed: true,
            ..Default::default()
        });
    }
    out
}

fn detect_pyenv() -> Option<RuntimeToolState> {
    let program = program_for("pyenv");
    let version = version_token(&run_output(&program, &["--version"], DETECT_TIMEOUT)?)?;
    let list = run_output(&program, &["versions"], DETECT_TIMEOUT).unwrap_or_default();
    let mut versions = parse_pyenv_versions(&list);
    let global = run_output(&program, &["global"], DETECT_TIMEOUT)
        .map_or_else(String::new, |text| text.trim().to_string());
    for version in &mut versions {
        version.website = "https://github.com/pyenv-win/pyenv-win".to_string();
        if version.spec == global {
            version.default = true;
        }
    }
    apply_python_release_dates(&mut versions, "");
    Some(RuntimeToolState {
        tool: "pyenv",
        label: "Python (pyenv-win)",
        program_version: version,
        versions,
        fnm_hook_missing: false,
    })
}

/// Parse `pyenv versions` output: `* 3.12.10 (set by ...)` marks the
/// active version, `system` is the PATH python and is skipped.
fn parse_pyenv_versions(text: &str) -> Vec<RuntimeVersion> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let current = line.starts_with('*');
        let line = line.trim_start_matches('*').trim();
        let Some(version) = line.split_whitespace().next() else {
            continue;
        };
        if version == "system" {
            continue;
        }
        out.push(RuntimeVersion {
            version: version.to_string(),
            spec: version.to_string(),
            default: current,
            managed: true,
            ..Default::default()
        });
    }
    out
}

fn detect_nvm() -> Option<RuntimeToolState> {
    let program = program_for("nvm");
    let version = version_token(&run_output(&program, &["version"], DETECT_TIMEOUT)?)?;
    let list = run_output(&program, &["list"], DETECT_TIMEOUT).unwrap_or_default();
    Some(RuntimeToolState {
        tool: "nvm",
        label: "Node (nvm-windows)",
        program_version: version,
        versions: parse_nvm_list(&list),
        fnm_hook_missing: false,
    })
}

/// Parse `nvm list` output: `* 20.18.0 (Currently using 64-bit executable)`
/// marks the active (symlinked) version; plain lines are inactive ones.
fn parse_nvm_list(text: &str) -> Vec<RuntimeVersion> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let current = line.starts_with('*');
        let line = line.trim_start_matches('*').trim();
        let Some(version) = line.split_whitespace().next() else {
            continue;
        };
        if !version.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let detail = line.split_once('(').map_or_else(String::new, |(_, rest)| {
            rest.trim_end_matches(')')
                .trim()
                .trim_start_matches("Currently using ")
                .to_string()
        });
        out.push(RuntimeVersion {
            version: version.to_string(),
            spec: version.to_string(),
            detail,
            website: "https://github.com/coreybutler/nvm-windows".to_string(),
            default: current,
            managed: true,
            ..Default::default()
        });
    }
    out
}

/// Map of Node version → (release date, LTS codename) from the dist
/// index, whose entries look like
/// `{version: "v24.11.0", date: "2025-10-28", lts: "Krypton"|false}`.
fn node_release_map(index: &Value) -> HashMap<String, (String, Option<String>)> {
    let mut map = HashMap::new();
    let Some(items) = index.as_array() else {
        return map;
    };
    for item in items {
        let Some(version) = item.get("version").and_then(Value::as_str) else {
            continue;
        };
        let date = item
            .get("date")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let lts = item
            .get("lts")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        map.insert(version.to_string(), (date, lts));
    }
    map
}

/// Fill release date, changelog website, LTS codename, and
/// update-available marker on fnm rows from the Node dist index. The
/// index is newest-first, so its first clean (non-prerelease) version
/// is the latest stable to compare against.
fn apply_node_index(versions: &mut [RuntimeVersion], index: &Value) {
    let map = node_release_map(index);
    let latest_stable = index
        .as_array()
        .and_then(|items| {
            items.iter().find_map(|item| {
                let version = item.get("version").and_then(Value::as_str)?;
                (!version.contains('-')).then(|| version.to_string())
            })
        })
        .unwrap_or_default();
    for version in versions.iter_mut() {
        if let Some((date, lts)) = map.get(&version.spec) {
            version.released.clone_from(date);
            version.website = format!(
                "https://github.com/nodejs/node/releases/tag/{}",
                version.spec
            );
            if let Some(codename) = lts
                && !version.detail.contains(codename.as_str())
            {
                version.detail = if version.detail.is_empty() {
                    codename.clone()
                } else {
                    format!("{}, {codename}", version.detail)
                };
            }
        }
        if !version.spec.contains('-')
            && !latest_stable.is_empty()
            && version_key(&version.spec) < version_key(&latest_stable)
        {
            version.available.clone_from(&latest_stable);
        }
    }
}

/// Parse `fnm list` output. Lines look like `* v22.14.0 default`,
/// `* v26.8.1 latest`, plus a trailing `* system` row that is not an
/// fnm-managed install and is skipped.
fn parse_fnm_list(text: &str) -> Vec<RuntimeVersion> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('*').trim();
        if line.is_empty() {
            continue;
        }
        let mut cols = line.split_whitespace();
        let Some(version) = cols.next() else {
            continue;
        };
        if version == "system" || !version.starts_with('v') {
            continue;
        }
        let aliases: Vec<&str> = cols.collect();
        out.push(RuntimeVersion {
            version: version.to_string(),
            spec: version.to_string(),
            detail: aliases
                .iter()
                .filter(|a| **a != "default")
                .copied()
                .collect::<Vec<_>>()
                .join(", "),
            default: aliases.contains(&"default"),
            managed: true,
            ..Default::default()
        });
    }
    out
}

/// True when neither PowerShell profile installs fnm's shell hook, so
/// `fnm default` would have no effect in new shells.
fn fnm_hook_missing() -> bool {
    let Some(profile) = crate::base::util::env_path("USERPROFILE") else {
        return true;
    };
    let profiles = [
        profile
            .join("Documents")
            .join("PowerShell")
            .join("Microsoft.PowerShell_profile.ps1"),
        profile
            .join("Documents")
            .join("WindowsPowerShell")
            .join("Microsoft.PowerShell_profile.ps1"),
    ];
    !profiles
        .iter()
        .any(|path| std::fs::read_to_string(path).is_ok_and(|text| text.contains("fnm env")))
}

/// Version managers that have an explicit set-default command. The
/// Python Install Manager picks its default itself (newest managed
/// runtime) and offers no command to change it.
pub fn supports_set_default(tool: &str) -> bool {
    matches!(tool, "rustup" | "fnm" | "uvpython" | "pyenv" | "nvm")
}

/// Installable versions for one manager, grouped into picker sections
/// and prefiltered to this machine's architecture. Runs the manager's
/// remote listing (or returns the fixed channel presets for rustup);
/// callers run this on a background thread.
pub fn available_sections(tool: &str) -> Vec<AvailableSection> {
    match tool {
        "fnm" => fnm_sections(),
        "pymanager" => {
            match run_output(
                &program_for("pymanager"),
                &["list", "--online", "--format=json"],
                REMOTE_TIMEOUT,
            ) {
                Some(text) => parse_py_sections(&text, std::env::consts::ARCH),
                None => Vec::new(),
            }
        }
        "rustup" => vec![AvailableSection {
            title: "Channels".to_string(),
            items: ["stable", "beta", "nightly"]
                .into_iter()
                .map(|channel| RuntimeAvailableVersion {
                    spec: channel.to_string(),
                    label: channel.to_string(),
                })
                .collect(),
        }],
        "uvpython" => uv_sections(),
        "pyenv" => pyenv_sections(),
        "nvm" => nvm_sections(),
        _ => Vec::new(),
    }
}

fn fnm_sections() -> Vec<AvailableSection> {
    let mut sections = vec![AvailableSection {
        title: "Suggested".to_string(),
        items: ["latest", "lts"]
            .into_iter()
            .map(|preset| RuntimeAvailableVersion {
                spec: preset.to_string(),
                label: preset.to_string(),
            })
            .collect(),
    }];
    let program = program_for("fnm");
    if let Some(text) = run_output(&program, &["list-remote", "--lts"], REMOTE_TIMEOUT) {
        let items = fnm_lts_section(&text);
        if !items.is_empty() {
            sections.push(AvailableSection {
                title: "LTS".to_string(),
                items,
            });
        }
    }
    if let Some(text) = run_output(&program, &["list-remote", "--sort", "desc"], REMOTE_TIMEOUT) {
        let all = parse_fnm_remote(&text);
        let (stable, prerelease): (Vec<_>, Vec<_>) =
            all.into_iter().partition(|v| !v.spec.contains('-'));
        if !stable.is_empty() {
            sections.push(AvailableSection {
                title: "Stable".to_string(),
                items: stable,
            });
        }
        if !prerelease.is_empty() {
            sections.push(AvailableSection {
                title: "Pre-release".to_string(),
                items: prerelease,
            });
        }
    }
    sections
}

/// The LTS picker section: `fnm list-remote --lts` prints oldest first,
/// so show the newest LTS releases first, capped — the full LTS history
/// is hundreds of entries deep and spotlights only its newest lines.
fn fnm_lts_section(text: &str) -> Vec<RuntimeAvailableVersion> {
    let mut items = parse_fnm_lts(text);
    items.reverse();
    items.truncate(20);
    items
}

/// Parse `fnm list-remote --lts` output: version plus codename, e.g.
/// `v24.11.0 (Krypton)`. The label keeps the codename; the spec is the
/// exact version token.
fn parse_fnm_lts(text: &str) -> Vec<RuntimeAvailableVersion> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(version) = line.split_whitespace().next() else {
            continue;
        };
        if version.starts_with('v') && version[1..].starts_with(|c: char| c.is_ascii_digit()) {
            out.push(RuntimeAvailableVersion {
                spec: version.to_string(),
                label: line.to_string(),
            });
        }
    }
    out
}

/// True when an installable variant matches this machine's architecture.
/// Python tags carry the architecture (`-64`, `-arm64`, `-32`), so the
/// other architectures' builds never show on this machine.
fn arch_matches(spec: &str, label: &str, arch: &str) -> bool {
    let spec = spec.to_lowercase();
    let haystack = format!("{spec} {}", label.to_lowercase());
    match arch {
        "aarch64" => !spec.ends_with("-64") || haystack.contains("arm64"),
        _ => !haystack.contains("arm64") && !spec.ends_with("-32"),
    }
}

/// Numeric `(major, minor, patch)` key of a version string, ignoring
/// prerelease suffixes (`3.16.0a3` keys as `3.16.0`).
fn version_key(version: &str) -> (u64, u64, u64) {
    let mut parts = [0u64; 3];
    for (i, segment) in version
        .trim_start_matches('v')
        .split('.')
        .take(3)
        .enumerate()
    {
        let digits: String = segment.chars().take_while(char::is_ascii_digit).collect();
        parts[i] = digits.parse().unwrap_or(0);
    }
    (parts[0], parts[1], parts[2])
}

fn is_prerelease_version(version: &str, tag: &str) -> bool {
    version.chars().any(|c| c.is_ascii_alphabetic()) || tag.contains("-dev")
}

fn parse_fnm_remote(text: &str) -> Vec<RuntimeAvailableVersion> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Some(version) = line.split_whitespace().next() else {
            continue;
        };
        if version.starts_with('v') && version[1..].starts_with(|c: char| c.is_ascii_digit()) {
            out.push(RuntimeAvailableVersion {
                spec: version.to_string(),
                label: version.to_string(),
            });
        }
    }
    out
}

/// Group a `PyManager` online listing into per-series sections for this
/// architecture. Embeddable variants are dropped (they duplicate the
/// normal install under the same tag), prereleases go in a trailing
/// section, and each series lists its newest patch first.
fn parse_py_sections(text: &str, arch: &str) -> Vec<AvailableSection> {
    let Ok(value) = serde_json::from_str::<Value>(json_slice(text, '{', '}')) else {
        return Vec::new();
    };
    let Some(items) = value.get("versions").and_then(Value::as_array) else {
        return Vec::new();
    };
    // (sort-version, spec, label, prerelease)
    let mut entries: Vec<(String, RuntimeAvailableVersion, bool)> = Vec::new();
    for item in items {
        let company = item.get("company").and_then(Value::as_str).unwrap_or("");
        let tag = item.get("tag").and_then(Value::as_str).unwrap_or("");
        if tag.is_empty() {
            continue;
        }
        let sort_version = item
            .get("sort-version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let label = item
            .get("display-name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map_or_else(|| sort_version.clone(), str::to_string);
        if label.to_lowercase().contains("embeddable") {
            continue;
        }
        let spec = py_install_arg(company, tag);
        if !arch_matches(&spec, &label, arch) {
            continue;
        }
        let prerelease = is_prerelease_version(&sort_version, tag);
        entries.push((
            sort_version,
            RuntimeAvailableVersion { spec, label },
            prerelease,
        ));
    }
    // One entry per spec: free-threaded (`t`) and plain builds share a
    // version but carry distinct tags, so spec dedupe is enough.
    entries.sort_by(|a, b| a.1.spec.cmp(&b.1.spec));
    entries.dedup_by(|a, b| a.1.spec == b.1.spec);

    series_sections(entries, "Python ")
}

/// Group `(sort-version, item, prerelease)` entries into per-series
/// sections (`{prefix}{major}.{minor}`), newest patch first inside each
/// series, with prereleases trailing in one section.
fn series_sections(
    entries: Vec<(String, RuntimeAvailableVersion, bool)>,
    title_prefix: &str,
) -> Vec<AvailableSection> {
    let mut sections: Vec<AvailableSection> = Vec::new();
    let mut prerelease_items: Vec<(String, RuntimeAvailableVersion)> = Vec::new();
    let mut stable: Vec<(String, RuntimeAvailableVersion)> = Vec::new();
    for (sort_version, item, prerelease) in entries {
        if prerelease {
            prerelease_items.push((sort_version, item));
        } else {
            stable.push((sort_version, item));
        }
    }
    stable.sort_by(|a, b| {
        version_key(&b.0)
            .cmp(&version_key(&a.0))
            .then_with(|| b.0.cmp(&a.0))
    });
    let mut current_minor: Option<String> = None;
    for (sort_version, item) in stable {
        let key = version_key(&sort_version);
        let minor = format!("{}.{}", key.0, key.1);
        let needs_header = current_minor.as_deref() != Some(minor.as_str());
        if needs_header {
            sections.push(AvailableSection {
                title: format!("{title_prefix}{minor}"),
                items: Vec::new(),
            });
            current_minor = Some(minor);
        }
        if let Some(last) = sections.last_mut() {
            last.items.push(item);
        }
    }
    if !prerelease_items.is_empty() {
        prerelease_items.sort_by(|a, b| {
            version_key(&b.0)
                .cmp(&version_key(&a.0))
                .then_with(|| b.0.cmp(&a.0))
        });
        sections.push(AvailableSection {
            title: "Pre-release".to_string(),
            items: prerelease_items.into_iter().map(|(_, item)| item).collect(),
        });
    }
    sections
}

fn uv_sections() -> Vec<AvailableSection> {
    let program = program_for("uvpython");
    let Some(text) = run_output(&program, &["python", "list"], REMOTE_TIMEOUT) else {
        return Vec::new();
    };
    let entries = parse_uv_available(&text)
        .into_iter()
        .map(|item| {
            let prerelease = is_prerelease_version(&item.spec, "");
            (item.spec.clone(), item, prerelease)
        })
        .collect();
    series_sections(entries, "Python ")
}

/// Parse `uv python list` download rows: impl-version tokens whose path
/// column is `<download available>`. Free-threaded (`+`) builds are
/// skipped; they need a distinct install request.
fn parse_uv_available(text: &str) -> Vec<RuntimeAvailableVersion> {
    let mut out = Vec::new();
    for line in text.lines() {
        if !line.contains("<download available>") {
            continue;
        }
        let Some(token) = line.split_whitespace().next() else {
            continue;
        };
        if token.contains('+') {
            continue;
        }
        let Some(version) = token.split('-').nth(1) else {
            continue;
        };
        if version.is_empty() || !version.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        out.push(RuntimeAvailableVersion {
            spec: version.to_string(),
            label: version.to_string(),
        });
    }
    out
}

fn pyenv_sections() -> Vec<AvailableSection> {
    let program = program_for("pyenv");
    let Some(text) = run_output(&program, &["install", "--list"], REMOTE_TIMEOUT) else {
        return Vec::new();
    };
    let entries = parse_pyenv_available(&text)
        .into_iter()
        .map(|version| {
            let prerelease = version.chars().any(|c| c.is_ascii_alphabetic());
            (
                version.clone(),
                RuntimeAvailableVersion {
                    spec: version.clone(),
                    label: version,
                },
                prerelease,
            )
        })
        .collect();
    series_sections(entries, "Python ")
}

/// Parse `pyenv install --list`: one version token per line under the
/// `Available versions:` header.
fn parse_pyenv_available(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| {
            line.starts_with(|c: char| c.is_ascii_digit())
                && line.contains('.')
                && !line.contains(char::is_whitespace)
        })
        .map(str::to_string)
        .collect()
}

fn nvm_sections() -> Vec<AvailableSection> {
    let mut sections = vec![AvailableSection {
        title: "Suggested".to_string(),
        items: ["latest", "lts"]
            .into_iter()
            .map(|preset| RuntimeAvailableVersion {
                spec: preset.to_string(),
                label: preset.to_string(),
            })
            .collect(),
    }];
    let program = program_for("nvm");
    if let Some(text) = run_output(&program, &["list", "available"], REMOTE_TIMEOUT) {
        let (current, lts) = parse_nvm_available(&text);
        if !lts.is_empty() {
            sections.push(AvailableSection {
                title: "LTS".to_string(),
                items: lts
                    .into_iter()
                    .map(|version| RuntimeAvailableVersion {
                        spec: version.clone(),
                        label: version,
                    })
                    .collect(),
            });
        }
        if !current.is_empty() {
            sections.push(AvailableSection {
                title: "Stable".to_string(),
                items: current
                    .into_iter()
                    .map(|version| RuntimeAvailableVersion {
                        spec: version.clone(),
                        label: version,
                    })
                    .collect(),
            });
        }
    }
    sections
}

/// Parse `nvm list available`: a two-column grid (`| CURRENT | LTS |`)
/// whose cells hold version numbers, newest first. Returns the current
/// and LTS columns separately.
fn parse_nvm_available(text: &str) -> (Vec<String>, Vec<String>) {
    let mut current = Vec::new();
    let mut lts = Vec::new();
    for line in text.lines() {
        if !line.contains('|') {
            continue;
        }
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        let version_like =
            |cell: &str| cell.starts_with(|c: char| c.is_ascii_digit()) && cell.contains('.');
        if cells.len() > 1 && version_like(cells[1]) {
            current.push(cells[1].trim_start_matches('v').to_string());
        }
        if cells.len() > 2 && version_like(cells[2]) {
            lts.push(cells[2].trim_start_matches('v').to_string());
        }
    }
    (current, lts)
}

/// Run one runtime action through the manager's CLI, streaming output
/// lines to `out` (the shared job output path, so Stop and the log work
/// exactly like package jobs).
pub fn run_action(
    tool: &str,
    action: &RuntimeAction,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    let program = program_for(tool);
    match (tool, action) {
        ("rustup", RuntimeAction::Install(version)) => {
            let mut cmd = command(&program);
            cmd.args(["toolchain", "install", version]);
            run_checked(&mut cmd, out)
        }
        ("rustup", RuntimeAction::Uninstall(versions)) => {
            for version in versions {
                let mut cmd = command(&program);
                cmd.args(["toolchain", "uninstall", version]);
                run_checked(&mut cmd, out)?;
            }
            Ok(())
        }
        // `py` prompts `[Y/n]` before installing or uninstalling, and
        // job children run with stdin closed, so without `--yes` the
        // prompt reads EOF, declines, and `py` still prints
        // "finished" with a success exit while removing nothing.
        // The GUI has already confirmed with the user, so accept here.
        ("pymanager", RuntimeAction::Install(version)) => {
            let mut cmd = command(&program);
            cmd.args(["install", "--yes", version]);
            run_checked(&mut cmd, out)
        }
        ("fnm" | "pyenv" | "nvm", RuntimeAction::Install(version)) => {
            let mut cmd = command(&program);
            cmd.args(["install", version]);
            run_checked(&mut cmd, out)
        }
        ("rustup" | "fnm", RuntimeAction::SetDefault(version)) => {
            let mut cmd = command(&program);
            cmd.args(["default", version]);
            run_checked(&mut cmd, out)
        }
        ("pymanager", RuntimeAction::Uninstall(tags)) => {
            let mut cmd = command(&program);
            cmd.arg("uninstall");
            cmd.arg("--yes");
            cmd.args(tags);
            run_checked(&mut cmd, out)
        }
        ("pymanager", RuntimeAction::SetDefault(_)) => Err(
            "The Python Install Manager picks its default (newest managed runtime) itself."
                .to_string(),
        ),
        ("fnm" | "nvm", RuntimeAction::Uninstall(versions)) => {
            for version in versions {
                let mut cmd = command(&program);
                cmd.args(["uninstall", version]);
                run_checked(&mut cmd, out)?;
            }
            Ok(())
        }
        ("uvpython", RuntimeAction::Install(version)) => {
            let mut cmd = command(&program);
            cmd.args(["python", "install", version]);
            run_checked(&mut cmd, out)
        }
        ("uvpython", RuntimeAction::Uninstall(versions)) => {
            for version in versions {
                let mut cmd = command(&program);
                cmd.args(["python", "uninstall", version]);
                run_checked(&mut cmd, out)?;
            }
            Ok(())
        }
        ("uvpython", RuntimeAction::SetDefault(version)) => {
            let mut cmd = command(&program);
            cmd.args(["python", "pin", "--global", version]);
            run_checked(&mut cmd, out)
        }
        ("pyenv", RuntimeAction::Uninstall(versions)) => {
            for version in versions {
                let mut cmd = command(&program);
                cmd.args(["uninstall", "-f", version]);
                run_checked(&mut cmd, out)?;
            }
            Ok(())
        }
        ("pyenv", RuntimeAction::SetDefault(version)) => {
            let mut cmd = command(&program);
            cmd.args(["global", version]);
            run_checked(&mut cmd, out)
        }
        ("nvm", RuntimeAction::SetDefault(version)) => {
            let mut cmd = command(&program);
            cmd.args(["use", version]);
            run_checked(&mut cmd, out)
        }
        _ => Err(format!("Unknown runtime manager: {tool}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RuntimeAction, RuntimeVersion, apply_node_index, arch_matches, fnm_lts_section,
        ftp_dir_date, ftp_listing_date, parse_fnm_list, parse_fnm_remote, parse_http_date,
        parse_nvm_available, parse_nvm_list, parse_py_list_json, parse_py_sections,
        parse_pyenv_versions, parse_rustup_list, parse_uv_available, parse_uv_installed,
        rust_channel,
    };
    use serde_json::Value;

    #[test]
    fn parses_rustup_toolchain_list() {
        let text =
            "stable-x86_64-pc-windows-msvc (active, default)\n1.100-x86_64-pc-windows-msvc\n";
        let versions = parse_rustup_list(text);
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0].spec, "stable-x86_64-pc-windows-msvc");
        assert_eq!(versions[0].version, "stable");
        assert_eq!(versions[0].detail, "x86_64-pc-windows-msvc");
        assert_eq!(versions[1].version, "1.100");
        assert!(versions[0].default);
        assert!(!versions[1].default);
        assert!(versions.iter().all(|v| v.managed));
    }

    #[test]
    fn parses_py_list_json() {
        let text = r#"{"versions":[{"sort-version":"3.14.6","company":"PythonCore","tag":"3.14-64","display-name":"Python 3.14.6","default":true},{"sort-version":"3.13.0","company":"Astral","tag":"CPython3.13.0","display-name":"CPython 3.13.0 (64-bit)","unmanaged":1}]}"#;
        let versions = parse_py_list_json(text);
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0].version, "3.14.6");
        assert_eq!(versions[0].spec, "3.14-64");
        assert!(versions[0].default);
        assert!(versions[0].managed);
        assert_eq!(versions[1].spec, "Astral\\CPython3.13.0");
        assert!(!versions[1].managed);
        assert_eq!(
            versions[1].detail,
            "CPython 3.13.0 (64-bit) · not managed by PyManager"
        );
    }

    #[test]
    fn filters_py_variants_to_the_machine_arch() {
        assert!(arch_matches("3.14-64", "Python 3.14.6", "x86_64"));
        assert!(!arch_matches(
            "3.14-arm64",
            "Python 3.14.6 (ARM64)",
            "x86_64"
        ));
        assert!(!arch_matches("3.14-32", "Python 3.14.6 (32-bit)", "x86_64"));
        assert!(arch_matches(
            "3.14-arm64",
            "Python 3.14.6 (ARM64)",
            "aarch64"
        ));
        assert!(!arch_matches("3.14-64", "Python 3.14.6", "aarch64"));
    }

    #[test]
    fn groups_py_available_into_series_sections() {
        let text = r#"{"versions":[
            {"sort-version":"3.14.6","company":"PythonCore","tag":"3.14-64","display-name":"Python 3.14.6"},
            {"sort-version":"3.14.5","company":"PythonCore","tag":"3.14-64","display-name":"Python 3.14.5"},
            {"sort-version":"3.14.6","company":"PythonCore","tag":"3.14-arm64","display-name":"Python 3.14.6 (ARM64)"},
            {"sort-version":"3.13.9","company":"PythonCore","tag":"3.13-64","display-name":"Python 3.13.9"},
            {"sort-version":"3.13.9","company":"PythonCore","tag":"3.13-64","display-name":"Python 3.13.9 (embeddable)"},
            {"sort-version":"3.16.0a3","company":"PythonCore","tag":"3.16-dev-64","display-name":"Python 3.16.0a3"}
        ]}"#;
        let sections = parse_py_sections(text, "x86_64");
        assert_eq!(sections.len(), 3);
        assert_eq!(sections[0].title, "Python 3.14");
        assert_eq!(sections[0].items.len(), 1);
        assert_eq!(sections[0].items[0].spec, "3.14-64");
        assert_eq!(sections[1].title, "Python 3.13");
        assert_eq!(sections[1].items.len(), 1);
        assert_eq!(sections[2].title, "Pre-release");
        assert_eq!(sections[2].items[0].spec, "3.16-dev-64");
    }

    #[test]
    fn lts_section_is_newest_first_and_capped() {
        use std::fmt::Write as _;
        let mut text = String::new();
        for version in 0..30 {
            let _ = writeln!(text, "v{version}.0.0 (Test)");
        }
        let section = fnm_lts_section(&text);
        assert_eq!(section.len(), 20);
        assert_eq!(section[0].spec, "v29.0.0");
        assert_eq!(section[0].label, "v29.0.0 (Test)");
        assert_eq!(section[19].spec, "v10.0.0");
    }

    #[test]
    fn parses_fnm_list_and_remote() {
        let text = "* v26.8.1 latest\n* v26.8.2 default\n* system\n";
        let versions = parse_fnm_list(text);
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0].detail, "latest");
        assert!(!versions[0].default);
        assert!(versions[1].default);
        assert_eq!(versions[1].detail, "");

        let remote = "v0.1.14\nv26.8.2\nnot-a-version\n";
        let available = parse_fnm_remote(remote);
        assert_eq!(available.len(), 2);
        assert_eq!(available[1].spec, "v26.8.2");
    }

    #[test]
    fn applies_node_index_dates_and_codenames() {
        let index: Value = serde_json::from_str(
            r#"[{"version":"v26.8.2","date":"2026-09-09","lts":false},{"version":"v24.11.0","date":"2025-10-28","lts":"Krypton"}]"#,
        )
        .unwrap_or_default();
        let mut versions = vec![
            RuntimeVersion {
                version: "v24.11.0".to_string(),
                spec: "v24.11.0".to_string(),
                ..Default::default()
            },
            RuntimeVersion {
                version: "v26.8.2".to_string(),
                spec: "v26.8.2".to_string(),
                detail: "latest".to_string(),
                ..Default::default()
            },
            RuntimeVersion {
                version: "v20.0.0".to_string(),
                spec: "v20.0.0".to_string(),
                ..Default::default()
            },
        ];
        apply_node_index(&mut versions, &index);
        assert_eq!(versions[0].released, "2025-10-28");
        assert_eq!(versions[0].detail, "Krypton");
        assert_eq!(
            versions[0].website,
            "https://github.com/nodejs/node/releases/tag/v24.11.0"
        );
        assert_eq!(versions[1].released, "2026-09-09");
        assert_eq!(versions[1].detail, "latest");
        assert_eq!(versions[2].released, "");
        assert_eq!(versions[2].website, "");
        // v24 predates the newest clean release (v26.8.2, first in the
        // descending index); the newest itself has no update pending,
        // and unknown versions stay unmarked.
        assert_eq!(versions[0].available, "v26.8.2");
        assert_eq!(versions[1].available, "");
        assert_eq!(versions[2].available, "v26.8.2");
    }

    #[test]
    fn reads_rustc_version_from_the_stable_manifest() {
        let toml = "[pkg.rustc]\nversion = \"1.92.0\"\n[pkg.cargo]\nversion = \"1.92.0\"\n";
        assert_eq!(super::manifest_rustc_version(toml), "1.92.0");
        assert_eq!(super::manifest_rustc_version("version = \"9.9.9\"\n"), "");
    }

    #[test]
    fn parses_http_and_ftp_dates() {
        assert_eq!(
            parse_http_date("Thu, 20 Feb 2025 17:05:49 GMT"),
            "2025-02-20"
        );
        assert_eq!(
            parse_http_date("Wed, 24 Dec 2026 14:02:45 GMT"),
            "2026-12-24"
        );
        assert_eq!(parse_http_date("garbage"), "");
        let listing = "<a href=\"python-3.14.6-amd64.zip\">python-3.14.6-amd64.zip</a>                            10-Jun-2026 12:16            36547413\n<a href=\"python-3.14.6-amd64.zip.crt\">python-3.14.6-amd64.zip.crt</a>                           11-Jun-2026 13:11                1148";
        assert_eq!(
            ftp_listing_date(listing, "python-3.14.6-amd64.zip"),
            "2026-06-10"
        );
        assert_eq!(ftp_listing_date(listing, "missing.zip"), "");
        // Directory fallback for versions without an exact package URL
        // (unmanaged finds, uv and pyenv-win installs): dated by the
        // amd64 installer row.
        let dir_listing = "<a href=\"python-3.12.10-amd64.exe\">python-3.12.10-amd64.exe</a> 05-May-2025 12:00 26900000\n<a href=\"python-3.12.10-embeddable-amd64.zip\">python-3.12.10-embeddable-amd64.zip</a> 05-May-2025 12:00 10000";
        assert_eq!(ftp_dir_date(dir_listing, "3.12.10"), "2025-05-05");
        assert_eq!(ftp_dir_date(dir_listing, "3.99.0"), "");
    }

    #[test]
    fn rust_channel_comes_from_the_toolchain_name() {
        assert_eq!(rust_channel("stable-x86_64-pc-windows-msvc"), "stable");
        assert_eq!(rust_channel("1.85.0-x86_64-pc-windows-msvc"), "1.85.0");
        assert_eq!(rust_channel("nightly"), "nightly");
    }

    #[test]
    fn finds_programs_in_path_dirs() {
        use super::find_in_dirs;
        let dir = std::env::temp_dir().join(format!("pergo-find-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());
        assert!(std::fs::write(dir.join("fnm.exe"), []).is_ok());
        assert!(find_in_dirs("fnm", std::slice::from_ref(&dir)));
        assert!(!find_in_dirs("rustup", std::slice::from_ref(&dir)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "live timing probe, run manually"]
    fn detect_tools_timing_probe() {
        for tool in super::TOOL_IDS {
            let start = std::time::Instant::now();
            let state = super::detect_tool(tool);
            eprintln!(
                "{tool}: {:?} -> {}",
                start.elapsed(),
                state.as_ref().map_or("not found".to_string(), |s| format!(
                    "{} versions, released={:?}",
                    s.versions.len(),
                    s.versions
                        .iter()
                        .map(|v| (v.version.clone(), v.released.clone()))
                        .collect::<Vec<_>>()
                ))
            );
        }
    }

    #[test]
    #[ignore = "live network probe, run manually"]
    fn rust_release_date_live_probe() {
        let stable = super::rust_release_date("stable");
        let pinned = super::rust_release_date("1.85.0");
        assert!(!stable.is_empty(), "stable channel date empty");
        assert!(!pinned.is_empty(), "1.85.0 channel date empty");
    }

    #[test]
    fn parses_uv_installed_managed_only() {
        let text = "cpython-3.15.3-windows-x86_64-none     C:\\Users\\Dan\\AppData\\Local\\Python\\pythoncore-3.15-64\\python.exe\ncpython-3.14.11-windows-x86_64-none    C:\\Users\\Dan\\AppData\\Roaming\\uv\\python\\cpython-3.14.11-windows-x86_64-none\\python.exe\ncpython-3.14.11-windows-x86_64-none    C:\\Users\\Dan\\.local\\bin\\python3.14.exe\n";
        let versions = parse_uv_installed(text);
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].version, "3.14.11");
        assert_eq!(versions[0].spec, "3.14.11");
        assert_eq!(versions[0].detail, "cpython · windows-x86_64");
        assert!(versions[0].managed);
        assert!(versions[0].location.contains("\\uv\\python\\"));
    }

    #[test]
    fn parses_uv_available_downloads() {
        let text = "cpython-3.15.3-windows-x86_64-none     <download available>\ncpython-3.16.0a3+freethreaded-windows-x86_64-none    <download available>\ncpython-3.14.11-windows-x86_64-none    C:\\Users\\Dan\\AppData\\Roaming\\uv\\python\\cpython-3.14.11-windows-x86_64-none\\python.exe\n";
        let available = parse_uv_available(text);
        assert_eq!(available.len(), 1);
        assert_eq!(available[0].spec, "3.15.3");
    }

    #[test]
    fn parses_pyenv_and_nvm_versions() {
        let text =
            "  system\n  3.11.9\n* 3.12.10 (set by C:\\Users\\Dan\\.pyenv\\pyenv-win\\version)\n";
        let versions = parse_pyenv_versions(text);
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[1].version, "3.12.10");
        assert!(versions[1].default);

        let nvm = "  22.14.0\n* 20.18.0 (Currently using 64-bit executable)\n";
        let versions = parse_nvm_list(nvm);
        assert_eq!(versions.len(), 2);
        assert!(versions[1].default);
        assert_eq!(versions[1].detail, "64-bit executable");
    }

    #[test]
    fn parses_nvm_available_grid() {
        let text = "|   CURRENT    |      LTS      |\n|--------------|---------------|\n|   26.5.0     |   24.18.0     |\n|   26.4.0     |   24.17.0     |\n|   26.3.0     |               |\n";
        let (current, lts) = parse_nvm_available(text);
        assert_eq!(current, vec!["26.5.0", "26.4.0", "26.3.0"]);
        assert_eq!(lts, vec!["24.18.0", "24.17.0"]);
    }

    #[test]
    fn action_labels_read_naturally() {
        assert_eq!(
            RuntimeAction::Install("3.13".to_string()).label(),
            "Install 3.13"
        );
        assert_eq!(
            RuntimeAction::SetDefault("stable".to_string()).label(),
            "Set default stable"
        );
    }
}
