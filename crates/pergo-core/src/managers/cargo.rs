use crate::base::model::Package;
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, curl_json, listing_output, map_parallel,
    pin_at, run_checked, validate_cli_value,
};
use crate::sources::versions::is_newer_version;

pub struct Cargo;

/// Exact install spec: `name@version` when a version is known, else the
/// bare name. Cargo writes no ranges into anything here.
#[cfg(test)]
fn cargo_spec(pkg: &Package) -> String {
    cargo_spec_with(pkg, &PackageOptions::default())
}

fn cargo_spec_with(pkg: &Package, opts: &PackageOptions) -> String {
    let version = opts.version.as_deref().unwrap_or(&pkg.available);
    pin_at(&pkg.id, version)
}

pub(super) fn build_install_args(
    pkg: &Package,
    opts: &PackageOptions,
    upgrade: bool,
) -> Vec<String> {
    let spec = cargo_spec_with(pkg, opts);
    let extra = if upgrade {
        &opts.update_args
    } else {
        &opts.install_args
    };
    let mut args = vec!["install".to_string(), "--force".to_string()];
    if let Some(location) = opts.location.as_deref() {
        args.push("--root".to_string());
        args.push(location.to_string());
    }
    args.push(spec);
    args.extend(extra.iter().cloned());
    args
}

pub(super) fn build_uninstall_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec!["uninstall".to_string()];
    if let Some(location) = opts.location.as_deref() {
        args.push("--root".to_string());
        args.push(location.to_string());
    }
    args.push(pkg.id.clone());
    args.extend(opts.uninstall_args.iter().cloned());
    args
}

/// Parse `cargo install --list` output. Each installed crate has a header
/// line `name vVERSION:` followed by indented binary names. Git and path
/// installs add a `(source)` suffix; they cannot be updated from crates.io,
/// so only registry installs (no suffix) are returned.
fn parse_install_list(text: &str) -> Vec<Package> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with(|c: char| c.is_whitespace()) {
            continue;
        }
        let Some(header) = line.trim_end().strip_suffix(':') else {
            continue;
        };
        let mut cols = header.split_whitespace();
        let (Some(name), Some(version)) = (cols.next(), cols.next()) else {
            continue;
        };
        // A third token is a git/path source; crates.io installs have none.
        if cols.next().is_some() {
            continue;
        }
        let version = version.trim_start_matches('v');
        if name.is_empty() || version.is_empty() {
            continue;
        }
        out.push(Package {
            name: name.to_string(),
            id: name.to_string(),
            current: version.to_string(),
            available: String::new(),
            source: "cargo".to_string(),
            selected: false,
        });
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

/// Latest stable version of a crate from the crates.io API.
fn crates_io_latest(name: &str) -> Option<String> {
    let url = format!(
        "https://crates.io/api/v1/crates/{}",
        name.to_ascii_lowercase()
    );
    let crate_obj = curl_json(&url)?.get("crate")?.clone();
    crate_obj
        .get("max_stable_version")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            crate_obj
                .get("max_version")
                .and_then(serde_json::Value::as_str)
        })
        .map(str::to_string)
}

fn validate_cargo_package(pkg: &Package, opts: &PackageOptions) -> Result<(), String> {
    validate_cli_value("package id", &pkg.id)?;
    if let Some(version) = opts.version.as_deref() {
        validate_cli_value("version", version)?;
    }
    if let Some(location) = opts.location.as_deref() {
        validate_cli_value("location", location)?;
    }
    Ok(())
}

impl PackageManager for Cargo {
    fn name(&self) -> &'static str {
        "cargo"
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("cargo");
        cmd.args(["install", "--list"]);
        let out = listing_output(&mut cmd, LIST_TIMEOUT, &[])?;
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(parse_install_list(&text))
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let installed = self.list_installed()?;
        let latests = map_parallel(&installed, |pkg| crates_io_latest(&pkg.id));
        let mut outp = Vec::new();
        for (pkg, latest) in installed.into_iter().zip(latests) {
            let Some(latest) = latest else { continue };
            if !is_newer_version(&pkg.current, &latest) {
                continue;
            }
            outp.push(Package {
                available: latest,
                ..pkg
            });
        }
        Ok(outp)
    }
    fn clear_cache(&self, out: &mut dyn FnMut(String)) -> Result<bool, String> {
        super::cargo_cache::clear(out)
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            location: true,
            version_on_install: true,
            version_on_update: true,
            custom_install_args: true,
            custom_update_args: true,
            custom_uninstall_args: true,
            ..Capabilities::default()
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
        // `--force` overwrites a manually installed copy of the binary,
        // matching what picking it in Install search asks for.
        validate_cargo_package(pkg, opts)?;
        let mut cmd = command("cargo");
        cmd.args(build_install_args(pkg, opts, false));
        run_checked(&mut cmd, out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        validate_cargo_package(pkg, opts)?;
        let mut cmd = command("cargo");
        cmd.args(build_install_args(pkg, opts, true));
        run_checked(&mut cmd, out)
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
        validate_cargo_package(pkg, opts)?;
        let mut cmd = command("cargo");
        cmd.args(build_uninstall_args(pkg, opts));
        run_checked(&mut cmd, out)
    }
}

#[cfg(test)]
mod tests {
    use super::{cargo_spec, parse_install_list};
    use crate::base::model::Package;

    #[test]
    fn parses_cargo_install_list() {
        let text = "cargo-audit v0.23.0:\n    cargo-audit.exe\nripgrep v14.1.0:\n    rg.exe\n";
        let pkgs = parse_install_list(text);
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].id, "cargo-audit");
        assert_eq!(pkgs[0].current, "0.23.0");
        assert_eq!(pkgs[1].id, "ripgrep");
        assert_eq!(pkgs[1].current, "14.1.0");
        assert_eq!(pkgs[1].source, "cargo");
    }

    #[test]
    fn skips_git_and_path_installs() {
        let text = "ripgrep v14.1.0:\n    rg.exe\nlocal-tool v0.1.0 (C:\\src\\local-tool):\n    local-tool.exe\ngit-tool v0.2.0 (https://github.com/example/git-tool#abc123):\n    git-tool.exe\n";
        let pkgs = parse_install_list(text);
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].id, "ripgrep");
    }

    #[test]
    fn specs_pin_exact_versions() {
        let pkg = Package {
            name: "ripgrep".to_string(),
            id: "ripgrep".to_string(),
            current: "14.0.0".to_string(),
            available: "14.1.0".to_string(),
            source: "cargo".to_string(),
            selected: false,
        };
        assert_eq!(cargo_spec(&pkg), "ripgrep@14.1.0");
        let bare = Package {
            available: String::new(),
            ..pkg
        };
        assert_eq!(cargo_spec(&bare), "ripgrep");
    }
}
