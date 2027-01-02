//! `winget` package manager.
//!
//! Installed rows pass through `is_winget_owned` before they reach the
//! Installed inventory. `winget list` also reports ARP-backed EXE/MSI entries
//! and any package that it upgraded once can get `Origin Source: winget`.
//! Only portable packages, MSIX packages, `Microsoft.Winget.Source_` rows,
//! and rows under `WinGet\Packages` stay as winget rows.

use crate::base::model::{InstalledItem, Package, RegistryRef};
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, PackageManager, WINGET_LIST_TIMEOUT, command, listing_output, metadata,
    run_checked, run_streaming, run_streaming_unelevated, strip_ansi, validate_cli_value,
    winget_state,
};
use crate::system::registry::{Root, View};
use std::collections::HashSet;
use std::io::Read as _;
use std::time::{Duration, Instant};

/// One installed package from `winget list --details`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct WingetInstalled {
    pub(super) name: String,
    pub(super) id: String,
    pub(super) version: String,
    pub(super) publisher: String,
    pub(super) local_identifier: String,
    pub(super) package_family_name: String,
    pub(super) scope: String,
    pub(super) arch: String,
    pub(super) install_location: String,
    pub(super) installer_category: String,
    pub(super) origin_source: String,
}

pub struct Winget;

impl PackageManager for Winget {
    fn name(&self) -> &'static str {
        "winget"
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("winget");
        cmd.args([
            "update",
            "--include-unknown",
            "--disable-interactivity",
            "--accept-source-agreements",
        ]);
        let out = listing_output(&mut cmd, WINGET_LIST_TIMEOUT, &[NO_INSTALLED_PACKAGE])?;
        let raw = String::from_utf8_lossy(&out.stdout);
        let text = strip_ansi(&raw);
        if let Some(line) = text
            .lines()
            .map(str::trim)
            .find(|line| is_source_failure(line))
        {
            return Err(format!("WinGet source error: {line}"));
        }
        let mut pkgs = parse_table(&text, "winget");
        reconcile_visual_studio_installer(&mut pkgs);
        winget_state::apply_to_upgrades(&mut pkgs);
        Ok(pkgs)
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        Ok(list_tracked()?
            .into_iter()
            .map(|row| Package {
                name: row.name,
                id: row.id,
                current: row.version,
                available: String::new(),
                source: "winget".to_string(),
                selected: false,
            })
            .collect())
    }
    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        Ok(list_tracked()?
            .into_iter()
            .map(|row| {
                let pkg = Package {
                    name: row.name,
                    id: row.id,
                    current: row.version,
                    available: String::new(),
                    source: "winget".to_string(),
                    selected: false,
                };
                let mut item = metadata::base_item(
                    &pkg,
                    "Winget",
                    format!("winget uninstall --id {} --silent", pkg.id),
                );
                item.publisher = row.publisher;
                item.install_location = row.install_location;
                if !row.scope.is_empty() {
                    item.scope = scope_label(&row.scope).to_string();
                }
                if !row.arch.is_empty() {
                    item.arch = arch_label(&row.arch).to_string();
                }
                if let Some(reg) = local_identifier_ref(&row.local_identifier) {
                    item.registry_key = reg.display();
                    item.registry_ref = Some(reg);
                }
                if let Some(full) = msix_full_name(&row.local_identifier) {
                    item.package_full_name = full.to_string();
                    item.package_family_name = row.package_family_name;
                }
                item
            })
            .collect())
    }
    fn clear_cache(&self, _out: &mut dyn FnMut(String)) -> Result<bool, String> {
        // Winget has no cache command.
        Ok(false)
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            architectures: true,
            scopes: true,
            location: true,
            version_on_install: true,
            version_on_update: true,
            custom_install_args: true,
            custom_update_args: true,
            custom_uninstall_args: true,
        }
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        self.upgrade_with(pkg, &PackageOptions::default(), out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        validate_cli_value("package id", &pkg.id)?;
        if is_rustup_package(pkg) {
            return install_rustup(pkg, out);
        }
        let target = opts
            .version
            .as_deref()
            .unwrap_or(pkg.available.trim())
            .trim()
            .to_string();
        let result = run_winget_with_retries(
            &mut || upgrade_command(pkg, false, opts),
            &mut || upgrade_command(pkg, true, opts),
            pkg,
            out,
        );
        match result {
            Ok(()) => {
                winget_state::record_success(&pkg.id, &target);
                Ok(())
            }
            Err(error)
                if error == UPDATE_NOT_APPLICABLE_MESSAGE
                    && (opts.scope.is_some() || opts.architecture.is_some()) =>
            {
                let relaxed = PackageOptions {
                    scope: None,
                    architecture: None,
                    ..opts.clone()
                };
                out("The update is not applicable with the saved scope or architecture; retrying with defaults.".to_string());
                match run_winget_with_retries(
                    &mut || upgrade_command(pkg, false, &relaxed),
                    &mut || upgrade_command(pkg, true, &relaxed),
                    pkg,
                    out,
                ) {
                    Ok(()) => {
                        winget_state::record_success(&pkg.id, &target);
                        Ok(())
                    }
                    Err(retry_error) => {
                        if retry_error == UPDATE_NOT_APPLICABLE_MESSAGE
                            || retry_error == UPDATE_NOT_SUPPORTED_MESSAGE
                        {
                            winget_state::record_refused(&pkg.id, &target);
                        }
                        Err(retry_error)
                    }
                }
            }
            Err(error) => {
                if error == UPDATE_NOT_APPLICABLE_MESSAGE || error == UPDATE_NOT_SUPPORTED_MESSAGE {
                    winget_state::record_refused(&pkg.id, &target);
                }
                Err(error)
            }
        }
    }
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        self.install_with(pkg, &PackageOptions::default(), out)
    }
    fn install_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        validate_cli_value("package id", &pkg.id)?;
        if is_rustup_package(pkg) {
            return install_rustup(pkg, out);
        }
        let (status, first) = run_attempt(&mut || install_command(pkg, opts), false, out)?;
        if succeeded(status) {
            return Ok(());
        }
        let mut current = first;
        let mut code = status.code();
        if current.is_installer_busy(code) {
            out(
                "Another Windows Installer operation is in progress. Waiting for it to finish…"
                    .to_string(),
            );
            if wait_for_windows_installer(MSI_BUSY_WAIT) {
                let (retry_status, retry) =
                    match run_attempt(&mut || install_command(pkg, opts), false, out) {
                        Ok(pair) => pair,
                        Err(e) => {
                            let message = current.error(code, out);
                            return Err(format!("{message} (retry could not start: {e})"));
                        }
                    };
                if succeeded(retry_status) {
                    return Ok(());
                }
                current.flush(out);
                current = retry;
                code = retry_status.code();
            }
        }
        if code == Some(ADMIN_CONTEXT_NOT_PERMITTED)
            || code == Some(INSTALLER_CANNOT_RUN_ELEVATED)
            || current.admin_context
        {
            // User-scope package or an installer that refuses elevation:
            // retry once without administrator rights.
            let (retry_status, retry) =
                match run_attempt(&mut || install_command(pkg, opts), true, out) {
                    Ok(pair) => pair,
                    Err(e) => {
                        let message = current.error(code, out);
                        return Err(format!("{message} (unelevated retry could not start: {e})"));
                    }
                };
            if succeeded(retry_status) {
                return Ok(());
            }
            current.flush(out);
            current = retry;
            code = retry_status.code();
        }
        Err(current.error(code, out))
    }
    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        self.uninstall_with(pkg, &PackageOptions::default(), out)
    }
    fn uninstall_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        validate_cli_value("package id", &pkg.id)?;
        run_winget_with_retries(
            &mut || uninstall_command(pkg, false, opts),
            &mut || uninstall_command(pkg, true, opts),
            pkg,
            out,
        )
    }
}

