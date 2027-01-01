use crate::base::model::Package;
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, listing_output, pin_eq, run_checked,
    run_streaming, validate_cli_value,
};
use crate::sources::versions::is_newer_version;
use std::time::Duration;

pub struct UvTool;

/// True for uv's pinned-tool refusal lines, e.g. `Nothing to upgrade`
/// and the `installed with an exact version pin` hint that follows it.
fn is_pin_notice(line: &str) -> bool {
    line.contains("Nothing to upgrade") || line.contains("exact version pin")
}

/// Spec for the pinned-tool reinstall: the exact new version when known,
/// else `@latest`.
fn upgrade_spec_with(pkg: &Package, opts: &PackageOptions) -> String {
    let version = opts.version.as_deref().unwrap_or(&pkg.available);
    if version.trim().is_empty() {
        format!("{}@latest", pkg.id)
    } else {
        tool_spec_with(pkg, opts)
    }
}

/// Force-install a tool at `spec`, retrying once when the entrypoint
/// copy fails because the existing executable is locked (a running
/// editor/LSP process, or antivirus scanning the fresh binary). The
/// first attempt may already have removed the old install, so the retry
/// is also the recovery path.
fn force_reinstall(id: &str, args: &[String], out: &mut dyn FnMut(String)) -> Result<(), String> {
    for attempt in 0..2 {
        let mut cmd = command("uv");
        cmd.args(args);
        let mut entrypoint_failed = false;
        let result = run_streaming(&mut cmd, &mut |line| {
            if line.contains("Failed to install entrypoint") {
                entrypoint_failed = true;
            }
            out(line);
        });
        match result {
            Ok(status) if status.success() => return Ok(()),
            Ok(status) => {
                if attempt == 0 && entrypoint_failed {
                    out(format!(
                        "Retrying {id} (its executable may have been locked by a running process).",
                    ));
                    std::thread::sleep(Duration::from_millis(750));
                    continue;
                }
                return Err(format!("exit code {:?}", status.code()));
            }
            Err(e) => return Err(e),
        }
    }
    Err("uv tool install failed".to_string())
}

/// Exact install spec: `name==version` when a version is known.
fn tool_spec_with(pkg: &Package, opts: &PackageOptions) -> String {
    let version = opts.version.as_deref().unwrap_or(&pkg.available);
    pin_eq(&pkg.id, version)
}

pub(super) fn build_install_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec![
        "tool".to_string(),
        "install".to_string(),
        "--force".to_string(),
        tool_spec_with(pkg, opts),
    ];
    args.extend(opts.install_args.iter().cloned());
    args
}

pub(super) fn build_force_update_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec![
        "tool".to_string(),
        "install".to_string(),
        "--force".to_string(),
        upgrade_spec_with(pkg, opts),
    ];
    args.extend(opts.update_args.iter().cloned());
    args
}

pub(super) fn build_upgrade_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec!["tool".to_string(), "upgrade".to_string(), pkg.id.clone()];
    args.extend(opts.update_args.iter().cloned());
    args
}

pub(super) fn build_uninstall_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec!["tool".to_string(), "uninstall".to_string(), pkg.id.clone()];
    args.extend(opts.uninstall_args.iter().cloned());
    args
}

/// Parse `uv tool list` output: one `name vVERSION` line per tool,
/// followed by indented `- executable` lines. With `outdated`, lines look
/// like `name vCURRENT [latest: NEW]`.
fn parse_tool_list(text: &str, outdated: bool) -> Vec<Package> {
    let mut outp = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('-') {
            continue;
        }
        let mut cols = line.split_whitespace();
        let (Some(name), Some(version)) = (cols.next(), cols.next()) else {
            continue;
        };
        if name.contains('[') || version.starts_with('[') {
            continue;
        }
        let current = version.trim_start_matches('v').to_string();
        let mut available = String::new();
        if outdated {
            let Some(rest) = line.split("[latest:").nth(1) else {
                continue;
            };
            available = rest
                .trim_end_matches(']')
                .trim()
                .trim_start_matches('v')
                .to_string();
            if available.is_empty() || !is_newer_version(&current, &available) {
                continue;
            }
        }
        outp.push(Package {
            name: name.to_string(),
            id: name.to_string(),
            current,
            available,
            source: "uvtool".to_string(),
            selected: false,
        });
    }
    outp.sort_by_key(|p| p.name.to_lowercase());
    outp
}

fn uv_tool_list(outdated: bool) -> Result<Vec<Package>, String> {
    let mut cmd = command("uv");
    cmd.args(["tool", "list"]);
    if outdated {
        cmd.arg("--outdated");
    }
    let out = listing_output(&mut cmd, LIST_TIMEOUT, &[])?;
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(parse_tool_list(&text, outdated))
}

fn validate_uvtool_package(pkg: &Package, opts: &PackageOptions) -> Result<(), String> {
    validate_cli_value("package id", &pkg.id)?;
    if let Some(version) = opts.version.as_deref() {
        validate_cli_value("version", version)?;
    }
    Ok(())
}

