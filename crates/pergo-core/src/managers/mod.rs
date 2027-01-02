use crate::base::cancel;
use crate::base::model::{InstalledItem, Package};
use crate::base::package_options::PackageOptions;
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub fn command(program: &str) -> Command {
    // Windows installs of Node and pnpm expose `npm`/`pnpm` only as
    // `.cmd` shims, which CreateProcess cannot launch directly ("program
    // not found"). When PATH resolves the program to a batch shim, run it
    // through `cmd /c` (as the Scoop manager already does) and let cmd
    // resolve the bare name itself.
    #[cfg(windows)]
    if batch_shim(program).is_some() {
        let mut cmd = crate::base::util::hidden_command("cmd");
        cmd.arg("/c").arg(program);
        return cmd;
    }
    crate::base::util::hidden_command(program)
}

/// PATH dirs and PATHEXT extensions, read once per session. Resolving a
/// program walks each dir with filesystem probes, and `command()` runs for
/// every spawn, so the inputs and the answers are both cached (a PATH
/// change or a mid-session install is picked up next launch, matching the
/// manager-availability cache below).
#[cfg(windows)]
static SHIM_ENV: std::sync::OnceLock<(Vec<std::path::PathBuf>, Vec<String>)> =
    std::sync::OnceLock::new();

#[cfg(windows)]
static SHIM_CACHE: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, Option<std::path::PathBuf>>>,
> = std::sync::OnceLock::new();

/// The batch shim PATH resolves `program` to, if any. Follows Windows
/// search order: each PATH directory in turn, extensions in PATHEXT order
/// within it. A `.exe`/`.com` hit wins over a shim and needs no wrapper.
#[cfg(windows)]
fn batch_shim(program: &str) -> Option<std::path::PathBuf> {
    let cache = SHIM_CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    if let Ok(map) = cache.lock()
        && let Some(found) = map.get(program)
    {
        return found.clone();
    }
    let (dirs, extensions) = SHIM_ENV.get_or_init(|| {
        let dirs: Vec<std::path::PathBuf> = std::env::var_os("PATH")
            .map_or_else(Vec::new, |path| std::env::split_paths(&path).collect());
        let extensions: Vec<String> = std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .map(|ext| ext.trim().to_ascii_lowercase())
            .filter(|ext| !ext.is_empty())
            .collect();
        (dirs, extensions)
    });
    let found = batch_shim_in(program, dirs, extensions, &|path| path.is_file());
    if let Ok(mut map) = cache.lock() {
        map.insert(program.to_string(), found.clone());
    }
    found
}

/// Pure form of [`batch_shim`]: the first existing file for `program`
/// across `dirs` and `extensions`, returned only when it is a batch file.
#[cfg(windows)]
fn batch_shim_in(
    program: &str,
    dirs: &[std::path::PathBuf],
    extensions: &[String],
    exists: &dyn Fn(&std::path::Path) -> bool,
) -> Option<std::path::PathBuf> {
    if program.is_empty()
        || program.contains(['\\', '/'])
        || std::path::Path::new(program).extension().is_some()
    {
        return None;
    }
    for dir in dirs {
        for ext in extensions {
            let candidate = dir.join(format!("{program}{ext}"));
            if exists(&candidate) {
                return if ext.eq_ignore_ascii_case(".bat") || ext.eq_ignore_ascii_case(".cmd") {
                    Some(candidate)
                } else {
                    None
                };
            }
        }
    }
    None
}

pub trait PackageManager: Send + Sync {
    fn name(&self) -> &'static str;
    /// True when the manager program runs and answers `--version`. Managers
    /// whose program name differs from the manager name, or that need a
    /// shell wrapper, override this.
    fn is_available(&self) -> bool {
        command(self.name())
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String>;
    /// List the packages this manager has installed.
    fn list_installed(&self) -> Result<Vec<Package>, String>;
    /// List installed items with details filled in for the Installed tab.
    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        Ok(self
            .list_installed()?
            .iter()
            .map(InstalledItem::from_package)
            .collect())
    }
    /// Clear the manager's download cache, sending each output line to `out`.
    /// Returns `Ok(false)` when the manager has no cache command.
    fn clear_cache(&self, out: &mut dyn FnMut(String)) -> Result<bool, String>;
    /// Upgrade one package, sending each output line to `out`. The default
    /// reinstalls at the pinned `available` version through [`Self::install`],
    /// which is how most managers upgrade; override when the manager has a
    /// distinct upgrade verb or flags.
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        self.install(pkg, out)
    }
    /// Uninstall one package, sending each output line to `out`.
    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String>;
    /// Install one package, sending each output line to `out`.
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String>;
    /// Which per-package install options this manager supports.
    fn capabilities(&self) -> Capabilities {
        Capabilities::default()
    }
    /// Install with saved per-package options. Managers without option
    /// support ignore the options.
    fn install_with(
        &self,
        pkg: &Package,
        _opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        self.install(pkg, out)
    }
    /// Upgrade with saved per-package options.
    fn upgrade_with(
        &self,
        pkg: &Package,
        _opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        self.upgrade(pkg, out)
    }
    /// Uninstall with saved per-package options.
    fn uninstall_with(
        &self,
        pkg: &Package,
        _opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        self.uninstall(pkg, out)
    }
}

/// Which per-package install options a manager supports. The options modal
/// hides fields that are off for the package's manager.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub architectures: bool,
    pub scopes: bool,
    pub location: bool,
    pub version_on_install: bool,
    pub version_on_update: bool,
    pub custom_install_args: bool,
    pub custom_update_args: bool,
    pub custom_uninstall_args: bool,
}

/// Manager availability, probed once per session by `manager_available`.
///
/// The update scan, installed scan, and Install search each probe every
/// manager with a `--version` spawn, so the answer is cached after the
/// first probe. Installing a manager clears the cache with
/// `refresh_all_availability` so scans see it without a restart.
static AVAILABILITY: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, bool>>,
> = std::sync::OnceLock::new();

/// Cached `is_available` probe for one manager, keyed by manager name.
pub fn manager_available(mgr: &dyn PackageManager) -> bool {
    let cache =
        AVAILABILITY.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    if let Ok(map) = cache.lock()
        && let Some(&found) = map.get(mgr.name())
    {
        return found;
    }
    let found = mgr.is_available();
    if let Ok(mut map) = cache.lock() {
        map.insert(mgr.name().to_string(), found);
    }
    found
}

/// Forget the cached `--version` probe for one manager, so the next
/// `manager_available` call probes again.
pub fn refresh_availability(name: &str) {
    if let Some(cache) = AVAILABILITY.get()
        && let Ok(mut map) = cache.lock()
    {
        map.remove(name);
    }
}

/// Forget every cached `--version` probe. The next scan checks each enabled
/// manager again.
pub fn refresh_all_availability() {
    if let Some(cache) = AVAILABILITY.get()
        && let Ok(mut map) = cache.lock()
    {
        map.clear();
    }
}

/// Package caches shown on the Caches tab: managers with a cache-clearing
/// command, plus `cargo` and `npx`, which have no manager backend (pergo
/// deletes their cache folders itself). `cargo` follows the Settings
/// source checkbox like the rest; `npx` is not a manager and its row
/// follows the `npm` checkbox. A row shows only when the size scan finds
/// files in its folders.
pub const CACHE_MANAGERS: &[&str] = &[
    "scoop", "choco", "npm", "npx", "pnpm", "yarn", "bun", "pip", "uv", "dotnet", "cargo",
];

/// What a package cache clears, for display: `(cache label, command)`.
/// `cargo` and `npx` show how pergo deletes their folders. `None` when
/// the manager has no cache command.
pub fn cache_info(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "scoop" => Some(("Download cache", "scoop cache rm *")),
        "choco" => Some(("HTTP cache", "choco cache remove -y")),
        "npm" => Some(("npm cache", "npm cache clean --force")),
        "npx" => Some(("npx cache", "delete _npx, _prebuilds and _logs")),
        "pnpm" => Some(("Metadata cache", "pnpm cache delete -y")),
        "pip" => Some(("Wheel and HTTP cache", "pip cache purge")),
        "uv" => Some(("uv cache", "uv cache clean")),
        "yarn" => Some(("Package cache", "yarn cache clean")),
        "bun" => Some(("Package cache", "bun pm cache rm")),
        "dotnet" => Some(("HTTP cache", "dotnet nuget locals http-cache --clear")),
        "cargo" => Some(("Crate cache", "delete registry\\cache and src")),
        _ => None,
    }
}

