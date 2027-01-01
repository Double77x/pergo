use crate::base::model::{InstalledItem, Package};
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, column_rows, command, json_slice, metadata,
    output_with_timeout, pin_at, run_checked,
};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct NpmList {
    #[serde(default)]
    dependencies: BTreeMap<String, NpmDep>,
}

#[derive(Deserialize)]
struct NpmDep {
    version: Option<String>,
}

pub struct Npm;

impl PackageManager for Npm {
    fn name(&self) -> &'static str {
        "npm"
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("npm");
        cmd.args(["outdated", "-g"]);
        let out = output_with_timeout(&mut cmd, LIST_TIMEOUT)?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let mut outp = Vec::new();
        for cols in column_rows(&text, 1) {
            if cols.len() >= 4 {
                outp.push(Package {
                    name: cols[0].to_string(),
                    id: cols[0].to_string(),
                    current: cols[1].to_string(),
                    available: cols[3].to_string(),
                    source: "npm".to_string(),
                    selected: false,
                });
            }
        }
        Ok(outp)
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("npm");
        cmd.args(["list", "-g", "--depth=0", "--json"]);
        let out = output_with_timeout(&mut cmd, LIST_TIMEOUT)?;
        let text = String::from_utf8_lossy(&out.stdout);
        let json = json_slice(&text, '{', '}');
        let list: NpmList = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut outp = Vec::new();
        for (name, dep) in list.dependencies {
            let Some(version) = dep.version else { continue };
            outp.push(Package {
                name: name.clone(),
                id: name,
                current: version,
                available: String::new(),
                source: "npm".to_string(),
                selected: false,
            });
        }
        Ok(outp)
    }
    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        let pkgs = self.list_installed()?;
        let root = metadata::node_global_root("npm");
        Ok(pkgs
            .into_iter()
            .map(|p| {
                let mut item = metadata::base_item(&p, "npm", format!("npm uninstall -g {}", p.id));
                if let Some(dir) = root.as_ref().map(|root| root.join(&p.id)) {
                    metadata::enrich_node(&mut item, &dir);
                }
                item
            })
            .collect())
    }
    fn clear_cache(&self, out: &mut dyn FnMut(String)) -> Result<bool, String> {
        let mut cmd = command("npm");
        cmd.args(["cache", "clean", "--force"]);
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
        let mut cmd = command("npm");
        cmd.args(build_install_args(pkg, opts, false));
        run_checked(&mut cmd, out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        let mut cmd = command("npm");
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
        let mut cmd = command("npm");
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
    let mut args = vec!["install".to_string(), "-g".to_string(), spec];
    args.extend(extra.iter().cloned());
    args
}

pub(super) fn build_uninstall_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec!["uninstall".to_string(), "-g".to_string(), pkg.id.clone()];
    args.extend(opts.uninstall_args.iter().cloned());
    args
}
