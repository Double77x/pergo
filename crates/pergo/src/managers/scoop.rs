use crate::base::model::{InstalledItem, Package};
use crate::managers::{PackageManager, command, metadata, run_streaming, strip_ansi};

pub struct Scoop;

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
        let out = command("cmd")
            .args(["/c", "scoop", "status"])
            .output()
            .map_err(|e| e.to_string())?;
        let raw = String::from_utf8_lossy(&out.stdout).to_string();
        let text = strip_ansi(&raw);
        Ok(parse(&text))
    }
    fn list_installed(&self) -> Result<Vec<Package>, String> {
        let out = command("cmd")
            .args(["/c", "scoop", "list"])
            .output()
            .map_err(|e| e.to_string())?;
        let raw = String::from_utf8_lossy(&out.stdout).to_string();
        let text = strip_ansi(&raw);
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
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(true)
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn upgrade(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let mut cmd = command("cmd");
        cmd.args(["/c", "scoop", "update", &pkg.id]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn install(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let mut cmd = command("cmd");
        cmd.args(["/c", "scoop", "install", &pkg.id]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
    }
    fn uninstall(&self, pkg: &Package, out: &mut dyn FnMut(String)) -> Result<(), String> {
        let mut cmd = command("cmd");
        cmd.args(["/c", "scoop", "uninstall", &pkg.id]);
        let status = run_streaming(&mut cmd, out)?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("exit code {:?}", status.code()))
        }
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
        if name.is_empty() || name == "Name" {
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
