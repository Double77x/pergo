use crate::base::model::{InstalledItem, Package};
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, json_slice, listing_output, metadata,
    output_with_timeout, pin_eq, run_checked, run_streaming, validate_cli_value,
};
use crate::sources::versions::is_newer_version;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct PipPkg {
    name: String,
    version: String,
}

/// Directory of the pip package from `pip --version` output, for example
/// `pip 26.2.1 from C:\...\Python312\Lib\site-packages\pip (python 3.12)`.
fn pip_package_dir(text: &str) -> Option<&str> {
    let after_from = text.split(" from ").nth(1)?;
    let dir = after_from.split(" (").next()?.trim();
    if dir.is_empty() { None } else { Some(dir) }
}

/// Python executable that owns the `pip` found on PATH.
/// Needed to update or remove pip itself: the pip launcher refuses those commands.
fn python_for_pip() -> Option<PathBuf> {
    let out = command("pip").arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut dir = Path::new(pip_package_dir(&text)?).parent()?.to_path_buf();
    loop {
        let python = dir.join("python.exe");
        if python.is_file() {
            return Some(python);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// Start of a `python -m pip` command. Use it instead of the pip launcher to
/// change pip itself.
fn pip_module_command() -> std::process::Command {
    let mut cmd = match python_for_pip() {
        Some(python) => command(&python.to_string_lossy()),
        None => command("python"),
    };
    cmd.arg("-m");
    apply_pip_env(&mut cmd);
    cmd
}

/// Non-interactive pip defaults for every pip command. The environment wins
/// over the user's pip.conf where those settings would break or stall a job.
fn apply_pip_env(cmd: &mut std::process::Command) {
    cmd.env("PIP_REQUIRE_VIRTUALENV", "false");
    cmd.env("PIP_DISABLE_PIP_VERSION_CHECK", "1");
    cmd.env("PIP_NO_INPUT", "1");
    cmd.env("PIP_NO_COLOR", "1");
}

fn pip_command() -> std::process::Command {
    let mut cmd = command("pip");
    apply_pip_env(&mut cmd);
    cmd
}

/// `pip install` the pinned spec, through `python -m pip` when the target is
/// pip itself (the launcher refuses to change pip). `--upgrade` is added only
/// on the upgrade path.
pub(super) fn build_install_args(
    pkg: &Package,
    opts: &PackageOptions,
    upgrade: bool,
) -> Vec<String> {
    let version = opts.version.as_deref().unwrap_or(&pkg.available);
    let spec = pin_eq(&pkg.id, version);
    let extra = if upgrade {
        &opts.update_args
    } else {
        &opts.install_args
    };
    let mut args = vec!["install".to_string()];
    if upgrade {
        args.push("--upgrade".to_string());
    }
    args.push(spec);
    args.extend(["--no-input", "--no-color"].map(str::to_string));
    args.extend(extra.iter().cloned());
    args
}

pub(super) fn build_uninstall_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec![
        "uninstall".to_string(),
        "-y".to_string(),
        "--no-input".to_string(),
        "--no-color".to_string(),
        pkg.id.clone(),
    ];
    args.extend(opts.uninstall_args.iter().cloned());
    args
}

/// Resolve false: an upgrade must not succeed when the requested version was
/// not reached.
fn pip_target_reached(pkg: &Package, opts: &PackageOptions, upgrade: bool) -> bool {
    if !upgrade || opts.version.is_some() {
        return true;
    }
    let target = pkg.available.trim();
    target.is_empty() || is_newer_version(&pkg.current, target)
}

fn is_externally_managed(lines: &[String]) -> bool {
    lines
        .join("\n")
        .to_ascii_lowercase()
        .contains("externally-managed-environment")
}

fn is_permission_failure(lines: &[String]) -> bool {
    let text = lines.join("\n").to_ascii_lowercase();
    (text.contains("permission denied")
        || text.contains("access is denied")
        || text.contains("winerror 5")
        || text.contains("consider using the --user option")
        || text.contains("defaulting to user installation"))
        && !text.contains("[winerror 32]")
}

fn run_pip_capture(
    cmd: &mut std::process::Command,
    out: &mut dyn FnMut(String),
) -> Result<(bool, Option<i32>, Vec<String>), String> {
    let mut lines = Vec::new();
    let status = {
        let mut log = |line: String| {
            lines.push(line.clone());
            out(line);
        };
        run_streaming(cmd, &mut log)?
    };
    Ok((status.success(), status.code(), lines))
}

fn last_line(lines: &[String]) -> &str {
    lines
        .iter()
        .rev()
        .map(|line| line.trim())
        .find(|line| !line.is_empty())
        .unwrap_or("no error output")
}

fn pip_install(
    pkg: &Package,
    upgrade: bool,
    opts: &PackageOptions,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    validate_pip_package(pkg, opts)?;
    if !pip_target_reached(pkg, opts, upgrade) {
        return Err(format!(
            "pip cannot upgrade {}: the requested version is not newer than {}. ",
            pkg.id, pkg.current
        ));
    }
    let extra = if upgrade {
        &opts.update_args
    } else {
        &opts.install_args
    };
    let already_has = |flag: &str| extra.iter().any(|arg| arg == flag);
    let build = |add: &[&str]| {
        let mut args = build_install_args(pkg, opts, upgrade);
        args.extend(add.iter().map(|flag| (*flag).to_string()));
        args
    };
    let make_cmd = |args: Vec<String>| {
        let mut cmd = if pkg.id.eq_ignore_ascii_case("pip") {
            let mut cmd = pip_module_command();
            cmd.arg("pip");
            cmd
        } else {
            pip_command()
        };
        cmd.args(args);
        cmd
    };

    let mut cmd = make_cmd(build(&[]));
    let (ok, mut code, mut lines) = run_pip_capture(&mut cmd, out)?;
    if ok {
        return Ok(());
    }

    let mut retry_flags: Vec<&str> = Vec::new();
    if is_externally_managed(&lines) {
        out(
            "Python environment is externally managed; retrying with --break-system-packages."
                .to_string(),
        );
        retry_flags.push("--break-system-packages");
        let mut cmd = make_cmd(build(&retry_flags));
        let (retry_ok, retry_code, retry_lines) = run_pip_capture(&mut cmd, out)?;
        if retry_ok {
            return Ok(());
        }
        code = retry_code;
        lines = retry_lines;
    }

    if is_permission_failure(&lines) && !already_has("--user") && !retry_flags.contains(&"--user") {
        out("pip could not write to the system Python; retrying with --user.".to_string());
        retry_flags.push("--user");
        let mut cmd = make_cmd(build(&retry_flags));
        let (retry_ok, retry_code, retry_lines) = run_pip_capture(&mut cmd, out)?;
        if retry_ok {
            return Ok(());
        }
        code = retry_code;
        lines = retry_lines;
    }

    Err(format!("exit code {code:?}: {}", last_line(&lines)))
}

fn validate_pip_package(pkg: &Package, opts: &PackageOptions) -> Result<(), String> {
    validate_cli_value("package id", &pkg.id)?;
    if let Some(version) = opts.version.as_deref() {
        validate_cli_value("version", version)?;
    }
    Ok(())
}

/// Parse pip's outdated table, skipping headers, warnings, and rows that do
/// not offer a newer version.
fn parse_pip_outdated(text: &str) -> Vec<Package> {
    let mut outp = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('[')
            || trimmed.to_ascii_uppercase().starts_with("WARNING")
            || trimmed.to_ascii_uppercase().starts_with("ERROR")
        {
            continue;
        }
        let cols: Vec<&str> = trimmed.split_whitespace().collect();
        if cols.len() < 3 {
            continue;
        }
        if cols[0].eq_ignore_ascii_case("Package") && cols[1].eq_ignore_ascii_case("Version") {
            continue;
        }
        if cols[0].chars().all(|c| c == '-') {
            continue;
        }
        if !is_newer_version(cols[1], cols[2]) {
            continue;
        }
        outp.push(Package {
            name: cols[0].to_string(),
            id: cols[0].to_string(),
            current: cols[1].to_string(),
            available: cols[2].to_string(),
            source: "pip".to_string(),
            selected: false,
        });
    }
    outp
}

pub struct Pip;

impl PackageManager for Pip {
    fn name(&self) -> &'static str {
        "pip"
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let mut cmd = pip_command();
        cmd.args(["list", "--outdated", "--no-input", "--no-color"]);
        let out = listing_output(&mut cmd, LIST_TIMEOUT, &[])?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        Ok(parse_pip_outdated(&text))
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let mut cmd = pip_command();
        cmd.args(["list", "--format=json", "--no-input", "--no-color"]);
        let out = listing_output(&mut cmd, LIST_TIMEOUT, &[])?;
        let text = String::from_utf8_lossy(&out.stdout);
        let json = json_slice(&text, '[', ']');
        let pkgs: Vec<PipPkg> = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut outp: Vec<Package> = pkgs
            .into_iter()
            .map(|p| Package {
                name: p.name.clone(),
                id: p.name,
                current: p.version,
                available: String::new(),
                source: "pip".to_string(),
                selected: false,
            })
            .collect();
        outp.sort_by_key(|a| a.name.to_lowercase());
        Ok(outp)
    }
    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        let pkgs = self.list_installed()?;
        let mut version_cmd = command("pip");
        version_cmd.arg("--version");
        let site = output_with_timeout(&mut version_cmd, LIST_TIMEOUT)
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .and_then(|text| {
                pip_package_dir(&text)
                    .and_then(|dir| Path::new(dir).parent().map(Path::to_path_buf))
            });
        let site_dirs = metadata::python_site_dirs(site);
        let index = metadata::python_index(&site_dirs);
        Ok(pkgs
            .into_iter()
            .map(|p| {
                let mut item = metadata::base_item(&p, "pip", format!("pip uninstall -y {}", p.id));
                metadata::apply_python_meta(&mut item, &index);
                item
            })
            .collect())
    }
    fn clear_cache(&self, out: &mut dyn FnMut(String)) -> Result<bool, String> {
        let mut cmd = pip_command();
        cmd.args(["cache", "purge"]);
        run_checked(&mut cmd, out).map(|()| true)
    }
    fn capabilities(&self) -> Capabilities {
        super::js_capabilities()
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        pip_install(pkg, true, &PackageOptions::default(), out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        pip_install(pkg, true, opts, out)
    }
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        pip_install(pkg, false, &PackageOptions::default(), out)
    }
    fn install_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        pip_install(pkg, false, opts, out)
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
        validate_pip_package(pkg, opts)?;
        let make_cmd = || {
            let mut cmd = if pkg.id.eq_ignore_ascii_case("pip") {
                let mut cmd = pip_module_command();
                cmd.arg("pip");
                cmd
            } else {
                pip_command()
            };
            cmd.args(build_uninstall_args(pkg, opts));
            cmd
        };
        let mut cmd = make_cmd();
        let (ok, mut code, mut lines) = run_pip_capture(&mut cmd, out)?;
        if ok {
            return Ok(());
        }
        if is_permission_failure(&lines) && !opts.uninstall_args.iter().any(|arg| arg == "--user") {
            out("pip could not change the system Python; retrying with --user.".to_string());
            let mut args = build_uninstall_args(pkg, opts);
            args.push("--user".to_string());
            let mut cmd = if pkg.id.eq_ignore_ascii_case("pip") {
                let mut cmd = pip_module_command();
                cmd.arg("pip");
                cmd
            } else {
                pip_command()
            };
            cmd.args(args);
            let (retry_ok, retry_code, retry_lines) = run_pip_capture(&mut cmd, out)?;
            if retry_ok {
                return Ok(());
            }
            code = retry_code;
            lines = retry_lines;
        }
        Err(format!("exit code {code:?}: {}", last_line(&lines)))
    }
}

