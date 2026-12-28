//! Microsoft Store (MSIX/Appx) packages: list, uninstall, and package details.
//!
//! `Get-AppxPackage` also returns sparse MSIX packages that Win32 installers
//! register for shell integration. Rows with `SignatureKind` Developer,
//! Enterprise, or None are skipped because they already appear as EXE or
//! registry rows. `NonRemovable` and `System` packages stay flagged as system
//! components.

use crate::base::model::InstalledProgram;
use crate::base::util;
use crate::system::registry::{Root, View};
use serde_json::Value;

const SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$start = @{}
Get-StartApps | ForEach-Object {
  if ($_.AppID) {
    $fam = ($_.AppID -split '!')[0]
    if ($fam -and -not $start.ContainsKey($fam)) { $start[$fam] = $_.Name }
  }
}
Get-AppxPackage | Where-Object { -not $_.IsFramework -and -not $_.IsResourcePackage -and -not $_.NonRemovable } | ForEach-Object {
  $dn = ''
  $desc = ''
  $pub = "$($_.Publisher)"
  $manifest = Join-Path $_.InstallLocation 'AppxManifest.xml'
  try {
    [xml]$x = Get-Content -LiteralPath $manifest -ErrorAction Stop
    $p = $x.Package.Properties
    if ($p.DisplayName -and "$($p.DisplayName)" -notmatch '^ms-resource:') { $dn = "$($p.DisplayName)" }
    if ($p.Description -and "$($p.Description)" -notmatch '^ms-resource:') { $desc = "$($p.Description)" }
    if ($p.PublisherDisplayName -and "$($p.PublisherDisplayName)" -notmatch '^ms-resource:') { $pub = "$($p.PublisherDisplayName)" }
  } catch {}
  if ($start.ContainsKey($_.PackageFamilyName)) { $dn = $start[$_.PackageFamilyName] }
  if (-not $dn) { $dn = $_.Name }
  [pscustomobject]@{
    Name = "$($_.Name)"
    DisplayName = $dn
    Version = "$($_.Version)"
    Publisher = $pub
    Description = $desc
    InstallLocation = "$($_.InstallLocation)"
    PackageFullName = "$($_.PackageFullName)"
    PackageFamilyName = "$($_.PackageFamilyName)"
    Architecture = "$($_.Architecture)"
    NonRemovable = [bool]$_.NonRemovable
    SignatureKind = "$($_.SignatureKind)"
  }
} | ConvertTo-Json -Compress -Depth 3
"#;

/// Read all installed Microsoft Store packages for the current user.
pub fn scan() -> Vec<InstalledProgram> {
    let output = util::hidden_command("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            SCRIPT,
        ])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_json(&text)
}

fn str_field(item: &Value, key: &str) -> String {
    item.get(key)
        .and_then(Value::as_str)
        .map_or("", str::trim)
        .to_string()
}

fn architecture_label(value: &str) -> &'static str {
    match value.to_ascii_lowercase().as_str() {
        "x64" => "64-bit",
        "x86" => "32-bit",
        "arm64" | "arm" => "ARM64",
        _ => "Neutral",
    }
}

