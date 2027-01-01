use crate::base::model::{InstalledItem, Package};
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, listing_output, metadata, run_checked,
    run_streaming, validate_cli_value,
};
use crate::sources::versions::compare_versions;
use std::cmp::Ordering;

pub struct Choco;

/// `choco <verb> <id> -y --no-progress` for the install, upgrade, and
/// uninstall paths. An explicit version on an upgrade also allows going to an
/// older release, because the user chose that version.
pub(super) fn build_args(verb: &str, pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec![verb.to_string(), pkg.id.clone()];
    if let Some(version) = opts.version.as_deref() {
        args.push(format!("--version={version}"));
        if verb == "upgrade" {
            args.push("--allow-downgrade".to_string());
        }
    }
    args.push("-y".to_string());
    args.push("--no-progress".to_string());
    let extra = match verb {
        "upgrade" => &opts.update_args,
        "uninstall" => &opts.uninstall_args,
        _ => &opts.install_args,
    };
    args.extend(extra.iter().cloned());
    args
}

/// Chocolatey exit codes that mean a restart is required to finish.
fn is_restart_code(code: Option<i32>) -> bool {
    matches!(code, Some(3010 | 1641))
}

/// Chocolatey exit codes that still mean the operation completed. `1614` is
/// "already installed" and `1605` is "product not installed" on uninstall.
fn is_success_code(code: Option<i32>) -> bool {
    matches!(code, Some(1614 | 1605))
}

/// Detect a Chocolatey upgrade that exited 0 without changing the package.
/// Success is valid only when the installed version is already at or above the
/// requested target.
fn no_op_upgrade_message(pkg: &Package, opts: &PackageOptions, lines: &[String]) -> Option<String> {
    let text = lines.join("\n").to_ascii_lowercase();
    let no_upgrade = text.contains("upgraded 0/")
        || text.contains("upgraded 0 ")
        || text.contains("no packages were upgraded")
        || text.contains("is the latest version available");
    if !no_upgrade {
        return None;
    }
    let target = opts.version.as_deref().unwrap_or(&pkg.available).trim();
    let current = pkg.current.trim();
    if target.is_empty() || current.is_empty() {
        return None;
    }
    if compare_versions(current, target) != Ordering::Less {
        return None;
    }
    Some(format!(
        "Chocolatey did not upgrade {}: the installed version is {current}, and the requested version is {target}.",
        pkg.id
    ))
}

fn run_verb(
    verb: &str,
    pkg: &Package,
    opts: &PackageOptions,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    validate_cli_value("package id", &pkg.id)?;
    if let Some(version) = opts.version.as_deref() {
        validate_cli_value("version", version)?;
    }
    let mut cmd = command("choco");
    cmd.args(build_args(verb, pkg, opts));
    let mut lines = Vec::new();
    let status = {
        let mut log = |line: String| {
            lines.push(line.clone());
            out(line);
        };
        run_streaming(&mut cmd, &mut log)?
    };
    let code = status.code();
    if is_restart_code(code) {
        return Err(format!(
            "A restart is required to finish this Chocolatey operation (exit code {code:?})."
        ));
    }
    if !status.success() && !is_success_code(code) {
        let detail = lines
            .iter()
            .rev()
            .map(|line| line.trim())
            .find(|line| !line.is_empty());
        return Err(match detail {
            Some(detail) => format!("exit code {code:?}: {detail}"),
            None => format!("exit code {code:?}"),
        });
    }
    if verb == "upgrade"
        && let Some(message) = no_op_upgrade_message(pkg, opts, &lines)
    {
        return Err(message);
    }
    Ok(())
}

impl PackageManager for Choco {
    fn name(&self) -> &'static str {
        "choco"
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("choco");
        cmd.args(["outdated", "--limit-output", "--no-progress"]);
        let out = listing_output(&mut cmd, LIST_TIMEOUT, &[2])?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        Ok(parse(&text))
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("choco");
        cmd.args(["list", "--limit-output", "--no-progress"]);
        let out = listing_output(&mut cmd, LIST_TIMEOUT, &[2])?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        Ok(parse_installed(&text))
    }
    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        let pkgs = self.list_installed()?;
        let lib = metadata::choco_lib_dir();
        Ok(pkgs
            .into_iter()
            .map(|p| {
                let mut item =
                    metadata::base_item(&p, "Chocolatey", format!("choco uninstall {} -y", p.id));
                metadata::enrich_choco(&mut item, &lib);
                item
            })
            .collect())
    }
    fn clear_cache(&self, out: &mut dyn FnMut(String)) -> Result<bool, String> {
        let mut cmd = command("choco");
        cmd.args(["cache", "remove", "-y"]);
        run_checked(&mut cmd, out).map(|()| true)
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            version_on_install: true,
            version_on_update: true,
            custom_install_args: true,
            custom_update_args: true,
            custom_uninstall_args: true,
            ..Capabilities::default()
        }
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        run_verb("upgrade", pkg, &PackageOptions::default(), out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        run_verb("upgrade", pkg, opts, out)
    }
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        run_verb("install", pkg, &PackageOptions::default(), out)
    }
    fn install_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        run_verb("install", pkg, opts, out)
    }
    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        run_verb("uninstall", pkg, &PackageOptions::default(), out)
    }
    fn uninstall_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        run_verb("uninstall", pkg, opts, out)
    }
}

