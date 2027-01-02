//! Administrator rights for package updates.
//!
//! The GUI asks for administrator rights once at startup through the Windows
//! "runas" verb. When that succeeds, every update runs in the elevated process
//! without more UAC prompts. If the user says no, the GUI continues without
//! rights and Chocolatey jobs (and installers that need rights) can fail.
//!
//! As a fallback, when Pergo is not elevated, a Chocolatey job starts a hidden
//! elevated copy of itself. The user approves one UAC prompt, and the elevated
//! copy runs all choco packages of the job. It writes its output to a log file
//! that the caller tails, and its results to a JSON file.

use crate::base::model::Package;
use crate::base::storage;
use crate::managers;
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE, HWND, WAIT_OBJECT_0};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};
use windows::core::PCWSTR;

/// Command-line flag the elevated copy is started with.
pub const JOB_FLAG: &str = "--elevated-job";

const PLAN_FILE: &str = "plan.json";
const LOG_FILE: &str = "log.txt";
const DONE_FILE: &str = "done.json";

/// One package of an elevated job and its position in the full job.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlanItem {
    /// Zero-based index in the full job; used for `[i/n]` log headers.
    pub position: usize,
    /// The package to upgrade or uninstall.
    pub pkg: Package,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct JobPlan {
    kind: String,
    stop_on_error: bool,
    total: usize,
    items: Vec<PlanItem>,
    /// Data folder override (`--data-dir`/`PERGO_DATA_DIR`) in force in the
    /// caller, so the helper reads the same config. Absent in old plans.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data_dir: Option<PathBuf>,
    /// Per-package options pinned for this job only (History rollback),
    /// overriding the saved options the helper would otherwise read.
    /// Absent in old plans.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    transient_options: Vec<crate::base::package_options::PackageOptions>,
}

/// Result of one package in an elevated job.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JobResult {
    /// Manager name, e.g. `choco`.
    pub source: String,
    /// Package id.
    pub id: String,
    /// True when the command succeeded.
    pub ok: bool,
    /// Error text when `ok` is false.
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct JobDone {
    results: Vec<JobResult>,
    error: Option<String>,
}

/// True when the current process runs with administrator rights.
pub fn is_elevated() -> bool {
    let mut token = HANDLE::default();
    let mut elevation = TOKEN_ELEVATION::default();
    let mut len = 0u32;
    let ok = {
        #[allow(unsafe_code)]
        unsafe {
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token).is_ok()
                && GetTokenInformation(
                    token,
                    TokenElevation,
                    Some(std::ptr::from_mut(&mut elevation).cast()),
                    std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                    &raw mut len,
                )
                .is_ok()
                && CloseHandle(token).is_ok()
        }
    };
    ok && elevation.TokenIsElevated != 0
}

/// Start an elevated copy of Pergo when the current process is not elevated
/// and the `run_as_admin` setting is on. Returns true when an elevated copy
/// started and the caller must exit. Returns false when Pergo is already
/// elevated, the setting is off, or the user declines the UAC prompt.
pub fn relaunch_elevated() -> bool {
    if is_elevated() || !crate::base::config::Config::load().run_as_admin {
        return false;
    }
    std::env::current_exe().is_ok_and(|exe| launch_self_elevated(&exe))
}

fn launch_self_elevated(exe: &Path) -> bool {
    let verb = wide(OsStr::new("runas"));
    let file = wide(exe.as_os_str());
    let dir = exe.parent().unwrap_or_else(|| Path::new("."));
    let dir_wide = wide(dir.as_os_str());
    // Carry a `--data-dir` override across the relaunch explicitly; the env
    // var set by `init_from_args` also propagates, but the flag cannot be
    // lost if the shell drops it.
    let params = storage::override_path().map(|path| {
        wide(OsStr::new(&format!(
            "{} \"{}\"",
            storage::DATA_DIR_FLAG,
            path.display()
        )))
    });
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        hwnd: HWND::default(),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: params
            .as_ref()
            .map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
        lpDirectory: PCWSTR(dir_wide.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    #[allow(unsafe_code)]
    let launched = unsafe { ShellExecuteExW(&raw mut info) };
    launched.is_ok()
}

/// Run the choco packages among `selected` (from index `start` onward) in one
/// elevated copy of Pergo. `kind` is `"upgrade"`, `"uninstall"` or `"install"`.
/// Each output line of the elevated copy goes to `out`.
pub fn run_batch(
    selected: &[Package],
    start: usize,
    kind: &str,
    stop_on_error: bool,
    transient_options: &[crate::base::package_options::PackageOptions],
    out: &mut dyn FnMut(String),
) -> Result<Vec<JobResult>, String> {
    let items: Vec<PlanItem> = selected
        .iter()
        .enumerate()
        .skip(start)
        .filter(|(_, p)| p.source == "choco")
        .map(|(i, p)| PlanItem {
            position: i,
            pkg: p.clone(),
        })
        .collect();
    let plan = JobPlan {
        kind: kind.to_string(),
        stop_on_error,
        total: selected.len(),
        items,
        data_dir: storage::override_path(),
        transient_options: transient_options.to_vec(),
    };
    run_job(&plan, out)
}

fn run_job(plan: &JobPlan, out: &mut dyn FnMut(String)) -> Result<Vec<JobResult>, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = job_dir();
    let plan_path = dir.join(PLAN_FILE);
    let log_path = dir.join(LOG_FILE);
    let done_path = dir.join(DONE_FILE);
    let setup = (|| -> Result<(), String> {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string(plan).map_err(|e| e.to_string())?;
        fs::write(&plan_path, text).map_err(|e| e.to_string())?;
        fs::write(&log_path, b"").map_err(|e| e.to_string())?;
        Ok(())
    })();
    if let Err(e) = setup {
        let _ = fs::remove_dir_all(&dir);
        return Err(e);
    }
    let handle = match launch_elevated(&plan_path, &exe) {
        Ok(h) => h,
        Err(e) => {
            let _ = fs::remove_dir_all(&dir);
            return Err(e);
        }
    };
    let outcome = wait_and_tail(handle, &log_path, &done_path, out);
    let _ = fs::remove_dir_all(&dir);
    outcome
}