pub mod bun;
mod cache_size;
pub mod cargo;
mod cargo_cache;
pub mod choco;
pub mod dotnet;
mod metadata;
mod npx_cache;

pub use cache_size::{CacheUsage, cache_stats, cache_usage};
pub mod npm;
pub mod pip;
pub mod pipx;
pub mod pnpm;
pub mod scoop;
pub mod uv;
pub mod uvtool;
pub mod vscode;
pub mod winget;
pub mod winget_state;
pub mod yarn;

/// Capabilities shared by the JavaScript package managers, which pin
/// versions in the install spec and accept extra arguments.
pub(super) fn js_capabilities() -> Capabilities {
    Capabilities {
        version_on_install: true,
        version_on_update: true,
        custom_install_args: true,
        custom_update_args: true,
        custom_uninstall_args: true,
        ..Capabilities::default()
    }
}

/// Package manager names in scan and display order.
pub const MANAGER_NAMES: &[&str] = &[
    "winget", "scoop", "choco", "npm", "pnpm", "yarn", "bun", "pip", "uv", "pipx", "uvtool",
    "dotnet", "cargo", "vscode",
];

pub fn all_managers() -> Vec<Box<dyn PackageManager>> {
    vec![
        Box::new(winget::Winget),
        Box::new(scoop::Scoop),
        Box::new(choco::Choco),
        Box::new(npm::Npm),
        Box::new(pnpm::Pnpm),
        Box::new(yarn::Yarn),
        Box::new(bun::Bun),
        Box::new(pip::Pip),
        Box::new(uv::Uv),
        Box::new(pipx::Pipx),
        Box::new(uvtool::UvTool),
        Box::new(dotnet::Dotnet),
        Box::new(cargo::Cargo),
        Box::new(vscode::VsCode::new("code")),
    ]
}

/// Clear one package cache. `cargo` and `npx` have no manager backend
/// and delete their cache folders directly; every other name runs its
/// manager's cache command.
pub fn clear_cache(name: &str, out: &mut dyn FnMut(String)) -> Result<bool, String> {
    if name == "cargo" {
        return cargo_cache::clear(out);
    }
    if name == "npx" {
        return npx_cache::clear(out);
    }
    let managers = all_managers();
    let Some(manager) = managers.iter().find(|m| m.name() == name) else {
        return Err("package manager not found".to_string());
    };
    manager.clear_cache(out)
}

/// JS global managers that share the npm registry and package ids, so a
/// global install can move between them.
pub const JS_SWAP_MANAGERS: &[&str] = &["npm", "pnpm", "yarn", "bun"];

/// Managers a global package from `source` can move to: the JS family
/// without the source itself. Empty when `source` has no swap family.
pub fn swap_targets(source: &str) -> Vec<&'static str> {
    if !JS_SWAP_MANAGERS.contains(&source) {
        return Vec::new();
    }
    JS_SWAP_MANAGERS
        .iter()
        .copied()
        .filter(|manager| *manager != source)
        .collect()
}

/// True when `id` names one of the JS managers itself. Moving a manager
/// this way would replace the tool mid-job (pnpm, for one, refuses to
/// uninstall itself), so such packages are never offered a move.
pub fn is_swap_self_id(id: &str) -> bool {
    let id = id.trim();
    JS_SWAP_MANAGERS
        .iter()
        .any(|manager| manager.eq_ignore_ascii_case(id))
}

/// The package to hand the target manager: same id at the installed
/// version, which each manager's `install` pins from `available`.
fn swap_target_package(pkg: &Package, target: &str) -> Package {
    Package {
        name: pkg.name.clone(),
        id: pkg.id.clone(),
        current: pkg.current.clone(),
        available: pkg.current.clone(),
        source: target.to_string(),
        selected: false,
    }
}

/// Move a global package to another manager at the same version: install
/// with the target first, then remove the source copy. Installing first
/// keeps the original working when the target install fails; a failure
/// removing the source copy afterwards leaves both copies installed.
pub fn move_package(
    pkg: &Package,
    target: &str,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    if !swap_targets(&pkg.source).contains(&target) {
        return Err(format!("cannot move a {} package to {target}", pkg.source));
    }
    if is_swap_self_id(&pkg.id) {
        return Err(format!(
            "{} is a package manager itself and cannot be moved",
            pkg.id
        ));
    }
    let managers = all_managers();
    let target_manager = managers
        .iter()
        .find(|manager| manager.name() == target)
        .ok_or_else(|| format!("package manager not found: {target}"))?;
    let source_manager = managers
        .iter()
        .find(|manager| manager.name() == pkg.source)
        .ok_or_else(|| format!("package manager not found: {}", pkg.source))?;
    if !manager_available(target_manager.as_ref()) {
        return Err(format!("{target} is not installed or not on PATH"));
    }
    let spec = pin_at(&pkg.id, &pkg.current);
    out(format!("Installing {spec} with {target}..."));
    let target_pkg = swap_target_package(pkg, target);
    target_manager
        .install(&target_pkg, out)
        .map_err(|e| format!("installing {spec} with {target} failed: {e}"))?;
    out(format!("Removing the {} copy...", pkg.source));
    source_manager.uninstall(pkg, out).map_err(|e| {
        format!(
            "installed with {target}, but removing the {} copy failed: {e}. \
             Both copies now exist; uninstall the {} copy to finish the move.",
            pkg.source, pkg.source
        )
    })
}

/// Re-install an npm global package with pnpm. Add it with pnpm first, then
/// remove the npm copy. Uses the installed version when it is known.
pub fn reinstall_with_pnpm(pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
    move_package(pkg, "pnpm", out)
}

/// Exact `@` pin for one package: `name@version`, or just `name` when the
/// version is empty or all whitespace.
pub fn pin_at(id: &str, version: &str) -> String {
    let version = version.trim();
    if version.is_empty() {
        id.to_string()
    } else {
        format!("{id}@{version}")
    }
}

/// Exact `==` pin for one package: `name==version`, or just `name` when the
/// version is empty or all whitespace.
pub fn pin_eq(id: &str, version: &str) -> String {
    let version = version.trim();
    if version.is_empty() {
        id.to_string()
    } else {
        format!("{id}=={version}")
    }
}

/// Lower a spawned job child's scheduling priority so a build that
/// saturates every core (rustc above all) cannot starve the UI thread.
/// Best-effort: failures leave the default priority untouched.
#[cfg(windows)]
fn set_below_normal_priority(child: &std::process::Child) {
    use std::os::windows::io::AsRawHandle;
    #[allow(unsafe_code)]
    let _ = unsafe {
        windows::Win32::System::Threading::SetPriorityClass(
            windows::Win32::Foundation::HANDLE(child.as_raw_handle()),
            windows::Win32::System::Threading::BELOW_NORMAL_PRIORITY_CLASS,
        )
    };
}

/// Run a command with piped stdout and stderr. Each cleaned output line goes
/// to `out` while the command runs; returns its exit status. Child stdin is
/// always null so a prompt cannot block a GUI job. The active child is
/// registered for cancellation and its process tree is killed on Stop.
pub fn run_streaming(cmd: &mut Command, out: &mut dyn FnMut(String)) -> Result<ExitStatus, String> {
    run_streaming_limited(cmd, out, None)
}

/// Run a command like [`run_streaming`], but kill its process tree when
/// `timeout` elapses. Maintenance actions use this to stay bounded.
pub fn run_streaming_with_timeout(
    cmd: &mut Command,
    out: &mut dyn FnMut(String),
    timeout: Duration,
) -> Result<ExitStatus, String> {
    run_streaming_limited(cmd, out, Some(timeout))
}

enum End {
    Exited(std::io::Result<ExitStatus>),
    Cancelled,
    TimedOut,
}

fn timeout_text(timeout: Duration) -> String {
    if timeout.as_secs() > 0 {
        format!("timed out after {} s", timeout.as_secs())
    } else {
        format!("timed out after {} ms", timeout.as_millis())
    }
}

