use crate::base::model::{InstalledItem, Package};
use crate::managers::{PackageManager, command, json_slice, metadata, run_streaming};
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct PipPkg {
    name: String,
    version: String,
}

/// Directory of the pip package from `pip --version` output, for example
/// `pip 26.2.1 from C:\...\Python312\Lib\site-packages\pip (python 3.12)`.
fn pip_package_dir(text: &str) -> Option<&str> {
    let after_from = text.split(" from ").nth(1)?;
    let dir = after_from.split(" (").next()?.trim();
    if dir.is_empty() { None } else { Some(dir) }
}

/// Python executable that owns the `pip` found on PATH.
/// Needed to update or remove pip itself: the pip launcher refuses those commands.
fn python_for_pip() -> Option<PathBuf> {
    let out = command("pip").arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut dir = Path::new(pip_package_dir(&text)?).parent()?.to_path_buf();
    loop {
        let python = dir.join("python.exe");
        if python.is_file() {
            return Some(python);
        }
        if !dir.pop() {
            return None;
        }
    }
}

/// Start of a `python -m pip` command. Use it instead of the pip launcher to
/// change pip itself.
fn pip_module_command() -> std::process::Command {
    let mut cmd = match python_for_pip() {
        Some(python) => command(&python.to_string_lossy()),
        None => command("python"),
    };
    cmd.arg("-m");
    cmd
}

pub struct Pip;

impl PackageManager for Pip {
    fn name(&self) -> &'static str {
        "pip"
    }
    fn is_available(&self) -> bool {
        command("pip")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let out = command("pip")
            .args(["list", "--outdated"])
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let mut outp = Vec::new();
        for l in text.lines().skip(2) {
            let cols: Vec<&str> = l.split_whitespace().collect();
            if cols.len() >= 3 {
                outp.push(Package {
                    name: cols[0].to_string(),
                    id: cols[0].to_string(),
                    current: cols[1].to_string(),
                    available: cols[2].to_string(),
                    source: "pip".to_string(),
                    selected: false,
                });
            }
        }
        Ok(outp)
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let out = command("pip")
            .args(["list", "--format=json"])
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let json = json_slice(&text, '[', ']');
        let pkgs: Vec<PipPkg> = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut outp: Vec<Package> = pkgs
            .into_iter()
            .map(|p| Package {
                name: p.name.clone(),
                id: p.name,
                current: p.version,
                available: String::new(),
                source: "pip".to_string(),
                selected: false,
            })
            .collect();
        outp.sort_by_key(|a| a.name.to_lowercase());
        Ok(outp)
    }
    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        let pkgs = self.list_installed()?;
        let site = command("pip")
            .arg("--version")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .and_then(|text| {
                pip_package_dir(&text)
                    .and_then(|dir| Path::new(dir).parent().map(Path::to_path_buf))
            });
        let site_dirs = metadata::python_site_dirs(site);
        let index = metadata::python_index(&site_dirs);
        Ok(pkgs
            .into_iter()
            .map(|p| {
                let mut item = metadata::base_item(&p, "pip", format!("pip uninstall -y {}", p.id));
                metadata::apply_python_meta(&mut item, &index);
                item
            })
            .collect())
    }
    fn clear_cache(&self, out: &mut dyn FnMut(String)) -> Result<bool, String> {
        let mut cmd = command("pip");
        cmd.args(["cache", "purge"]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(true)
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let spec = format!("{}=={}", pkg.id, pkg.available);
        let mut cmd = if pkg.id.eq_ignore_ascii_case("pip") {
            let mut cmd = pip_module_command();
            cmd.args(["pip", "install", "--upgrade", &spec]);
            cmd
        } else {
            let mut cmd = command("pip");
            cmd.args(["install", "--upgrade", &spec]);
            cmd
        };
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
        let mut cmd = if pkg.id.eq_ignore_ascii_case("pip") {
            let mut cmd = pip_module_command();
            cmd.args(["pip", "install", &spec]);
            cmd
        } else {
            let mut cmd = command("pip");
            cmd.args(["install", &spec]);
            cmd
        };
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let mut cmd = if pkg.id.eq_ignore_ascii_case("pip") {
            let mut cmd = pip_module_command();
            cmd.args(["pip", "uninstall", "-y", &pkg.id]);
            cmd
        } else {
            let mut cmd = command("pip");
            cmd.args(["uninstall", "-y", &pkg.id]);
            cmd
        };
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
    use super::pip_package_dir;

    #[test]
    fn parses_pip_package_dir_from_version_output() {
        let text = r"pip 26.2.1 from C:\Users\A\AppData\Local\Programs\Python\Python312\Lib\site-packages\pip (python 3.12)
";
        assert_eq!(
            pip_package_dir(text),
            Some(r"C:\Users\A\AppData\Local\Programs\Python\Python312\Lib\site-packages\pip")
        );
        assert_eq!(pip_package_dir("pip 26.2.1"), None);
    }
}
