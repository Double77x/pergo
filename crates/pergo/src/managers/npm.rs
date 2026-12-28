use crate::base::model::{InstalledItem, Package};
use crate::managers::{PackageManager, command, json_slice, metadata, run_streaming};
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
    fn is_available(&self) -> bool {
        command("npm")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let out = command("npm")
            .args(["outdated", "-g"])
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let mut outp = Vec::new();
        for l in text.lines().skip(1) {
            let cols: Vec<&str> = l.split_whitespace().collect();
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
        let out = command("npm")
            .args(["list", "-g", "--depth=0", "--json"])
            .output()
            .map_err(|e| e.to_string())?;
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
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(true)
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let spec = format!("{}@{}", pkg.id, pkg.available);
        let mut cmd = command("npm");
        cmd.args(["install", "-g", &spec]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let spec = if pkg.available.trim().is_empty() {
            pkg.id.clone()
        } else {
            format!("{}@{}", pkg.id, pkg.available.trim())
        };
        let mut cmd = command("npm");
        cmd.args(["install", "-g", &spec]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let mut cmd = command("npm");
        cmd.args(["uninstall", "-g", &pkg.id]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
}
