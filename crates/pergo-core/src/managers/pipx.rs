use crate::base::model::Package;
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, listing_output, map_parallel, pin_eq,
    pypi_latest, run_checked, validate_cli_value,
};
use crate::sources::versions::is_newer_version;
use serde_json::Value;

pub struct Pipx;

/// Exact install spec: `name==version` when a version is known.
#[cfg(test)]
fn pipx_spec(pkg: &Package) -> String {
    pin_eq(&pkg.id, &pkg.available)
}

/// Parse `pipx list --json`: a `venvs` map whose entries carry
/// `metadata.main_package` with the package name and installed version.
fn parse_pipx_list(text: &str) -> Vec<Package> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let Some(venvs) = value.get("venvs").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut outp = Vec::new();
    for (venv_name, venv) in venvs {
        let main = venv
            .get("metadata")
            .and_then(|m| m.get("main_package"))
            .cloned()
            .unwrap_or(Value::Null);
        let id = main
            .get("package")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map_or_else(|| venv_name.clone(), str::to_string);
        let version = main
            .get("package_version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        outp.push(Package {
            name: id.clone(),
            id,
            current: version,
            available: String::new(),
            source: "pipx".to_string(),
            selected: false,
        });
    }
    outp.sort_by_key(|p| p.name.to_lowercase());
    outp
}

fn validate_pipx_package(pkg: &Package, opts: &PackageOptions) -> Result<(), String> {
    validate_cli_value("package id", &pkg.id)?;
    if let Some(version) = opts.version.as_deref() {
        validate_cli_value("version", version)?;
    }
    Ok(())
}

impl PackageManager for Pipx {
    fn name(&self) -> &'static str {
        "pipx"
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("pipx");
        cmd.args(["list", "--json"]);
        let out = listing_output(&mut cmd, LIST_TIMEOUT, &[])?;
        let text = String::from_utf8_lossy(&out.stdout);
        if serde_json::from_str::<Value>(&text).is_err() {
            return Err("pipx list returned invalid JSON".to_string());
        }
        Ok(parse_pipx_list(&text))
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let installed = self.list_installed()?;
        let latests = map_parallel(&installed, |pkg| pypi_latest(&pkg.id));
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
    fn clear_cache(&self, _out: &mut dyn FnMut(String)) -> Result<bool, String> {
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
        validate_pipx_package(pkg, opts)?;
        let mut cmd = command("pipx");
        cmd.args(build_install_args(pkg, opts, true));
        run_checked(&mut cmd, out)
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
        validate_pipx_package(pkg, opts)?;
        let mut cmd = command("pipx");
        cmd.args(build_install_args(pkg, opts, false));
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
        validate_pipx_package(pkg, opts)?;
        let mut cmd = command("pipx");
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
    if upgrade && version.trim().is_empty() {
        let mut args = vec!["upgrade".to_string(), pkg.id.clone()];
        args.extend(opts.update_args.iter().cloned());
        return args;
    }
    let spec = pin_eq(&pkg.id, version);
    let extra = if upgrade {
        &opts.update_args
    } else {
        &opts.install_args
    };
    let mut args = vec!["install".to_string(), "--force".to_string(), spec];
    args.extend(extra.iter().cloned());
    args
}

pub(super) fn build_uninstall_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec!["uninstall".to_string(), pkg.id.clone()];
    args.extend(opts.uninstall_args.iter().cloned());
    args
}

#[cfg(test)]
mod tests {
    use super::{parse_pipx_list, pipx_spec};
    use crate::base::model::Package;

    #[test]
    fn parses_pipx_list_json() {
        let text = r#"{"venvs":{"ruff":{"metadata":{"main_package":{"package":"ruff","package_version":"0.8.0"}}},"black":{"metadata":{"main_package":{"package":"black","package_version":"24.10.0"}}}}}"#;
        let pkgs = parse_pipx_list(text);
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].id, "black");
        assert_eq!(pkgs[0].current, "24.10.0");
        assert_eq!(pkgs[1].id, "ruff");
        assert_eq!(pkgs[1].current, "0.8.0");
        assert_eq!(pkgs[1].source, "pipx");
        assert!(parse_pipx_list("not json").is_empty());
    }

    #[test]
    fn specs_pin_exact_versions() {
        let pkg = Package {
            name: "ruff".to_string(),
            id: "ruff".to_string(),
            current: String::new(),
            available: "0.8.0".to_string(),
            source: "pipx".to_string(),
            selected: false,
        };
        assert_eq!(pipx_spec(&pkg), "ruff==0.8.0");
    }
}