fn job_dir() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("pergo-job-{}-{stamp}", std::process::id()))
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn launch_elevated(plan_path: &Path, exe: &Path) -> Result<HANDLE, String> {
    let verb = wide(OsStr::new("runas"));
    let file = wide(exe.as_os_str());
    let params = wide(OsStr::new(&format!(
        "{JOB_FLAG} \"{}\"",
        plan_path.display()
    )));
    let exe_dir = exe.parent().unwrap_or_else(|| Path::new("."));
    let dir = wide(exe_dir.as_os_str());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: HWND::default(),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        lpDirectory: PCWSTR(dir.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    #[allow(unsafe_code)]
    let launched = unsafe { ShellExecuteExW(&raw mut info) };
    launched.map_err(|e| {
        if e.code() == ERROR_CANCELLED.to_hresult() {
            "administrator approval was cancelled".to_string()
        } else {
            format!("could not start the elevated process: {}", e.message())
        }
    })?;
    if info.hProcess.is_invalid() {
        return Err("could not start the elevated process".to_string());
    }
    Ok(info.hProcess)
}

fn wait_and_tail(
    handle: HANDLE,
    log_path: &Path,
    done_path: &Path,
    out: &mut dyn FnMut(String),
) -> Result<Vec<JobResult>, String> {
    let mut file = File::open(log_path).ok();
    let mut pos = 0u64;
    let mut pending = String::new();
    loop {
        read_new_lines(&mut file, &mut pos, &mut pending, out);
        let wait = {
            #[allow(unsafe_code)]
            unsafe {
                WaitForSingleObject(handle, 0)
            }
        };
        if wait == WAIT_OBJECT_0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    read_new_lines(&mut file, &mut pos, &mut pending, out);
    let rest = pending.trim();
    if !rest.is_empty() {
        out(rest.to_string());
    }
    let mut code = 0u32;
    #[allow(unsafe_code)]
    unsafe {
        let _ = GetExitCodeProcess(handle, &raw mut code);
        let _ = CloseHandle(handle);
    }
    let done = fs::read_to_string(done_path)
        .ok()
        .and_then(|s| serde_json::from_str::<JobDone>(&s).ok());
    match done {
        Some(JobDone {
            results,
            error: None,
        }) => Ok(results),
        Some(JobDone { error: Some(e), .. }) => Err(e),
        None => Err(format!(
            "the elevated job ended without a result (exit code {code})"
        )),
    }
}

fn read_new_lines(
    file: &mut Option<File>,
    pos: &mut u64,
    pending: &mut String,
    out: &mut dyn FnMut(String),
) {
    let Some(f) = file else {
        return;
    };
    if f.seek(SeekFrom::Start(*pos)).is_err() {
        return;
    }
    let mut chunk = Vec::new();
    match f.read_to_end(&mut chunk) {
        Ok(n) if n > 0 => {
            *pos += n as u64;
            pending.push_str(&String::from_utf8_lossy(&chunk));
        }
        _ => return,
    }
    while let Some(i) = pending.find('\n') {
        let line = pending[..i].trim_end_matches('\r').to_string();
        pending.drain(..=i);
        if !line.is_empty() {
            out(line);
        }
    }
}

/// Entry point for the elevated copy (`pergo --elevated-job <plan>`).
/// Runs the plan and returns the process exit code.
pub fn run_helper(plan_arg: &str) -> i32 {
    let plan_path = Path::new(plan_arg);
    let dir = plan_path.parent().unwrap_or_else(|| Path::new("."));
    let done = match fs::read_to_string(plan_path)
        .ok()
        .and_then(|s| serde_json::from_str::<JobPlan>(&s).ok())
    {
        Some(plan) => {
            // Match the caller's data folder before reading any config.
            if let Some(data_dir) = &plan.data_dir {
                // Safe here: helper entry, before execute spawns any worker.
                #[allow(unsafe_code)]
                unsafe {
                    std::env::set_var(storage::DATA_DIR_ENV, data_dir);
                }
                storage::set_override(data_dir.clone());
            }
            execute(&plan, dir)
        }
        None => JobDone {
            results: Vec::new(),
            error: Some("could not read the job plan".to_string()),
        },
    };
    let failed = done.error.is_some() || done.results.iter().any(|r| !r.ok);
    if let Ok(text) = serde_json::to_string(&done) {
        let _ = fs::write(dir.join(DONE_FILE), text);
    }
    i32::from(failed)
}

fn execute(plan: &JobPlan, dir: &Path) -> JobDone {
    let mut log = match OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(LOG_FILE))
    {
        Ok(f) => f,
        Err(e) => {
            return JobDone {
                results: Vec::new(),
                error: Some(format!("cannot open the job log: {e}")),
            };
        }
    };
    let managers = managers::all_managers();
    let saved_options = crate::base::config::Config::load().package_options;
    let mut results = Vec::new();
    let verb = match plan.kind.as_str() {
        "uninstall" => "Uninstalling",
        "install" => "Installing",
        _ => "Updating",
    };
    for item in &plan.items {
        write_line(
            &mut log,
            &format!(
                "[{}/{}] {verb} {} ({}) via {}",
                item.position + 1,
                plan.total,
                item.pkg.name,
                item.pkg.id,
                item.pkg.source
            ),
        );
        let mgr = managers.iter().find(|m| m.name() == item.pkg.source);
        let res = match mgr {
            Some(m) => {
                // Transient (rollback) pins ride in the plan and win over
                // the saved options this helper reads from the data folder.
                let opts = plan
                    .transient_options
                    .iter()
                    .find(|options| options.source == item.pkg.source && options.id == item.pkg.id)
                    .cloned()
                    .or_else(|| {
                        saved_options
                            .iter()
                            .find(|options| {
                                options.source == item.pkg.source && options.id == item.pkg.id
                            })
                            .cloned()
                    })
                    .unwrap_or_default();
                let mut sink = |line: String| write_line(&mut log, &format!("    {line}"));
                match plan.kind.as_str() {
                    "uninstall" => m.uninstall_with(&item.pkg, &opts, &mut sink),
                    "install" => m.install_with(&item.pkg, &opts, &mut sink),
                    _ => m.upgrade_with(&item.pkg, &opts, &mut sink),
                }
            }
            None => Err(format!("no manager for source {}", item.pkg.source)),
        };
        match res {
            Ok(()) => {
                write_line(&mut log, &format!("    ok: {}", item.pkg.id));
                results.push(JobResult {
                    source: item.pkg.source.clone(),
                    id: item.pkg.id.clone(),
                    ok: true,
                    error: None,
                });
            }
            Err(e) => {
                write_line(&mut log, &format!("    FAIL {}: {e}", item.pkg.id));
                results.push(JobResult {
                    source: item.pkg.source.clone(),
                    id: item.pkg.id.clone(),
                    ok: false,
                    error: Some(e),
                });
                if plan.stop_on_error {
                    break;
                }
            }
        }
    }
    JobDone {
        results,
        error: None,
    }
}

fn write_line(file: &mut File, line: &str) {
    let _ = writeln!(file, "{line}");
    let _ = file.flush();
}

#[cfg(test)]
mod tests {
    use super::JobPlan;

    #[test]
    fn old_plan_json_still_deserializes() {
        let old = r#"{
            "kind": "upgrade",
            "stop_on_error": false,
            "total": 1,
            "items": [{
                "position": 0,
                "pkg": {
                    "name": "Git",
                    "id": "Git.Git",
                    "current": "2.49.0",
                    "available": "2.50.0",
                    "source": "winget",
                    "selected": false
                }
            }]
        }"#;
        let plan: Result<JobPlan, _> = serde_json::from_str(old);
        let Ok(plan) = plan else {
            panic!("old plan must deserialize");
        };
        assert_eq!(plan.kind, "upgrade");
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].pkg.id, "Git.Git");
        assert_eq!(plan.data_dir, None);
    }

    #[test]
    fn plan_json_with_data_dir_deserializes() {
        let text = r#"{
            "kind": "upgrade",
            "stop_on_error": false,
            "total": 0,
            "items": [],
            "data_dir": "C:\\data\\pergo-test"
        }"#;
        let plan: Result<JobPlan, _> = serde_json::from_str(text);
        let Ok(plan) = plan else {
            panic!("plan with data_dir must deserialize");
        };
        assert_eq!(
            plan.data_dir,
            Some(std::path::PathBuf::from(r"C:\data\pergo-test"))
        );
    }
}
