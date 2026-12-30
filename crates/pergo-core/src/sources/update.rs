//! Pergo self-update from GitHub Releases and the bundled changelog.

use crate::base::util::wide;
use crate::managers::command;
use crate::messages::AppMsg;
use serde_json::Value;
use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Write as _};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MoveFileExW};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW,
};
use windows::core::PCWSTR;

/// Installed version of this build.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Public releases page.
pub const RELEASES_URL: &str = "https://github.com/Double77x/pergo/releases";
/// Direct download of the latest portable exe.
pub const DOWNLOAD_URL: &str =
    "https://github.com/Double77x/pergo/releases/latest/download/pergo.exe";
/// Command-line flag for the hidden helper that swaps in a downloaded update.
pub const APPLY_UPDATE_FLAG: &str = "--apply-update";
/// File name of the downloaded update next to the running app.
pub const UPDATE_FILE: &str = "pergo.update.exe";
/// Smallest plausible size of a release exe, to reject error pages.
const MIN_UPDATE_BYTES: u64 = 1_000_000;
/// How long the helper waits for the old app process to exit.
const WAIT_EXIT_MS: u32 = 30_000;
/// How long the helper retries the file move over the old exe.
const REPLACE_WAIT: Duration = Duration::from_secs(15);
/// Latest stable release from the GitHub API.
const LATEST_URL: &str = "https://api.github.com/repos/Double77x/pergo/releases/latest";
/// Public changelog page in the repository root.
pub const CHANGELOG_URL: &str = "https://github.com/Double77x/pergo/blob/main/CHANGELOG.md";
/// Changelog from the repository root, bundled into the app.
pub const CHANGELOG_MD: &str = include_str!("../../../../CHANGELOG.md");

/// One GitHub release shown in the update check and the changelog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppRelease {
    /// Version without the leading `v`, for example `0.1.1`.
    pub version: String,
    /// Release tag as published, for example `v0.1.1`.
    pub tag: String,
    /// Release title.
    pub title: String,
    /// Release page URL.
    pub url: String,
    /// Publish date as `YYYY-MM-DD`, or empty when unknown.
    pub date: String,
    /// Release notes in Markdown.
    pub notes: String,
    /// SHA-256 of the release `pergo.exe`, when GitHub publishes a digest.
    pub sha256: Option<String>,
}

/// Parse the numeric part of a version tag such as `v1.2.3` or `1.2`.
fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let trimmed = text.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = match parts.next() {
        Some(part) => part.parse::<u64>().ok()?,
        None => 0,
    };
    let patch = match parts.next() {
        Some(part) => part.parse::<u64>().ok()?,
        None => 0,
    };
    Some((major, minor, patch))
}

/// True when `latest` is a newer version than `current`. Invalid versions
/// never count as newer.
pub fn is_newer(current: &str, latest: &str) -> bool {
    let (Some(current), Some(latest)) = (parse_version(current), parse_version(latest)) else {
        return false;
    };
    latest > current
}

/// Read one release object. Drafts and prereleases are skipped.
fn parse_release(value: &Value) -> Option<AppRelease> {
    if value.get("draft").and_then(Value::as_bool) == Some(true)
        || value.get("prerelease").and_then(Value::as_bool) == Some(true)
    {
        return None;
    }
    let tag = value.get("tag_name")?.as_str()?.trim();
    if tag.is_empty() {
        return None;
    }
    let title = value
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(tag)
        .to_string();
    let url = value
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("{RELEASES_URL}/tag/{tag}"), ToString::to_string);
    let date = value
        .get("published_at")
        .and_then(Value::as_str)
        .map_or_else(String::new, |s| s.chars().take(10).collect::<String>());
    let notes = value
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Some(AppRelease {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        tag: tag.to_string(),
        title,
        url,
        date,
        notes,
        sha256: release_asset_sha256(value),
    })
}

