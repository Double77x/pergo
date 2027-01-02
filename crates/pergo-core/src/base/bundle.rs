//! Portable package bundle export/import.
//!
//! A bundle is one JSON file listing manager-owned packages by
//! `(source, id)` with their pinned version and any saved per-package
//! options, so a machine setup can be recreated with one import. Registry
//! programs and Store apps are not installable from ids, so export skips
//! them (and counts the skip). Import validates entries through the same
//! `package_options` rules as saved options before anything is queued.

use crate::base::model::{InstalledItem, Package};
use crate::base::package_options::{self, PackageOptions};
use serde::{Deserialize, Serialize};

/// Bundle schema identifier written as `schema` in every bundle file.
pub const BUNDLE_SCHEMA: &str = "pergo.bundle.v1";

/// The only bundle format version this build reads and writes.
pub const BUNDLE_VERSION: u32 = 1;

/// One portable bundle file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bundle {
    /// Always [`BUNDLE_SCHEMA`].
    pub schema: String,
    /// Format version, currently [`BUNDLE_VERSION`].
    pub version: u32,
    /// Packages to install, sorted by `(source, id)`.
    #[serde(default)]
    pub packages: Vec<BundleEntry>,
}

/// One package in a bundle: identity plus the pinned version and any
/// saved per-package options (flattened, mirroring `PackageOptions`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleEntry {
    /// Manager source name, e.g. `winget`.
    pub source: String,
    /// Package id used by the manager.
    pub id: String,
    /// Display name at export time; readability only, never used to install.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Pinned exact version (the installed version at export time).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Saved architecture option (`x64`, `x86`, `arm64`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    /// Saved scope option (`user` or `machine`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Saved install location option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// Saved extra install arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub install_args: Vec<String>,
    /// Saved extra update arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub update_args: Vec<String>,
    /// Saved extra uninstall arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uninstall_args: Vec<String>,
}

impl BundleEntry {
    /// True when any per-package option field is set.
    pub fn has_options(&self) -> bool {
        self.architecture.is_some()
            || self.scope.is_some()
            || self.location.is_some()
            || !self.install_args.is_empty()
            || !self.update_args.is_empty()
            || !self.uninstall_args.is_empty()
    }

    /// This entry as `PackageOptions`, validated by the shared rules.
    /// The pinned version rides along as the options version, so import
    /// persists exactly what export saved.
    pub fn to_options(&self) -> Result<PackageOptions, String> {
        package_options::normalize_and_validate(PackageOptions {
            source: self.source.clone(),
            id: self.id.clone(),
            version: self.version.clone(),
            architecture: self.architecture.clone(),
            scope: self.scope.clone(),
            location: self.location.clone(),
            install_args: self.install_args.clone(),
            update_args: self.update_args.clone(),
            uninstall_args: self.uninstall_args.clone(),
        })
        .map_err(|e| format!("{}:{}: {e}", self.source, self.id))
    }

    /// This entry as an install job package at the pinned version.
    pub fn to_package(&self) -> Package {
        Package {
            name: self
                .name
                .clone()
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| self.id.clone()),
            id: self.id.clone(),
            current: String::new(),
            available: self.version.clone().unwrap_or_default(),
            source: self.source.clone(),
            selected: false,
        }
    }
}

