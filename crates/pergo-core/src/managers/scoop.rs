use crate::base::model::{InstalledItem, Package};
use crate::base::package_options::PackageOptions;
use crate::managers::{
    Capabilities, LIST_TIMEOUT, PackageManager, command, listing_output, metadata,
    output_with_timeout, run_checked, run_streaming, strip_ansi, validate_cli_value,
};

pub struct Scoop;

/// `scoop <verb> <id>` through `cmd /c` (scoop is a PowerShell shim) for the
/// install, update, and uninstall paths.
fn extra_args<'a>(verb: &str, opts: &'a PackageOptions) -> &'a [String] {
    match verb {
        "update" => &opts.update_args,
        "uninstall" => &opts.uninstall_args,
        _ => &opts.install_args,
    }
}

pub(super) fn build_args(verb: &str, pkg: &Package, opts: &PackageOptions) -> Vec<String> {
    let mut args = vec![
        "/c".to_string(),
        "scoop".to_string(),
        verb.to_string(),
        pkg.id.clone(),
    ];
    if verb == "update" {
        // Held apps need `--force`; it is harmless for normal updates.
        args.push("--force".to_string());
    }
    args.extend(extra_args(verb, opts).iter().cloned());
    args
}

/// PowerShell command that prints a Scoop table without console-width
/// truncation. Scoop formats tables with PowerShell, and long names or
/// versions are cut off at the default console width.
fn table_command(verb: &str) -> std::process::Command {
    let script = format!("scoop {verb} | Out-String -Width 4096; exit $LASTEXITCODE");
    let mut cmd = command("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    cmd
}

/// True when Scoop's output asks for another attempt with `--global`.
fn needs_global_retry(lines: &[String], already_global: bool) -> bool {
    if already_global {
        return false;
    }
    let text = lines.join("\n").to_ascii_lowercase();
    text.contains("try again with the --global flag")
        || text.contains("requires admin rights")
        || text.contains("can't shim")
        || text.contains("you can't shim")
}

/// True when the target package reported success after the last error line.
fn target_succeeded(lines: &[String], id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    let mut succeeded = false;
    for line in lines {
        let lower = line.to_ascii_lowercase();
        if lower.contains("error") || lower.contains("warn") {
            succeeded = false;
        }
        if lower.contains(&id)
            && (lower.contains("successfully") || lower.contains("is now installed"))
        {
            succeeded = true;
        }
    }
    succeeded
}

fn last_line(lines: &[String]) -> &str {
    lines
        .iter()
        .rev()
        .map(|line| line.trim())
        .find(|line| !line.is_empty())
        .unwrap_or("no output")
}

fn run_scoop_args(
    args: &[String],
    out: &mut dyn FnMut(String),
) -> Result<(Option<i32>, Vec<String>), String> {
    let mut cmd = command("cmd");
    cmd.args(args);
    let mut lines = Vec::new();
    let status = {
        let mut log = |line: String| {
            lines.push(line.clone());
            out(line);
        };
        run_streaming(&mut cmd, &mut log)?
    };
    Ok((status.code(), lines))
}

fn run_verb(
    verb: &str,
    pkg: &Package,
    opts: &PackageOptions,
    out: &mut dyn FnMut(String),
) -> Result<(), String> {
    validate_cli_value("package id", &pkg.id)?;
    let mut args = build_args(verb, pkg, opts);
    let (mut code, mut lines) = run_scoop_args(&args, out)?;
    if code != Some(0) && needs_global_retry(&lines, args.iter().any(|arg| arg == "--global")) {
        out(format!(
            "Scoop asked for a global operation; retrying {} with --global.",
            pkg.id
        ));
        args.push("--global".to_string());
        let (retry_code, retry_lines) = run_scoop_args(&args, out)?;
        code = retry_code;
        lines = retry_lines;
    }
    if code.is_some_and(|code| code == 3010 || code == 1641) {
        return Err(format!(
            "A restart is required to finish this Scoop operation (exit code {code:?})."
        ));
    }
    if code != Some(0) && !target_succeeded(&lines, &pkg.id) {
        return Err(format!("exit code {code:?}: {}", last_line(&lines)));
    }
    Ok(())
}

impl PackageManager for Scoop {
    fn name(&self) -> &'static str {
        "scoop"
    }
    fn is_available(&self) -> bool {
        command("cmd")
            .args(["/c", "scoop", "--version"])
            .output()
            .is_ok_and(|o| o.status.success())
    }
    fn list_upgrades(&self) -> Result<Vec<Package>, String> {
        let mut cmd = table_command("status");
        let out = listing_output(&mut cmd, LIST_TIMEOUT, &[])?;
        let raw = String::from_utf8_lossy(&out.stdout).to_string();
        let text = strip_ansi(&raw);
        Ok(parse(&text))
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let mut cmd = table_command("list");
        let out = output_with_timeout(&mut cmd, LIST_TIMEOUT)?;
        let raw = String::from_utf8_lossy(&out.stdout).to_string();
        let text = strip_ansi(&raw);
        if !out.status.success() {
            let lower = text.to_ascii_lowercase();
            if out.status.code() == Some(1)
                && (lower.contains("aren't any apps installed")
                    || lower.contains("no apps installed"))
            {
                return Ok(Vec::new());
            }
            let detail = text
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("no error output");
            return Err(format!("exit code {:?}: {detail}", out.status.code()));
        }
        Ok(parse_installed(&text))
    }
    fn list_installed_details(&self) -> Result<Vec<InstalledItem>, String> {
        let pkgs = self.list_installed()?;
        let apps = metadata::scoop_apps_dir();
        Ok(pkgs
            .into_iter()
            .map(|p| {
                let mut item =
                    metadata::base_item(&p, "Scoop", format!("scoop uninstall {}", p.id));
                metadata::enrich_scoop(&mut item, &apps);
                item
            })
            .collect())
    }
    fn clear_cache(&self, out: &mut dyn FnMut(String)) -> Result<bool, String> {
        let mut cmd = command("cmd");
        cmd.args(["/c", "scoop", "cache", "rm", "*"]);
        run_checked(&mut cmd, out).map(|()| true)
    }
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            custom_install_args: true,
            custom_update_args: true,
            custom_uninstall_args: true,
            ..Capabilities::default()
        }
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        run_verb("update", pkg, &PackageOptions::default(), out)
    }
    fn upgrade_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        run_verb("update", pkg, opts, out)
    }
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        run_verb("install", pkg, &PackageOptions::default(), out)
    }
    fn install_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        run_verb("install", pkg, opts, out)
    }
    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        run_verb("uninstall", pkg, &PackageOptions::default(), out)
    }
    fn uninstall_with(
        &self,
        pkg: &Package,
        opts: &PackageOptions,
        out: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        run_verb("uninstall", pkg, opts, out)
    }
}