/// SHA-256 digest of the `pergo.exe` release asset, when GitHub publishes it.
fn release_asset_sha256(value: &Value) -> Option<String> {
    value
        .get("assets")
        .and_then(Value::as_array)?
        .iter()
        .find(|asset| asset.get("name").and_then(Value::as_str) == Some("pergo.exe"))?
        .get("digest")
        .and_then(Value::as_str)?
        .strip_prefix("sha256:")
        .map(str::to_ascii_lowercase)
        .filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Parse the response of the latest-release endpoint.
pub fn parse_latest(text: &str) -> Result<AppRelease, String> {
    let value: Value = serde_json::from_str(text)
        .map_err(|_| "GitHub returned an unreadable response.".to_string())?;
    if let Some(message) = value.get("message").and_then(Value::as_str) {
        return Err(format!("GitHub: {message}"));
    }
    parse_release(&value).ok_or_else(|| "No release was found.".to_string())
}

/// Download JSON text from GitHub with the bundled curl. Child processes run
/// hidden through [`command`].
fn fetch_json(url: &str) -> Result<String, String> {
    let mut cmd = command("curl.exe");
    cmd.args([
        "-s",
        "-L",
        "--max-time",
        "12",
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        "User-Agent: pergo",
        url,
    ]);
    let out = cmd
        .output()
        .map_err(|e| format!("could not run curl: {e}"))?;
    if !out.status.success() {
        return Err("GitHub could not be reached.".to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Ask GitHub Releases for the latest Pergo release.
pub fn check_latest() -> Result<AppRelease, String> {
    fetch_json(LATEST_URL).and_then(|text| parse_latest(&text))
}

/// Run the update check on a background thread and send the result.
pub fn spawn_check(tx: Sender<AppMsg>) {
    thread::spawn(move || {
        let _ = tx.send(AppMsg::AppUpdate(check_latest()));
    });
}

/// Download the newest release and start the update helper on a background
/// thread.
pub fn spawn_install(tx: Sender<AppMsg>, sha256: Option<String>) {
    thread::spawn(move || {
        let result = install_latest(sha256.as_deref());
        let _ = tx.send(AppMsg::AppUpdateInstalled(result));
    });
}

/// Path of the downloaded update next to the running exe.
pub fn update_path(exe: &Path) -> PathBuf {
    exe.with_file_name(UPDATE_FILE)
}

/// Download the latest portable exe next to this one and start the helper that
/// swaps it in after this process exits. Returns `Ok(())` when the helper is
/// running; the caller must then quit so the helper can replace the exe.
pub fn install_latest(sha256: Option<&str>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("could not find the Pergo exe: {e}"))?;
    if exe.parent().is_none() {
        return Err("could not find the Pergo folder.".to_string());
    }
    let download = update_path(&exe);
    download_exe(&download)?;
    if let Some(expected) = sha256 {
        let actual = file_sha256(&download);
        if !actual.is_some_and(|hex| hex.eq_ignore_ascii_case(expected)) {
            let _ = fs::remove_file(&download);
            return Err("The update download did not match the release hash.".to_string());
        }
    }
    let target = exe.to_string_lossy().into_owned();
    let started = command(download.to_string_lossy().as_ref())
        .arg(APPLY_UPDATE_FLAG)
        .arg(std::process::id().to_string())
        .arg(&target)
        .spawn();
    if let Err(e) = started {
        let _ = fs::remove_file(&download);
        return Err(format!("could not start the update helper: {e}"));
    }
    Ok(())
}

/// Download `DOWNLOAD_URL` to `dest` and check that it looks like an exe.
fn download_exe(dest: &Path) -> Result<(), String> {
    let _ = fs::remove_file(dest);
    let dest_text = dest.to_string_lossy().into_owned();
    let out = command("curl.exe")
        .args([
            "-f",
            "-L",
            "--retry",
            "1",
            "--max-time",
            "300",
            "-o",
            dest_text.as_str(),
            DOWNLOAD_URL,
        ])
        .output()
        .map_err(|e| format!("could not run curl: {e}"))?;
    if !out.status.success() {
        let _ = fs::remove_file(dest);
        return Err(
            "Could not download the update. Check the connection and folder permissions."
                .to_string(),
        );
    }
    let size = fs::metadata(dest)
        .map_err(|e| format!("could not read the update download: {e}"))?
        .len();
    if size < MIN_UPDATE_BYTES {
        let _ = fs::remove_file(dest);
        return Err("The update download is not a valid Pergo exe.".to_string());
    }
    let mut file =
        fs::File::open(dest).map_err(|e| format!("could not read the update download: {e}"))?;
    let mut magic = [0u8; 2];
    let mz = file.read_exact(&mut magic).is_ok() && &magic == b"MZ";
    drop(file);
    if !mz {
        let _ = fs::remove_file(dest);
        return Err("The update download is not a valid Pergo exe.".to_string());
    }
    Ok(())
}

/// SHA-256 of a file via Windows `certutil`. Returns `None` when unavailable.
fn file_sha256(path: &Path) -> Option<String> {
    let path_text = path.to_string_lossy().into_owned();
    let out = command("certutil.exe")
        .args(["-hashfile", path_text.as_str(), "SHA256"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_certutil_sha256(&String::from_utf8_lossy(&out.stdout))
}

/// Hex SHA-256 line from `certutil -hashfile` output.
fn parse_certutil_sha256(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| line.len() == 64 && line.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
}

/// File name of the helper step log next to the target exe.
const UPDATE_LOG_FILE: &str = "pergo-update.log";

/// Append one timestamped line to the helper step log next to `target`.
/// The helper runs after the app quits and has no other voice, so each step
/// leaves a line here for diagnosis. Failures to write are ignored.
fn update_log(target: &Path, line: &str) {
    let Some(dir) = target.parent() else {
        return;
    };
    let path = dir.join(UPDATE_LOG_FILE);
    let stamp = crate::base::util::timestamp_label(crate::base::util::now_secs());
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{stamp} {line}");
    }
}

/// Entry point for the hidden helper (`pergo.update.exe --apply-update <pid>
/// <target>`). Waits for the old app to exit, replaces it with this exe, and
/// starts it again. Returns the process exit code. Every outcome is written
/// to `pergo-update.log` next to the target and failures also show an error
/// box, so a failed update never ends in silence.
pub fn run_apply_helper(pid: u32, target: &str) -> i32 {
    let target = PathBuf::from(target);
    if target.as_os_str().is_empty() {
        return 2;
    }
    update_log(
        &target,
        &format!(
            "helper started, waiting for pid {pid}, target {}",
            target.display()
        ),
    );
    if pid != 0 && !wait_for_exit(pid) {
        update_log(
            &target,
            "old app still running after the wait, starting it again",
        );
        show_error(
            "Pergo is still running, so the update was not installed. Close Pergo, then run the update again.",
        );
        let _ = start_exe(&target);
        return 1;
    }
    let Ok(current) = std::env::current_exe() else {
        update_log(&target, "could not find the downloaded update file");
        show_error("Pergo could not find the downloaded update file.");
        let _ = start_exe(&target);
        return 1;
    };
    if let Err(e) = replace_exe(&current, &target) {
        update_log(&target, &format!("replace failed: {e}"));
        show_error(&format!("Pergo could not install the update: {e}"));
        let _ = start_exe(&target);
        return 1;
    }
    update_log(&target, "exe replaced, starting the updated app");
    if let Err(e) = start_exe(&target) {
        update_log(&target, &format!("restart failed: {e}"));
        show_error(&format!("Pergo updated, but could not restart: {e}"));
        return 1;
    }
    update_log(&target, "updated app started");
    0
}

/// Wait up to [`WAIT_EXIT_MS`] for process `pid` to exit. True when it is gone.
fn wait_for_exit(pid: u32) -> bool {
    let handle = {
        #[allow(unsafe_code)]
        unsafe {
            OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                pid,
            )
        }
    };
    let Ok(handle) = handle else {
        return true;
    };
    let wait = {
        #[allow(unsafe_code)]
        unsafe {
            WaitForSingleObject(handle, WAIT_EXIT_MS)
        }
    };
    #[allow(unsafe_code)]
    unsafe {
        let _ = CloseHandle(handle);
    }
    wait == WAIT_OBJECT_0
}

/// Move `source` over `target`, retrying while Windows or a scanner holds
/// either file. The direct move is tried first; once a few seconds pass,
/// each retry also tries the copy-and-move path, because moving the running
/// helper image itself can be the part Windows refuses.
fn replace_exe(source: &Path, target: &Path) -> Result<(), String> {
    let started = Instant::now();
    let deadline = started + REPLACE_WAIT;
    let mut attempt = move_file_replace(source, target);
    loop {
        match attempt {
            Ok(()) => return Ok(()),
            Err(e) => {
                if Instant::now() >= deadline {
                    return Err(e);
                }
                if started.elapsed() > Duration::from_secs(5)
                    && copy_replace(source, target).is_ok()
                {
                    return Ok(());
                }
            }
        }
        thread::sleep(Duration::from_millis(250));
        attempt = move_file_replace(source, target);
    }
}

/// Move a file over another file with `MoveFileExW`.
fn move_file_replace(source: &Path, target: &Path) -> Result<(), String> {
    let from = wide_os(source.as_os_str());
    let to = wide_os(target.as_os_str());
    let result = {
        #[allow(unsafe_code)]
        unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVEFILE_REPLACE_EXISTING,
            )
        }
    };
    result.map_err(|e| e.message())
}

/// Copy the downloaded exe next to the target, then move it into place.
fn copy_replace(source: &Path, target: &Path) -> Result<(), String> {
    let staged = PathBuf::from(format!("{}.new", target.display()));
    fs::copy(source, &staged).map_err(|e| format!("could not copy the new exe: {e}"))?;
    match move_file_replace(&staged, target) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&staged);
            Err(e)
        }
    }
}

