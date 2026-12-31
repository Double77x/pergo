use crate::base::cancel;
use crate::base::model::{InstalledItem, Package};
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;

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
}

/// Manager availability, probed once per session by `manager_available`.
///
/// The update scan, installed scan, and Install search each probe every
/// manager with a `--version` spawn, so the answer is cached after the
/// first probe. A manager installed mid-session is picked up next launch.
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
pub mod winget;
pub mod yarn;

/// Package manager names in scan and display order.
pub const MANAGER_NAMES: &[&str] = &[
    "winget", "scoop", "choco", "npm", "pnpm", "yarn", "bun", "pip", "uv", "pipx", "uvtool",
    "dotnet", "cargo",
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
    for line in rx {
        out(line);
    }
    for reader in readers {
        let _ = reader.join();
    }
    let waited = child.wait();
    cancel::clear_child(pid);
    if cancel::is_cancelled() {
        return Err("stopped".to_string());
    }
    waited.map_err(|e| e.to_string())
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

pub use http::{curl_bytes, curl_fetch, curl_json, curl_text};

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