fn find(hay: &[char], needle: &str) -> Option<usize> {
    let n: Vec<char> = needle.chars().collect();
    (0..hay.len()).find(|&i| hay[i..].starts_with(&n))
}

fn column_get(lc: &[char], a: usize, b: usize) -> String {
    let end = b.min(lc.len());
    let start = a.min(end);
    lc[start..end].iter().collect::<String>().trim().to_string()
}

fn parse(text: &str) -> Vec<Package> {
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    let mut hi = None;
    for (i, l) in lines.iter().enumerate() {
        if l.contains("Name") && l.contains("Installed") && l.contains("Latest") {
            hi = Some(i);
            break;
        }
    }
    let Some(hi) = hi else { return vec![] };
    let header: Vec<char> = lines[hi].chars().collect();
    let i_name = find(&header, "Name").unwrap_or(0);
    let i_inst = find(&header[i_name..], "Installed").map_or(i_name, |x| x + i_name);
    let i_latest = find(&header[i_inst..], "Latest").map_or(i_inst, |x| x + i_inst);

    let mut out = Vec::new();
    for l in &lines[hi + 1..] {
        let t = l.trim();
        if t.is_empty() {
            continue;
        }
        if t.chars().all(|c| c == '-' || c == ' ') {
            continue;
        }
        if t.starts_with("WARN") || t.starts_with("INFO") {
            continue;
        }
        let lc: Vec<char> = l.chars().collect();
        let name = column_get(&lc, i_name, i_inst);
        let current = column_get(&lc, i_inst, i_latest);
        let available = column_get(&lc, i_latest, lc.len().max(i_latest + 1));
        let available = available
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string();
        if name.is_empty() || name == "Name" || available.is_empty() || available == current {
            continue;
        }
        if name.chars().all(|c| c == '-') {
            continue;
        }
        out.push(Package {
            name: name.clone(),
            id: name,
            current,
            available,
            source: "scoop".to_string(),
            selected: false,
        });
    }
    out
}

/// Parse the table printed by `scoop list`: Name, Version, Source, Updated, Info.
fn parse_installed(text: &str) -> Vec<Package> {
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    let mut hi = None;
    for (i, l) in lines.iter().enumerate() {
        if l.contains("Name") && l.contains("Version") && l.contains("Source") {
            hi = Some(i);
            break;
        }
    }
    let Some(hi) = hi else { return vec![] };
    let header: Vec<char> = lines[hi].chars().collect();
    let i_name = find(&header, "Name").unwrap_or(0);
    let i_ver = find(&header[i_name..], "Version").map_or(i_name, |x| x + i_name);
    let i_src = find(&header[i_ver..], "Source").map_or(i_ver, |x| x + i_ver);

    let mut out = Vec::new();
    for l in &lines[hi + 1..] {
        let t = l.trim();
        if t.is_empty() {
            continue;
        }
        if t.chars().all(|c| c == '-' || c == ' ') {
            continue;
        }
        if t.starts_with("WARN") || t.starts_with("INFO") {
            continue;
        }
        let lc: Vec<char> = l.chars().collect();
        let name = column_get(&lc, i_name, i_ver);
        let version = column_get(&lc, i_ver, i_src);
        if name.is_empty() || name == "Name" || version.is_empty() {
            continue;
        }
        out.push(Package {
            name: name.clone(),
            id: name,
            current: version,
            available: String::new(),
            source: "scoop".to_string(),
            selected: false,
        });
    }
    out
}
