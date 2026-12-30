use crate::base::model::Package;
use crate::managers::{PackageManager, command, curl_json, map_parallel, pin_at, run_checked};

pub struct Cargo;

/// Exact install spec: `name@version` when a version is known, else the
/// bare name. Cargo writes no ranges into anything here.
fn cargo_spec(pkg: &Package) -> String {
    pin_at(&pkg.id, &pkg.available)
}

/// Parse `cargo install --list` output. Each installed crate has a header
/// line `name vVERSION:` followed by indented binary names.
fn parse_install_list(text: &str) -> Vec<Package> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.starts_with(|c: char| c.is_whitespace()) {
            continue;
        }
        let Some(header) = line.trim_end().strip_suffix(':') else {
            continue;
        };
        let Some((name, version)) = header.rsplit_once(' ') else {
            continue;
        };
        let version = version.trim_start_matches('v');
        if name.is_empty() || version.is_empty() || name.contains(' ') {
            continue;
        }
        out.push(Package {
            name: name.to_string(),
            id: name.to_string(),
            current: version.to_string(),
            available: String::new(),
            source: "cargo".to_string(),
            selected: false,
        });
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

/// Latest stable version of a crate from the crates.io API.
fn crates_io_latest(name: &str) -> Option<String> {
    let url = format!("https://crates.io/api/v1/crates/{name}");
    let crate_obj = curl_json(&url)?.get("crate")?.clone();
    crate_obj
        .get("max_stable_version")
        .and_then(serde_json::Value::as_str)
        .or_else(|| {
            crate_obj
                .get("max_version")
                .and_then(serde_json::Value::as_str)
        })
        .map(str::to_string)
}

impl PackageManager for Cargo {
    fn name(&self) -> &'static str {
        "cargo"
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let out = command("cargo")
            .args(["install", "--list"])
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(parse_install_list(&text))
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let installed = self.list_installed()?;
        let latests = map_parallel(&installed, |pkg| crates_io_latest(&pkg.id));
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
        super::cargo_cache::clear(out)
    }
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        // `--force` overwrites a manually installed copy of the binary,
        // matching what picking it in Install search asks for.
        let spec = cargo_spec(pkg);
        let mut cmd = command("cargo");
        cmd.args(["install", "--force", &spec]);
        run_checked(&mut cmd, out)
    }
    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let mut cmd = command("cargo");
        cmd.args(["uninstall", &pkg.id]);
        run_checked(&mut cmd, out)
    }
}

#[cfg(test)]
mod tests {
    use super::{cargo_spec, parse_install_list};
    use crate::base::model::Package;

    #[test]
    fn parses_cargo_install_list() {
        let text = "cargo-audit v0.23.0:\n    cargo-audit.exe\nripgrep v14.1.0:\n    rg.exe\n";
        let pkgs = parse_install_list(text);
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].id, "cargo-audit");
        assert_eq!(pkgs[0].current, "0.23.0");
        assert_eq!(pkgs[1].id, "ripgrep");
        assert_eq!(pkgs[1].current, "14.1.0");
        assert_eq!(pkgs[1].source, "cargo");
    }

    #[test]
    fn specs_pin_exact_versions() {
        let pkg = Package {
            name: "ripgrep".to_string(),
            id: "ripgrep".to_string(),
            current: "14.0.0".to_string(),
            available: "14.1.0".to_string(),
            source: "cargo".to_string(),
            selected: false,
        };
        assert_eq!(cargo_spec(&pkg), "ripgrep@14.1.0");
        let bare = Package {
            available: String::new(),
            ..pkg
        };
        assert_eq!(cargo_spec(&bare), "ripgrep");
    }
}
