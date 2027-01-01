use crate::base::model::Package;
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, listing_output, map_parallel,
    npm_registry_latest, pin_at, run_checked, validate_cli_value,
};
use crate::sources::versions::is_newer_version;

pub struct Yarn;

/// Major version of the installed yarn, when it answers. Yarn Berry (2+)
/// has no global installs; only Classic (1.x) `yarn global` is managed.
fn yarn_major() -> Option<u32> {
    let out = command("yarn").arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim().split('.').next()?.trim().parse().ok()
}

fn is_classic() -> bool {
    yarn_major() == Some(1)
}

/// Exact install spec: `name@version` when a version is known.
#[cfg(test)]
fn yarn_spec(pkg: &Package) -> String {
    pin_at(&pkg.id, &pkg.available)
}

/// Parse Classic `yarn global list` output: tree lines like
/// `├─ pkg@1.0.0` or `└─ @scope/pkg@2.0.0`.
fn parse_global_list(text: &str) -> Vec<Package> {
    let mut outp = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim().trim_start_matches(['├', '└', '─', '-']).trim();
        let Some(pos) = trimmed.rfind('@') else {
            continue;
        };
        if pos == 0 {
            continue;
        }
        let (name, version) = (&trimmed[..pos], &trimmed[pos + 1..]);
        let version = version.trim();
        if name.is_empty() || name.contains(' ') || version.is_empty() {
            continue;
        }
        outp.push(Package {
            name: name.to_string(),
            id: name.to_string(),
            current: version.to_string(),
            available: String::new(),
            source: "yarn".to_string(),
            selected: false,
        });
    }
    outp.sort_by_key(|p| p.name.to_lowercase());
    outp
}

fn require_classic() -> Result<(), String> {
    if is_classic() {
        Ok(())
    } else {
        Err("Yarn Berry has no global installs to manage".to_string())
    }
}

impl PackageManager for Yarn {
    fn name(&self) -> &'static str {
        "yarn"
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        if !is_classic() {
            return Ok(Vec::new());
        }
        let mut cmd = command("yarn");
        cmd.args(["global", "list"]);
        let out = listing_output(&mut cmd, LIST_TIMEOUT, &[])?;
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(parse_global_list(&text))
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let installed = self.list_installed()?;
        let latests = map_parallel(&installed, |pkg| npm_registry_latest(&pkg.id));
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
        let mut cmd = command("yarn");
        cmd.args(["cache", "clean"]);
        run_checked(&mut cmd, out).map(|()| true)
    }
    fn capabilities(&self) -> Capabilities {
        super::js_capabilities()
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
        require_classic()?;
        validate_cli_value("package id", &pkg.id)?;
        if let Some(version) = opts.version.as_deref() {
            validate_cli_value("version", version)?;
        }
        let mut cmd = command("yarn");
        cmd.args(build_install_args(pkg, opts, false));
        run_checked(&mut cmd, out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        require_classic()?;
        validate_cli_value("package id", &pkg.id)?;
        if let Some(version) = opts.version.as_deref() {
            validate_cli_value("version", version)?;
        }
        let mut cmd = command("yarn");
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
        require_classic()?;
        validate_cli_value("package id", &pkg.id)?;
        let mut cmd = command("yarn");
        cmd.args(build_uninstall_args(pkg, opts));
        run_checked(&mut cmd, out)
    }
}

pub(super) fn build_install_args(
    pkg: &Package,
    opts: &PackageOptions,
    upgrade: bool,
) -> Vec<String> {
    let version = opts.version.as_deref().unwrap_or(&pkg.available);
    let spec = pin_at(&pkg.id, version);
    let extra = if upgrade {
        &opts.update_args
    } else {
        &opts.install_args
    };
    let mut args = vec!["global".to_string(), "add".to_string(), spec];
    args.extend(extra.iter().cloned());
    args
}

pub(super) fn build_uninstall_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec!["global".to_string(), "remove".to_string(), pkg.id.clone()];
    args.extend(opts.uninstall_args.iter().cloned());
    args
}

#[cfg(test)]
mod tests {
    use super::{parse_global_list, yarn_spec};
    use crate::base::model::Package;

    #[test]
    fn parses_yarn_classic_global_list() {
        let text = "yarn global v1.22.22\n├─ pkg@1.0.0\n└─ @scope/tool@2.0.0\nDone in 0.05s.\n";
        let pkgs = parse_global_list(text);
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].id, "@scope/tool");
        assert_eq!(pkgs[0].current, "2.0.0");
        assert_eq!(pkgs[1].id, "pkg");
        assert_eq!(pkgs[1].source, "yarn");
    }

    #[test]
    fn specs_pin_exact_versions() {
        let pkg = Package {
            name: "pkg".to_string(),
            id: "pkg".to_string(),
            current: String::new(),
            available: "1.0.0".to_string(),
            source: "yarn".to_string(),
            selected: false,
        };
        assert_eq!(yarn_spec(&pkg), "pkg@1.0.0");
    }
}