/// Winget exit code when no installed package matches the input criteria,
/// and when no packages are installed for a listing.
const NO_INSTALLED_PACKAGE: i32 = -1_978_335_212;

/// Winget exit code when the new version uses a different install technology.
const INSTALLER_TYPE_CHANGED: i32 = -1_978_335_090;

/// Winget exit code when an operation on a user-scope package is refused
/// from an administrator context: winget will not install, upgrade, or
/// uninstall user-scope packages while elevated. Pergo runs elevated, so
/// such attempts retry once without administrator rights.
const ADMIN_CONTEXT_NOT_PERMITTED: i32 = -1_978_335_107;

/// Winget exit code when the installer refuses to run elevated.
const INSTALLER_CANNOT_RUN_ELEVATED: i32 = -1_978_335_146;

/// Winget exit code when the operation needs administrator rights.
const NEEDS_ELEVATION: i32 = -1_978_335_207;

/// Win32 error code for an operation that needs elevation.
const APPX_NEEDS_ELEVATION: u32 = 0x8007_3D28;

/// Winget exit code for a failed uninstall. Some packages (Microsoft
/// Edge is the known case) cannot be removed through winget's installer
/// path at all; callers compare against this message to fall back to the
/// program's own ARP uninstaller.
const UNINSTALL_FAILED: i32 = -1_978_335_184;

/// Winget codes that mean a restart is required to finish the operation.
const RESTART_REQUIRED_CODES: [i32; 2] = [-1_978_334_967, -1_978_334_965];

/// Winget codes that mean the package (or target version) is already installed.
const ALREADY_INSTALLED_CODES: [i32; 3] = [-1_978_334_963, -1_978_335_153, -1_978_334_962];

/// Winget exit code when the publisher says to update another way.
const UPDATE_NOT_SUPPORTED: i32 = -1_978_334_956;

/// Winget exit code when the offered update does not apply on this system.
const UPDATE_NOT_APPLICABLE: i32 = -1_978_335_189;

/// Winget exit code when another Windows Installer operation is running.
const MSI_BUSY: i32 = -1_978_334_974;

/// Error text for an update that does not apply on this system.
const UPDATE_NOT_APPLICABLE_MESSAGE: &str = "WinGet found no applicable update for this system.";

/// Error text for an update the publisher requires another method for.
const UPDATE_NOT_SUPPORTED_MESSAGE: &str = "WinGet cannot update this package. Its publisher requires updating it another way, for example from inside the app itself.";

/// How long to wait for a running Windows Installer operation.
pub(crate) const MSI_BUSY_WAIT: Duration = Duration::from_secs(300);

fn is_source_failure(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    lower.starts_with("failed when searching source")
        || lower.starts_with("failed when opening source")
        || lower.starts_with("failed in attempting to update the source")
}

fn is_already_installed(code: Option<i32>) -> bool {
    code.is_some_and(|code| ALREADY_INSTALLED_CODES.contains(&code))
}

fn succeeded(status: std::process::ExitStatus) -> bool {
    status.success() || is_already_installed(status.code())
}

