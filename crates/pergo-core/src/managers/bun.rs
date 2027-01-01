use crate::base::model::Package;
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, PackageManager, command, map_parallel, npm_registry_latest, pin_at, run_checked,
    strip_range,
};
use serde_json::Value;
use std::path::PathBuf;

pub struct Bun;

/// Bun's global install folder: `$BUN_INSTALL/install/global`, or
/// `~/.bun/install/global` when `BUN_INSTALL` is unset.
fn global_dir() -> Option<PathBuf> {
    crate::base::util::env_path("BUN_INSTALL")
        .or_else(|| crate::base::util::env_path("USERPROFILE").map(|p| p.join(".bun")))
        .map(|root| root.join("install").join("global"))
}

/// Parse Bun's global `package.json`: its `dependencies` map names each
/// globally installed package and the version spec it was installed with.
fn parse_global_dependencies(text: &str) -> Vec<Package> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let Some(deps) = value.get("dependencies").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut outp = Vec::new();
    for (name, spec) in deps {
        let Some(spec) = spec.as_str() else { continue };
        outp.push(Package {
            name: name.clone(),
            id: name.clone(),
            current: strip_range(spec),
            available: String::new(),
            source: "bun".to_string(),
            selected: false,
        });
    }
    outp.sort_by_key(|p| p.name.to_lowercase());
    outp
}

/// Exact install spec: `name@version` when a version is known.
#[cfg(test)]
fn bun_spec(pkg: &Package) -> String {
    pin_at(&pkg.id, &pkg.available)
}

impl PackageManager for Bun {
    fn name(&self) -> &'static str {
        "bun"
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let Some(path) = global_dir().map(|dir| dir.join("package.json")) else {
            return Ok(Vec::new());
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return Ok(Vec::new());
        };
        Ok(parse_global_dependencies(&text))
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let installed = self.list_installed()?;
        let latests = map_parallel(&installed, |pkg| npm_registry_latest(&pkg.id));
        let mut outp = Vec::new();
        for (pkg, latest) in installed.into_iter().zip(latests) {
            let Some(latest) = latest else { continue };
            if latest == pkg.current {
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
        let mut cmd = command("bun");
        cmd.args(["pm", "cache", "rm"]);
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
        let mut cmd = command("bun");
        cmd.args(build_install_args(pkg, opts, false));
        run_checked(&mut cmd, out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        let mut cmd = command("bun");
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
        let mut cmd = command("bun");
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
    let mut args = vec!["add".to_string(), "-g".to_string(), spec];
    args.extend(extra.iter().cloned());
    args
}

pub(super) fn build_uninstall_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec!["remove".to_string(), "-g".to_string(), pkg.id.clone()];
    args.extend(opts.uninstall_args.iter().cloned());
    args
}

#[cfg(test)]
mod tests {
    use super::{bun_spec, parse_global_dependencies};
    use crate::base::model::Package;

    #[test]
    fn parses_bun_global_package_json() {
        let text = r#"{"dependencies":{"pkg":"1.0.0","@scope/tool":"^2.0.0"}}"#;
        let pkgs = parse_global_dependencies(text);
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].id, "@scope/tool");
        assert_eq!(pkgs[0].current, "2.0.0");
        assert_eq!(pkgs[1].id, "pkg");
        assert_eq!(pkgs[1].source, "bun");
        assert!(parse_global_dependencies("{}").is_empty());
    }

    #[test]
    fn specs_pin_exact_versions() {
        let pkg = Package {
            name: "pkg".to_string(),
            id: "pkg".to_string(),
            current: String::new(),
            available: "1.0.0".to_string(),
            source: "bun".to_string(),
            selected: false,
        };
        assert_eq!(bun_spec(&pkg), "pkg@1.0.0");
    }
}
