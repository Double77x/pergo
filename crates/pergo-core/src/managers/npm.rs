use crate::base::model::{InstalledItem, Package};
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, json_slice, metadata, output_with_timeout,
    pin_at, run_checked, run_streaming, validate_cli_value,
};
use crate::sources::versions::is_newer_version;
use serde_json::Value;

pub struct Npm;

/// Local package name of an npm alias id (`alias:npm:target@range` or
/// `alias:target@range`). Real npm package names never contain a colon.
pub(super) fn npm_local_name(id: &str) -> &str {
    match id.split_once(':') {
        Some((local, _)) if !local.trim().is_empty() => local,
        _ => id,
    }
}

/// Exact npm install spec. Aliases keep their alias syntax so npm updates the
/// dependency under the same local name.
pub(super) fn npm_install_spec(id: &str, version: &str) -> String {
    let Some((local, target)) = id.split_once(':') else {
        return pin_at(id, version);
    };
    let local = local.trim();
    let target = target.trim().trim_start_matches("npm:");
    if local.is_empty() || target.is_empty() {
        return pin_at(id, version);
    }
    let at = target.rfind('@').filter(|&index| index > 0);
    let target_name = at.map_or(target, |index| &target[..index]);
    let version = version.trim();
    if version.is_empty() {
        format!("{local}@npm:{target_name}")
    } else {
        format!("{local}@npm:{target_name}@{version}")
    }
}

/// True when custom npm arguments hide warnings. The install-script warning
/// is then hidden too, so `--strict-allow-scripts` is added.
pub(super) fn silences_warnings(args: &[String]) -> bool {
    for (index, arg) in args.iter().enumerate() {
        if arg == "-s" || arg.eq_ignore_ascii_case("--silent") {
            return true;
        }
        if arg.eq_ignore_ascii_case("--loglevel")
            && args.get(index + 1).is_some_and(|level| {
                level.eq_ignore_ascii_case("silent") || level.eq_ignore_ascii_case("error")
            })
        {
            return true;
        }
        if let Some(level) = arg.strip_prefix("--loglevel=")
            && (level.eq_ignore_ascii_case("silent") || level.eq_ignore_ascii_case("error"))
        {
            return true;
        }
    }
    false
}

/// Error text when npm blocked install scripts even though it exited 0.
pub(super) fn blocked_scripts_message(lines: &[String]) -> Option<String> {
    let text = lines.join("\n").to_ascii_lowercase();
    if text.contains("install scripts blocked")
        || text.contains("not covered by allowscripts")
        || text.contains("\"unreviewedscripts\"")
        || text.contains("npm warn install-scripts")
    {
        return Some(
            "npm blocked install scripts for this package. Review the package's install scripts and allow them in npm's configuration, then try again."
                .to_string(),
        );
    }
    None
}

fn npm_error_text(error: &Value) -> String {
    let code = error.get("code").and_then(Value::as_str).unwrap_or("");
    let summary = error.get("summary").and_then(Value::as_str).unwrap_or("");
    match (code.is_empty(), summary.is_empty()) {
        (false, false) => format!("{code}: {summary}"),
        (false, true) => code.to_string(),
        (true, false) => summary.to_string(),
        (true, true) => "npm reported an error".to_string(),
    }
}

/// True when a global npm listing failed only because the global prefix folder
/// does not exist yet. An ENOENT inside `node_modules` is a real failure.
pub(super) fn missing_global_prefix(error: &Value) -> bool {
    if error.get("code").and_then(Value::as_str) != Some("ENOENT") {
        return false;
    }
    let summary = error.get("summary").and_then(Value::as_str).unwrap_or("");
    let Some(start) = summary.find('\'') else {
        return false;
    };
    let rest = &summary[start + 1..];
    let Some(end) = rest.find('\'') else {
        return false;
    };
    let path = &rest[..end];
    !path
        .split(['\\', '/'])
        .any(|part| part.eq_ignore_ascii_case("node_modules"))
}

fn parse_outdated_json(text: &str) -> Result<Vec<Package>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let value: Value = serde_json::from_str(text)
        .map_err(|e| format!("npm outdated returned invalid JSON: {e}"))?;
    if let Some(error) = value.get("error") {
        if missing_global_prefix(error)
            || error.get("code").and_then(Value::as_str) == Some("ELSPROBLEMS")
        {
            return Ok(Vec::new());
        }
        return Err(format!("npm outdated failed: {}", npm_error_text(error)));
    }
    let Some(map) = value.as_object() else {
        return Err("npm outdated returned a non-object JSON value".to_string());
    };
    let mut outp = Vec::new();
    for (id, item) in map {
        let Some(item) = item.as_object() else {
            continue;
        };
        let current = item
            .get("current")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let latest = item
            .get("latest")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if id.is_empty() || current.is_empty() || latest.is_empty() {
            continue;
        }
        if !is_newer_version(current, latest) {
            continue;
        }
        outp.push(Package {
            name: id.clone(),
            id: id.clone(),
            current: current.to_string(),
            available: latest.to_string(),
            source: "npm".to_string(),
            selected: false,
        });
    }
    outp.sort_by_key(|p| p.name.to_lowercase());
    Ok(outp)
}

