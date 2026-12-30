use crate::base::model::Package;
use crate::managers::{PackageManager, command, curl_json, map_parallel, run_checked};

pub struct Dotnet;

/// `dotnet tool <verb> -g <id>`, pinned to the available version when known.
/// Shared by the update and install paths; uninstall takes no version.
fn tool_install_like(pkg: &Package, verb: &str, out: &mut dyn FnMut(String)) -> Result<(), String> {
    let mut cmd = command("dotnet");
    cmd.args(["tool", verb, "-g", &pkg.id]);
    let version = pkg.available.trim();
    if !version.is_empty() {
        cmd.args(["--version", version]);
    }
    run_checked(&mut cmd, out)
}

/// Parse `dotnet tool list -g` output. Everything before the dashed
/// separator (including first-run welcome text) is skipped. Rows are
/// `Package Id  Version  Commands`.
fn parse_tool_list(text: &str) -> Vec<Package> {
    let mut seen_separator = false;
    let mut outp = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("---") {
            seen_separator = true;
            continue;
        }
        if !seen_separator || trimmed.is_empty() {
            continue;
        }
        let mut cols = trimmed.split_whitespace();
        let (Some(id), Some(version)) = (cols.next(), cols.next()) else {
            continue;
        };
        outp.push(Package {
            name: id.to_string(),
            id: id.to_string(),
            current: version.to_string(),
            available: String::new(),
            source: "dotnet".to_string(),
            selected: false,
        });
    }
    outp.sort_by_key(|p| p.name.to_lowercase());
    outp
}

/// Newest non-prerelease version on `NuGet` for one package id, from the
/// flat-container version index. Prerelease ids keep prereleases.
fn nuget_latest(id: &str, current: &str) -> Option<String> {
    let url = format!(
        "https://api.nuget.org/v3-flatcontainer/{}/index.json",
        id.to_lowercase()
    );
    let versions = curl_json(&url)?.get("versions")?.as_array()?.clone();
    let keep_prerelease = current.contains('-');
    versions
        .iter()
        .filter_map(serde_json::Value::as_str)
        .rev()
        .find(|v| keep_prerelease || !v.contains('-'))
        .map(str::to_string)
}

impl PackageManager for Dotnet {
    fn name(&self) -> &'static str {
        "dotnet"
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let out = command("dotnet")
            .args(["tool", "list", "-g"])
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(parse_tool_list(&text))
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let installed = self.list_installed()?;
        let latests = map_parallel(&installed, |pkg| nuget_latest(&pkg.id, &pkg.current));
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
        let mut cmd = command("dotnet");
        cmd.args(["nuget", "locals", "http-cache", "--clear"]);
        run_checked(&mut cmd, out).map(|()| true)
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        tool_install_like(pkg, "update", out)
    }
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        tool_install_like(pkg, "install", out)
    }
    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let mut cmd = command("dotnet");
        cmd.args(["tool", "uninstall", "-g", &pkg.id]);
        run_checked(&mut cmd, out)
    }
}

#[cfg(test)]
mod tests {
    use super::parse_tool_list;

    #[test]
    fn parses_dotnet_tool_list_table() {
        let text = "Welcome to .NET 9.0!\nPackage Id      Version      Commands\n-------------------------------------\ndotnet-ef       8.0.0        dotnet-ef\n";
        let pkgs = parse_tool_list(text);
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].id, "dotnet-ef");
        assert_eq!(pkgs[0].current, "8.0.0");
        assert_eq!(pkgs[0].source, "dotnet");
        assert!(parse_tool_list("Package Id   Version\n------\n").is_empty());
    }
}