fn run_streaming_limited(
    cmd: &mut Command,
    out: &mut dyn FnMut(String),
    timeout: Option<Duration>,
) -> Result<ExitStatus, String> {
    if cancel::is_cancelled() {
        return Err("stopped".to_string());
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let pid = child.id();
    // Job children (rustc above all) can saturate every core while
    // compiling; below-normal priority keeps the UI thread scheduled so
    // the window stays responsive whatever is running.
    #[cfg(windows)]
    set_below_normal_priority(&child);
    cancel::set_child(pid);
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || forward(stdout, &tx)));
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || forward(stderr, &tx)));
    }
    drop(tx);
    let deadline = timeout.map(|limit| Instant::now() + limit);
    let end = loop {
        if cancel::is_cancelled() {
            break End::Cancelled;
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            break End::TimedOut;
        }
        match child.try_wait() {
            Ok(Some(status)) => break End::Exited(Ok(status)),
            Ok(None) => {}
            Err(error) => break End::Exited(Err(error)),
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => out(line),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    };
    match &end {
        End::Cancelled | End::TimedOut => {
            cancel::kill_tree(pid);
            let _ = child.kill();
            let _ = child.wait();
        }
        End::Exited(Err(_)) => {
            let _ = child.kill();
            let _ = child.wait();
        }
        End::Exited(Ok(_)) => {}
    }
    cancel::clear_child(pid);
    // Drain the lines the readers already buffered, but do not wait for
    // pipe EOF. On Windows a detached grandchild (for example an installer
    // that launches the freshly installed app) can inherit the stdout and
    // stderr handles and keep the readers blocked after the command itself
    // has exited; waiting on the channel kept the job open at 99% after a
    // successful update. Stop once the lines go quiet.
    let mut readers_done = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(line) => out(line),
            Err(mpsc::RecvTimeoutError::Timeout) => break,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                readers_done = true;
                break;
            }
        }
    }
    if readers_done {
        for reader in readers {
            let _ = reader.join();
        }
    }
    match end {
        End::Cancelled => Err("stopped".to_string()),
        End::TimedOut => Err(timeout_text(timeout.unwrap_or_default())),
        End::Exited(Ok(status)) => {
            if cancel::is_cancelled() {
                Err("stopped".to_string())
            } else {
                Ok(status)
            }
        }
        End::Exited(Err(error)) => Err(error.to_string()),
    }
}

/// Run a command with a hard time limit and return its full output. stdout
/// and stderr are drained on reader threads so a full pipe cannot deadlock
/// the wait. The process tree is killed on timeout or Stop; those paths
/// return `"timed out after N s"` and `"stopped"`.
pub fn output_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    if cancel::is_cancelled() {
        return Err("stopped".to_string());
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let pid = child.id();
    #[cfg(windows)]
    set_below_normal_priority(&child);
    cancel::set_child(pid);
    let read_all = |pipe: Option<Box<dyn Read + Send>>| {
        pipe.map(|mut pipe| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.read_to_end(&mut buf);
                buf
            })
        })
    };
    let stdout_reader = read_all(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let stderr_reader = read_all(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    let mut stopped = false;
    let status = loop {
        if cancel::is_cancelled() {
            stopped = true;
            cancel::kill_tree(pid);
            let _ = child.kill();
            let _ = child.wait();
            break Err("stopped".to_string());
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    cancel::kill_tree(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(timeout_text(timeout));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                break Err(error.to_string());
            }
        }
    };
    cancel::clear_child(pid);
    let stdout = stdout_reader
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    let stderr = stderr_reader
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    if stopped || cancel::is_cancelled() {
        return Err("stopped".to_string());
    }
    if timed_out {
        return Err(timeout_text(timeout));
    }
    let status = status?;
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// Run a command like [`run_streaming`], but under a restricted token at
/// medium integrity, dropping administrator rights the parent process may
/// hold. Used to retry winget operations on user-scope packages, which
/// winget refuses from an administrator context. Falls back to
/// [`run_streaming`] off Windows.
pub(super) fn run_streaming_unelevated(
    cmd: &Command,
    out: &mut dyn FnMut(String),
) -> Result<ExitStatus, String> {
    #[cfg(windows)]
    let result = run_streaming_unelevated_windows(cmd, out);
    #[cfg(not(windows))]
    let result = {
        let mut cmd = cmd.clone();
        run_streaming(&mut cmd, out)
    };
    result
}

/// Quote one argument for a Windows command line.
fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut quoted = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => {
                backslashes += 1;
                quoted.push(ch);
            }
            '"' => {
                quoted.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                quoted.push_str("\\\"");
            }
            _ => {
                backslashes = 0;
                quoted.push(ch);
            }
        }
    }
    quoted.push_str(&"\\".repeat(backslashes));
    quoted.push('"');
    quoted
}

/// Build a `CreateProcess` environment block (sorted, double-null
/// terminated UTF-16) from entries, dropping keys mapped to `None`.
/// The sort is case-insensitive: `CreateProcess` rejects an unsorted block.
fn env_block(entries: &[(std::ffi::OsString, Option<std::ffi::OsString>)]) -> Vec<u16> {
    let mut merged: std::collections::BTreeMap<String, (String, String)> =
        std::collections::BTreeMap::new();
    for (key, value) in entries {
        let upper = key.to_string_lossy().to_ascii_uppercase();
        match value {
            Some(value) => {
                merged.insert(
                    upper,
                    (
                        key.to_string_lossy().into_owned(),
                        value.to_string_lossy().into_owned(),
                    ),
                );
            }
            None => {
                merged.remove(&upper);
            }
        }
    }
    let mut block = Vec::new();
    for (_, (key, value)) in merged {
        block.extend(format!("{key}={value}").encode_utf16());
        block.push(0);
    }
    block.push(0);
    block
}

/// A primary token for the interactive user without administrator rights:
/// a duplicate of the Explorer shell token (already medium integrity
/// with the session's groups), falling back to a restricted LUA token
/// derived from this process when Explorer is not running. The flag
/// says the token may go through `CreateProcessWithTokenW`: from an
/// elevated caller `CreateProcessAsUserW` fails with
/// `ERROR_PRIVILEGE_NOT_HELD` (0x80070522) even with
/// `SeImpersonatePrivilege` enabled, while `WithTokenW` works with the
/// Explorer token. Restricted LUA tokens are rejected by `WithTokenW`,
/// so they keep the `AsUser` path.
#[cfg(windows)]
fn unelevated_token() -> Result<(windows::Win32::Foundation::HANDLE, bool), String> {
    match explorer_token() {
        Ok(token) => Ok((token, true)),
        Err(_) => restricted_token().map(|token| (token, false)),
    }
}

#[cfg(windows)]
fn explorer_token() -> Result<windows::Win32::Foundation::HANDLE, String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Security::{
        DuplicateTokenEx, SecurityIdentification, TOKEN_ALL_ACCESS, TokenPrimary,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let err = |what: &str, e: windows::core::Error| format!("explorer token ({what}): {e}");
    #[allow(unsafe_code)]
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
        .map_err(|e| err("snapshot", e))?;
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut pid = None;
    #[allow(unsafe_code)]
    let mut more = unsafe { Process32FirstW(snapshot, &raw mut entry) }.is_ok();
    while more {
        let end = entry
            .szExeFile
            .iter()
            .position(|&ch| ch == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
        if name.eq_ignore_ascii_case("explorer.exe") {
            pid = Some(entry.th32ProcessID);
            break;
        }
        #[allow(unsafe_code)]
        let next = unsafe { Process32NextW(snapshot, &raw mut entry) };
        more = next.is_ok();
    }
    #[allow(unsafe_code)]
    let _ = unsafe { CloseHandle(snapshot) };
    let pid = pid.ok_or_else(|| "explorer.exe not found".to_string())?;
    #[allow(unsafe_code)]
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map_err(|e| err("OpenProcess", e))?;
    let mut token = windows::Win32::Foundation::HANDLE::default();
    #[allow(unsafe_code)]
    let opened = unsafe { OpenProcessToken(process, TOKEN_ALL_ACCESS, &raw mut token) };
    #[allow(unsafe_code)]
    let _ = unsafe { CloseHandle(process) };
    opened.map_err(|e| err("OpenProcessToken", e))?;
    let mut duplicated = windows::Win32::Foundation::HANDLE::default();
    #[allow(unsafe_code)]
    let duplicated_result = unsafe {
        DuplicateTokenEx(
            token,
            TOKEN_ALL_ACCESS,
            None,
            SecurityIdentification,
            TokenPrimary,
            &raw mut duplicated,
        )
    };
    #[allow(unsafe_code)]
    let _ = unsafe { CloseHandle(token) };
    duplicated_result.map_err(|e| err("DuplicateTokenEx", e))?;
    Ok(duplicated)
}

/// Enable the privileges `CreateProcessAsUserW` needs on this process's
/// token when they are assigned but disabled, as they are in an elevated
/// administrator token. Without this the call fails with
/// `ERROR_PRIVILEGE_NOT_HELD` (0x80070522) and the unelevated retry never
/// starts. Absent privileges (a standard medium-integrity token) are
/// simply not enabled; the spawn then reports its own error.
#[cfg(windows)]
fn enable_create_process_privileges() {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
    use windows::Win32::Security::{
        AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
        TOKEN_ACCESS_MASK, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::core::PWSTR;
    let mut token = HANDLE::default();
    #[allow(unsafe_code)]
    if unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ACCESS_MASK(TOKEN_ADJUST_PRIVILEGES.0 | TOKEN_QUERY.0),
            &raw mut token,
        )
    }
    .is_err()
    {
        return;
    }
    for name in ["SeImpersonatePrivilege", "SeAssignPrimaryTokenPrivilege"] {
        let mut luid = LUID::default();
        let mut wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        #[allow(unsafe_code)]
        if unsafe { LookupPrivilegeValueW(None, PWSTR(wide.as_mut_ptr()), &raw mut luid) }.is_err()
        {
            continue;
        }
        let privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        #[allow(unsafe_code)]
        let _ = unsafe {
            AdjustTokenPrivileges(token, false, Some(&raw const privileges), 0, None, None)
        };
    }
    #[allow(unsafe_code)]
    let _ = unsafe { CloseHandle(token) };
}