impl PackageManager for UvTool {
    fn name(&self) -> &'static str {
        "uvtool"
    }
    fn is_available(&self) -> bool {
        command("uv")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        uv_tool_list(false)
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        uv_tool_list(true)
    }
    fn clear_cache(&self, _out: &mut dyn FnMut(String)) -> Result<bool, String> {
        // The uv manager's cache row already offers `uv cache clean`,
        // which covers the shared cache uv tool installs use.
        Ok(false)
    }
    fn capabilities(&self) -> Capabilities {
        super::js_capabilities()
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
        validate_uvtool_package(pkg, opts)?;
        if opts.version.is_some() {
            return force_reinstall(&pkg.id, &build_force_update_args(pkg, opts), out);
        }
        let mut cmd = command("uv");
        cmd.args(build_upgrade_args(pkg, opts));
        let mut pinned = false;
        let status = run_streaming(&mut cmd, &mut |line| {
            if is_pin_notice(&line) {
                pinned = true;
            }
            out(line);
        })?;
        if !status.success() {
            return Err(format!("exit code {:?}", status.code()));
        }
        if pinned {
            // uv refuses to upgrade tools installed with an exact pin
            // (how Pergo installs them), exits 0, and changes nothing.
            // Reinstall at the new exact version instead. Extras added
            // with `--with` at install time are not carried over here;
            // unpinned tools keep them via the normal upgrade above.
            out(format!(
                "{} is pinned, reinstalling it at the new version.",
                pkg.id
            ));
            force_reinstall(&pkg.id, &build_force_update_args(pkg, opts), out)
        } else {
            Ok(())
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
        // `--force` (via the helper) also overwrites a same-named
        // entrypoint left by another install source, which plain
        // `uv tool install` refuses to touch.
        validate_uvtool_package(pkg, opts)?;
        force_reinstall(&pkg.id, &build_install_args(pkg, opts), out)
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
        validate_uvtool_package(pkg, opts)?;
        let mut cmd = command("uv");
        cmd.args(build_uninstall_args(pkg, opts));
        run_checked(&mut cmd, out)
    }
}

#[cfg(test)]
mod tests {
    use super::{is_pin_notice, parse_tool_list, tool_spec_with, upgrade_spec_with};
    use crate::base::model::Package;
    use crate::base::package_options::PackageOptions;

    #[test]
    fn parses_uv_tool_list_output() {
        let text = "cgt-calc v0.0.0\n- cgt-calc\nruff v0.15.19\n- ruff\n";
        let pkgs = parse_tool_list(text, false);
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[1].id, "ruff");
        assert_eq!(pkgs[1].current, "0.15.19");
        assert_eq!(pkgs[1].source, "uvtool");
    }

    #[test]
    fn parses_uv_tool_outdated_output() {
        let text =
            "cgt-calc v0.0.0 [latest: 4.1.0]\n- cgt-calc\nruff v0.15.19 [latest: 0.17.8]\n- ruff\n";
        let pkgs = parse_tool_list(text, true);
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[1].current, "0.15.19");
        assert_eq!(pkgs[1].available, "0.17.8");
        let older = "tool v2.0.0 [latest: 1.0.0]\n- tool\nsame v1.0 [latest: 1.0.0]\n- same\n";
        assert!(parse_tool_list(older, true).is_empty());
    }

    #[test]
    fn detects_uv_pin_notices() {
        assert!(is_pin_notice("Nothing to upgrade"));
        assert!(is_pin_notice(
            "hint: `ruff` is pinned to `0.15.19` (installed with an exact version pin); reinstall with `uv tool install ruff@latest` to upgrade to a new version."
        ));
        assert!(!is_pin_notice("Updated ruff v0.15.19 -> v0.17.8"));
    }

    #[test]
    fn upgrade_specs_pin_the_new_version() {
        let pkg = Package {
            name: "ruff".to_string(),
            id: "ruff".to_string(),
            current: "0.15.19".to_string(),
            available: "0.17.8".to_string(),
            source: "uvtool".to_string(),
            selected: false,
        };
        assert_eq!(
            upgrade_spec_with(&pkg, &PackageOptions::default()),
            "ruff==0.17.8"
        );
        let bare = Package {
            available: String::new(),
            ..pkg
        };
        assert_eq!(
            upgrade_spec_with(&bare, &PackageOptions::default()),
            "ruff@latest"
        );
    }

    #[test]
    fn specs_pin_exact_versions() {
        let pkg = Package {
            name: "ruff".to_string(),
            id: "ruff".to_string(),
            current: String::new(),
            available: "0.8.0".to_string(),
            source: "uvtool".to_string(),
            selected: false,
        };
        assert_eq!(
            tool_spec_with(&pkg, &PackageOptions::default()),
            "ruff==0.8.0"
        );
    }
}
