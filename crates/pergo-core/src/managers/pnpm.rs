use crate::base::model::{InstalledItem, Package};
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, json_slice, metadata, output_with_timeout,
    pin_at, run_checked, validate_cli_value,
};
use crate::sources::versions::is_newer_version;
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
    run_checked(&mut cmd, out)
}

fn parse_outdated_table(text: &str) -> Vec<Package> {
    let mut outp = Vec::new();
    for line in text.lines() {
        if !line.contains('│') && !line.contains('|') {
            continue;
        }
        let separator = if line.contains('│') { '│' } else { '|' };
        let mut cols: Vec<&str> = line.split(separator).map(str::trim).collect();
        if cols.first() == Some(&"") {
            cols.remove(0);
        }
        if cols.last() == Some(&"") {
            cols.pop();
        }
        if cols.len() < 3 {
            continue;
        }
        let name = cols[0];
        let current = cols[1];
        let latest = cols[2];
        if name.is_empty() || current.is_empty() || latest.is_empty() {
            continue;
        }
        if name.eq_ignore_ascii_case("Package") || name.starts_with(['┌', '├', '└', '─']) {
            continue;
        }
        if !is_newer_version(current, latest) {
            continue;
        }
        outp.push(Package {
            name: name.to_string(),
            id: name.to_string(),
            current: current.to_string(),
            available: latest.to_string(),
            source: "pnpm".to_string(),
            selected: false,
        });
    }
    outp
}

impl PackageManager for Pnpm {
    fn name(&self) -> &'static str {
        "pnpm"
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("pnpm");
        cmd.args(["outdated", "-g"]);
        let out = output_with_timeout(&mut cmd, LIST_TIMEOUT)?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() {
            let code = out.status.code();
            let lower = stderr.to_ascii_lowercase();
            // `pnpm outdated` returns 1 when it found updates. Any other
            // nonzero result, an empty table, or an error prefix is a failed
            // listing.
            if code != Some(1)
                || text.trim().is_empty()
                || lower.contains("err_pnpm")
                || lower.contains("error")
            {
                let detail = stderr
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .unwrap_or("no error output");
                return Err(format!("exit code {code:?}: {detail}"));
            }
        }
        Ok(parse_outdated_table(&text))
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("pnpm");
        cmd.args(["list", "-g", "--depth=0", "--json"]);
        let out = output_with_timeout(&mut cmd, LIST_TIMEOUT)?;
        let text = String::from_utf8_lossy(&out.stdout);
        match installed_pairs(&text) {
            Ok(pairs) => Ok(pairs.into_iter().map(|(p, _)| p).collect()),
            Err(error) if !out.status.success() => {
                Err(format!("exit code {:?}: {error}", out.status.code()))
            }
            Err(error) => Err(error),
        }
    }
    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        let mut cmd = command("pnpm");
        cmd.args(["list", "-g", "--depth=0", "--json"]);
        let out = output_with_timeout(&mut cmd, LIST_TIMEOUT)?;
        let text = String::from_utf8_lossy(&out.stdout);
        let pairs = match installed_pairs(&text) {
            Ok(pairs) => pairs,
            Err(error) if !out.status.success() => {
                return Err(format!("exit code {:?}: {error}", out.status.code()));
            }
            Err(error) => return Err(error),
        };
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
        validate_cli_value("package id", &pkg.id)?;
        if let Some(version) = opts.version.as_deref() {
            validate_cli_value("version", version)?;
        }
        if is_self(pkg) {
            let version = opts.version.as_deref().unwrap_or(&pkg.available);
            return self_update(version, out);
        }
        let mut cmd = command("pnpm");
        cmd.args(build_install_args(pkg, opts, false));
        run_checked(&mut cmd, out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        validate_cli_value("package id", &pkg.id)?;
        if let Some(version) = opts.version.as_deref() {
            validate_cli_value("version", version)?;
        }
        if is_self(pkg) {
            let version = opts.version.as_deref().unwrap_or(&pkg.available);
            return self_update(version, out);
        }
        let mut cmd = command("pnpm");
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
        validate_cli_value("package id", &pkg.id)?;
        if is_self(pkg) {
            return Err("pnpm cannot uninstall itself".to_string());
        }
        let mut cmd = command("pnpm");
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
    use super::{CLEAR_CACHE_ARGS, is_self};
    use crate::base::model::Package;

    #[test]
    fn clear_cache_deletes_metadata_cache_without_prompts() {
        assert_eq!(CLEAR_CACHE_ARGS, ["cache", "delete", "-y"]);
    }

    #[test]
    fn parses_outdated_table_and_skips_old_versions() {
        let text = "┌─────────┬─────────┬────────┐\n\
│ Package │ Current │ Latest │\n\
├─────────┼─────────┼────────┤\n\
│ tool    │ 1.0.0   │ 2.0.0  │\n\
│ old     │ 2.0.0   │ 1.9.0  │\n\
│ same    │ 1.0     │ 1.0.0  │\n\
└─────────┴─────────┴────────┘\n";
        let rows = super::parse_outdated_table(text);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "tool");
        assert_eq!(rows[0].available, "2.0.0");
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