/// Build a bundle from installed rows and the saved per-package options.
/// Rows whose source is not a manager (registry programs, Store apps)
/// are skipped; the returned count says how many were skipped. Duplicate
/// `(source, id)` rows keep the first occurrence.
pub fn build_bundle(items: &[InstalledItem], saved_options: &[PackageOptions]) -> (Bundle, usize) {
    let mut packages: Vec<BundleEntry> = Vec::new();
    let mut skipped = 0usize;
    for item in items {
        if !crate::sources::inventory::is_manager_source(&item.source) {
            skipped += 1;
            continue;
        }
        if packages
            .iter()
            .any(|entry| entry.source == item.source && entry.id == item.id)
        {
            continue;
        }
        let options = saved_options
            .iter()
            .find(|o| o.source == item.source && o.id == item.id);
        packages.push(BundleEntry {
            source: item.source.clone(),
            id: item.id.clone(),
            name: (!item.name.trim().is_empty()).then(|| item.name.clone()),
            version: (!item.version.trim().is_empty()).then(|| item.version.clone()),
            architecture: options.and_then(|o| o.architecture.clone()),
            scope: options.and_then(|o| o.scope.clone()),
            location: options.and_then(|o| o.location.clone()),
            install_args: options.map_or_else(Vec::new, |o| o.install_args.clone()),
            update_args: options.map_or_else(Vec::new, |o| o.update_args.clone()),
            uninstall_args: options.map_or_else(Vec::new, |o| o.uninstall_args.clone()),
        });
    }
    packages.sort_by(|a, b| a.source.cmp(&b.source).then_with(|| a.id.cmp(&b.id)));
    (
        Bundle {
            schema: BUNDLE_SCHEMA.to_string(),
            version: BUNDLE_VERSION,
            packages,
        },
        skipped,
    )
}

/// Parse and check a bundle file's text. Unknown fields, a foreign
/// schema, or a newer format version are hard errors.
pub fn parse_bundle(text: &str) -> Result<Bundle, String> {
    let bundle: Bundle =
        serde_json::from_str(text).map_err(|e| format!("Not a valid Pergo bundle: {e}"))?;
    if bundle.schema != BUNDLE_SCHEMA {
        return Err(format!("Not a Pergo bundle (schema {:?}).", bundle.schema));
    }
    if bundle.version != BUNDLE_VERSION {
        return Err(format!(
            "Bundle version {} is not supported by this Pergo version (expected {}).",
            bundle.version, BUNDLE_VERSION
        ));
    }
    Ok(bundle)
}

impl Bundle {
    /// Validate every entry and return the per-package options to persist
    /// for entries that carry any, in bundle order. Entries without
    /// options fields still validate their identity (and pinned version
    /// syntax via the same rules).
    pub fn validated_options(&self) -> Result<Vec<PackageOptions>, String> {
        let mut out = Vec::new();
        for entry in &self.packages {
            let options = entry.to_options()?;
            if entry.has_options() {
                out.push(options);
            }
        }
        Ok(out)
    }

    /// Split entries into packages to install and entries already
    /// installed (matched by `(source, id)`, case-insensitive).
    pub fn partition_installed(
        &self,
        installed: &[InstalledItem],
    ) -> (Vec<BundleEntry>, Vec<BundleEntry>) {
        let mut install = Vec::new();
        let mut already = Vec::new();
        for entry in &self.packages {
            let present = installed.iter().any(|item| {
                item.source.eq_ignore_ascii_case(&entry.source)
                    && item.id.eq_ignore_ascii_case(&entry.id)
            });
            if present {
                already.push(entry.clone());
            } else {
                install.push(entry.clone());
            }
        }
        (install, already)
    }
}

#[cfg(test)]
mod tests {
    use super::{BUNDLE_SCHEMA, BUNDLE_VERSION, Bundle, BundleEntry, build_bundle, parse_bundle};
    use crate::base::model::InstalledItem;
    use crate::base::package_options::PackageOptions;

    fn item(source: &str, name: &str, id: &str, version: &str) -> InstalledItem {
        InstalledItem {
            source: source.to_string(),
            name: name.to_string(),
            id: id.to_string(),
            version: version.to_string(),
            ..InstalledItem::default()
        }
    }