/// Start the updated exe again.
fn start_exe(target: &Path) -> Result<(), String> {
    let mut cmd = command(target.to_string_lossy().as_ref());
    if let Some(dir) = target.parent() {
        cmd.current_dir(dir);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("could not start {}: {e}", target.display()))
}

/// Show a native error box from the hidden update helper. Topmost and
/// foreground flags keep it from hiding behind other windows: the main app
/// has already closed by the time the helper reports anything.
fn show_error(text: &str) {
    let body = wide(text);
    let caption = wide("Pergo");
    #[allow(unsafe_code)]
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(body.as_ptr()),
            PCWSTR(caption.as_ptr()),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST,
        );
    }
}

/// UTF-16 with trailing NUL, for Windows API paths.
fn wide_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::{
        CHANGELOG_MD, CHANGELOG_URL, is_newer, parse_certutil_sha256, parse_latest, parse_version,
    };

    #[test]
    fn version_compare_handles_tags_and_short_versions() {
        assert!(is_newer("0.1.0", "v0.1.1"));
        assert!(is_newer("0.1.9", "0.1.10"));
        assert!(is_newer("0.1", "0.2.0"));
        assert!(!is_newer("0.1.1", "v0.1.1"));
        assert!(!is_newer("0.2.0", "v0.1.9"));
        assert!(!is_newer("0.1.0", "nightly"));
        assert_eq!(parse_version("v1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_version("2.0"), Some((2, 0, 0)));
    }

    #[test]
    fn latest_release_parses_and_reports_api_errors() {
        let json = r###"{"tag_name":"v0.2.0","name":"Pergo v0.2.0","html_url":"https://github.com/Double77x/pergo/releases/tag/v0.2.0","published_at":"2026-12-28T10:00:00Z","body":"## Changes\n* Added updates","draft":false,"prerelease":false,"assets":[{"name":"pergo.exe","digest":"sha256:a2923ab007f1204707034db487fff0a5020907e4accfa7a93f6faf6b93ee4f8e"},{"name":"pergo.exe.sha256"}]}"###;
        let release = parse_latest(json).unwrap_or_default();
        assert_eq!(release.version, "0.2.0");
        assert_eq!(release.tag, "v0.2.0");
        assert_eq!(release.date, "2026-12-28");
        assert_eq!(release.notes, "## Changes\n* Added updates");
        assert_eq!(
            release.sha256.as_deref(),
            Some("a2923ab007f1204707034db487fff0a5020907e4accfa7a93f6faf6b93ee4f8e")
        );
        assert!(parse_latest(r#"{"tag_name":"v0.3.0"}"#).is_ok_and(|r| r.sha256.is_none()));
        assert!(parse_latest(r#"{"message":"Not Found"}"#).is_err());
        assert!(parse_latest("<html>").is_err());
    }

    #[test]
    fn reads_sha256_from_certutil_output() {
        let text = "SHA256 hash of file C:\\x\\pergo.exe:\r\nA2923AB007F1204707034DB487FFF0A5020907E4ACCFA7A93F6FAF6B93EE4F8E\r\nCertUtil: -hashfile command completed successfully.\r\n";
        assert_eq!(
            parse_certutil_sha256(text).as_deref(),
            Some("a2923ab007f1204707034db487fff0a5020907e4accfa7a93f6faf6b93ee4f8e")
        );
        assert!(parse_certutil_sha256("no hash here").is_none());
    }

    #[test]
    fn replace_exe_moves_new_file_over_old() {
        let dir = std::env::temp_dir().join(format!("pergo-update-test-{}", std::process::id()));
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let source = dir.join(super::UPDATE_FILE);
        let target = dir.join("pergo.exe");
        assert!(std::fs::write(&source, b"new").is_ok());
        assert!(std::fs::write(&target, b"old").is_ok());
        assert!(super::replace_exe(&source, &target).is_ok());
        assert_eq!(std::fs::read(&target).unwrap_or_default(), b"new");
        assert!(!source.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bundled_changelog_uses_the_repo_root_file() {
        assert!(CHANGELOG_MD.starts_with("# Changelog"));
        assert!(CHANGELOG_MD.contains("## [0.1.0]"));
        assert_eq!(
            CHANGELOG_URL,
            "https://github.com/Double77x/pergo/blob/main/CHANGELOG.md"
        );
    }
}
