use crate::base::model::{InstalledItem, Package};
use crate::managers::{PackageManager, command, json_slice, metadata, run_streaming};
use serde::Deserialize;

#[derive(Deserialize)]
struct UvPkg {
    name: String,
    version: String,
    latest_version: Option<String>,
}

pub struct Uv;

/// Id used for uv itself in the updates list.
const SELF_ID: &str = "uv-self";

/// Read the versions from `uv self update --dry-run` output, for example
/// `Would update uv from v0.14.0 to v0.15.0`.
fn parse_self_update(text: &str) -> Option<(String, String)> {
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("Would update uv from ") else {
            continue;
        };
        let (current, available) = rest.split_once(" to ")?;
        let current = current.trim().trim_start_matches('v').to_string();
        let available = available.trim().trim_start_matches('v').to_string();
        if !current.is_empty() && !available.is_empty() && current != available {
            return Some((current, available));
        }
    }
    None
}

/// The uv executable itself, when `uv self update` finds a newer version.
fn self_update() -> Option<Package> {
    let out = command("uv")
        .args(["self", "update", "--dry-run"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push('\n');
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    let (current, available) = parse_self_update(&text)?;
    Some(Package {
        name: "uv".to_string(),
        id: SELF_ID.to_string(),
        current,
        available,
        source: "uv".to_string(),
        selected: false,
    })
}

impl PackageManager for Uv {
    fn name(&self) -> &'static str {
        "uv"
    }
    fn is_available(&self) -> bool {
        command("uv")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let out = command("uv")
            .args(["pip", "list", "--outdated", "--format", "json"])
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        // strip leading "Using Python..." line if present
        let json_part = text
            .lines()
            .find(|l| l.trim_start().starts_with('['))
            .unwrap_or(&text);
        let pkgs: Vec<UvPkg> = serde_json::from_str(json_part).map_err(|e| e.to_string())?;
        let mut outp = Vec::new();
        if let Some(pkg) = self_update() {
            outp.push(pkg);
        }
        for p in pkgs {
            let avail = p.latest_version.unwrap_or_default();
            if avail.is_empty() {
                continue;
            }
            outp.push(Package {
                name: p.name.clone(),
                id: p.name,
                current: p.version,
                available: avail,
                source: "uv".to_string(),
                selected: false,
            });
        }
        Ok(outp)
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let out = command("uv")
            .args(["pip", "list", "--format", "json"])
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let json = json_slice(&text, '[', ']');
        let pkgs: Vec<UvPkg> = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut outp: Vec<Package> = pkgs
            .into_iter()
            .map(|p| Package {
                name: p.name.clone(),
                id: p.name,
                current: p.version,
                available: String::new(),
                source: "uv".to_string(),
                selected: false,
            })
            .collect();
        outp.sort_by_key(|a| a.name.to_lowercase());
        Ok(outp)
    }
    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        let pkgs = self.list_installed()?;
        let site_dirs = metadata::python_site_dirs(None);
        let index = metadata::python_index(&site_dirs);
        Ok(pkgs
            .into_iter()
            .map(|p| {
                let mut item = metadata::base_item(&p, "uv", format!("uv pip uninstall {}", p.id));
                metadata::apply_python_meta(&mut item, &index);
                item
            })
            .collect())
    }
    fn clear_cache(&self, out: &mut dyn FnMut(String)) -> Result<bool, String> {
        let mut cmd = command("uv");
        cmd.args(["cache", "clean"]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(true)
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let mut cmd = command("uv");
        if pkg.id == SELF_ID {
            cmd.args(["self", "update"]);
        } else {
            let spec = format!("{}=={}", pkg.id, pkg.available);
            cmd.args(["pip", "install", "--upgrade", &spec]);
        }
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
            format!("{}=={}", pkg.id, pkg.available.trim())
        };
        let mut cmd = command("uv");
        cmd.args(["pip", "install", &spec]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        if pkg.id == SELF_ID {
            return Err("uv cannot uninstall itself".to_string());
        }
        let mut cmd = command("uv");
        cmd.args(["pip", "uninstall", &pkg.id]);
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
    use super::parse_self_update;

    #[test]
    fn parses_uv_self_update_output() {
        assert_eq!(
            parse_self_update(
                "info: Checking for updates...\nWould update uv from v0.14.0 to v0.15.0\n"
            ),
            Some(("0.14.0".to_string(), "0.15.0".to_string()))
        );
        assert_eq!(
            parse_self_update(
                "info: Checking for updates...\nsuccess: You're already on version v0.14.0 of uv (the latest version).\n"
            ),
            None
        );
    }
}