    #[test]
    fn build_bundle_skips_non_manager_rows_and_counts_them() {
        let rows = vec![
            item("winget", "Git", "Git.Git", "2.50.0"),
            item("programs", "Old Tool", "HKLM\\Uninstall\\Old", "1.0"),
            item(
                "ms_store",
                "Calculator",
                "Microsoft.WindowsCalculator",
                "11.0",
            ),
            item("npm", "Tool", "tool", ""),
        ];
        let options = vec![PackageOptions {
            source: "winget".to_string(),
            id: "Git.Git".to_string(),
            architecture: Some("x64".to_string()),
            install_args: vec!["/VERYSILENT".to_string()],
            ..PackageOptions::default()
        }];
        let (bundle, skipped) = build_bundle(&rows, &options);
        assert_eq!(skipped, 2);
        assert_eq!(bundle.schema, BUNDLE_SCHEMA);
        assert_eq!(bundle.version, BUNDLE_VERSION);
        assert_eq!(bundle.packages.len(), 2);
        // Sorted by (source, id): npm before winget.
        assert_eq!(bundle.packages[0].source, "npm");
        assert_eq!(bundle.packages[0].version, None);
        let git = &bundle.packages[1];
        assert_eq!(git.id, "Git.Git");
        assert_eq!(git.version, Some("2.50.0".to_string()));
        assert_eq!(git.architecture, Some("x64".to_string()));
        assert_eq!(git.install_args, vec!["/VERYSILENT".to_string()]);
        assert!(git.has_options());
    }

    #[test]
    fn bundle_round_trips_through_json() {
        let rows = vec![item("cargo", "ripgrep", "ripgrep", "14.1.0")];
        let (bundle, _) = build_bundle(&rows, &[]);
        let text = serde_json::to_string_pretty(&bundle).unwrap_or_default();
        let parsed = parse_bundle(&text);
        assert_eq!(parsed, Ok(bundle));
    }

    #[test]
    fn parse_bundle_rejects_foreign_schema_and_newer_versions() {
        let foreign = r#"{"schema":"other.app.v9","version":1,"packages":[]}"#;
        assert!(parse_bundle(foreign).is_err());
        let newer = r#"{"schema":"pergo.bundle.v1","version":99,"packages":[]}"#;
        let err = parse_bundle(newer);
        assert!(err.is_err());
        let unknown_field = r#"{"schema":"pergo.bundle.v1","version":1,"packages":[{"source":"winget","id":"X","surprise":true}]}"#;
        assert!(parse_bundle(unknown_field).is_err());
        assert!(parse_bundle("not json").is_err());
    }

    #[test]
    fn validated_options_rejects_bad_entries_with_context() {
        let bundle = Bundle {
            schema: BUNDLE_SCHEMA.to_string(),
            version: BUNDLE_VERSION,
            packages: vec![BundleEntry {
                source: "winget".to_string(),
                id: "Git.Git".to_string(),
                location: Some("relative\\path".to_string()),
                ..BundleEntry::default()
            }],
        };
        let err = bundle.validated_options();
        let Err(message) = err else {
            panic!("relative location must be rejected");
        };
        assert!(message.starts_with("winget:Git.Git:"), "got: {message}");
    }

    #[test]
    fn partition_separates_already_installed_case_insensitively() {
        let bundle = Bundle {
            schema: BUNDLE_SCHEMA.to_string(),
            version: BUNDLE_VERSION,
            packages: vec![
                BundleEntry {
                    source: "winget".to_string(),
                    id: "git.git".to_string(),
                    ..BundleEntry::default()
                },
                BundleEntry {
                    source: "cargo".to_string(),
                    id: "ripgrep".to_string(),
                    ..BundleEntry::default()
                },
            ],
        };
        let installed = vec![item("winget", "Git", "Git.Git", "2.50.0")];
        let (install, already) = bundle.partition_installed(&installed);
        assert_eq!(already.len(), 1);
        assert_eq!(already[0].id, "git.git");
        assert_eq!(install.len(), 1);
        assert_eq!(install[0].id, "ripgrep");
        assert_eq!(install[0].to_package().available, "");
    }
}