#[cfg(windows)]
fn restricted_token() -> Result<windows::Win32::Foundation::HANDLE, String> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        CREATE_RESTRICTED_TOKEN_FLAGS, CreateRestrictedToken, DISABLE_MAX_PRIVILEGE, LUA_TOKEN,
        TOKEN_ACCESS_MASK, TOKEN_DUPLICATE,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let err = |what: &str, e: windows::core::Error| format!("restricted token ({what}): {e}");
    let mut source = HANDLE::default();
    #[allow(unsafe_code)]
    let opened = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ACCESS_MASK(TOKEN_DUPLICATE.0),
            &raw mut source,
        )
    };
    opened.map_err(|e| err("OpenProcessToken", e))?;
    let mut restricted = HANDLE::default();
    #[allow(unsafe_code)]
    let created = unsafe {
        CreateRestrictedToken(
            source,
            CREATE_RESTRICTED_TOKEN_FLAGS(DISABLE_MAX_PRIVILEGE.0 | LUA_TOKEN.0),
            None,
            None,
            None,
            &raw mut restricted,
        )
    };
    #[allow(unsafe_code)]
    let _ = unsafe { CloseHandle(source) };
    created.map_err(|e| err("CreateRestrictedToken", e))?;
    Ok(restricted)
}

#[cfg(windows)]
fn run_streaming_unelevated_windows(
    cmd: &Command,
    out: &mut dyn FnMut(String),
) -> Result<ExitStatus, String> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle};
    use std::os::windows::process::ExitStatusExt;
    use windows::Win32::Foundation::{
        CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation,
    };
    use windows::Win32::Security::{
        PSID, SID_AND_ATTRIBUTES, SetTokenInformation, TOKEN_MANDATORY_LABEL, TokenIntegrityLevel,
    };
    use windows::Win32::System::Threading::{
        CREATE_NO_WINDOW, CREATE_PROCESS_LOGON_FLAGS, CREATE_UNICODE_ENVIRONMENT,
        CreateProcessAsUserW, CreateProcessWithTokenW, GetExitCodeProcess, PROCESS_INFORMATION,
        STARTF_USESTDHANDLES, STARTUPINFOW, WaitForSingleObject,
    };
    use windows::core::PWSTR;

    if cancel::is_cancelled() {
        return Err("stopped".to_string());
    }
    enable_create_process_privileges();
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut command_line: String = quote_arg(&program);
    for arg in cmd.get_args() {
        command_line.push(' ');
        command_line.push_str(&quote_arg(&arg.to_string_lossy()));
    }
    let mut command_line_wide: Vec<u16> = command_line.encode_utf16().collect();
    command_line_wide.push(0);

    let mut entries: Vec<(std::ffi::OsString, Option<std::ffi::OsString>)> = std::env::vars_os()
        .map(|(key, value)| (key, Some(value)))
        .collect();
    entries.extend(
        cmd.get_envs()
            .map(|(key, value)| (key.to_owned(), value.map(ToOwned::to_owned))),
    );
    let env_wide = env_block(&entries);

    let current_dir_wide: Option<Vec<u16>> = cmd.get_current_dir().map(|dir| {
        let mut wide: Vec<u16> = dir.as_os_str().to_string_lossy().encode_utf16().collect();
        wide.push(0);
        wide
    });
    let (out_reader, out_writer) = std::io::pipe().map_err(|e| e.to_string())?;
    let (in_reader, in_writer) = std::io::pipe().map_err(|e| e.to_string())?;
    let mut process_info = PROCESS_INFORMATION::default();
    let mut spawn = |process_info: &mut PROCESS_INFORMATION| -> Result<(), String> {
        let err = |what: &str, e: windows::core::Error| {
            format!("could not start {program} unelevated ({what}): {e}")
        };
        let (restricted, use_with_token) = unelevated_token()
            .map_err(|e| format!("could not start {program} unelevated (token): {e}"))?;
        // Drop the integrity label to medium (S-1-16-8192) as well, so the
        // child also loses high-integrity-only access paths.
        let sid: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 5, 0x00, 0x20, 0, 0];
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: PSID(sid.as_ptr() as *mut _),
                Attributes: 0,
            },
        };
        #[allow(unsafe_code)]
        let _ = unsafe {
            SetTokenInformation(
                restricted,
                TokenIntegrityLevel,
                (&raw const label).cast::<core::ffi::c_void>(),
                std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32,
            )
        };
        for handle in [out_writer.as_raw_handle(), in_reader.as_raw_handle()] {
            #[allow(unsafe_code)]
            let _ = unsafe {
                SetHandleInformation(
                    HANDLE(handle.cast()),
                    HANDLE_FLAG_INHERIT.0,
                    HANDLE_FLAG_INHERIT,
                )
            };
        }
        let startup = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_USESTDHANDLES,
            hStdInput: HANDLE(in_reader.as_raw_handle().cast()),
            hStdOutput: HANDLE(out_writer.as_raw_handle().cast()),
            hStdError: HANDLE(out_writer.as_raw_handle().cast()),
            ..Default::default()
        };
        let current_dir = current_dir_wide
            .as_ref()
            .map_or(windows::core::PCWSTR::null(), |wide| {
                windows::core::PCWSTR(wide.as_ptr())
            });
        #[allow(unsafe_code)]
        let spawned = unsafe {
            if use_with_token {
                CreateProcessWithTokenW(
                    restricted,
                    CREATE_PROCESS_LOGON_FLAGS(0),
                    windows::core::PCWSTR::null(),
                    Some(PWSTR(command_line_wide.as_mut_ptr())),
                    CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                    Some(env_wide.as_ptr().cast::<core::ffi::c_void>()),
                    current_dir,
                    &raw const startup,
                    process_info,
                )
            } else {
                CreateProcessAsUserW(
                    Some(restricted),
                    windows::core::PCWSTR::null(),
                    Some(PWSTR(command_line_wide.as_mut_ptr())),
                    None,
                    None,
                    true,
                    CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                    Some(env_wide.as_ptr().cast::<core::ffi::c_void>()),
                    current_dir,
                    &raw const startup,
                    process_info,
                )
            }
        };
        #[allow(unsafe_code)]
        let _ = unsafe { CloseHandle(restricted) };
        spawned.map_err(|e| {
            err(
                if use_with_token {
                    "CreateProcessWithTokenW"
                } else {
                    "CreateProcessAsUser"
                },
                e,
            )
        })
    };
    let spawned = spawn(&mut process_info);
    drop(out_writer);
    drop(in_reader);
    drop(in_writer);
    #[allow(unsafe_code)]
    let reader_file = unsafe { std::fs::File::from_raw_handle(out_reader.into_raw_handle()) };
    spawned?;
    let pid = process_info.dwProcessId;
    cancel::set_child(pid);
    let (tx, rx) = mpsc::channel::<String>();
    let reader = std::thread::spawn(move || forward(reader_file, &tx));
    for line in rx {
        out(line);
    }
    let _ = reader.join();
    #[allow(unsafe_code)]
    let waited = unsafe { WaitForSingleObject(process_info.hProcess, u32::MAX) };
    let _ = waited;
    let mut code: u32 = 0;
    #[allow(unsafe_code)]
    let _ = unsafe { GetExitCodeProcess(process_info.hProcess, &raw mut code) };
    #[allow(unsafe_code)]
    let _ = unsafe { CloseHandle(process_info.hProcess) };
    #[allow(unsafe_code)]
    let _ = unsafe { CloseHandle(process_info.hThread) };
    cancel::clear_child(pid);
    if cancel::is_cancelled() {
        return Err("stopped".to_string());
    }
    Ok(ExitStatus::from_raw(code))
}