fn parse_installed_json(text: &str) -> Result<Vec<Package>, String> {
    let json = json_slice(text, '{', '}');
    let value: Value =
        serde_json::from_str(json).map_err(|e| format!("npm list returned invalid JSON: {e}"))?;
    if let Some(error) = value.get("error") {
        let code = error.get("code").and_then(Value::as_str);
        if missing_global_prefix(error) {
            return Ok(Vec::new());
        }
        let sparse = value
            .get("dependencies")
            .and_then(Value::as_object)
            .is_none();
        if code != Some("ELSPROBLEMS") || sparse {
            return Err(format!("npm list failed: {}", npm_error_text(error)));
        }
    }
    let mut outp = Vec::new();
    if let Some(deps) = value.get("dependencies").and_then(Value::as_object) {
        for (name, dep) in deps {
            let Some(version) = dep.get("version").and_then(Value::as_str) else {
                continue;
            };
            outp.push(Package {
                name: name.clone(),
                id: name.clone(),
                current: version.to_string(),
                available: String::new(),
                source: "npm".to_string(),
                selected: false,
            });
        }
    }
    outp.sort_by_key(|p| p.name.to_lowercase());
    Ok(outp)
}

fn validate_package(pkg: &Package, opts: &PackageOptions) -> Result<(), String> {
    validate_cli_value("package id", npm_local_name(&pkg.id))?;
    if let Some(version) = opts.version.as_deref() {
        validate_cli_value("version", version)?;
    }
    Ok(())
}

fn run_npm(cmd: &mut std::process::Command, out: &mut dyn FnMut(String)) -> Result<(), String> {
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
    if let Some(message) = blocked_scripts_message(&lines) {
        return Err(message);
    }
    Ok(())
}

impl PackageManager for Npm {
    fn name(&self) -> &'static str {
        "npm"
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("npm");
        cmd.args(["outdated", "--json", "--global"]);
        let out = crate::managers::listing_output(&mut cmd, LIST_TIMEOUT, &[1])?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        if !out.status.success() && text.trim().is_empty() {
            return Err(format!(
                "exit code {:?}: npm produced no JSON",
                out.status.code()
            ));
        }
        parse_outdated_json(&text)
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let mut cmd = command("npm");
        cmd.args(["list", "-g", "--depth=0", "--json"]);
        let out = output_with_timeout(&mut cmd, LIST_TIMEOUT)?;
        let text = String::from_utf8_lossy(&out.stdout);
        match parse_installed_json(&text) {
            Ok(packages) => Ok(packages),
            Err(error) if out.status.success() => Err(error),
            Err(error) => Err(format!("exit code {:?}: {error}", out.status.code())),
        }
    }
    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        let pkgs = self.list_installed()?;
        let root = metadata::node_global_root("npm");
        Ok(pkgs
            .into_iter()
            .map(|p| {
                let local = npm_local_name(&p.id);
                let mut item = metadata::base_item(&p, "npm", format!("npm uninstall -g {local}"));
                if let Some(dir) = root.as_ref().map(|root| root.join(local)) {
                    metadata::enrich_node(&mut item, &dir);
                }
                item
            })
            .collect())
    }
    fn clear_cache(&self, out: &mut dyn FnMut(String)) -> Result<bool, String> {
        let mut cmd = command("npm");
        cmd.args(["cache", "clean", "--force"]);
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
        validate_package(pkg, opts)?;
        let mut cmd = command("npm");
        cmd.args(build_install_args(pkg, opts, false));
        run_npm(&mut cmd, out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        validate_package(pkg, opts)?;
        let mut cmd = command("npm");
        cmd.args(build_install_args(pkg, opts, true));
        run_npm(&mut cmd, out)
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
        validate_package(pkg, opts)?;
        let mut cmd = command("npm");
        cmd.args(build_uninstall_args(pkg, opts));
        run_npm(&mut cmd, out)
    }
}

pub(super) fn build_install_args(
    pkg: &Package,
    opts: &PackageOptions,
    upgrade: bool,
) -> Vec<String> {
    let version = opts.version.as_deref().unwrap_or(&pkg.available);
    let spec = npm_install_spec(&pkg.id, version);
    let extra = if upgrade {
        &opts.update_args
    } else {
        &opts.install_args
    };
    let mut args = vec!["install".to_string(), "-g".to_string(), spec];
    if silences_warnings(extra)
        && !extra
            .iter()
            .any(|arg| arg.eq_ignore_ascii_case("--strict-allow-scripts"))
    {
        args.push("--strict-allow-scripts".to_string());
    }
    args.extend(extra.iter().cloned());
    args
}

pub(super) fn build_uninstall_args(pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec![
        "uninstall".to_string(),
        "-g".to_string(),
        npm_local_name(&pkg.id).to_string(),
    ];
    args.extend(opts.uninstall_args.iter().cloned());
    args
}