/// Wait until no Windows Installer transaction holds `Global\_MSIExecute`.
/// Returns true when the mutex is free (or when the check is unavailable).
/// Shared with MSI program repair (`sources::programs`).
pub(crate) fn wait_for_windows_installer(timeout: Duration) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_ACCESS_RIGHTS};
        use windows::core::PCWSTR;
        let name = crate::base::util::wide("Global\\_MSIExecute");
        let deadline = Instant::now() + timeout;
        loop {
            let opened = {
                #[allow(unsafe_code)]
                unsafe {
                    OpenMutexW(
                        SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
                        false,
                        PCWSTR(name.as_ptr()),
                    )
                }
            };
            match opened {
                Ok(handle) => {
                    #[allow(unsafe_code)]
                    unsafe {
                        let _ = CloseHandle(handle);
                    }
                }
                Err(_) => return true,
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    #[cfg(not(windows))]
    {
        let _ = timeout;
        true
    }
}

/// Error text for a winget uninstall failure. Callers compare against
/// this constant (as a prefix, since the winget error line may follow)
/// instead of matching exit codes themselves.
pub const WINGET_UNINSTALL_FAILED_MESSAGE: &str = "winget failed to uninstall the package";

/// Error text for an installer technology change. Callers compare against
/// this constant instead of matching the wording themselves.
pub const INSTALLER_TYPE_CHANGED_MESSAGE: &str = "the new version uses a different install method. Uninstall the old version, then install the new version.";

/// True when a winget output line says no installed package matched.
fn is_no_installed_package(line: &str) -> bool {
    line.to_ascii_lowercase()
        .contains("no installed package found matching input criteria")
}

/// True when a winget output line says the operation was refused from an
/// administrator context (a user-scope package while elevated).
fn is_admin_context(line: &str) -> bool {
    line.to_ascii_lowercase().contains("administrator context")
}

/// True when a winget output line says the new version uses a different
/// install technology than the installed one.
fn is_installer_type_changed(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    (line.contains("install technology") || line.contains("installation technology"))
        && (line.contains("different") || line.contains("differ"))
}

/// Output state for one winget try. It holds back the "no installed
/// package" line so a retry can replace it, and drops the installer-type line
/// so the error can show one clear message instead.
#[derive(Default)]
struct UpgradeAttempt {
    missing: bool,
    changed_type: bool,
    admin_context: bool,
    held: Vec<String>,
    failed_line: Option<String>,
}

impl UpgradeAttempt {
    /// True when Winget could not change the package because another
    /// Windows Installer operation is running.
    fn is_installer_busy(&self, code: Option<i32>) -> bool {
        code == Some(MSI_BUSY)
            || code == Some(1618)
            || (code == Some(UNINSTALL_FAILED)
                && self
                    .failed_line
                    .as_deref()
                    .is_some_and(|line| line.trim_end().ends_with("1618")))
    }

    fn log(&mut self, line: String, out: &mut dyn FnMut(String)) {
        if is_no_installed_package(&line) {
            self.missing = true;
            self.held.push(line);
        } else if is_admin_context(&line) {
            // Held back like the other retry triggers: if the unelevated
            // retry succeeds, the user never sees this alarming line.
            self.admin_context = true;
            self.held.push(line);
        } else if is_installer_type_changed(&line) {
            self.changed_type = true;
            self.held.push(line);
        } else {
            let lower = line.to_ascii_lowercase();
            if lower.contains("fail") || lower.contains("error") {
                self.failed_line = Some(line.clone());
            }
            out(line);
        }
    }

    fn flush(&mut self, out: &mut dyn FnMut(String)) {
        for line in self.held.drain(..) {
            out(line);
        }
    }

    fn error(&mut self, code: Option<i32>, out: &mut dyn FnMut(String)) -> String {
        if self.changed_type || code == Some(INSTALLER_TYPE_CHANGED) {
            return INSTALLER_TYPE_CHANGED_MESSAGE.to_string();
        }
        if code.is_some_and(|code| RESTART_REQUIRED_CODES.contains(&code)) {
            return format!(
                "A restart is required to finish this update (WinGet exit code {code:?})."
            );
        }
        if code == Some(UPDATE_NOT_SUPPORTED) {
            return UPDATE_NOT_SUPPORTED_MESSAGE.to_string();
        }
        if code == Some(UPDATE_NOT_APPLICABLE) {
            return UPDATE_NOT_APPLICABLE_MESSAGE.to_string();
        }
        if self.is_installer_busy(code) {
            return "Another installation is still in progress. Wait for it to finish, then try again.".to_string();
        }
        if code == Some(INSTALLER_CANNOT_RUN_ELEVATED) {
            return "This installer cannot run from an elevated process. Retry without administrator rights.".to_string();
        }
        if code == Some(NEEDS_ELEVATION)
            || code.is_some_and(|code| code as u32 == APPX_NEEDS_ELEVATION)
        {
            return "This package needs administrator rights. Run Pergo as administrator and try again.".to_string();
        }
        self.flush(out);
        if code == Some(UNINSTALL_FAILED) {
            return match &self.failed_line {
                Some(line) => format!("{WINGET_UNINSTALL_FAILED_MESSAGE}: {line}"),
                None => WINGET_UNINSTALL_FAILED_MESSAGE.to_string(),
            };
        }
        match &self.failed_line {
            Some(line) => format!("exit code {code:?}: {line}"),
            None => format!("exit code {code:?}"),
        }
    }
}

/// Run one winget attempt, elevated or with administrator rights dropped,
/// collecting retry-trigger lines in an [`UpgradeAttempt`].
fn run_attempt(
    make: &mut dyn FnMut() -> std::process::Command,
    unelevated: bool,
    out: &mut dyn FnMut(String),
) -> Result<(std::process::ExitStatus, UpgradeAttempt), String> {
    let mut attempt = UpgradeAttempt::default();
    let status = {
        let mut log = |line: String| attempt.log(line, out);
        let mut cmd = make();
        if unelevated {
            run_streaming_unelevated(&cmd, &mut log)?
        } else {
            run_streaming(&mut cmd, &mut log)?
        }
    };
    Ok((status, attempt))
}

/// Run a winget upgrade or uninstall: by id first, then unelevated when
/// the administrator-context refusal hits, then by exact listed name when
/// winget cannot match the package by id (some MSI/ARP packages installed
/// outside winget). The name retry keeps the elevation of the last attempt.
fn run_winget_with_retries(
    mut by_id: impl FnMut() -> std::process::Command,
    mut by_name: impl FnMut() -> std::process::Command,
    pkg: &Package,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    let (status, mut current) = run_attempt(&mut by_id, false, out)?;
    if succeeded(status) {
        return Ok(());
    }
    let mut unelevated = false;
    let mut code = status.code();
    if current.is_installer_busy(code) {
        out(
            "Another Windows Installer operation is in progress. Waiting for it to finish…"
                .to_string(),
        );
        if wait_for_windows_installer(MSI_BUSY_WAIT) {
            let result = run_attempt(&mut by_id, false, out);
            let (retry_status, retry) = match result {
                Ok(pair) => pair,
                Err(e) => {
                    let message = current.error(code, out);
                    return Err(format!("{message} (retry could not start: {e})"));
                }
            };
            if succeeded(retry_status) {
                return Ok(());
            }
            current.flush(out);
            current = retry;
            code = retry_status.code();
        }
    }
    if code == Some(ADMIN_CONTEXT_NOT_PERMITTED)
        || code == Some(INSTALLER_CANNOT_RUN_ELEVATED)
        || current.admin_context
    {
        unelevated = true;
        let (retry_status, retry) = match run_attempt(&mut by_id, true, out) {
            Ok(pair) => pair,
            Err(e) => {
                let message = current.error(code, out);
                return Err(format!("{message} (unelevated retry could not start: {e})"));
            }
        };
        if succeeded(retry_status) {
            return Ok(());
        }
        current.flush(out);
        current = retry;
        code = retry_status.code();
    }
    let name = pkg.name.trim();
    let can_retry = !name.is_empty() && !name.eq_ignore_ascii_case(pkg.id.trim());
    if (current.missing || code == Some(NO_INSTALLED_PACKAGE)) && can_retry {
        // winget may fail to match an MSI/ARP package installed outside
        // winget when filtered by id. Retry with the exact listed name.
        let result = run_attempt(&mut by_name, unelevated, out);
        let (retry_status, mut retry) = match result {
            Ok(pair) => pair,
            Err(e) => {
                current.flush(out);
                return Err(e);
            }
        };
        if succeeded(retry_status) {
            return Ok(());
        }
        return Err(retry.error(retry_status.code(), out));
    }
    Err(current.error(code, out))
}

/// Add the winget architecture, scope, and location flags when set.
fn push_target_options(cmd: &mut std::process::Command, opts: &PackageOptions) {
    if let Some(architecture) = opts.architecture.as_deref() {
        cmd.args(["--architecture", architecture]);
    }
    if let Some(scope) = opts.scope.as_deref() {
        cmd.args(["--scope", scope]);
    }
    if let Some(location) = opts.location.as_deref() {
        cmd.args(["--location", location]);
    }
}

fn push_extra_args(cmd: &mut std::process::Command, args: &[String]) {
    for arg in args {
        cmd.arg(arg);
    }
}

/// Pass `--source` when a package comes from a non-default `WinGet` source.
fn push_source(cmd: &mut std::process::Command, pkg: &Package) {
    let source = pkg.source.trim();
    if !source.is_empty() && !source.eq_ignore_ascii_case("winget") {
        cmd.args(["--source", source]);
    }
}

/// Build the winget install command for one package.
pub(super) fn install_command(pkg: &Package, opts: &PackageOptions) -> std::process::Command {
    let mut cmd = command("winget");
    cmd.args([
        "install",
        "--id",
        &pkg.id,
        "--exact",
        "--silent",
        "--accept-package-agreements",
        "--accept-source-agreements",
        "--disable-interactivity",
    ]);
    push_source(&mut cmd, pkg);
    let version = opts.version.as_deref().unwrap_or(pkg.available.trim());
    if !version.is_empty() {
        cmd.args(["--version", version]);
    }
    push_target_options(&mut cmd, opts);
    push_extra_args(&mut cmd, &opts.install_args);
    cmd
}

/// Build the winget upgrade command, filtered by id or by exact listed name.
pub(super) fn upgrade_command(
    pkg: &Package,
    by_name: bool,
    opts: &PackageOptions,
) -> std::process::Command {
    let mut cmd = command("winget");
    cmd.args(["upgrade"]);
    if by_name {
        cmd.args(["--name", pkg.name.trim(), "--exact"]);
    } else {
        cmd.args(["--id", pkg.id.trim()]);
    }
    cmd.args([
        "--silent",
        "--accept-package-agreements",
        "--accept-source-agreements",
        "--disable-interactivity",
        "--include-unknown",
    ]);
    push_source(&mut cmd, pkg);
    if let Some(version) = opts.version.as_deref() {
        cmd.args(["--version", version]);
    }
    push_target_options(&mut cmd, opts);
    push_extra_args(&mut cmd, &opts.update_args);
    cmd
}

/// Build the winget uninstall command, filtered by id or by exact listed name.
pub(super) fn uninstall_command(
    pkg: &Package,
    by_name: bool,
    opts: &PackageOptions,
) -> std::process::Command {
    let mut cmd = command("winget");
    cmd.args(["uninstall"]);
    if by_name {
        cmd.args(["--name", pkg.name.trim(), "--exact"]);
    } else {
        cmd.args(["--id", pkg.id.trim()]);
    }
    cmd.args([
        "--silent",
        "--accept-source-agreements",
        "--disable-interactivity",
    ]);
    push_extra_args(&mut cmd, &opts.uninstall_args);
    cmd
}

/// Winget package id of the Visual Studio Installer.
const VISUAL_STUDIO_INSTALLER_ID: &str = "Microsoft.VisualStudio.Installer";

/// Fix the Visual Studio Installer row in winget's update list.
///
/// The Visual Studio Installer updates itself in place but leaves the old
/// version in its Add/Remove Programs entry, so winget keeps offering the
/// same update after the installer is already newer. Read the real version
/// from the installed `setup.exe`, use it as the current version, and drop
/// the row when the installed installer is at least the offered version.
fn reconcile_visual_studio_installer(upgrades: &mut Vec<Package>) {
    let installed = visual_studio_installer_version();
    reconcile_visual_studio_installer_with(upgrades, installed.as_deref());
}

fn reconcile_visual_studio_installer_with(upgrades: &mut Vec<Package>, installed: Option<&str>) {
    let Some(installed) = installed
        .map(str::trim)
        .filter(|version| !version.is_empty())
    else {
        return;
    };
    upgrades.retain_mut(|pkg| {
        if !pkg
            .id
            .trim()
            .eq_ignore_ascii_case(VISUAL_STUDIO_INSTALLER_ID)
        {
            return true;
        }
        let available = pkg.available.trim();
        if !available.is_empty()
            && crate::sources::versions::compare_versions(installed, available)
                != std::cmp::Ordering::Less
        {
            return false;
        }
        if crate::sources::versions::compare_versions(installed, pkg.current.trim())
            == std::cmp::Ordering::Greater
        {
            pkg.current = installed.to_string();
        }
        true
    });
}

/// Version of the installed Visual Studio Installer from its `setup.exe`
/// file version, or `None` when the installer is not found.
fn visual_studio_installer_version() -> Option<String> {
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        let Some(root) = std::env::var_os(var) else {
            continue;
        };
        let path = std::path::PathBuf::from(root)
            .join("Microsoft Visual Studio")
            .join("Installer")
            .join("setup.exe");
        let Some(path) = path.to_str() else {
            continue;
        };
        if let Some(version) = crate::base::util::file_version_string(path, "FileVersion")
            .or_else(|| crate::base::util::file_version_string(path, "ProductVersion"))
        {
            return Some(version);
        }
    }
    None
}