/// Time limit for a manager listing command (`list_upgrades`, `list_installed`).
pub const LIST_TIMEOUT: Duration = Duration::from_secs(180);

/// Time limit for winget listing commands, which can refresh its source index.
pub const WINGET_LIST_TIMEOUT: Duration = Duration::from_secs(300);

/// Run a package-manager listing command and check its exit status. Exit
/// codes in `allowed` count as success (for example npm `outdated` returns 1
/// when updates exist, and Chocolatey enhanced output can return 2).
pub fn listing_output(
    cmd: &mut Command,
    timeout: Duration,
    allowed: &[i32],
) -> Result<std::process::Output, String> {
    let out = output_with_timeout(cmd, timeout)?;
    let code = out.status.code();
    if out.status.success() || code.is_some_and(|code| allowed.contains(&code)) {
        return Ok(out);
    }
    let stderr_raw = String::from_utf8_lossy(&out.stderr);
    let stdout_raw = String::from_utf8_lossy(&out.stdout);
    let stderr = strip_ansi(&stderr_raw);
    let stdout = strip_ansi(&stdout_raw);
    let detail = stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("no error output");
    Err(format!("exit code {code:?}: {detail}"))
}

/// True when a value is safe to pass to a package-manager command as a
/// positional argument or option value: non-empty, without control
/// characters, and not beginning with `-` (which would parse as an option).
pub fn safe_cli_value(value: &str) -> bool {
    let trimmed = value.trim();
    !trimmed.is_empty() && !trimmed.starts_with('-') && !trimmed.chars().any(char::is_control)
}

/// Error text for an unsafe package id or version.
pub fn unsafe_cli_value_error(kind: &str, value: &str) -> String {
    if value.trim().is_empty() {
        format!("{kind} is empty")
    } else {
        format!("{kind} {value:?} cannot be passed to a package manager command")
    }
}

/// Check a package id or version before building a command that takes it as a
/// positional argument or option value.
pub fn validate_cli_value(kind: &str, value: &str) -> Result<(), String> {
    if safe_cli_value(value) {
        Ok(())
    } else {
        Err(unsafe_cli_value_error(kind, value))
    }
}

/// Run `cmd` streaming its output, mapping a non-zero exit to the shared
/// `exit code {:?}` error text. Managers with custom failure handling (held
/// retry lines, labelled steps) keep using `run_streaming` directly.
pub fn run_checked(cmd: &mut Command, out: &mut dyn FnMut(String)) -> Result<(), String> {
    let status = run_streaming(cmd, out)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("exit code {:?}", status.code()))
    }
}

/// HTTP fetches through curl; see [`http`]. Re-exported here so callers keep
/// using the `crate::managers::curl_*` paths.
pub mod http;

pub use http::{curl_bytes, curl_fetch, curl_json, curl_text, post_json};

/// Maximum number of items [`map_parallel`] runs at the same time. Each item
/// typically spawns a child process (a registry lookup curl), so an unbounded
/// fan-out would exhaust threads and trip registry rate limits.
const MAP_PARALLEL_WORKERS: usize = 8;

/// Run `f` over every item on a bounded worker pool, keeping the input order.
/// Failed joins drop their item; callers use fallible lookups inside `f`.
pub fn map_parallel<T, R>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R>
where
    T: Sync,
    R: Send,
{
    if items.is_empty() {
        return Vec::new();
    }
    let workers = items.len().min(MAP_PARALLEL_WORKERS);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        let f = &f;
        for _ in 0..workers {
            let next = &next;
            handles.push(scope.spawn(|| {
                let mut part = Vec::new();
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(index) else {
                        break;
                    };
                    part.push((index, f(item)));
                }
                part
            }));
        }
        let mut slots: Vec<Option<R>> = (0..items.len()).map(|_| None).collect();
        for handle in handles {
            if let Ok(part) = handle.join() {
                for (index, value) in part {
                    slots[index] = Some(value);
                }
            }
        }
        slots.into_iter().flatten().collect()
    })
}

/// Latest version of a package on the npm registry. Yarn and Bun global
/// packages come from the same registry as npm's.
pub fn npm_registry_latest(name: &str) -> Option<String> {
    let url = format!(
        "https://registry.npmjs.org/{}/latest",
        crate::sources::catalog::url_encode(name)
    );
    curl_json(&url)?
        .get("version")?
        .as_str()
        .map(str::to_string)
}

/// Latest version of a project on `PyPI`, for pipx and uv tool upgrades.
pub fn pypi_latest(name: &str) -> Option<String> {
    let url = format!(
        "https://pypi.org/pypi/{}/json",
        crate::sources::catalog::url_encode(name)
    );
    curl_json(&url)?
        .get("info")?
        .get("version")?
        .as_str()
        .map(str::to_string)
}

/// Drop a leading version-range prefix (`^`, `~`, `>=`, `v`, spaces) from
/// a stored global-package version, leaving the bare version number.
pub fn strip_range(version: &str) -> String {
    version
        .trim()
        .trim_start_matches(['^', '~', '>', '<', '=', 'v', ' '])
        .trim()
        .to_string()
}

/// One physical output line as the terminal would show it: text that
/// overwrites itself with carriage returns (progress bars) reaches the
/// log once, in its final form, instead of as a flood of redraw fragments
/// that can stall the UI while a verbose tool runs.
fn forward_line(text: &str) -> String {
    // Some Windows tools write UTF-16LE text. Drop NUL bytes so the ASCII
    // text stays readable in the log.
    let text = text.replace('\0', "");
    // Drop the line terminator first: with CRLF endings the segment after
    // the last '\r' would be just "\n", losing the whole line.
    let text = text.trim_end_matches(['\r', '\n']);
    let last = text.rsplit('\r').next().unwrap_or("");
    strip_ansi(last).trim_end().to_string()
}

fn forward<R: Read>(reader: R, tx: &mpsc::Sender<String>) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&buf);
        let line = forward_line(&text);
        if !line.is_empty() {
            let _ = tx.send(line);
        }
    }
}

/// Return the part of `text` from the first `open` to the last `close`.
/// Used to skip banner lines that commands print before JSON output.
pub fn json_slice(text: &str, open: char, close: char) -> &str {
    let (Some(start), Some(end)) = (text.find(open), text.rfind(close)) else {
        return "";
    };
    if end < start { "" } else { &text[start..=end] }
}

/// Whitespace-column rows of a command output table: skips `skip` header
/// lines, then yields each line's whitespace-split columns.
pub fn column_rows(text: &str, skip: usize) -> impl Iterator<Item = Vec<&str>> + '_ {
    text.lines()
        .skip(skip)
        .map(|line| line.split_whitespace().collect())
}

/// Try to read a progress fraction (0.0..=1.0) from a command output line.
/// Understands byte counters like pip's `9.7/9.7 MB 15.9 MB/s` and plain
/// percentages like `42%`.
pub fn parse_progress(line: &str) -> Option<f32> {
    byte_progress(line).or_else(|| percent_progress(line))
}

/// Read `done/total UNIT` (for example `9.7/9.7 MB`).
fn byte_progress(line: &str) -> Option<f32> {
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'/' || i == 0 || i + 1 >= bytes.len() {
            continue;
        }
        let mut start = i;
        while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.') {
            start -= 1;
        }
        let mut end = i + 1;
        while end < bytes.len() && bytes[end] == b' ' {
            end += 1;
        }
        let num_start = end;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
            end += 1;
        }
        if start == i || num_start == end {
            continue;
        }
        let mut unit_at = end;
        while unit_at < bytes.len() && bytes[unit_at] == b' ' {
            unit_at += 1;
        }
        let unit: String = line[unit_at..]
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .collect();
        let is_size = matches!(
            unit.as_str(),
            "B" | "kB" | "KB" | "MB" | "GB" | "TB" | "KiB" | "MiB" | "GiB" | "TiB"
        );
        if !is_size {
            continue;
        }
        let (Ok(done), Ok(total)) = (
            line[start..i].parse::<f32>(),
            line[num_start..end].parse::<f32>(),
        ) else {
            continue;
        };
        if total > 0.0 && done >= 0.0 {
            return Some((done / total).clamp(0.0, 1.0));
        }
    }
    None
}

/// Read a plain percentage such as `42%`.
fn percent_progress(line: &str) -> Option<f32> {
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b != b'%' {
            continue;
        }
        let mut start = i;
        while start > 0 && (bytes[start - 1].is_ascii_digit() || bytes[start - 1] == b'.') {
            start -= 1;
        }
        if start == i {
            continue;
        }
        if let Ok(pct) = line[start..i].trim_end_matches('.').parse::<f32>()
            && (0.0..=100.0).contains(&pct)
        {
            return Some(pct / 100.0);
        }
    }
    None
}