/// Parse the JSON printed by the PowerShell package scan.
pub fn parse_json(text: &str) -> Vec<InstalledProgram> {
    let trimmed = text.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
        return Vec::new();
    };
    let items: Vec<&Value> = match &value {
        Value::Array(arr) => arr.iter().collect(),
        Value::Object(_) => vec![&value],
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for item in items {
        let package_full_name = str_field(item, "PackageFullName");
        let package_family_name = str_field(item, "PackageFamilyName");
        if package_full_name.is_empty() || package_family_name.is_empty() {
            continue;
        }
        let mut name = str_field(item, "DisplayName");
        if name.is_empty() {
            name = str_field(item, "Name");
        }
        if name.is_empty() {
            continue;
        }
        let signature = str_field(item, "SignatureKind");
        // Win32 installers register sparse MSIX packages with a Developer
        // signature for shell integration and components. They are not Store
        // installs and already show under their EXE/registry entry.
        if matches!(
            signature.to_ascii_lowercase().as_str(),
            "developer" | "enterprise" | "none"
        ) {
            continue;
        }
        let non_removable = item
            .get("NonRemovable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let system_component = non_removable || signature.eq_ignore_ascii_case("System");
        let installer = if signature.is_empty() {
            "Microsoft Store".to_string()
        } else {
            signature.clone()
        };
        let architecture = architecture_label(&str_field(item, "Architecture"));
        let location = str_field(item, "InstallLocation");
        out.push(InstalledProgram {
            name,
            publisher: str_field(item, "Publisher"),
            version: str_field(item, "Version"),
            install_date: String::new(),
            size_kb: 0,
            install_location: location,
            uninstall_string: String::new(),
            quiet_uninstall_string: String::new(),
            display_icon: String::new(),
            website: String::new(),
            comment: str_field(item, "Description"),
            installer,
            store_app: true,
            package_full_name: package_full_name.clone(),
            package_family_name,
            registry_key: format!("Microsoft Store\\{package_full_name}"),
            key_path: String::new(),
            root: Root::Hkcu,
            view: View::Bit64,
            scope: "Microsoft Store",
            arch: architecture,
            system_component,
            windows_installer: false,
            selected: false,
        });
    }
    out
}

/// Remove one Microsoft Store package with `Remove-AppxPackage`.
pub fn uninstall(program: &InstalledProgram, out: &mut dyn FnMut(String)) -> Result<(), String> {
    if !program.store_app || program.package_full_name.is_empty() {
        return Err("This is not a Microsoft Store package.".to_string());
    }
    let escaped = program.package_full_name.replace('\'', "''");
    let command = format!("$ErrorActionPreference='Stop'; Remove-AppxPackage -Package '{escaped}'");
    out(format!(
        "Remove-AppxPackage -Package {}",
        program.package_full_name
    ));
    util::run_hidden(
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &command,
        ],
    )
    .map_err(|e| format!("Remove-AppxPackage failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::parse_json;

    #[test]
    fn parses_single_package_object() {
        let text = r#"{"Name":"Microsoft.WindowsCalculator","DisplayName":"Calculator","Version":"11.2210.0.0","Publisher":"CN=Microsoft Corporation","Description":"Calc","InstallLocation":"C:\\Program Files\\WindowsApps\\Microsoft.WindowsCalculator_11.0_x64__8wekyb3d8bbwe","PackageFullName":"Microsoft.WindowsCalculator_11.0_x64__8wekyb3d8bbwe","PackageFamilyName":"Microsoft.WindowsCalculator_8wekyb3d8bbwe","Architecture":"X64","NonRemovable":false,"SignatureKind":"Store"}"#;
        let apps = parse_json(text);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Calculator");
        assert!(apps[0].store_app);
        assert_eq!(apps[0].arch, "64-bit");
        assert!(!apps[0].system_component);
    }

    #[test]
    fn skips_sideloaded_developer_packages() {
        let text = r#"[{"Name":"Malwarebytes.AntiMalware","DisplayName":"Malwarebytes Anti-Malware","PackageFullName":"Malwarebytes.AntiMalware_5.0.0.115_neutral__fjscb452b7c5t","PackageFamilyName":"Malwarebytes.AntiMalware_fjscb452b7c5t","SignatureKind":"Developer"},{"Name":"Real.StoreApp","DisplayName":"Store App","PackageFullName":"Real.StoreApp_1.0_x64__abc","PackageFamilyName":"Real.StoreApp_abc","SignatureKind":"Store"}]"#;
        let apps = parse_json(text);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Store App");
        assert!(apps[0].store_app);
    }

    #[test]
    fn marks_system_packages() {
        let text = r#"[{"Name":"A","DisplayName":"A","PackageFullName":"A_1_x64__p","PackageFamilyName":"A_p","NonRemovable":true,"SignatureKind":"System"},{"Name":"B","DisplayName":"B","PackageFullName":"B_1_x64__p","PackageFamilyName":"B_p","NonRemovable":false,"SignatureKind":"Store"}]"#;
        let apps = parse_json(text);
        assert_eq!(apps.len(), 2);
        assert!(apps[0].system_component);
        assert!(!apps[1].system_component);
    }
}
