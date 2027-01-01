use crate::base::model::Package;
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, map_parallel, npm_registry_latest,
    output_with_timeout, pin_at, run_checked, run_streaming, strip_ansi, validate_cli_value,
};
use crate::sources::versions::is_newer_version;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub struct Bun;

/// Bun's global install folder: `BUN_INSTALL_GLOBAL_DIR`, then
/// `$BUN_INSTALL/install/global`, then `~/.bun/install/global`.
fn global_dir() -> Option<PathBuf> {
    crate::base::util::env_path("BUN_INSTALL_GLOBAL_DIR")
        .or_else(|| {
            crate::base::util::env_path("BUN_INSTALL")
                .map(|root| root.join("install").join("global"))
        })
        .or_else(|| {
            crate::base::util::env_path("USERPROFILE")
                .map(|home| home.join(".bun").join("install").join("global"))
        })
}

fn strip_range(spec: &str) -> String {
    spec.trim()
        .trim_start_matches(['^', '~', '>', '=', '<'])
        .trim()
        .to_string()
}

/// Installed version from `<global_dir>/node_modules/<name>/package.json`,
/// or the range-stripped spec when the package file cannot be read.
fn installed_version(global_dir: Option<&Path>, name: &str, spec: &str) -> String {
    let Some(dir) = global_dir else {
        return strip_range(spec);
    };
    let manifest = dir.join("node_modules").join(name).join("package.json");
    let Ok(text) = std::fs::read_to_string(manifest) else {
        return strip_range(spec);
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return strip_range(spec);
    };
    value
        .get("version")
        .and_then(Value::as_str)
        .filter(|version| !version.trim().is_empty())
        .map_or_else(|| strip_range(spec), str::to_string)
}

/// Parse Bun's global `package.json`: its `dependencies` map names each
/// globally installed package and the version spec it was installed with.
#[cfg(test)]
fn parse_global_dependencies(text: &str) -> Vec<Package> {
    parse_global_dependencies_in(text, None)
}

fn parse_global_dependencies_in(text: &str, global_dir: Option<&Path>) -> Vec<Package> {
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
            current: installed_version(global_dir, name, spec),
            available: String::new(),
            source: "bun".to_string(),
            selected: false,
        });
    }
    outp.sort_by_key(|p| p.name.to_lowercase());
    outp
}

/// Parse the `bun outdated` table. Columns are Package, Current, Update,
/// Latest. The Update column is the update target; Latest is opt-in in Bun.
fn parse_bun_outdated(text: &str) -> Vec<Package> {
    let mut outp = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || (!line.contains('│') && !line.contains('|')) {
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
        if cols.len() < 4 {
            continue;
        }
        let name = cols[0];
        let current = cols[1];
        let update = cols[2];
        if name.is_empty()
            || current.is_empty()
            || update.is_empty()
            || update == "-"
            || name.eq_ignore_ascii_case("Package")
            || name.chars().all(|c| "─┌┐└┘├┤┬┴┼│| ".contains(c))
        {
            continue;
        }
        if !is_newer_version(current, update) {
            continue;
        }
        outp.push(Package {
            name: name.to_string(),
            id: name.to_string(),
            current: current.to_string(),
            available: update.to_string(),
            source: "bun".to_string(),
            selected: false,
        });
    }
    outp.sort_by_key(|p| p.name.to_lowercase());
    outp
}

/// Error text when Bun blocked postinstall scripts even though it exited 0.
fn blocked_postinstalls_message(lines: &[String]) -> Option<String> {
    let text = lines.join("\n").to_ascii_lowercase();
    let mentions = text.contains("postinstall")
        || text.contains("post-install")
        || text.contains("lifecycle scripts");
    if mentions && text.contains("blocked") {
        return Some(
            "Bun blocked install scripts for this package. Review the package's scripts and allow them, then try again."
                .to_string(),
        );
    }
    None
}