fn parse(text: &str) -> Vec<Package> {
    let mut out = Vec::new();
    for l in text.lines() {
        let t = l.trim();
        if t.is_empty() {
            continue;
        }
        if t.contains('|') {
            let parts: Vec<&str> = t.split('|').collect();
            if parts.len() >= 3 {
                let name = parts[0].trim();
                let current = parts[1].trim();
                let available = parts[2].trim();
                if name.is_empty() || current.is_empty() || available.is_empty() {
                    continue;
                }
                if is_outdated_header(current, available) {
                    continue;
                }
                // The fourth column is `Pinned`. Pinned packages cannot be
                // upgraded by Chocolatey, so they are not offered as updates.
                if parts
                    .get(3)
                    .is_some_and(|pinned| pinned.trim().eq_ignore_ascii_case("true"))
                {
                    continue;
                }
                if compare_versions(current, available) != Ordering::Less {
                    continue;
                }
                out.push(Package {
                    name: name.to_string(),
                    id: name.to_string(),
                    current: current.to_string(),
                    available: available.to_string(),
                    source: "choco".to_string(),
                    selected: false,
                });
            }
        }
    }
    out
}

/// True when the row is the `choco outdated` column header. Chocolatey 2.8
/// prints `Output is Id | Version | Available Version | Pinned`; older
/// versions print `Output is package name | current version | available
/// version | pinned?`. The first column label changes, so match the version
/// columns.
fn is_outdated_header(current: &str, available: &str) -> bool {
    available.eq_ignore_ascii_case("available version")
        && (current.eq_ignore_ascii_case("version")
            || current.eq_ignore_ascii_case("current version"))
}

/// Parse `choco list --limit-output`: one `name|version` pair per line.
fn parse_installed(text: &str) -> Vec<Package> {
    let mut out = Vec::new();
    for l in text.lines() {
        let t = l.trim();
        if t.is_empty() {
            continue;
        }
        let Some((name, version)) = t.split_once('|') else {
            continue;
        };
        let name = name.trim();
        let version = version.trim();
        if name.is_empty() || version.is_empty() {
            continue;
        }
        out.push(Package {
            name: name.to_string(),
            id: name.to_string(),
            current: version.to_string(),
            available: String::new(),
            source: "choco".to_string(),
            selected: false,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{no_op_upgrade_message, parse};
    use crate::base::model::Package;
    use crate::base::package_options::PackageOptions;

    #[test]
    fn skips_pinned_and_non_newer_outdated_rows() {
        let text = "Output is Id | Version | Available Version | Pinned\r\n\
7zip|23.01|24.09|false\r\n\
vlc|3.0.20|3.0.21|true\r\n\
old|2.0|1.0|false\r\n\
pin-older|1.0|1.0|true\r\n\
Chocolatey has determined 4 package(s) are outdated.\r\n";
        let pkgs = parse(text);
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].id, "7zip");
    }

    #[test]
    fn detects_noop_upgrade_only_when_target_was_not_reached() {
        let pkg = Package {
            name: "vlc".to_string(),
            id: "vlc".to_string(),
            current: "3.0.20".to_string(),
            available: "3.0.21".to_string(),
            source: "choco".to_string(),
            selected: false,
        };
        let lines = vec!["Chocolatey upgraded 0/1 packages.".to_string()];
        assert!(no_op_upgrade_message(&pkg, &PackageOptions::default(), &lines).is_some());
        let already = Package {
            current: "3.0.21".to_string(),
            ..pkg.clone()
        };
        assert!(no_op_upgrade_message(&already, &PackageOptions::default(), &lines).is_none());
        let real = vec!["Chocolatey upgraded 1/1 packages.".to_string()];
        assert!(no_op_upgrade_message(&pkg, &PackageOptions::default(), &real).is_none());
    }

    #[test]
    fn parses_outdated_rows_and_skips_choco_2_header() {
        let text = "Chocolatey v2.8.0\r\nOutdated Packages\r\n Output is Id | Version | Available Version | Pinned\r\n\r\n7zip|23.01|24.09|false\r\nvlc|3.0.20|3.0.21|false\r\n\r\nChocolatey has determined 2 package(s) are outdated.\r\n";
        let pkgs = parse(text);
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].id, "7zip");
        assert_eq!(pkgs[0].current, "23.01");
        assert_eq!(pkgs[0].available, "24.09");
        assert_eq!(pkgs[1].id, "vlc");
    }

    #[test]
    fn skips_outdated_header_when_no_packages_are_outdated() {
        let text = "Chocolatey v2.8.0\r\nOutdated Packages\r\n Output is Id | Version | Available Version | Pinned\r\n\r\n\r\nChocolatey has determined 0 package(s) are outdated.\r\n";
        assert!(parse(text).is_empty());
    }

    #[test]
    fn skips_older_outdated_header() {
        let text = "Outdated Packages\r\n Output is package name | current version | available version | pinned?\r\n\r\nputty|0.68|0.68.0.20170412|false\r\n";
        let pkgs = parse(text);
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].id, "putty");
    }
}
