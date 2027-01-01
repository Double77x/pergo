//! Hold rules: hiding updates, skipping one version, or skipping major versions.

use crate::base::config::{Config, HiddenPackage, HoldRule};
use crate::base::model::Package;

/// Why a saved rule keeps a package out of the Upgrades list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// Every update is hidden.
    Hidden,
    /// The available version is the skipped one.
    SkippedVersion,
    /// The available version has a newer major version than the installed one.
    SkipMajor,
}

/// Major version of a version string: `"v2.1.0"` and `"2"` give 2,
/// `"2024.10"` gives 2024. Returns `None` when the first component is not a
/// number, such as `"nightly"` or `"latest"`.
pub fn major(version: &str) -> Option<u64> {
    let version = version.trim().trim_start_matches(['v', 'V']);
    let head = version.split(['.', '-', '+', ' ']).next()?;
    if head.is_empty() || !head.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    head.parse().ok()
}

/// Why a single rule holds `pkg` back, or `None` when it does not apply to
/// this update (for example, the user skipped 2.0.0 and 2.1.0 is available).
pub fn held_by(rule: &HiddenPackage, pkg: &Package) -> Option<Held> {
    let available = pkg.available.trim();
    if available.is_empty() {
        return None;
    }
    match rule.rule {
        HoldRule::Hide => Some(Held::Hidden),
        HoldRule::SkipVersion => {
            let skipped = rule.version.as_deref()?.trim();
            (!skipped.is_empty() && available.eq_ignore_ascii_case(skipped))
                .then_some(Held::SkippedVersion)
        }
        HoldRule::SkipMajor => {
            let current = pkg.current.trim();
            if current.is_empty() {
                return None;
            }
            match (major(current), major(available)) {
                (Some(current), Some(available)) if available <= current => None,
                // A newer major, or a version shape we cannot compare: hold.
                _ => Some(Held::SkipMajor),
            }
        }
    }
}

/// Why a saved config rule holds `pkg` back, if any.
pub fn held_in_config(config: &Config, pkg: &Package) -> Option<Held> {
    config
        .update_rule(&pkg.source, &pkg.id)
        .and_then(|rule| held_by(rule, pkg))
}

/// Short label for a saved rule, shown in the Hidden view.
pub fn rule_label(rule: &HiddenPackage) -> String {
    match rule.rule {
        HoldRule::Hide => "Hidden".to_string(),
        HoldRule::SkipVersion => {
            let version = rule
                .version
                .as_deref()
                .map(str::trim)
                .filter(|version| !version.is_empty())
                .unwrap_or("version");
            format!("Skip {version}")
        }
        HoldRule::SkipMajor => "Skip major".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Held, held_by, held_in_config, major, rule_label};
    use crate::base::config::{Config, HiddenPackage, HoldRule};
    use crate::base::model::Package;

    fn pkg(current: &str, available: &str) -> Package {
        Package {
            name: "App".to_string(),
            id: "App.Id".to_string(),
            current: current.to_string(),
            available: available.to_string(),
            source: "winget".to_string(),
            selected: false,
        }
    }

    fn rule(rule: HoldRule, version: Option<&str>) -> HiddenPackage {
        HiddenPackage {
            name: "App".to_string(),
            id: "App.Id".to_string(),
            source: "winget".to_string(),
            rule,
            version: version.map(str::to_string),
        }
    }

    #[test]
    fn major_parses_leading_number_only() {
        assert_eq!(major("2.1.0"), Some(2));
        assert_eq!(major("v3.0"), Some(3));
        assert_eq!(major("2024.10.1"), Some(2024));
        assert_eq!(major("1-beta"), Some(1));
        assert_eq!(major("nightly"), None);
        assert_eq!(major(""), None);
    }

    #[test]
    fn hide_holds_every_update() {
        let r = rule(HoldRule::Hide, None);
        assert_eq!(held_by(&r, &pkg("1.0.0", "1.0.1")), Some(Held::Hidden));
        assert_eq!(held_by(&r, &pkg("1.0.0", "9.0.0")), Some(Held::Hidden));
        assert_eq!(held_by(&r, &pkg("1.0.0", "")), None);
    }

    #[test]
    fn skip_version_holds_only_the_skipped_version() {
        let r = rule(HoldRule::SkipVersion, Some("2.0.0"));
        assert_eq!(
            held_by(&r, &pkg("1.0.0", "2.0.0")),
            Some(Held::SkippedVersion)
        );
        assert_eq!(held_by(&r, &pkg("1.0.0", "2.1.0")), None);
        assert_eq!(
            held_by(&rule(HoldRule::SkipVersion, None), &pkg("1.0.0", "2.0.0")),
            None
        );
        assert_eq!(
            held_by(
                &rule(HoldRule::SkipVersion, Some("  ")),
                &pkg("1.0.0", "2.0.0")
            ),
            None
        );
    }

    #[test]
    fn skip_major_holds_only_newer_major() {
        let r = rule(HoldRule::SkipMajor, None);
        assert_eq!(held_by(&r, &pkg("1.4.0", "1.5.0")), None);
        assert_eq!(held_by(&r, &pkg("1.4.0", "2.0.0")), Some(Held::SkipMajor));
        assert_eq!(held_by(&r, &pkg("2.0.0", "10.0.0")), Some(Held::SkipMajor));
        assert_eq!(
            held_by(&r, &pkg("nightly", "2024.1")),
            Some(Held::SkipMajor)
        );
        assert_eq!(held_by(&r, &pkg("1.0", "")), None);
        assert_eq!(held_by(&r, &pkg("", "2.0")), None);
    }

    #[test]
    fn config_lookup_uses_source_and_id() {
        let mut config = Config::default();
        let p = pkg("1.4.0", "2.0.0");
        config.skip_major(&p);
        assert_eq!(held_in_config(&config, &p), Some(Held::SkipMajor));
        let other = Package {
            id: "Other.Id".to_string(),
            ..p.clone()
        };
        assert_eq!(held_in_config(&config, &other), None);
        let same_major = pkg("1.4.0", "1.5.0");
        assert_eq!(held_in_config(&config, &same_major), None);
    }

    #[test]
    fn labels_describe_the_rule() {
        assert_eq!(rule_label(&rule(HoldRule::Hide, None)), "Hidden");
        assert_eq!(
            rule_label(&rule(HoldRule::SkipVersion, Some("2.0.0"))),
            "Skip 2.0.0"
        );
        assert_eq!(
            rule_label(&rule(HoldRule::SkipVersion, None)),
            "Skip version"
        );
        assert_eq!(rule_label(&rule(HoldRule::SkipMajor, None)), "Skip major");
    }
}
