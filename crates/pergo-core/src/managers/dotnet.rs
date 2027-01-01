use crate::base::model::Package;
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, curl_json, listing_output, map_parallel,
    run_checked, validate_cli_value,
};
use crate::sources::versions::{compare_versions, is_newer_version};

pub struct Dotnet;

pub(super) fn build_install_args(
    pkg: &Package,
    opts: &PackageOptions,
    upgrade: bool,
) -> Vec<String> {
    let verb = if upgrade { "update" } else { "install" };
    let version = opts.version.as_deref().unwrap_or(pkg.available.trim());
    let extra = if upgrade {
        &opts.update_args
    } else {
        &opts.install_args
    };
    let mut args = vec![
        "tool".to_string(),
        verb.to_string(),
        "-g".to_string(),
        pkg.id.clone(),
    ];
    if !version.trim().is_empty() {
        args.push("--version".to_string());
        args.push(version.trim().to_string());
    }
    if let Some(arch) = opts.architecture.as_deref().map(str::trim)
        && !arch.is_empty()
    {
        args.push("--arch".to_string());
        args.push(arch.to_string());
    }
    args.extend(extra.iter().cloned());
    args
}

pub(super) fn build_uninstall_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec![
        "tool".to_string(),
        "uninstall".to_string(),
        "-g".to_string(),
        pkg.id.clone(),
    ];
    args.extend(opts.uninstall_args.iter().cloned());
    args
}

/// `dotnet tool <verb> -g <id>`, pinned to the available version when known.
/// Shared by the update and install paths; uninstall takes no version.
fn tool_install_like(
    pkg: &Package,
    upgrade: bool,
    opts: &PackageOptions,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    validate_dotnet_package(pkg, opts)?;
    let mut cmd = command("dotnet");
    cmd.args(build_install_args(pkg, opts, upgrade));
    run_checked(&mut cmd, out)
}

fn validate_dotnet_package(pkg: &Package, opts: &PackageOptions) -> Result<(), String> {
    validate_cli_value("package id", &pkg.id)?;
    if let Some(version) = opts.version.as_deref() {
        validate_cli_value("version", version)?;
    }
    if let Some(arch) = opts.architecture.as_deref() {
        validate_cli_value("architecture", arch)?;
    }
    Ok(())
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
        .filter(|v| keep_prerelease || !v.contains('-'))
        .max_by(|a, b| compare_versions(a, b))
        .map(str::to_string)
}

impl PackageManager for Dotnet {
    fn name(&self) -> &'static str {
        "dotnet"
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("dotnet");
        cmd.args(["tool", "list", "-g"]);
        let out = listing_output(&mut cmd, LIST_TIMEOUT, &[])?;
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(parse_tool_list(&text))
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let installed = self.list_installed()?;
        let latests = map_parallel(&installed, |pkg| nuget_latest(&pkg.id, &pkg.current));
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
        let mut cmd = command("dotnet");
        cmd.args(["nuget", "locals", "http-cache", "--clear"]);
        run_checked(&mut cmd, out).map(|()| true)
    }
    fn capabilities(&self) -> Capabilities {
        let mut caps = super::js_capabilities();
        caps.architectures = true;
        caps
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        tool_install_like(pkg, true, &PackageOptions::default(), out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        tool_install_like(pkg, true, opts, out)
    }
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        tool_install_like(pkg, false, &PackageOptions::default(), out)
    }
    fn install_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        tool_install_like(pkg, false, opts, out)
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
        validate_dotnet_package(pkg, opts)?;
        let mut cmd = command("dotnet");
        cmd.args(build_uninstall_args(pkg, opts));
        run_checked(&mut cmd, out)
    }
}

#[cfg(test)]
mod tests {
    use super::{build_install_args, parse_tool_list};
    use crate::base::model::Package;
    use crate::base::package_options::PackageOptions;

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

    #[test]
    fn includes_architecture_when_set() {
        let pkg = Package {
            name: "dotnet-ef".to_string(),
            id: "dotnet-ef".to_string(),
            current: "8.0.0".to_string(),
            available: "9.0.0".to_string(),
            source: "dotnet".to_string(),
            selected: false,
        };
        let opts = PackageOptions {
            architecture: Some("arm64".to_string()),
            ..PackageOptions::default()
        };
        let args = build_install_args(&pkg, &opts, true);
        let arch = args.iter().position(|arg| arg == "--arch");
        assert_eq!(
            arch.and_then(|i| args.get(i + 1)).map(String::as_str),
            Some("arm64")
        );
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--version" && w[1] == "9.0.0")
        );
    }
}
