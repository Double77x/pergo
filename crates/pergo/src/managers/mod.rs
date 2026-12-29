use crate::base::cancel;
use crate::base::model::{InstalledItem, Package};
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;

pub fn command(program: &str) -> Command {
    crate::base::util::hidden_command(program)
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
    /// Upgrade one package, sending each output line to `out`.
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String>;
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
/// command, plus cache-only entries (`cargo`) that pergo clears itself.
pub const CACHE_MANAGERS: &[&str] = &["scoop", "choco", "npm", "pnpm", "pip", "uv", "cargo"];

/// Caches with no package manager backend in pergo. They have no Settings
/// source checkbox and always show on the Caches tab.
pub const CACHE_ONLY_MANAGERS: &[&str] = &["cargo"];

/// True when `name` is a cache-only entry.
pub fn is_cache_only(name: &str) -> bool {
    CACHE_ONLY_MANAGERS.contains(&name)
}

/// What a package cache clears, for display: `(cache label, command)`. A
/// cache-only entry shows how pergo deletes its folder. `None` when the
/// manager has no cache command.
pub fn cache_info(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "scoop" => Some(("Download cache", "scoop cache rm *")),
        "choco" => Some(("HTTP cache", "choco cache remove -y")),
        "npm" => Some(("npm cache", "npm cache clean --force")),
        "pnpm" => Some(("Metadata cache", "pnpm cache delete -y")),
        "pip" => Some(("Wheel and HTTP cache", "pip cache purge")),
        "uv" => Some(("uv cache", "uv cache clean")),
        "cargo" => Some(("Crate cache", "delete registry\\cache and src")),
        _ => None,
    }
}

mod cache_size;
mod cargo_cache;
pub mod choco;
mod metadata;

pub use cache_size::cache_stats;
pub mod npm;
pub mod pip;
pub mod pnpm;
pub mod scoop;
pub mod uv;
pub mod winget;

/// Package manager names in scan and display order.
pub const MANAGER_NAMES: &[&str] = &["winget", "scoop", "choco", "npm", "pnpm", "pip", "uv"];

pub fn all_managers() -> Vec<Box<dyn PackageManager>> {
    vec![
        Box::new(winget::Winget),
        Box::new(scoop::Scoop),
        Box::new(choco::Choco),
        Box::new(npm::Npm),
        Box::new(pnpm::Pnpm),
        Box::new(pip::Pip),
        Box::new(uv::Uv),
    ]
}

/// Clear one package cache. Cache-only entries (`cargo`) delete their cache
/// folders directly; every other name runs its manager's cache command.
pub fn clear_cache(name: &str, out: &mut dyn FnMut(String)) -> Result<bool, String> {
    if name == "cargo" {
        return cargo_cache::clear(out);
    }
    let managers = all_managers();
    let Some(manager) = managers.iter().find(|m| m.name() == name) else {
        return Err("package manager not found".to_string());
    };
    manager.clear_cache(out)
}

/// Re-install an npm global package with pnpm. Add it with pnpm first, then
/// remove the npm copy. Uses the installed version when it is known.
pub fn reinstall_with_pnpm(pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
    if !command("pnpm")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return Err("pnpm is not installed or not on PATH".to_string());
    }
    let spec = pnpm_spec(pkg);
    out(format!("pnpm add -g {spec}"));
    let mut add = command("pnpm");
    add.args(["add", "-g", &spec]);
    let status = run_streaming(&mut add, out)?;
    if !status.success() {
        return Err(format!("pnpm add failed (exit code {:?})", status.code()));
    }
    out(format!("npm uninstall -g {}", pkg.id));
    let mut remove = command("npm");
    remove.args(["uninstall", "-g", &pkg.id]);
    let status = run_streaming(&mut remove, out)?;
    if !status.success() {
        return Err(format!(
            "npm uninstall failed (exit code {:?})",
            status.code()
        ));
    }
    Ok(())
}

/// Package spec for a pnpm global add: `name@version`, or just `name`.
fn pnpm_spec(pkg: &Package) -> String {
    let version = pkg.current.trim();
    if version.is_empty() {
        pkg.id.clone()
    } else {
        format!("{}@{}", pkg.id, version)
    }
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

fn forward<R: Read>(reader: R, tx: &mpsc::Sender<String>) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        // Some Windows tools write UTF-16LE text. Drop NUL bytes so the
        // ASCII text stays readable in the log.
        let text = String::from_utf8_lossy(&buf).replace('\0', "");
        for part in text.split('\r') {
            let line = strip_ansi(part);
            let line = line.trim_end();
            if !line.is_empty() {
                let _ = tx.send(line.to_string());
            }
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

/// Remove ANSI escape sequences (colors, cursor movement).
pub fn strip_ansi(s: &str) -> String {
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
    out
}

#[cfg(test)]
mod tests {
    use super::{parse_progress, pnpm_spec};
    use crate::base::model::Package;

    #[test]
    fn manager_names_match_manager_order() {
        let names: Vec<&str> = super::all_managers().iter().map(|m| m.name()).collect();
        assert_eq!(names.as_slice(), super::MANAGER_NAMES);
    }

    #[test]
    fn cargo_is_a_cache_only_entry() {
        assert!(super::is_cache_only("cargo"));
        assert!(!super::is_cache_only("npm"));
        assert!(super::CACHE_MANAGERS.contains(&"cargo"));
        assert!(super::cache_info("cargo").is_some());
    }

    #[test]
    fn pnpm_spec_uses_current_version() {
        let mut pkg = Package {
            name: "left-pad".to_string(),
            id: "left-pad".to_string(),
            current: "1.3.0".to_string(),
            available: "1.4.0".to_string(),
            source: "npm".to_string(),
            selected: false,
        };
        assert_eq!(pnpm_spec(&pkg), "left-pad@1.3.0");
        pkg.current.clear();
        assert_eq!(pnpm_spec(&pkg), "left-pad");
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