/// Run `bun outdated` in the global folder. Returns `Ok(None)` when the
/// command failed in a way that should use the registry fallback.
fn bun_outdated(dir: &Path) -> Result<Option<Vec<Package>>, String> {
    let mut cmd = command("bun");
    cmd.arg("outdated");
    cmd.current_dir(dir);
    let out = output_with_timeout(&mut cmd, LIST_TIMEOUT)?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
        if combined.contains("missing lockfile")
            || combined.contains("no lockfile")
            || (combined.contains("lockfile") && combined.contains("not found"))
        {
            return Ok(Some(Vec::new()));
        }
        return Ok(None);
    }
    Ok(Some(parse_bun_outdated(&strip_ansi(&stdout))))
}

fn run_bun(cmd: &mut std::process::Command, out: &mut dyn FnMut(String)) -> Result<(), String> {
    let mut lines = Vec::new();
    let status = {
        let mut log = |line: String| {
            lines.push(line.clone());
            out(line);
        };
        run_streaming(cmd, &mut log)?
    };
    if !status.success() {
        let detail = lines
            .iter()
            .rev()
            .map(|line| line.trim())
            .find(|line| !line.is_empty());
        return Err(match detail {
            Some(detail) => format!("exit code {:?}: {detail}", status.code()),
            None => format!("exit code {:?}", status.code()),
        });
    }
    if let Some(message) = blocked_postinstalls_message(&lines) {
        return Err(message);
    }
    Ok(())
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
        let Some(dir) = global_dir() else {
            return Ok(Vec::new());
        };
        let Ok(text) = std::fs::read_to_string(dir.join("package.json")) else {
            return Ok(Vec::new());
        };
        Ok(parse_global_dependencies_in(&text, Some(&dir)))
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        if let Some(dir) = global_dir()
            && dir.join("package.json").is_file()
            && let Some(rows) = bun_outdated(&dir)?
        {
            return Ok(rows);
        }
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
        validate_bun_package(pkg, opts)?;
        let mut cmd = command("bun");
        cmd.args(build_install_args(pkg, opts, false));
        run_bun(&mut cmd, out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        validate_bun_package(pkg, opts)?;
        let mut cmd = command("bun");
        cmd.args(build_install_args(pkg, opts, true));
        run_bun(&mut cmd, out)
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
        validate_bun_package(pkg, opts)?;
        let mut cmd = command("bun");
        cmd.args(build_uninstall_args(pkg, opts));
        run_bun(&mut cmd, out)
    }
}

fn validate_bun_package(pkg: &Package, opts: &PackageOptions) -> Result<(), String> {
    validate_cli_value("package id", &pkg.id)?;
    if let Some(version) = opts.version.as_deref() {
        validate_cli_value("version", version)?;
    }
    Ok(())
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
    use super::{
        blocked_postinstalls_message, bun_spec, parse_bun_outdated, parse_global_dependencies,
    };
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
    fn parses_bun_outdated_table_using_update_column() {
        let text = "┌─────────┬─────────┬────────┬────────┐\n\
│ Package │ Current │ Update │ Latest │\n\
├─────────┼─────────┼────────┼────────┤\n\
│ tool    │ 1.0.0   │ 2.0.0  │ 3.0.0  │\n\
│ old     │ 2.0.0   │ 1.9.0  │ 1.9.0  │\n\
└─────────┴─────────┴────────┴────────┘\n";
        let rows = parse_bun_outdated(text);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "tool");
        assert_eq!(rows[0].available, "2.0.0");
        assert_eq!(rows[0].source, "bun");
        let ascii = "| Package | Current | Update | Latest |\n| tool | 1.0.0 | 2.0.0 | 3.0.0 |\n";
        assert_eq!(parse_bun_outdated(ascii).len(), 1);
    }

    #[test]
    fn detects_blocked_postinstalls() {
        assert!(blocked_postinstalls_message(&["Blocked 2 postinstalls".to_string()]).is_some());
        assert!(blocked_postinstalls_message(&["installed 1 package".to_string()]).is_none());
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