/// Winget package id of the Rustup installer.
const RUSTUP_PACKAGE_ID: &str = "Rustlang.Rustup";

/// True for the Rustup package, whose installer needs special handling.
fn is_rustup_package(pkg: &Package) -> bool {
    pkg.id.trim().eq_ignore_ascii_case(RUSTUP_PACKAGE_ID)
}

/// Download URL of `rustup-init.exe` for one Rust host architecture,
/// optionally pinned to a Rustup release version (the winget `--version`
/// the user picked) instead of the latest from `dist`.
fn rustup_init_url(arch: &str, version: &str) -> Option<String> {
    let target = match arch {
        "x86_64" => "x86_64-pc-windows-msvc",
        "aarch64" => "aarch64-pc-windows-msvc",
        "x86" => "i686-pc-windows-msvc",
        _ => return None,
    };
    let version = version.trim();
    if version.is_empty() {
        Some(format!(
            "https://static.rust-lang.org/rustup/dist/{target}/rustup-init.exe"
        ))
    } else {
        Some(format!(
            "https://static.rust-lang.org/rustup/archive/{version}/{target}/rustup-init.exe"
        ))
    }
}

/// Install (or update) Rustup by running `rustup-init.exe -y` directly.
///
/// Winget launches that console installer without `CREATE_NO_WINDOW`, so
/// it allocates its own terminal window and its output never reaches
/// Pergo's log. Running it here keeps it hidden (the shared streaming
/// path sets `CREATE_NO_WINDOW`, pipes stdio, and nulls stdin) and
/// streams everything into the log like any other job.
fn install_rustup(pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
    fn run(pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let url = rustup_init_url(std::env::consts::ARCH, &pkg.available)
            .ok_or_else(|| format!("no rustup-init for architecture {}", std::env::consts::ARCH))?;
        let dest =
            std::env::temp_dir().join(format!("pergo-rustup-init-{}.exe", std::process::id()));
        let dest_text = dest.to_string_lossy().into_owned();
        let _ = std::fs::remove_file(&dest);
        out("Downloading rustup-init…".to_string());
        let mut curl = command("curl.exe");
        curl.args([
            "-fsSL",
            "--retry",
            "1",
            "--max-time",
            "600",
            "-o",
            dest_text.as_str(),
            url.as_str(),
        ]);
        let downloaded = run_streaming(&mut curl, out);
        let result = (|| -> Result<(), String> {
            let status = downloaded?;
            if !status.success() {
                return Err(format!("rustup-init download failed ({status})"));
            }
            let mut file = std::fs::File::open(&dest)
                .map_err(|e| format!("could not read the rustup-init download: {e}"))?;
            let mut magic = [0u8; 2];
            let mz = file.read_exact(&mut magic).is_ok() && &magic == b"MZ";
            drop(file);
            if !mz {
                return Err("The rustup-init download is not a valid exe.".to_string());
            }
            out("Installing Rustup…".to_string());
            let mut cmd = crate::base::util::hidden_command(&dest_text);
            cmd.arg("-y");
            run_checked(&mut cmd, out)
        })();
        let _ = std::fs::remove_file(&dest);
        result
    }
    run(pkg, out)
}