#[cfg(test)]
mod tests {
    use super::{
        blocked_scripts_message, build_install_args, build_uninstall_args, missing_global_prefix,
        npm_install_spec, parse_installed_json, parse_outdated_json, silences_warnings,
    };
    use crate::base::model::Package;
    use crate::base::package_options::PackageOptions;
    use serde_json::Value;

    fn pkg() -> Package {
        Package {
            name: "tool".to_string(),
            id: "tool".to_string(),
            current: "1.0.0".to_string(),
            available: "2.0.0".to_string(),
            source: "npm".to_string(),
            selected: false,
        }
    }

    #[test]
    fn parses_outdated_json_and_skips_non_newer_versions() {
        let text = r#"{
            "tool": {"current": "1.0.0", "wanted": "1.0.0", "latest": "2.0.0"},
            "prerelease": {"current": "2.0.0-rc.1", "wanted": "2.0.0-rc.1", "latest": "1.9.0"},
            "same": {"current": "1.0", "latest": "1.0.0"}
        }"#;
        let pkgs = parse_outdated_json(text).unwrap_or_default();
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].id, "tool");
        assert_eq!(pkgs[0].available, "2.0.0");
        assert!(parse_outdated_json("{}").is_ok_and(|p| p.is_empty()));
        assert!(parse_outdated_json("not json").is_err());
    }

    #[test]
    fn handles_missing_global_prefix_and_real_errors() {
        let missing: Value = serde_json::from_str(
            r#"{"error":{"code":"ENOENT","summary":"ENOENT: no such file or directory, lstat 'C:\\Users\\me\\AppData\\Roaming\\npm'"}}"#,
        )
        .unwrap_or(Value::Null);
        let error = missing.get("error").unwrap_or(&Value::Null);
        assert!(missing_global_prefix(error));
        assert!(parse_outdated_json(&missing.to_string()).is_ok_and(|p| p.is_empty()));
        let deleted: Value = serde_json::from_str(
            r#"{"error":{"code":"ENOENT","summary":"ENOENT: no such file or directory, lstat 'C:\\Users\\me\\AppData\\Roaming\\npm\\node_modules\\gone'"}}"#,
        )
        .unwrap_or(Value::Null);
        assert!(!missing_global_prefix(
            deleted.get("error").unwrap_or(&Value::Null)
        ));
        assert!(parse_outdated_json(&deleted.to_string()).is_err());
    }

    #[test]
    fn parses_installed_list_with_elspblems_and_empty_missing_prefix() {
        let text = r#"{"dependencies":{"tool":{"version":"1.0.0"}},"problems":["extraneous: x"]}"#;
        let pkgs = parse_installed_json(text).unwrap_or_default();
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].current, "1.0.0");
        let empty = r#"{"error":{"code":"ENOENT","summary":"ENOENT: no such file or directory, lstat 'C:\\Users\\me\\AppData\\Roaming\\npm'"}}"#;
        assert!(parse_installed_json(empty).is_ok_and(|p| p.is_empty()));
    }

    #[test]
    fn aliases_keep_their_syntax_in_commands() {
        assert_eq!(
            npm_install_spec("eslint-v9:eslint@^9.x", "9.10.0"),
            "eslint-v9@npm:eslint@9.10.0"
        );
        assert_eq!(
            npm_install_spec("@scope/alias:@scope/target@^1", "1.2.0"),
            "@scope/alias@npm:@scope/target@1.2.0"
        );
        assert_eq!(npm_install_spec("tool", "2.0.0"), "tool@2.0.0");
        let mut alias = pkg();
        alias.id = "eslint-v9:eslint@^9.x".to_string();
        let opts = PackageOptions::default();
        assert_eq!(
            build_uninstall_args(&alias, &opts)
                .last()
                .map(String::as_str),
            Some("eslint-v9")
        );
        let install = build_install_args(&alias, &opts, true);
        assert!(
            install
                .iter()
                .any(|arg| arg == "eslint-v9@npm:eslint@2.0.0")
        );
    }

    #[test]
    fn detects_blocked_scripts_and_silenced_warnings() {
        assert!(
            blocked_scripts_message(&[
                "npm warn install-scripts Some packages have install scripts blocked".to_string()
            ])
            .is_some()
        );
        assert!(blocked_scripts_message(&["added 1 package".to_string()]).is_none());
        assert!(silences_warnings(&["--silent".to_string()]));
        assert!(silences_warnings(&[
            "--loglevel".to_string(),
            "error".to_string()
        ]));
        assert!(silences_warnings(&["--loglevel=silent".to_string()]));
        assert!(!silences_warnings(&["--verbose".to_string()]));
        let opts = PackageOptions {
            install_args: vec!["--silent".to_string()],
            ..PackageOptions::default()
        };
        let args = build_install_args(&pkg(), &opts, false);
        assert!(args.iter().any(|arg| arg == "--strict-allow-scripts"));
        let opts = PackageOptions {
            install_args: vec!["--silent".to_string(), "--strict-allow-scripts".to_string()],
            ..PackageOptions::default()
        };
        let args = build_install_args(&pkg(), &opts, false);
        assert_eq!(
            args.iter()
                .filter(|arg| *arg == "--strict-allow-scripts")
                .count(),
            1
        );
    }
}
