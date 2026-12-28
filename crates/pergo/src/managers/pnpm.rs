use crate::base::model::{InstalledItem, Package};
use crate::managers::{PackageManager, command, json_slice, metadata, run_streaming};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Deserialize)]
struct PnpmItem {
    #[serde(default)]
    dependencies: BTreeMap<String, PnpmDep>,
}

#[derive(Deserialize)]
struct PnpmDep {
    version: Option<String>,
    #[serde(default)]
    path: Option<String>,
}

fn installed_pairs(text: &str) -> Result<Vec<(Package, Option<String>)>, String> {
    let json = json_slice(text, '[', ']');
    let items: Vec<PnpmItem> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut deps: BTreeMap<String, (String, Option<String>)> = BTreeMap::new();
    for item in items {
        for (name, dep) in item.dependencies {
            if let Some(version) = dep.version {
                deps.entry(name).or_insert((version, dep.path));
            }
        }
    }
    Ok(deps
        .into_iter()
        .map(|(name, (version, path))| {
            (
                Package {
                    name: name.clone(),
                    id: name,
                    current: version,
                    available: String::new(),
                    source: "pnpm".to_string(),
                    selected: false,
                },
                path,
            )
        })
        .collect())
}

pub struct Pnpm;

/// Arguments for `pnpm cache delete`. With no package names it deletes every
/// registry metadata cache file. `-y` answers any confirmation prompt so the
/// command always finishes in a GUI job.
const CLEAR_CACHE_ARGS: [&str; 3] = ["cache", "delete", "-y"];

/// True when the package is pnpm itself. pnpm refuses `pnpm add -g pnpm`
/// (`ERR_PNPM_GLOBAL_PNPM_INSTALL`) and needs `pnpm self-update` instead.
fn is_self(pkg: &Package) -> bool {
    pkg.id.eq_ignore_ascii_case("pnpm")
}

/// Update pnpm itself with `pnpm self-update [version]`.
fn self_update(version: &str, out: &mut dyn FnMut(String)) -> Result<(), String> {
    let mut cmd = command("pnpm");
    cmd.arg("self-update");
    let version = version.trim();
    if !version.is_empty() {
        cmd.arg(version);
    }
    let status = run_streaming(&mut cmd, out)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("exit code {:?}", status.code()))
    }
}

impl PackageManager for Pnpm {
    fn name(&self) -> &'static str {
        "pnpm"
    }
    fn is_available(&self) -> bool {
        command("pnpm")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let out = command("pnpm")
            .args(["outdated", "-g"])
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let mut outp = Vec::new();
        for l in text.lines() {
            if !l.contains('│') {
                continue;
            }
            let parts: Vec<&str> = l.split('│').collect();
            // filter empties
            let cols: Vec<String> = parts
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if cols.len() < 3 {
                continue;
            }
            if cols[0].eq_ignore_ascii_case("Package") {
                continue;
            }
            if cols[0].starts_with('┌') || cols[0].starts_with('├') || cols[0].starts_with('└')
            {
                continue;
            }
            let name = cols[0].clone();
            let current = cols[1].clone();
            let latest = cols[2].clone();
            if name.is_empty() {
                continue;
            }
            outp.push(Package {
                name: name.clone(),
                id: name,
                current,
                available: latest,
                source: "pnpm".to_string(),
                selected: false,
            });
        }
        Ok(outp)
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let out = command("pnpm")
            .args(["list", "-g", "--depth=0", "--json"])
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(installed_pairs(&text)?
            .into_iter()
            .map(|(p, _)| p)
            .collect())
    }
    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        let out = command("pnpm")
            .args(["list", "-g", "--depth=0", "--json"])
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let pairs = installed_pairs(&text)?;
        let root = pairs
            .iter()
            .any(|(_, path)| path.is_none())
            .then(|| metadata::node_global_root("pnpm"))
            .flatten();
        Ok(pairs
            .into_iter()
            .map(|(p, path)| {
                let mut item = metadata::base_item(&p, "pnpm", format!("pnpm remove -g {}", p.id));
                let dir = path
                    .map(PathBuf::from)
                    .filter(|dir| dir.is_dir())
                    .or_else(|| root.as_ref().map(|root| root.join(&p.id)));
                if let Some(dir) = dir {
                    metadata::enrich_node(&mut item, &dir);
                }
                item
            })
            .collect())
    }
    fn clear_cache(&self, out: &mut dyn FnMut(String)) -> Result<bool, String> {
        let mut cmd = command("pnpm");
        cmd.args(CLEAR_CACHE_ARGS);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(true)
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        if is_self(pkg) {
            return self_update(&pkg.available, out);
        }
        let spec = format!("{}@{}", pkg.id, pkg.available);
        let mut cmd = command("pnpm");
        cmd.args(["add", "-g", &spec]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        if is_self(pkg) {
            return self_update(&pkg.available, out);
        }
        let spec = if pkg.available.trim().is_empty() {
            pkg.id.clone()
        } else {
            format!("{}@{}", pkg.id, pkg.available.trim())
        };
        let mut cmd = command("pnpm");
        cmd.args(["add", "-g", &spec]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        if is_self(pkg) {
            return Err("pnpm cannot uninstall itself".to_string());
        }
        let mut cmd = command("pnpm");
        cmd.args(["remove", "-g", &pkg.id]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CLEAR_CACHE_ARGS, is_self};
    use crate::base::model::Package;

    #[test]
    fn clear_cache_deletes_metadata_cache_without_prompts() {
        assert_eq!(CLEAR_CACHE_ARGS, ["cache", "delete", "-y"]);
    }

    #[test]
    fn detects_pnpm_itself() {
        let mut pkg = Package {
            name: "pnpm".to_string(),
            id: "pnpm".to_string(),
            current: "11.0.0".to_string(),
            available: "12.0.0".to_string(),
            source: "pnpm".to_string(),
            selected: false,
        };
        assert!(is_self(&pkg));
        pkg.id = "PNPM".to_string();
        assert!(is_self(&pkg));
        pkg.id = "typescript".to_string();
        assert!(!is_self(&pkg));
    }
}
