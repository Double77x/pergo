//! Per-package install options saved by package identity.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Longest package version accepted in options.
pub const MAX_VERSION_LEN: usize = 128;
/// Longest install location accepted in options.
pub const MAX_LOCATION_LEN: usize = 260;
/// Most entries one custom argument list may hold.
pub const MAX_ARG_COUNT: usize = 32;
/// Longest single custom argument accepted.
pub const MAX_ARG_LEN: usize = 512;

/// Per-package install options. Keys are the exact `(source, id)` pair.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackageOptions {
    pub source: String,
    pub id: String,
    #[serde(default)]
    pub version: Option<String>,
    /// `x64`, `x86`, or `arm64`.
    #[serde(default)]
    pub architecture: Option<String>,
    /// `user` or `machine`.
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub install_args: Vec<String>,
    #[serde(default)]
    pub update_args: Vec<String>,
    #[serde(default)]
    pub uninstall_args: Vec<String>,
}

impl PackageOptions {
    /// True when no option field is set.
    pub fn is_empty(&self) -> bool {
        self.version.is_none()
            && self.architecture.is_none()
            && self.scope.is_none()
            && self.location.is_none()
            && self.install_args.is_empty()
            && self.update_args.is_empty()
            && self.uninstall_args.is_empty()
    }
}

/// Sources whose commands run through a `cmd.exe` shim, so their arguments
/// are parsed by `cmd.exe` again.
pub fn uses_cmd_shim(source: &str) -> bool {
    matches!(source, "npm" | "pnpm" | "yarn" | "bun" | "scoop")
}

/// Reject characters `cmd.exe` would interpret when the source runs through
/// a `.cmd` shim. Native executables receive arguments without a shell, so
/// their metacharacters stay literal.
pub fn validate_args_for_source(source: &str, args: &[String]) -> Result<(), String> {
    if !uses_cmd_shim(source) {
        return Ok(());
    }
    for arg in args {
        if arg.contains(['&', '|', '<', '>', '^', '%', '!', '\r', '\n']) {
            return Err(format!(
                "{source} runs through cmd.exe, so this argument is not allowed: {arg}"
            ));
        }
    }
    Ok(())
}

fn clean_text(
    value: Option<String>,
    label: &str,
    max_len: usize,
) -> Result<Option<String>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().any(char::is_control) {
        return Err(format!("{label} cannot contain control characters."));
    }
    if trimmed.chars().count() > max_len {
        return Err(format!("{label} must be {max_len} characters or fewer."));
    }
    Ok(Some(trimmed.to_string()))
}

fn clean_args(args: &[String], label: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for arg in args {
        let trimmed = arg.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.chars().any(char::is_control) {
            return Err(format!("{label} cannot contain control characters."));
        }
        if trimmed.chars().count() > MAX_ARG_LEN {
            return Err(format!(
                "Each {label} entry must be {MAX_ARG_LEN} characters or fewer."
            ));
        }
        out.push(trimmed.to_string());
    }
    if out.len() > MAX_ARG_COUNT {
        return Err(format!("{label} can have at most {MAX_ARG_COUNT} entries."));
    }
    Ok(out)
}

/// Trim fields, drop empty values, and validate every option.
pub fn normalize_and_validate(mut options: PackageOptions) -> Result<PackageOptions, String> {
    options.source = options.source.trim().to_string();
    options.id = options.id.trim().to_string();
    if options.source.is_empty() || options.id.is_empty() {
        return Err("Package source and id are required.".to_string());
    }
    options.version = clean_text(options.version, "Version", MAX_VERSION_LEN)?;
    options.architecture = match clean_text(options.architecture, "Architecture", 16)?
        .map(|value| value.to_ascii_lowercase())
    {
        None => None,
        Some(value) if matches!(value.as_str(), "x64" | "x86" | "arm64") => Some(value),
        Some(_) => return Err("Architecture must be x64, x86, or arm64.".to_string()),
    };
    options.scope =
        match clean_text(options.scope, "Scope", 16)?.map(|value| value.to_ascii_lowercase()) {
            None => None,
            Some(value) if matches!(value.as_str(), "user" | "machine") => Some(value),
            Some(_) => return Err("Scope must be user or machine.".to_string()),
        };
    options.location = clean_text(options.location, "Location", MAX_LOCATION_LEN)?;
    if let Some(location) = &options.location {
        if location.contains(['%', '$']) {
            return Err("Location cannot contain % or $ expansion characters.".to_string());
        }
        if !Path::new(location).is_absolute() {
            return Err("Location must be an absolute path.".to_string());
        }
    }
    options.install_args = clean_args(&options.install_args, "Install arguments")?;
    options.update_args = clean_args(&options.update_args, "Update arguments")?;
    options.uninstall_args = clean_args(&options.uninstall_args, "Uninstall arguments")?;
    for args in [
        &options.install_args,
        &options.update_args,
        &options.uninstall_args,
    ] {
        validate_args_for_source(&options.source, args)?;
    }
    Ok(options)
}