#[cfg(test)]
mod tests {
    use super::{build_install_args, parse_pip_outdated, pip_package_dir};
    use crate::base::model::Package;
    use crate::base::package_options::PackageOptions;

    #[test]
    fn parses_pip_outdated_rows_and_skips_warnings() {
        let text = "WARNING: pip is being invoked by an old script wrapper.\n\
Package   Version   Latest    Type\n\
-------   -------   --------  -----\n\
requests  2.31.0    2.32.3    wheel\n\
old       2.0       1.9       wheel\n\
same      1.0       1.0.0     wheel\n";
        let pkgs = parse_pip_outdated(text);
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].id, "requests");
        assert_eq!(pkgs[0].available, "2.32.3");
    }

    #[test]
    fn install_args_are_noninteractive_and_keep_custom_flags_last() {
        let pkg = Package {
            name: "requests".to_string(),
            id: "requests".to_string(),
            current: "2.31.0".to_string(),
            available: "2.32.3".to_string(),
            source: "pip".to_string(),
            selected: false,
        };
        let opts = PackageOptions {
            install_args: vec!["--user".to_string()],
            ..PackageOptions::default()
        };
        let args = build_install_args(&pkg, &opts, false);
        assert_eq!(args[0], "install");
        assert_eq!(args[1], "requests==2.32.3");
        assert!(args.contains(&"--no-input".to_string()));
        assert!(args.contains(&"--no-color".to_string()));
        assert_eq!(args.last().map(String::as_str), Some("--user"));
    }

    #[test]
    fn parses_pip_package_dir_from_version_output() {
        let text = r"pip 26.2.1 from C:\Users\A\AppData\Local\Programs\Python\Python312\Lib\site-packages\pip (python 3.12)
";
        assert_eq!(
            pip_package_dir(text),
            Some(r"C:\Users\A\AppData\Local\Programs\Python\Python312\Lib\site-packages\pip")
        );
        assert_eq!(pip_package_dir("pip 26.2.1"), None);
    }
}