fn find_substr(hay: &[char], needle: &str) -> Option<usize> {
    let n: Vec<char> = needle.chars().collect();
    if n.is_empty() {
        return Some(0);
    }
    (0..hay.len()).find(|&i| hay[i..].starts_with(&n))
}

pub fn parse_table(text: &str, source: &str) -> Vec<Package> {
    parse_rows(text, Some(source), false)
}

/// Installed packages that winget itself owns.
///
/// The row needs `Origin Source: winget`. It is then kept when it is portable,
/// has an MSIX local identifier, uses `Microsoft.Winget.Source_`, or lives
/// under `WinGet\Packages`. ARP-backed EXE/MSI programs are dropped so the
/// registry source owns them and they do not appear twice. The legacy table
/// fallback path runs only when `list --details` returns no rows.
fn is_winget_owned(row: &WingetInstalled) -> bool {
    if !row.origin_source.eq_ignore_ascii_case("winget") {
        return false;
    }
    if row.installer_category.eq_ignore_ascii_case("portable") {
        return true;
    }
    if msix_full_name(&row.local_identifier).is_some() {
        return true;
    }
    let local = row.local_identifier.to_ascii_lowercase();
    if local.contains("microsoft.winget.source_") {
        return true;
    }
    row.install_location
        .replace('/', "\\")
        .to_ascii_lowercase()
        .contains("\\microsoft\\winget\\packages\\")
}

fn list_tracked() -> Result<Vec<WingetInstalled>, String> {
    let mut cmd = command("winget");
    cmd.args([
        "list",
        "--details",
        "--disable-interactivity",
        "--accept-source-agreements",
    ]);
    let out = listing_output(&mut cmd, WINGET_LIST_TIMEOUT, &[NO_INSTALLED_PACKAGE])?;
    let raw = String::from_utf8_lossy(&out.stdout);
    let text = strip_ansi(&raw);
    let rows = parse_details(&text);
    if !rows.is_empty() {
        return Ok(rows.into_iter().filter(is_winget_owned).collect());
    }
    // Older winget builds without --details: fall back to the table output.
    let mut cmd = command("winget");
    cmd.args([
        "list",
        "--disable-interactivity",
        "--accept-source-agreements",
    ]);
    let out = listing_output(&mut cmd, WINGET_LIST_TIMEOUT, &[NO_INSTALLED_PACKAGE])?;
    let raw = String::from_utf8_lossy(&out.stdout);
    let text = strip_ansi(&raw);
    Ok(parse_rows(&text, None, true)
        .into_iter()
        .filter(|pkg| pkg.source == "winget")
        .map(|pkg| WingetInstalled {
            name: pkg.name,
            id: pkg.id,
            version: pkg.current,
            origin_source: "winget".to_string(),
            ..WingetInstalled::default()
        })
        .collect())
}

/// Parse `winget list --details` blocks: `Name [Id]` followed by `Key: Value` lines.
pub(super) fn parse_details(text: &str) -> Vec<WingetInstalled> {
    let mut out = Vec::new();
    let mut current: Option<WingetInstalled> = None;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some((name, id)) = parse_detail_header(trimmed) {
            if let Some(row) = current.take() {
                out.push(finish_detail_row(row));
            }
            current = Some(WingetInstalled {
                name,
                id,
                ..WingetInstalled::default()
            });
            continue;
        }
        let Some(row) = current.as_mut() else {
            continue;
        };
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let value = value.trim().to_string();
        match key.trim().to_ascii_lowercase().as_str() {
            "version" => row.version = value,
            "publisher" => row.publisher = value,
            "local identifier" => row.local_identifier = value,
            "package family name" => row.package_family_name = value,
            "installed scope" => row.scope = value,
            "installed architecture" => row.arch = value,
            "installed location" => row.install_location = value,
            "installer category" => row.installer_category = value,
            "origin source" => row.origin_source = value,
            _ => {}
        }
    }
    if let Some(row) = current {
        out.push(finish_detail_row(row));
    }
    out
}

fn finish_detail_row(mut row: WingetInstalled) -> WingetInstalled {
    if row.installer_category.is_empty() && msix_full_name(&row.local_identifier).is_some() {
        row.installer_category = "msix".to_string();
    }
    row
}

fn parse_detail_header(line: &str) -> Option<(String, String)> {
    let line = strip_index_prefix(line);
    let line = line.strip_suffix(']')?;
    let open = line.rfind(" [")?;
    let name = line[..open].trim();
    let id = line[open + 2..].trim();
    if name.is_empty() || id.is_empty() {
        return None;
    }
    Some((name.to_string(), id.to_string()))
}

fn strip_index_prefix(line: &str) -> &str {
    let Some(rest) = line.strip_prefix('(') else {
        return line;
    };
    let Some((count, rest)) = rest.split_once(") ") else {
        return line;
    };
    let mut parts = count.split('/');
    let (Some(done), Some(total), None) = (parts.next(), parts.next(), parts.next()) else {
        return line;
    };
    let is_number = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_digit());
    if is_number(done) && is_number(total) {
        rest.trim_start()
    } else {
        line
    }
}

/// Registry key that backs an `ARP\Scope\Arch\Key` local identifier.
pub(super) fn local_identifier_ref(local: &str) -> Option<RegistryRef> {
    let mut parts = local.trim().splitn(4, '\\');
    if !parts.next()?.eq_ignore_ascii_case("ARP") {
        return None;
    }
    let scope = parts.next()?;
    let arch = parts.next()?;
    let key = parts.next()?.trim();
    if key.is_empty() {
        return None;
    }
    let root = match scope.to_ascii_lowercase().as_str() {
        "machine" => Root::Hklm,
        "user" => Root::Hkcu,
        _ => return None,
    };
    let base = if arch.eq_ignore_ascii_case("x86") {
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall"
    } else {
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall"
    };
    Some(RegistryRef {
        root,
        key_path: format!("{base}\\{key}"),
        view: View::Bit64,
    })
}

fn msix_full_name(local: &str) -> Option<&str> {
    let (kind, rest) = local.trim().split_once('\\')?;
    kind.eq_ignore_ascii_case("MSIX")
        .then_some(rest)
        .filter(|name| !name.is_empty())
}

fn scope_label(scope: &str) -> &'static str {
    match scope.to_ascii_lowercase().as_str() {
        "user" => "Current user",
        "machine" => "All users",
        _ => "",
    }
}

fn arch_label(arch: &str) -> &'static str {
    match arch.to_ascii_lowercase().as_str() {
        "x64" => "64-bit",
        "x86" => "32-bit",
        "arm64" => "ARM64",
        "neutral" => "Neutral",
        _ => "",
    }
}

/// Column positions for one Winget table, in character cells of the header.
#[derive(Clone, Copy)]
struct WingetColumns {
    name: usize,
    id: usize,
    version: usize,
    available: Option<usize>,
    source: Option<usize>,
}