/// Sanitize saved entries on load: invalid or empty entries are dropped,
/// and a later duplicate of the same `(source, id)` replaces an earlier one.
pub fn sanitize_saved(saved: Vec<PackageOptions>) -> Vec<PackageOptions> {
    let mut out: Vec<PackageOptions> = Vec::new();
    for raw in saved {
        let Ok(options) = normalize_and_validate(raw) else {
            continue;
        };
        if options.is_empty() {
            continue;
        }
        out.retain(|existing| !(existing.source == options.source && existing.id == options.id));
        out.push(options);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{PackageOptions, normalize_and_validate, sanitize_saved, validate_args_for_source};

    fn options(source: &str) -> PackageOptions {
        PackageOptions {
            source: source.to_string(),
            id: "tool".to_string(),
            ..PackageOptions::default()
        }
    }

    #[test]
    fn normalizes_and_drops_empty_fields() {
        let mut raw = options("winget");
        raw.version = Some("  1.2.3  ".to_string());
        raw.location = Some("  C:\\Tools\\App  ".to_string());
        raw.install_args = vec!["--one".to_string(), "   ".to_string()];
        let clean = normalize_and_validate(raw);
        assert!(clean.is_ok());
        if let Ok(clean) = clean {
            assert_eq!(clean.version.as_deref(), Some("1.2.3"));
            assert_eq!(clean.location.as_deref(), Some("C:\\Tools\\App"));
            assert_eq!(clean.install_args, vec!["--one".to_string()]);
            assert!(!clean.is_empty());
        }
        let empty = normalize_and_validate(options("npm"));
        assert!(empty.is_ok_and(|clean| clean.is_empty()));
    }

    #[test]
    fn rejects_invalid_values() {
        let mut relative = options("winget");
        relative.location = Some("tools\\app".to_string());
        assert_eq!(
            normalize_and_validate(relative).err().as_deref(),
            Some("Location must be an absolute path.")
        );
        let mut variable = options("winget");
        variable.location = Some("C:\\%TEMP%\\app".to_string());
        assert!(normalize_and_validate(variable).is_err());
        let mut arch = options("winget");
        arch.architecture = Some("mips".to_string());
        assert!(normalize_and_validate(arch).is_err());
        let mut version = options("npm");
        version.version = Some("x".repeat(200));
        assert!(normalize_and_validate(version).is_err());
        let mut control = options("npm");
        control.install_args = vec!["bad\narg".to_string()];
        assert!(normalize_and_validate(control).is_err());
    }

    #[test]
    fn cmd_shim_sources_reject_shell_characters() {
        let args = vec!["--flag=a&b".to_string()];
        assert!(validate_args_for_source("npm", &args).is_err());
        assert!(validate_args_for_source("scoop", &args).is_err());
        assert!(validate_args_for_source("winget", &args).is_ok());
        let mut npm = options("npm");
        npm.install_args = args.clone();
        assert!(normalize_and_validate(npm).is_err());
        let mut winget = options("winget");
        winget.install_args = args;
        assert!(normalize_and_validate(winget).is_ok());
    }

    #[test]
    fn saved_entries_ignore_invalid_and_empty_values() {
        let mut good = options("pip");
        good.version = Some("2.0".to_string());
        let mut duplicate = options("pip");
        duplicate.version = Some("3.0".to_string());
        let mut bad = options("winget");
        bad.scope = Some("elsewhere".to_string());
        let saved = sanitize_saved(vec![good, bad, options("cargo"), duplicate]);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].version.as_deref(), Some("3.0"));
    }
}