/// Remove ANSI escape sequences (colors, cursor movement). Most lines carry
/// none, so the common case borrows the input instead of copying it.
pub fn strip_ansi(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains('\x1b') {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            while let Some(&n) = chars.peek() {
                chars.next();
                if n == 'm' {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    std::borrow::Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::{
        env_block, forward_line, is_swap_self_id, parse_progress, quote_arg, swap_target_package,
        swap_targets,
    };
    use crate::base::model::Package;

    #[test]
    fn forward_line_keeps_only_the_final_carriage_return_segment() {
        assert_eq!(forward_line("Compiling ripgrep\n"), "Compiling ripgrep");
        assert_eq!(
            forward_line("Building 1/450\rBuilding 200/450\rBuilding 450/450\n"),
            "Building 450/450"
        );
        assert_eq!(forward_line("\r\n"), "");
        assert_eq!(forward_line("  indented output  \n"), "  indented output");
        // CRLF-terminated lines keep their text (cmd.exe and other
        // Windows tools write these; the final segment after the '\r'
        // would otherwise be just the '\n').
        assert_eq!(forward_line("plain line\r\n"), "plain line");
        assert_eq!(
            forward_line("Building 1/450\rBuilding 450/450\r\n"),
            "Building 450/450"
        );
    }

    #[test]
    fn manager_names_match_manager_order() {
        let names: Vec<&str> = super::all_managers().iter().map(|m| m.name()).collect();
        assert_eq!(names.as_slice(), super::MANAGER_NAMES);
    }

    #[cfg(windows)]
    #[test]
    fn batch_shim_resolution_follows_searchpath_order() {
        use super::batch_shim_in;
        use std::path::{Path, PathBuf};
        let dirs = vec![PathBuf::from(r"C:\first"), PathBuf::from(r"C:\second")];
        let exts = [
            ".com".to_string(),
            ".exe".to_string(),
            ".bat".to_string(),
            ".cmd".to_string(),
        ];
        let has = |paths: &[&str]| {
            let owned: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            move |path: &Path| owned.contains(&path.to_path_buf())
        };
        // Shim-only install (stock Node/pnpm): the .cmd hit wraps.
        assert_eq!(
            batch_shim_in("npm", &dirs, &exts, &has(&[r"C:\first\npm.cmd"])),
            Some(PathBuf::from(r"C:\first\npm.cmd"))
        );
        // An .exe in an earlier directory wins over a later shim...
        assert_eq!(
            batch_shim_in(
                "npm",
                &dirs,
                &exts,
                &has(&[r"C:\second\npm.cmd", r"C:\first\npm.exe"])
            ),
            None
        );
        // ...and over a shim in the same directory.
        assert_eq!(
            batch_shim_in(
                "npm",
                &dirs,
                &exts,
                &has(&[r"C:\first\npm.cmd", r"C:\first\npm.exe"])
            ),
            None
        );
        // No hit, an explicit extension, and a qualified path never wrap.
        assert_eq!(batch_shim_in("npm", &dirs, &exts, &has(&[])), None);
        assert_eq!(
            batch_shim_in("curl.exe", &dirs, &exts, &has(&[r"C:\first\curl.exe"])),
            None
        );
        assert_eq!(
            batch_shim_in(r"C:\bin\npm", &dirs, &exts, &has(&[r"C:\bin\npm.cmd"])),
            None
        );
    }

    #[test]
    fn quote_arg_follows_windows_rules() {
        assert_eq!(quote_arg("winget"), "winget");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg("two words"), "\"two words\"");
        assert_eq!(
            quote_arg(r"C:\Program Files\fnm"),
            r#""C:\Program Files\fnm""#
        );
        assert_eq!(quote_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote_arg("two words\\"), "\"two words\\\\\"");
    }

    #[test]
    fn env_block_is_sorted_double_null_terminated() {
        let entries = vec![
            ("B".into(), Some("2".into())),
            ("A".into(), Some("1".into())),
            ("GONE".into(), None),
        ];
        let block = env_block(&entries);
        let text = String::from_utf16_lossy(&block);
        assert_eq!(text, "A=1\0B=2\0\0");
    }

    #[test]
    fn cargo_is_a_manager_and_a_cache_row() {
        assert!(super::CACHE_MANAGERS.contains(&"cargo"));
        assert!(super::cache_info("cargo").is_some());
        assert!(super::MANAGER_NAMES.contains(&"cargo"));
        assert!(
            super::all_managers()
                .iter()
                .any(|manager| manager.name() == "cargo")
        );
    }

    #[test]
    fn npx_is_a_cache_row_but_not_a_manager() {
        assert!(super::CACHE_MANAGERS.contains(&"npx"));
        assert!(super::cache_info("npx").is_some());
        assert!(!super::MANAGER_NAMES.contains(&"npx"));
        assert!(
            !super::all_managers()
                .iter()
                .any(|manager| manager.name() == "npx")
        );
    }

    #[test]
    fn swap_targets_are_the_js_family_without_the_source() {
        assert_eq!(swap_targets("npm"), ["pnpm", "yarn", "bun"]);
        assert_eq!(swap_targets("bun"), ["npm", "pnpm", "yarn"]);
        assert_eq!(swap_targets("winget"), Vec::<&str>::new());
        assert_eq!(swap_targets("pipx"), Vec::<&str>::new());
    }

    #[test]
    fn swap_self_id_names_the_managers_themselves() {
        assert!(is_swap_self_id("pnpm"));
        assert!(is_swap_self_id(" NPM "));
        assert!(!is_swap_self_id("typescript"));
        assert!(!is_swap_self_id("@scope/pnpm"));
    }

    #[test]
    fn swap_target_package_pins_the_installed_version() {
        let pkg = Package {
            name: "left-pad".to_string(),
            id: "left-pad".to_string(),
            current: "1.3.0".to_string(),
            available: "1.4.0".to_string(),
            source: "npm".to_string(),
            selected: true,
        };
        let target = swap_target_package(&pkg, "pnpm");
        assert_eq!(target.source, "pnpm");
        assert_eq!(target.available, "1.3.0");
        assert_eq!(target.current, "1.3.0");
        assert!(!target.selected);
    }

    #[test]
    fn move_package_refuses_non_family_and_self_packages() {
        let pkg = Package {
            name: "ruff".to_string(),
            id: "ruff".to_string(),
            current: "0.8.0".to_string(),
            available: String::new(),
            source: "pipx".to_string(),
            selected: false,
        };
        assert_eq!(
            super::move_package(&pkg, "npm", &mut |_| {}).err(),
            Some("cannot move a pipx package to npm".to_string())
        );
        let self_pkg = Package {
            source: "npm".to_string(),
            id: "pnpm".to_string(),
            ..pkg
        };
        assert_eq!(
            super::move_package(&self_pkg, "bun", &mut |_| {}).err(),
            Some("pnpm is a package manager itself and cannot be moved".to_string())
        );
    }

    #[test]
    fn stop_terminates_running_child_tree() {
        use crate::base::cancel::{self, TEST_LOCK};
        use std::process::Command;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cancel::reset();
        let (tx, rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            let started = Instant::now();
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", "ping", "-n", "30", "127.0.0.1"]);
            let result = super::run_streaming(&mut cmd, &mut |_| {});
            let _ = tx.send((result, started.elapsed()));
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cancel::has_active_child() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(cancel::has_active_child(), "child process did not start");
        cancel::stop();
        let outcome = rx.recv_timeout(Duration::from_secs(5));
        assert!(
            matches!(outcome, Ok((Err(ref e), _)) if e == "stopped"),
            "expected stopped error, got {:?}",
            outcome.as_ref().map(|(result, _)| result)
        );
        if let Ok((_, elapsed)) = outcome {
            assert!(elapsed < Duration::from_secs(5), "stop took {elapsed:?}");
        }
        let _ = handle.join();
        cancel::reset();
    }

    /// Needs a token holding `SeImpersonatePrivilege` (an elevated admin
    /// shell): a medium-integrity test process cannot enable a privilege
    /// it was never assigned, so `CreateProcessAsUser` fails there.
    /// Run with `cargo test -- --ignored unelevated` from an admin shell.
    #[test]
    #[ignore = "needs an elevated token with SeImpersonatePrivilege"]
    fn unelevated_child_streams_output() {
        use crate::base::cancel::{self, TEST_LOCK};
        use std::cell::RefCell;
        use std::process::Command;
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cancel::reset();
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "echo unelevated-ok"]);
        let lines: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let Ok(status) = super::run_streaming_unelevated(&cmd, &mut |line| {
            lines.borrow_mut().push(line);
        }) else {
            panic!("unelevated child should start from an elevated token");
        };
        assert!(status.success(), "unelevated child failed: {status}");
        assert!(
            lines
                .borrow()
                .iter()
                .any(|line| line.contains("unelevated-ok")),
            "missing echo output: {:?}",
            lines.borrow()
        );
        cancel::reset();
    }

    #[test]
    fn prompting_child_does_not_block_on_stdin() {
        use crate::base::cancel::{self, TEST_LOCK};
        use std::process::Command;
        use std::sync::mpsc;
        use std::time::Duration;
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cancel::reset();
        let (tx, rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", "set /p value="]);
            let result = super::run_streaming(&mut cmd, &mut |_| {});
            let _ = tx.send(result.is_ok());
        });
        let outcome = rx.recv_timeout(Duration::from_secs(5));
        assert!(matches!(outcome, Ok(true)), "child blocked on stdin");
        let _ = handle.join();
        cancel::reset();
    }

    #[test]
    fn cancelled_job_does_not_spawn_a_command() {
        use crate::base::cancel::{self, TEST_LOCK};
        use std::process::Command;
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cancel::reset();
        cancel::stop();
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "echo", "should-not-run"]);
        let result = super::run_streaming(&mut cmd, &mut |_| {});
        assert_eq!(result.err().as_deref(), Some("stopped"));
        cancel::reset();
    }

    #[test]
    fn refresh_availability_reprobes_manager() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Probe {
            probes: Arc<AtomicUsize>,
        }
        impl super::PackageManager for Probe {
            fn name(&self) -> &'static str {
                "pergo-test-probe"
            }
            fn is_available(&self) -> bool {
                self.probes.fetch_add(1, Ordering::SeqCst);
                true
            }
            fn list_upgrades(&self) -> Result<Vec<Package>, String> {
                Ok(Vec::new())
            }
            fn list_installed(&self) -> Result<Vec<Package>, String> {
                Ok(Vec::new())
            }
            fn clear_cache(&self, _out: &mut dyn FnMut(String)) -> Result<bool, String> {
                Ok(false)
            }
            fn uninstall(
                &self,
                _pkg: &Package,
                _out: &mut dyn FnMut(String),
            ) -> Result<(), String> {
                Ok(())
            }
            fn install(&self, _pkg: &Package, _out: &mut dyn FnMut(String)) -> Result<(), String> {
                Ok(())
            }
        }
        let probes = Arc::new(AtomicUsize::new(0));
        let mgr = Probe {
            probes: probes.clone(),
        };
        super::refresh_availability("pergo-test-probe");
        assert!(super::manager_available(&mgr));
        assert!(super::manager_available(&mgr));
        assert_eq!(probes.load(Ordering::SeqCst), 1);
        super::refresh_availability("pergo-test-probe");
        assert!(super::manager_available(&mgr));
        assert_eq!(probes.load(Ordering::SeqCst), 2);
        super::refresh_all_availability();
        assert!(super::manager_available(&mgr));
        assert_eq!(probes.load(Ordering::SeqCst), 3);
        super::refresh_availability("pergo-test-probe");
    }

    #[test]
    fn output_with_timeout_reports_output_timeout_and_stop() {
        use crate::base::cancel::{self, TEST_LOCK};
        use std::process::Command;
        use std::time::Duration;
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cancel::reset();
        let mut fast = Command::new("cmd");
        fast.args(["/C", "echo", "hello-timeout"]);
        let out = super::output_with_timeout(&mut fast, Duration::from_secs(5));
        assert!(out.is_ok(), "fast command failed: {out:?}");
        if let Ok(out) = out {
            assert!(String::from_utf8_lossy(&out.stdout).contains("hello-timeout"));
        }
        let mut slow = Command::new("cmd");
        slow.args(["/C", "ping", "-n", "30", "127.0.0.1"]);
        let started = std::time::Instant::now();
        let timed_out = super::output_with_timeout(&mut slow, Duration::from_millis(200));
        assert_eq!(timed_out.err().as_deref(), Some("timed out after 200 ms"));
        assert!(started.elapsed() < Duration::from_secs(5));
        cancel::stop();
        let mut stopped = Command::new("cmd");
        stopped.args(["/C", "echo", "never"]);
        let result = super::output_with_timeout(&mut stopped, Duration::from_secs(5));
        assert_eq!(result.err().as_deref(), Some("stopped"));
        cancel::reset();
    }

    #[test]
    fn streaming_with_timeout_stops_slow_commands() {
        use crate::base::cancel::{self, TEST_LOCK};
        use std::process::Command;
        use std::time::Duration;
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cancel::reset();
        let mut slow = Command::new("cmd");
        slow.args(["/C", "ping", "-n", "30", "127.0.0.1"]);
        let started = std::time::Instant::now();
        let result =
            super::run_streaming_with_timeout(&mut slow, &mut |_| {}, Duration::from_millis(200));
        assert_eq!(result.err().as_deref(), Some("timed out after 200 ms"));
        assert!(started.elapsed() < Duration::from_secs(5));
        cancel::reset();
    }

    #[cfg(windows)]
    #[test]
    fn streaming_returns_when_a_grandchild_keeps_pipes_open() {
        use crate::base::cancel::{self, TEST_LOCK};
        use std::process::Command;
        use std::time::{Duration, Instant};
        let _guard = TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cancel::reset();
        // `start /B` launches a detached ping that inherits the stdout pipe
        // while the parent cmd exits at once, like an installer that leaves
        // the freshly installed app running.
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "echo parent-output & start /B ping -n 5 127.0.0.1"]);
        let started = Instant::now();
        let mut lines = Vec::new();
        let result = super::run_streaming(&mut cmd, &mut |line| lines.push(line));
        assert!(result.is_ok(), "streaming failed: {result:?}");
        assert!(lines.iter().any(|line| line == "parent-output"));
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "waited for the grandchild: {:?}",
            started.elapsed()
        );
        cancel::reset();
    }

    #[test]
    fn reads_byte_fraction_and_percent() {
        assert_eq!(
            parse_progress("  ━━━━ 9.7/9.7 MB 15.9 MB/s 0:00:00"),
            Some(1.0)
        );
        assert_eq!(parse_progress("   2.0/8.0 MB 3.2 MB/s"), Some(0.25));
        assert_eq!(parse_progress("Downloading 50%"), Some(0.5));
        assert_eq!(
            parse_progress("Requirement already satisfied: narwhals>=1.15.1"),
            None
        );
        assert_eq!(
            parse_progress("Downloading https://example.com/a.whl"),
            None
        );
    }
}