const NAME_HEADERS: &[&str] = &[
    "Name",
    "Nom",
    "Nombre",
    "Nome",
    "Название",
    "Наименование",
    "名前",
    "이름",
    "名称",
    "名稱",
    "Nazwa",
    "Naam",
];
const ID_HEADERS: &[&str] = &[
    "Id",
    "ID",
    "Identifiant",
    "Identificador",
    "Kennung",
    "아이디",
    "識別子",
    "标识符",
    "識別碼",
    "Identyfikator",
];
const VERSION_HEADERS: &[&str] = &[
    "Version",
    "Versión",
    "Versione",
    "Версия",
    "バージョン",
    "버전",
    "版本",
    "Wersja",
    "Versie",
];
const AVAILABLE_HEADERS: &[&str] = &[
    "Available",
    "Disponible",
    "Disponibile",
    "Verfügbar",
    "Доступна",
    "Доступно",
    "利用可能",
    "사용 가능",
    "可用",
    "Actualización",
    "Aggiornamento",
    "Aktualisierung",
];
const SOURCE_HEADERS: &[&str] = &[
    "Source",
    "Fuente",
    "Origine",
    "Quelle",
    "Источник",
    "ソース",
    "출처",
    "源",
    "來源",
    "Bron",
];

fn find_alias(hay: &[char], aliases: &[&str]) -> Option<usize> {
    aliases
        .iter()
        .filter_map(|alias| find_substr(hay, alias))
        .min()
}

fn header_columns(line: &str) -> Option<WingetColumns> {
    let hay: Vec<char> = line.chars().collect();
    let name = find_alias(&hay, NAME_HEADERS)?;
    let id = find_alias(&hay, ID_HEADERS)?;
    let version = find_alias(&hay, VERSION_HEADERS)?;
    let available = find_alias(&hay, AVAILABLE_HEADERS);
    let source = find_alias(&hay, SOURCE_HEADERS);
    if !(name < id && id < version) {
        return None;
    }
    if available.is_some_and(|position| position <= version) {
        return None;
    }
    if source.is_some_and(|position| position <= version) {
        return None;
    }
    if let (Some(available), Some(source)) = (available, source)
        && source <= available
    {
        return None;
    }
    Some(WingetColumns {
        name,
        id,
        version,
        available,
        source,
    })
}

