use crate::base::model::{InstalledItem, Package};
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, column_rows, command, json_slice, metadata,
    output_with_timeout, pin_eq, run_checked,
};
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

/// `pip install` the pinned spec, through `python -m pip` when the target is
/// pip itself (the launcher refuses to change pip). `--upgrade` is added only
/// on the upgrade path.
pub(super) fn build_install_args(
    pkg: &Package,
    opts: &PackageOptions,
    upgrade: bool,
) -> Vec<String> {
    let version = opts.version.as_deref().unwrap_or(&pkg.available);
    let spec = pin_eq(&pkg.id, version);
    let extra = if upgrade {
        &opts.update_args
    } else {
        &opts.install_args
    };
    let mut args = vec!["install".to_string()];
    if upgrade {
        args.push("--upgrade".to_string());
    }
    args.push(spec);
    args.extend(extra.iter().cloned());
    args
}

pub(super) fn build_uninstall_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec!["uninstall".to_string(), "-y".to_string(), pkg.id.clone()];
    args.extend(opts.uninstall_args.iter().cloned());
    args
}

fn pip_install(
    pkg: &Package,
    upgrade: bool,
    opts: &PackageOptions,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    let mut cmd = if pkg.id.eq_ignore_ascii_case("pip") {
        let mut cmd = pip_module_command();
        cmd.arg("pip");
        cmd
    } else {
        command("pip")
    };
    cmd.args(build_install_args(pkg, opts, upgrade));
    run_checked(&mut cmd, out)
}

pub struct Pip;

impl PackageManager for Pip {
    fn name(&self) -> &'static str {
        "pip"
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("pip");
        cmd.args(["list", "--outdated"]);
        let out = output_with_timeout(&mut cmd, LIST_TIMEOUT)?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let mut outp = Vec::new();
        for cols in column_rows(&text, 2) {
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
        let mut cmd = command("pip");
        cmd.args(["list", "--format=json"]);
        let out = output_with_timeout(&mut cmd, LIST_TIMEOUT)?;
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
        let mut version_cmd = command("pip");
        version_cmd.arg("--version");
        let site = output_with_timeout(&mut version_cmd, LIST_TIMEOUT)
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
        run_checked(&mut cmd, out).map(|()| true)
    }
    fn capabilities(&self) -> Capabilities {
        super::js_capabilities()
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        pip_install(pkg, true, &PackageOptions::default(), out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        pip_install(pkg, true, opts, out)
    }
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        pip_install(pkg, false, &PackageOptions::default(), out)
    }
    fn install_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        pip_install(pkg, false, opts, out)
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
        let mut cmd = if pkg.id.eq_ignore_ascii_case("pip") {
            let mut cmd = pip_module_command();
            cmd.arg("pip");
            cmd
        } else {
            command("pip")
        };
        cmd.args(build_uninstall_args(pkg, opts));
        run_checked(&mut cmd, out)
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