#[cfg(test)]
mod option_tests {
    use super::{
        MANAGER_NAMES, all_managers, bun, cargo, choco, dotnet, npm, pip, pipx, pnpm, scoop, uv,
        uvtool, winget, yarn,
    };
    use crate::base::model::Package;
    use crate::base::package_options::PackageOptions;

    fn pkg(source: &str) -> Package {
        Package {
            name: "Tool".to_string(),
            id: "tool".to_string(),
            current: "1.0.0".to_string(),
            available: "2.0.0".to_string(),
            source: source.to_string(),
            selected: false,
        }
    }

    fn cmd_args(cmd: &std::process::Command) -> Vec<String> {
        cmd.get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    fn full_options(source: &str) -> PackageOptions {
        PackageOptions {
            source: source.to_string(),
            id: "tool".to_string(),
            version: Some("1.5.0".to_string()),
            architecture: Some("x64".to_string()),
            scope: Some("machine".to_string()),
            location: Some("C:\\Tools".to_string()),
            install_args: vec!["--one".to_string()],
            update_args: vec!["--two".to_string()],
            uninstall_args: vec!["--three".to_string()],
        }
    }

    #[test]
    fn every_manager_declares_capabilities() {
        let managers = all_managers();
        assert_eq!(managers.len(), MANAGER_NAMES.len());
        for (manager, name) in managers.iter().zip(MANAGER_NAMES) {
            assert_eq!(manager.name(), *name);
            let caps = manager.capabilities();
            assert!(
                caps.architectures
                    || caps.scopes
                    || caps.location
                    || caps.version_on_install
                    || caps.version_on_update
                    || caps.custom_install_args
                    || caps.custom_update_args
                    || caps.custom_uninstall_args,
                "{name} has no capabilities"
            );
        }
    }

    #[test]
    fn default_options_keep_todays_commands() {
        let opts = PackageOptions::default();
        let npm_pkg = pkg("npm");
        assert_eq!(
            npm::build_install_args(&npm_pkg, &opts, false),
            ["install", "-g", "tool@2.0.0"]
        );
        assert_eq!(
            npm::build_uninstall_args(&npm_pkg, &opts),
            ["uninstall", "-g", "tool"]
        );
        let pnpm_pkg = pkg("pnpm");
        assert_eq!(
            pnpm::build_install_args(&pnpm_pkg, &opts, false),
            ["add", "-g", "tool@2.0.0"]
        );
        assert_eq!(
            pnpm::build_uninstall_args(&pnpm_pkg, &opts),
            ["remove", "-g", "tool"]
        );
        let yarn_pkg = pkg("yarn");
        assert_eq!(
            yarn::build_install_args(&yarn_pkg, &opts, false),
            ["global", "add", "tool@2.0.0"]
        );
        assert_eq!(
            yarn::build_uninstall_args(&yarn_pkg, &opts),
            ["global", "remove", "tool"]
        );
        let bun_pkg = pkg("bun");
        assert_eq!(
            bun::build_install_args(&bun_pkg, &opts, false),
            ["add", "-g", "tool@2.0.0"]
        );
        assert_eq!(
            bun::build_uninstall_args(&bun_pkg, &opts),
            ["remove", "-g", "tool"]
        );
        let native_pip = pkg("pip");
        assert_eq!(
            pip::build_install_args(&native_pip, &opts, false),
            ["install", "tool==2.0.0", "--no-input", "--no-color"]
        );
        assert_eq!(
            pip::build_install_args(&native_pip, &opts, true),
            [
                "install",
                "--upgrade",
                "tool==2.0.0",
                "--no-input",
                "--no-color"
            ]
        );
        assert_eq!(
            pip::build_uninstall_args(&native_pip, &opts),
            ["uninstall", "-y", "--no-input", "--no-color", "tool"]
        );
        let uv_pkg = pkg("uv");
        assert_eq!(
            uv::build_install_args(&uv_pkg, &opts, false),
            ["pip", "install", "tool==2.0.0"]
        );
        assert_eq!(
            uv::build_uninstall_args(&uv_pkg, &opts),
            ["pip", "uninstall", "tool"]
        );
        let standalone = pkg("pipx");
        assert_eq!(
            pipx::build_install_args(&standalone, &opts, false),
            ["install", "--force", "tool==2.0.0"]
        );
        assert_eq!(
            pipx::build_install_args(&standalone, &opts, true),
            ["install", "--force", "tool==2.0.0"]
        );
        assert_eq!(
            pipx::build_uninstall_args(&standalone, &opts),
            ["uninstall", "tool"]
        );
        let uvtool_pkg = pkg("uvtool");
        assert_eq!(
            uvtool::build_install_args(&uvtool_pkg, &opts),
            ["tool", "install", "--force", "tool==2.0.0"]
        );
        assert_eq!(
            uvtool::build_upgrade_args(&uvtool_pkg, &opts),
            ["tool", "upgrade", "tool"]
        );
        assert_eq!(
            uvtool::build_uninstall_args(&uvtool_pkg, &opts),
            ["tool", "uninstall", "tool"]
        );
        let dotnet_pkg = pkg("dotnet");
        assert_eq!(
            dotnet::build_install_args(&dotnet_pkg, &opts, false),
            ["tool", "install", "-g", "tool", "--version", "2.0.0"]
        );
        assert_eq!(
            dotnet::build_install_args(&dotnet_pkg, &opts, true),
            ["tool", "update", "-g", "tool", "--version", "2.0.0"]
        );
        assert_eq!(
            dotnet::build_uninstall_args(&dotnet_pkg, &opts),
            ["tool", "uninstall", "-g", "tool"]
        );
        let cargo_pkg = pkg("cargo");
        assert_eq!(
            cargo::build_install_args(&cargo_pkg, &opts, false),
            ["install", "--force", "tool@2.0.0"]
        );
        assert_eq!(
            cargo::build_uninstall_args(&cargo_pkg, &opts),
            ["uninstall", "tool"]
        );
        let choco_pkg = pkg("choco");
        assert_eq!(
            choco::build_args("install", &choco_pkg, &opts),
            ["install", "tool", "-y", "--no-progress"]
        );
        assert_eq!(
            choco::build_args("upgrade", &choco_pkg, &opts),
            ["upgrade", "tool", "-y", "--no-progress"]
        );
        assert_eq!(
            choco::build_args("uninstall", &choco_pkg, &opts),
            ["uninstall", "tool", "-y", "--no-progress"]
        );
        let scoop_pkg = pkg("scoop");
        assert_eq!(
            scoop::build_args("install", &scoop_pkg, &opts),
            ["/c", "scoop", "install", "tool"]
        );
        assert_eq!(
            scoop::build_args("update", &scoop_pkg, &opts),
            ["/c", "scoop", "update", "tool", "--force"]
        );
        let winget_pkg = pkg("winget");
        let install = cmd_args(&winget::install_command(&winget_pkg, &opts));
        assert!(install.windows(2).any(|w| w == ["--version", "2.0.0"]));
        assert!(!install.iter().any(|arg| arg == "--scope"));
        let upgrade = cmd_args(&winget::upgrade_command(&winget_pkg, false, &opts));
        assert!(!upgrade.iter().any(|arg| arg == "--version"));
    }

    #[test]
    fn options_change_supported_arguments() {
        let npm_pkg = pkg("npm");
        let opts = full_options("npm");
        assert_eq!(
            npm::build_install_args(&npm_pkg, &opts, false),
            ["install", "-g", "tool@1.5.0", "--one"]
        );
        assert_eq!(
            npm::build_install_args(&npm_pkg, &opts, true),
            ["install", "-g", "tool@1.5.0", "--two"]
        );
        assert_eq!(
            npm::build_uninstall_args(&npm_pkg, &opts),
            ["uninstall", "-g", "tool", "--three"]
        );
        let pip_pkg = pkg("pip");
        let pip_opts = full_options("pip");
        assert_eq!(
            pip::build_install_args(&pip_pkg, &pip_opts, false),
            [
                "install",
                "tool==1.5.0",
                "--no-input",
                "--no-color",
                "--one"
            ]
        );
        let uvtool_pkg = pkg("uvtool");
        let uv_opts = full_options("uvtool");
        assert_eq!(
            uvtool::build_force_update_args(&uvtool_pkg, &uv_opts),
            ["tool", "install", "--force", "tool==1.5.0", "--two"]
        );
        assert_eq!(
            uvtool::build_upgrade_args(&uvtool_pkg, &uv_opts),
            ["tool", "upgrade", "tool", "--two"]
        );
        let dotnet_pkg = pkg("dotnet");
        let dotnet_opts = full_options("dotnet");
        assert_eq!(
            dotnet::build_install_args(&dotnet_pkg, &dotnet_opts, true),
            [
                "tool",
                "update",
                "-g",
                "tool",
                "--version",
                "1.5.0",
                "--arch",
                "x64",
                "--two"
            ]
        );
        let cargo_pkg = pkg("cargo");
        let cargo_opts = full_options("cargo");
        assert_eq!(
            cargo::build_install_args(&cargo_pkg, &cargo_opts, false),
            [
                "install",
                "--force",
                "--root",
                "C:\\Tools",
                "tool@1.5.0",
                "--one"
            ]
        );
        assert_eq!(
            cargo::build_uninstall_args(&cargo_pkg, &cargo_opts),
            ["uninstall", "--root", "C:\\Tools", "tool", "--three"]
        );
        let winget_pkg = pkg("winget");
        let winget_opts = full_options("winget");
        let install = cmd_args(&winget::install_command(&winget_pkg, &winget_opts));
        assert!(install.windows(2).any(|w| w == ["--architecture", "x64"]));
        assert!(install.windows(2).any(|w| w == ["--scope", "machine"]));
        assert!(install.windows(2).any(|w| w == ["--location", "C:\\Tools"]));
        assert_eq!(install.last().map(String::as_str), Some("--one"));
        let uninstall = cmd_args(&winget::uninstall_command(&winget_pkg, false, &winget_opts));
        assert_eq!(uninstall.last().map(String::as_str), Some("--three"));
        assert!(!uninstall.iter().any(|arg| arg == "--scope"));
        let npm_opts = full_options("npm");
        let plain = npm::build_install_args(&npm_pkg, &PackageOptions::default(), false);
        assert_eq!(plain.len(), 3);
        assert!(npm_opts.architecture.is_some());
    }
}