/// Parse `winget list` output. Only rows that belong to a source (winget or
/// msstore) are returned, so plain Add/Remove Programs entries are skipped.
fn parse_rows(text: &str, default_source: Option<&str>, managed_only: bool) -> Vec<Package> {
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let mut header = None;
    for (index, line) in lines.iter().enumerate() {
        if line.to_ascii_lowercase().contains("have pins") {
            continue;
        }
        if let Some(columns) = header_columns(line) {
            header = Some((index, columns));
            break;
        }
    }
    let Some((hi, columns)) = header else {
        return vec![];
    };
    if !managed_only && columns.available.is_none() {
        return vec![];
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for line in &lines[hi + 1..] {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.chars().all(|c| c == '-' || c == ' ') {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if lower.contains("have pins") || lower.starts_with("the following") {
            continue;
        }
        if lower.contains("upgrades available") || lower.contains("package(s) have") {
            break;
        }
        let lc: Vec<char> = line.chars().collect();
        let get = |a: usize, b: usize| -> String {
            let end = b.min(lc.len());
            let start = a.min(end);
            lc[start..end].iter().collect::<String>().trim().to_string()
        };
        let version_end = columns.available.or(columns.source).unwrap_or(lc.len());
        let name = get(columns.name, columns.id);
        let id = get(columns.id, columns.version);
        let current = get(columns.version, version_end);
        let available = columns.available.map_or_else(String::new, |start| {
            let end = match columns.source {
                Some(source) if source > start => source,
                _ => lc.len(),
            };
            get(start, end)
        });
        let src = columns
            .source
            .map_or_else(String::new, |start| get(start, lc.len()));
        if id.is_empty() {
            continue;
        }
        if managed_only && src.is_empty() {
            continue;
        }
        let source = if src.is_empty() {
            default_source.map_or_else(String::new, str::to_string)
        } else {
            src
        };
        if managed_only && !seen.insert((id.clone(), source.clone())) {
            continue;
        }
        out.push(Package {
            name,
            id,
            current,
            available,
            source,
            selected: false,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        ADMIN_CONTEXT_NOT_PERMITTED, INSTALLER_TYPE_CHANGED, INSTALLER_TYPE_CHANGED_MESSAGE,
        NO_INSTALLED_PACKAGE, UNINSTALL_FAILED, UpgradeAttempt, WINGET_UNINSTALL_FAILED_MESSAGE,
        WingetInstalled, install_command, is_admin_context, is_installer_type_changed,
        is_no_installed_package, is_rustup_package, is_winget_owned, local_identifier_ref,
        parse_details, reconcile_visual_studio_installer_with, rustup_init_url, uninstall_command,
        upgrade_command,
    };
    use crate::base::model::Package;
    use crate::system::registry::{Root, View};

    fn args(cmd: &std::process::Command) -> Vec<String> {
        cmd.get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn retry_upgrade_by_exact_name_when_id_fails() {
        let pkg = Package {
            name: "PowerShell 7.6.11.0-x64".to_string(),
            id: "Microsoft.PowerShell".to_string(),
            current: "7.6.11.0".to_string(),
            available: "7.7.1.0".to_string(),
            source: "winget".to_string(),
            selected: false,
        };
        let by_id = args(&upgrade_command(
            &pkg,
            false,
            &crate::base::package_options::PackageOptions::default(),
        ));
        assert!(
            by_id
                .windows(2)
                .any(|w| w == ["--id", "Microsoft.PowerShell"])
        );
        let by_name = args(&upgrade_command(
            &pkg,
            true,
            &crate::base::package_options::PackageOptions::default(),
        ));
        assert!(
            by_name
                .windows(3)
                .any(|w| w == ["--name", "PowerShell 7.6.11.0-x64", "--exact"])
        );
        assert!(is_no_installed_package(
            "No installed package found matching input criteria."
        ));
        assert!(!is_no_installed_package("No applicable update found."));
    }

    #[test]
    fn uninstall_by_exact_name_when_id_fails() {
        let pkg = Package {
            name: "PowerShell 7.6.11.0-x64".to_string(),
            id: "Microsoft.PowerShell".to_string(),
            current: "7.6.11.0".to_string(),
            available: "7.7.1.0".to_string(),
            source: "winget".to_string(),
            selected: false,
        };
        let by_id = args(&uninstall_command(
            &pkg,
            false,
            &crate::base::package_options::PackageOptions::default(),
        ));
        assert!(
            by_id
                .windows(2)
                .any(|w| w == ["--id", "Microsoft.PowerShell"])
        );
        let by_name = args(&uninstall_command(
            &pkg,
            true,
            &crate::base::package_options::PackageOptions::default(),
        ));
        assert!(
            by_name
                .windows(3)
                .any(|w| w == ["--name", "PowerShell 7.6.11.0-x64", "--exact"])
        );
        // The GUI compares upgrade errors against this constant to offer an
        // uninstall and reinstall, so its wording is pinned here.
        assert_eq!(
            INSTALLER_TYPE_CHANGED_MESSAGE,
            "the new version uses a different install method. Uninstall the old version, then install the new version."
        );
    }

    #[test]
    fn admin_context_refusal_is_detected_and_retried_unelevated() {
        assert_eq!(ADMIN_CONTEXT_NOT_PERMITTED, -1_978_335_107);
        let line = "The requested operation is not permitted from an administrator context on packages installed within the user scope.";
        assert!(is_admin_context(line));
        assert!(!is_admin_context("Successfully installed."));
        // The refusal line is held back so a successful unelevated retry
        // never shows it, and flushed when every attempt fails.
        let mut attempt = UpgradeAttempt::default();
        let mut lines = Vec::new();
        {
            let mut out = |line: String| lines.push(line);
            attempt.log(line.to_string(), &mut out);
            assert_eq!(attempt.held.len(), 1);
            assert!(attempt.admin_context);
            let error = attempt.error(Some(ADMIN_CONTEXT_NOT_PERMITTED), &mut out);
            assert_eq!(error, "exit code Some(-1978335107)");
        }
        assert_eq!(lines, vec![line.to_string()]);
    }

    #[test]
    fn uninstall_failure_maps_to_plain_words_with_winget_line() {
        assert_eq!(UNINSTALL_FAILED, -1_978_335_184);
        let mut attempt = UpgradeAttempt::default();
        let mut lines = Vec::new();
        let error = {
            let mut out = |line: String| lines.push(line);
            attempt.log(
                "Failed to remove package Microsoft.Edge".to_string(),
                &mut out,
            );
            attempt.error(Some(UNINSTALL_FAILED), &mut out)
        };
        assert!(
            error.starts_with(WINGET_UNINSTALL_FAILED_MESSAGE),
            "{error}"
        );
        assert!(
            error.contains("Failed to remove package Microsoft.Edge"),
            "{error}"
        );
        // A generic failure keeps the exit code and appends winget's line.
        let mut attempt = UpgradeAttempt::default();
        let error = {
            let mut out = |line: String| lines.push(line);
            attempt.log("Install failed with error 0x80070005".to_string(), &mut out);
            attempt.error(Some(-1_978_335_100), &mut out)
        };
        assert_eq!(
            error,
            "exit code Some(-1978335100): Install failed with error 0x80070005"
        );
    }

    fn installer_update(current: &str, available: &str) -> Package {
        Package {
            name: "Microsoft Visual Studio Installer".to_string(),
            id: "Microsoft.VisualStudio.Installer".to_string(),
            current: current.to_string(),
            available: available.to_string(),
            source: "winget".to_string(),
            selected: false,
        }
    }

    #[test]
    fn drops_visual_studio_installer_update_when_installed_is_newer() {
        let mut rows = vec![installer_update("3.13.2069.59209", "4.12.34.54489")];
        reconcile_visual_studio_installer_with(&mut rows, Some("4.13.39.59135"));
        assert!(rows.is_empty());
        let mut equal = vec![installer_update("3.13.2069.59209", "4.12.34.54489")];
        reconcile_visual_studio_installer_with(&mut equal, Some("4.12.34.54489"));
        assert!(equal.is_empty());
    }

    #[test]
    fn shows_real_current_version_for_visual_studio_installer_update() {
        let mut rows = vec![installer_update("3.13.2069.59209", "4.12.34.54489")];
        reconcile_visual_studio_installer_with(&mut rows, Some("4.0.0.1"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].current, "4.0.0.1");
        let mut old = vec![installer_update("3.13.2069.59209", "4.12.34.54489")];
        reconcile_visual_studio_installer_with(&mut old, Some("3.13.2069.59209"));
        assert_eq!(old[0].current, "3.13.2069.59209");
    }

    #[test]
    fn ignores_other_packages_and_missing_installer_version() {
        let mut rows = vec![Package {
            name: "Example Tool".to_string(),
            id: "Example.Tool".to_string(),
            current: "1.0".to_string(),
            available: "2.0".to_string(),
            source: "winget".to_string(),
            selected: false,
        }];
        reconcile_visual_studio_installer_with(&mut rows, Some("9.9.9"));
        assert_eq!(rows.len(), 1);
        let mut unresolved = vec![installer_update("3.13.2069.59209", "4.12.34.54489")];
        reconcile_visual_studio_installer_with(&mut unresolved, None);
        assert_eq!(unresolved.len(), 1);
        assert_eq!(unresolved[0].current, "3.13.2069.59209");
    }

    #[test]
    fn rustup_package_is_matched_case_insensitively_with_trim() {
        let rustup = |id: &str| Package {
            name: "Rustup".to_string(),
            id: id.to_string(),
            current: String::new(),
            available: String::new(),
            source: "winget".to_string(),
            selected: false,
        };
        assert!(is_rustup_package(&rustup("Rustlang.Rustup")));
        assert!(is_rustup_package(&rustup(" rustlang.rustup ")));
        assert!(!is_rustup_package(&rustup("Rustlang.Rustup2")));
        assert!(!is_rustup_package(&rustup("schniz.fnm")));
    }

    #[test]
    fn rustup_init_url_maps_known_architectures() {
        assert_eq!(
            rustup_init_url("x86_64", "").as_deref(),
            Some("https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-msvc/rustup-init.exe")
        );
        assert_eq!(
            rustup_init_url("aarch64", " ").as_deref(),
            Some(
                "https://static.rust-lang.org/rustup/dist/aarch64-pc-windows-msvc/rustup-init.exe"
            )
        );
        assert_eq!(
            rustup_init_url("x86", "").as_deref(),
            Some("https://static.rust-lang.org/rustup/dist/i686-pc-windows-msvc/rustup-init.exe")
        );
        assert_eq!(
            rustup_init_url("x86_64", "1.29.0").as_deref(),
            Some(
                "https://static.rust-lang.org/rustup/archive/1.29.0/x86_64-pc-windows-msvc/rustup-init.exe"
            )
        );
        assert_eq!(rustup_init_url("riscv64", ""), None);
    }

    #[test]
    fn install_command_targets_exact_id_without_scope() {
        let pkg = Package {
            name: "Fast Node Manager".to_string(),
            id: "schniz.fnm".to_string(),
            current: String::new(),
            available: "1.39.0".to_string(),
            source: "winget".to_string(),
            selected: false,
        };
        let args = args(&install_command(
            &pkg,
            &crate::base::package_options::PackageOptions::default(),
        ));
        assert_eq!(
            args,
            [
                "install",
                "--id",
                "schniz.fnm",
                "--exact",
                "--silent",
                "--accept-package-agreements",
                "--accept-source-agreements",
                "--disable-interactivity",
                "--version",
                "1.39.0",
            ]
        );
    }

    #[test]
    fn options_add_target_flags_and_custom_arguments() {
        use crate::base::package_options::PackageOptions;
        let pkg = Package {
            name: "Tool".to_string(),
            id: "Vendor.Tool".to_string(),
            current: "1.0".to_string(),
            available: "2.0".to_string(),
            source: "winget".to_string(),
            selected: false,
        };
        let opts = PackageOptions {
            source: "winget".to_string(),
            id: "Vendor.Tool".to_string(),
            version: Some("1.5".to_string()),
            architecture: Some("x64".to_string()),
            scope: Some("machine".to_string()),
            location: Some("C:\\Tools".to_string()),
            install_args: vec!["--verbose".to_string()],
            update_args: vec!["--force".to_string()],
            uninstall_args: vec!["--purge".to_string()],
        };
        let install = args(&install_command(&pkg, &opts));
        assert!(install.windows(2).any(|w| w == ["--version", "1.5"]));
        assert!(install.windows(2).any(|w| w == ["--architecture", "x64"]));
        assert!(install.windows(2).any(|w| w == ["--scope", "machine"]));
        assert!(install.windows(2).any(|w| w == ["--location", "C:\\Tools"]));
        assert_eq!(install.last().map(String::as_str), Some("--verbose"));
        let upgrade = args(&upgrade_command(&pkg, false, &opts));
        assert!(upgrade.windows(2).any(|w| w == ["--version", "1.5"]));
        assert_eq!(upgrade.last().map(String::as_str), Some("--force"));
        let plain_upgrade = args(&upgrade_command(&pkg, false, &PackageOptions::default()));
        assert!(!plain_upgrade.iter().any(|arg| arg == "--version"));
        assert!(plain_upgrade.iter().any(|arg| arg == "--include-unknown"));
        let msstore = Package {
            source: "msstore".to_string(),
            ..pkg.clone()
        };
        let store_args = args(&upgrade_command(
            &msstore,
            false,
            &PackageOptions::default(),
        ));
        assert!(store_args.windows(2).any(|w| w == ["--source", "msstore"]));
        let uninstall = args(&uninstall_command(&pkg, false, &opts));
        assert_eq!(uninstall.last().map(String::as_str), Some("--purge"));
    }

    #[test]
    fn reports_installer_type_change_in_plain_words() {
        let raw = "A newer version was found, but the install technology is different from the current version installed. Please uninstall the package and install the newer version.";
        assert!(is_installer_type_changed(raw));
        let mut attempt = UpgradeAttempt::default();
        let mut lines = Vec::new();
        {
            let mut out = |line: String| lines.push(line);
            attempt.log(raw.to_string(), &mut out);
            let error = attempt.error(Some(INSTALLER_TYPE_CHANGED), &mut out);
            assert_eq!(
                error,
                "the new version uses a different install method. Uninstall the old version, then install the new version."
            );
        }
        {
            let mut out = |line: String| lines.push(line);
            let mut localized = UpgradeAttempt::default();
            let error = localized.error(Some(INSTALLER_TYPE_CHANGED), &mut out);
            assert!(error.contains("different install method"));
            let mut missing = UpgradeAttempt::default();
            missing.log(
                "No installed package found matching input criteria.".to_string(),
                &mut out,
            );
            let error = missing.error(Some(NO_INSTALLED_PACKAGE), &mut out);
            assert_eq!(error, "exit code Some(-1978335212)");
        }
        assert_eq!(
            lines,
            vec!["No installed package found matching input criteria.".to_string()]
        );
    }

    const DETAILS: &str = "(1/4) Example Tool [Example.Tool]\r\n\
Version: 2.0\r\n\
Publisher: Example Corp\r\n\
Local Identifier: ARP\\Machine\\X64\\{GUID}\r\n\
Installer Category: exe\r\n\
Installed Scope: Machine\r\n\
Installed Architecture: X64\r\n\
Installed Location: C:\\Program Files\\Example\r\n\
Origin Source: winget\r\n\
(2/4) EXE App [Vendor.ExeApp]\r\n\
Version: 1.0\r\n\
Local Identifier: ARP\\Machine\\X86\\Vendor App\r\n\
Installer Category: exe\r\n\
Origin Source: msstore\r\n\
(3/4) Store App [XP123]\r\n\
Version: 3.0\r\n\
Local Identifier: MSIX\\Vendor.StoreApp_1.0_x64__abc\r\n\
Package Family Name: vendor.storeapp_abc\r\n\
Origin Source: winget\r\n";

    #[test]
    fn parses_details_and_origin_source() {
        let rows = parse_details(DETAILS);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "Example Tool");
        assert_eq!(rows[0].id, "Example.Tool");
        assert_eq!(rows[0].version, "2.0");
        assert_eq!(rows[0].publisher, "Example Corp");
        assert_eq!(rows[0].origin_source, "winget");
        assert_eq!(rows[0].install_location, "C:\\Program Files\\Example");
        assert_eq!(rows[0].installer_category, "exe");
        assert_eq!(rows[1].origin_source, "msstore");
        assert_eq!(rows[2].installer_category, "msix");
        assert_eq!(rows[2].package_family_name, "vendor.storeapp_abc");
        assert_eq!(
            rows[2].local_identifier,
            "MSIX\\Vendor.StoreApp_1.0_x64__abc"
        );
    }

    #[test]
    fn keeps_only_winget_owned_packages() {
        let mut arp = WingetInstalled {
            origin_source: "winget".to_string(),
            installer_category: "exe".to_string(),
            local_identifier: "ARP\\Machine\\X64\\{GUID}".to_string(),
            install_location: "C:\\Program Files\\Example".to_string(),
            ..WingetInstalled::default()
        };
        assert!(!is_winget_owned(&arp));
        arp.installer_category = "portable".to_string();
        arp.local_identifier =
            "ARP\\User\\X64\\Vendor.Tool_Microsoft.Winget.Source_8wekyb3d8bbwe".to_string();
        arp.install_location =
            "C:\\Users\\Me\\AppData\\Local\\Microsoft\\WinGet\\Packages\\Vendor.Tool".to_string();
        assert!(is_winget_owned(&arp));
        let msix = WingetInstalled {
            origin_source: "winget".to_string(),
            installer_category: "msix".to_string(),
            local_identifier: "MSIX\\Vendor.App_1_x64__abc".to_string(),
            ..WingetInstalled::default()
        };
        assert!(is_winget_owned(&msix));
        let untracked = WingetInstalled {
            origin_source: String::new(),
            installer_category: "msix".to_string(),
            ..WingetInstalled::default()
        };
        assert!(!is_winget_owned(&untracked));
    }

    #[test]
    fn maps_arp_local_identifiers_to_registry_keys() {
        let Some(machine) = local_identifier_ref("ARP\\Machine\\X64\\Git_is1") else {
            panic!("Machine ARP id should map to a registry key");
        };
        assert_eq!(machine.root, Root::Hklm);
        assert_eq!(
            machine.key_path,
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Git_is1"
        );
        assert_eq!(machine.view, View::Bit64);
        let Some(user) = local_identifier_ref("ARP\\User\\X86\\App") else {
            panic!("User ARP id should map to a registry key");
        };
        assert_eq!(user.root, Root::Hkcu);
        assert_eq!(
            user.key_path,
            "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\App"
        );
        assert!(local_identifier_ref("MSIX\\Vendor.App_1_x64__abc").is_none());
        assert!(local_identifier_ref("something else").is_none());
    }
}
