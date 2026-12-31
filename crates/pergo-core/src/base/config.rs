//! Settings stored in `pergo.config.json` in the Pergo data folder.

use crate::base::model::Package;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Largest minimum release age accepted in settings.
pub const MAX_RELEASE_AGE_DAYS: u32 = 365;

/// Largest backup retention in days accepted in settings.
pub const MAX_BACKUP_RETENTION_DAYS: u32 = 365;

/// Largest saved-log retention in days accepted in settings.
pub const MAX_LOG_RETENTION_DAYS: u32 = 365;

/// Default main-window size in logical pixels: width and height.
pub const DEFAULT_WINDOW_SIZE: [f32; 2] = [1180.0, 760.0];

/// Minimum main-window size in logical pixels: width and height.
pub const MIN_WINDOW_SIZE: [f32; 2] = [900.0, 560.0];

/// Largest saved main-window dimension accepted in settings.
const MAX_WINDOW_SIZE: f32 = 10_000.0;

/// Largest share of a display's usable area the window may take at startup.
/// On a small laptop screen (high display scaling, short usable height) the
/// requested size shrinks to this share instead of filling the whole screen.
const WINDOW_FIT_FRACTION: f32 = 0.85;

/// Fit a requested main-window size inside a display's usable area.
///
/// Each dimension is capped at `WINDOW_FIT_FRACTION` of the usable size,
/// but never below the minimum window size, and never above the usable size
/// itself. A non-positive or non-finite usable size (no display reported)
/// leaves the requested size clamped to the usual bounds.
pub fn fit_window_size(desired: [f32; 2], visible: [f32; 2]) -> [f32; 2] {
    let fit_dim = |want: f32, min: f32, usable: f32| -> f32 {
        let want = if want.is_finite() && want > 0.0 {
            want
        } else {
            min
        };
        if !usable.is_finite() || usable <= 0.0 {
            return want.clamp(min, MAX_WINDOW_SIZE);
        }
        let floor = min.min(usable);
        let cap = (usable * WINDOW_FIT_FRACTION).max(floor);
        want.clamp(floor, cap)
    };
    [
        fit_dim(desired[0], MIN_WINDOW_SIZE[0], visible[0]),
        fit_dim(desired[1], MIN_WINDOW_SIZE[1], visible[1]),
    ]
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum AutoSelect {
    #[default]
    None,
    All,
}

/// Which colour scheme the window follows: the Windows system setting, or
/// an explicit light/dark variant. The active theme variant (light or dark)
/// is selected to match.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ColorScheme {
    #[default]
    System,
    Light,
    Dark,
}

/// Glass material behind the translucent cards.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BackdropMaterial {
    /// Live blur of the windows behind (default; glassier, heavier on the GPU).
    #[default]
    Acrylic,
    /// Fast, wallpaper-tinted Mica (no blur; subtle on dark wallpapers).
    Mica,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    pub enabled_managers: Vec<String>,
    /// One-time migration marker: `cargo` joined the source checkboxes
    /// after first release, when its Caches row always showed. Configs
    /// without the marker gain `cargo` in `enabled_managers` once, so
    /// existing installs keep their row until they untick it.
    #[serde(default)]
    pub cargo_source_migrated: bool,
    pub auto_select: AutoSelect,
    pub confirm_before_update: bool,
    pub stop_on_error: bool,
    /// Ask Windows for administrator rights when the GUI starts.
    #[serde(default = "default_run_as_admin")]
    pub run_as_admin: bool,
    /// Legacy single theme path, migrated into `theme_light`/`theme_dark`
    /// on first load after the split. Kept so old config files still parse.
    #[serde(default)]
    pub theme: Option<String>,
    /// Theme file for the light variant. `None` uses the built-in light theme.
    #[serde(default)]
    pub theme_light: Option<String>,
    /// Theme file for the dark variant. `None` uses the built-in theme.
    #[serde(default)]
    pub theme_dark: Option<String>,
    /// Colour scheme selection: system, light, or dark.
    #[serde(default)]
    pub color_scheme: ColorScheme,
    /// Glass material behind the translucent cards: live-blur Acrylic
    /// (default) or fast wallpaper-tinted Mica.
    #[serde(default)]
    pub backdrop: BackdropMaterial,
    /// Card/frame translucency override (0.2..=1.0). `None` uses the
    /// per-mode defaults.
    #[serde(default)]
    pub glass_opacity: Option<f32>,
    /// Font family for the GUI. `None` uses the built-in default.
    #[serde(default)]
    pub font_family: Option<String>,
    /// Interface font size as a percentage of the default (100). Scales
    /// the window rem size, so the three rem text tiers (12, 13 and 15 px
    /// at 100) grow and shrink together. Clamped to 80..=130 on load.
    #[serde(default = "default_font_scale_percent")]
    pub font_scale_percent: u32,
    /// Packages hidden from the Upgrades list, kept out of updates.
    #[serde(default)]
    pub hidden_packages: Vec<HiddenPackage>,
    /// Optional extra table columns that are shown, namespaced per view.
    #[serde(default)]
    pub extra_columns: Vec<String>,
    /// Saved table column widths, namespaced per view (`updates.name`).
    #[serde(default)]
    pub column_widths: BTreeMap<String, f32>,
    /// Saved table column order per view (`updates` -> column keys).
    #[serde(default)]
    pub column_order: BTreeMap<String, Vec<String>>,
    /// Hidden table columns, namespaced per view (`updates.id`).
    #[serde(default)]
    pub hidden_columns: Vec<String>,
    /// Hide and block upgrades whose release date is younger than this.
    /// `0` turns the policy off.
    #[serde(default)]
    pub min_release_age_days: u32,
    /// Last-set per-manager supply-chain cooldown days, parallel to
    /// `sources::supply_chain::POLICIES`. Empty means none set yet, so
    /// the settings inputs seed from `min_release_age_days`.
    #[serde(default)]
    pub supply_chain_days: Vec<u32>,
    /// Check GitHub Releases for a newer Pergo version at startup.
    #[serde(default = "default_check_updates")]
    pub check_updates_on_start: bool,
    /// Show the details pane beside the package and install tables.
    #[serde(default = "default_show_preview")]
    pub show_preview: bool,
    /// Ask before uninstalling programs or deleting items.
    #[serde(default = "default_run_as_admin")]
    pub confirm_before_uninstall: bool,
    /// Export registry keys to the backup folder before deleting them.
    #[serde(default = "default_run_as_admin")]
    pub backup_before_delete: bool,
    /// Delete backup files older than this many days. `0` keeps them forever.
    #[serde(default = "default_backup_retention_days")]
    pub backup_retention_days: u32,
    /// Write each session log to the logs folder in the data folder.
    #[serde(default)]
    pub auto_save_logs: bool,
    /// Delete saved logs older than this many days. `0` keeps them forever.
    #[serde(default = "default_log_retention_days")]
    pub log_retention_days: u32,
    /// Include system components in the Installed list.
    #[serde(default)]
    pub show_system_components: bool,
    /// Recent task durations in milliseconds, keyed by operation (for
    /// example `step:Cache`, `item:Upgrade:winget`, `scan-updates:winget`).
    /// Used to estimate progress on long tasks that report no fraction.
    #[serde(default)]
    pub task_durations: BTreeMap<String, u64>,
    /// Sidebar collapsed to an icon rail.
    #[serde(default)]
    pub sidebar_collapsed: bool,
    /// Last saved main-window size in logical pixels: width and height.
    #[serde(default)]
    pub window_size: Option<[f32; 2]>,
    /// Last folder scanned on the Disk usage tab (profile by default).
    #[serde(default)]
    pub disk_root: Option<PathBuf>,
    /// Rank Disk usage tiles by file count instead of allocated size.
    #[serde(default)]
    pub disk_files_metric: bool,
    /// Show apparent lengths instead of allocated bytes on Disk usage.
    #[serde(default)]
    pub disk_apparent_size: bool,
    /// Count hidden entries in Disk usage totals.
    #[serde(default = "default_include_hidden")]
    pub disk_include_hidden: bool,
    /// Nesting levels drawn on the Disk usage treemap.
    #[serde(default = "default_disk_depth")]
    pub disk_max_depth: u32,
    /// Colour Disk usage tiles by last-modified age instead of category.
    #[serde(default)]
    pub disk_age_mode: bool,
    /// Allow mutating agent commands (`pergo agent plan`/`apply` and
    /// the MCP tools). Off by default: an agent can read everything,
    /// but nothing changes on the system until the user opts in here.
    #[serde(default)]
    pub agent_allow_mutations: bool,
}

fn default_include_hidden() -> bool {
    true
}

fn default_disk_depth() -> u32 {
    3
}

fn default_show_preview() -> bool {
    true
}

fn default_check_updates() -> bool {
    true
}

/// A package the user hid from the Upgrades list.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct HiddenPackage {
    pub name: String,
    pub id: String,
    pub source: String,
}

fn default_run_as_admin() -> bool {
    true
}

fn default_backup_retention_days() -> u32 {
    5
}

fn default_log_retention_days() -> u32 {
    5
}

fn default_font_scale_percent() -> u32 {
    100
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled_managers: vec![
                "winget".to_string(),
                "scoop".to_string(),
                "choco".to_string(),
                "uv".to_string(),
                "npm".to_string(),
                "pnpm".to_string(),
                "yarn".to_string(),
                "bun".to_string(),
                "pip".to_string(),
                "pipx".to_string(),
                "uvtool".to_string(),
                "dotnet".to_string(),
                "cargo".to_string(),
                "programs".to_string(),
                "ms_store".to_string(),
            ],
            cargo_source_migrated: true,
            auto_select: AutoSelect::None,
            confirm_before_update: true,
            stop_on_error: false,
            run_as_admin: true,
            theme: None,
            theme_light: None,
            theme_dark: None,
            color_scheme: ColorScheme::System,
            backdrop: BackdropMaterial::Acrylic,
            glass_opacity: None,
            font_family: None,
            font_scale_percent: 100,
            hidden_packages: Vec::new(),
            extra_columns: Vec::new(),
            column_widths: BTreeMap::new(),
            column_order: BTreeMap::new(),
            hidden_columns: Vec::new(),
            min_release_age_days: 0,
            supply_chain_days: Vec::new(),
            check_updates_on_start: true,
            show_preview: true,
            confirm_before_uninstall: true,
            backup_before_delete: true,
            backup_retention_days: default_backup_retention_days(),
            auto_save_logs: false,
            log_retention_days: default_log_retention_days(),
            show_system_components: false,
            task_durations: BTreeMap::new(),
            sidebar_collapsed: false,
            window_size: None,
            disk_root: None,
            disk_files_metric: false,
            disk_apparent_size: false,
            disk_include_hidden: true,
            disk_max_depth: default_disk_depth(),
            disk_age_mode: false,
            agent_allow_mutations: false,
        }
    }
}

impl Config {
    /// Folder that holds the settings, backups, themes, and cache.
    pub fn dir() -> PathBuf {
        crate::base::storage::dir()
    }

    /// Settings file path in the data folder.
    pub fn path() -> PathBuf {
        Self::dir().join("pergo.config.json")
    }

    /// Rewrite saved theme paths after the data folder moves. Themes inside
    /// the old `themes` folder follow the folder; VS Code themes keep their
    /// original path.
    pub fn relocate_theme_paths(&mut self, old_themes: &Path, new_themes: &Path) {
        for slot in [&mut self.theme, &mut self.theme_light, &mut self.theme_dark] {
            if let Some(path) = slot.as_deref()
                && let Ok(rest) = Path::new(path).strip_prefix(old_themes)
            {
                *slot = Some(new_themes.join(rest).to_string_lossy().into_owned());
            }
        }
    }

    /// Read settings from `pergo.config.json`, or use defaults.
    pub fn load() -> Self {
        let mut config = fs::read_to_string(Self::path())
            .ok()
            .and_then(|text| serde_json::from_str::<Config>(&text).ok())
            .unwrap_or_default();
        config.normalize();
        config
    }

    /// Saved main-window size in logical pixels, clamped to usable bounds.
    /// `None` when no valid size was saved.
    pub fn saved_window_size(&self) -> Option<[f32; 2]> {
        let [width, height] = self.window_size?;
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return None;
        }
        Some([
            width.clamp(MIN_WINDOW_SIZE[0], MAX_WINDOW_SIZE),
            height.clamp(MIN_WINDOW_SIZE[1], MAX_WINDOW_SIZE),
        ])
    }

    /// Clamp values and normalize manager names.
    pub fn normalize(&mut self) {
        self.min_release_age_days = self.min_release_age_days.min(MAX_RELEASE_AGE_DAYS);
        self.font_scale_percent = match self.font_scale_percent {
            0 => 100,
            value => value.clamp(80, 130),
        };
        for days in &mut self.supply_chain_days {
            *days = (*days).min(MAX_RELEASE_AGE_DAYS);
        }
        self.backup_retention_days = self.backup_retention_days.min(MAX_BACKUP_RETENTION_DAYS);
        self.log_retention_days = self.log_retention_days.min(MAX_LOG_RETENTION_DAYS);
        self.window_size = self.saved_window_size();
        self.enabled_managers = self
            .enabled_managers
            .iter()
            .map(|m| match m.as_str() {
                "Winget" | "winget" => "winget".to_string(),
                "Scoop" | "scoop" => "scoop".to_string(),
                "Chocolatey" | "choco" | "chocolatey" => "choco".to_string(),
                ".NET" | "dotnet" => "dotnet".to_string(),
                "uv tool" | "uv-tool" | "uvtool" => "uvtool".to_string(),
                other => other.to_lowercase(),
            })
            .collect();
        if !self.cargo_source_migrated {
            if !self.enabled_managers.iter().any(|m| m == "cargo") {
                self.enabled_managers.push("cargo".to_string());
            }
            self.cargo_source_migrated = true;
        }
    }

    pub fn save(&self) {
        let _ = crate::base::util::write_json_atomic_pretty(&Self::path(), self);
    }

    pub fn is_manager_enabled(&self, name: &str) -> bool {
        self.enabled_managers.iter().any(|m| m == name)
    }

    /// True when the optional column is enabled, with the view scope first
    /// (`updates.publisher`) and the old unscoped key as a fallback.
    pub fn is_extra_column(&self, key: &str) -> bool {
        self.extra_columns.iter().any(|k| k == key)
    }

    /// True when an optional column is enabled for one view.
    pub fn is_extra_column_in(&self, scope: &str, key: &str) -> bool {
        self.is_extra_column(&format!("{scope}.{key}")) || self.is_extra_column(key)
    }

    /// True when a table column is hidden for one view. The scoped key is
    /// preferred; the unscoped key is accepted for older or hand-edited files.
    pub fn is_column_hidden(&self, scope: &str, key: &str) -> bool {
        self.hidden_columns
            .iter()
            .any(|k| k == &format!("{scope}.{key}") || k == key)
    }

    /// True when a column is shown for one view. Base columns are visible
    /// unless hidden; optional extra columns must also be enabled.
    pub fn is_column_visible(&self, scope: &str, key: &str, extra: bool) -> bool {
        if self.is_column_hidden(scope, key) {
            return false;
        }
        !extra || self.is_extra_column_in(scope, key)
    }

    /// Show or hide any column for one view. Optional extra columns are kept
    /// in `extra_columns` when shown, so old config files behave the same.
    pub fn set_column_visible(&mut self, scope: &str, key: &str, visible: bool, extra: bool) {
        let full = format!("{scope}.{key}");
        self.hidden_columns.retain(|k| k != &full && k != key);
        if extra {
            self.extra_columns.retain(|k| k != &full && k != key);
        }
        if visible {
            if extra {
                self.extra_columns.push(full);
            }
        } else {
            self.hidden_columns.push(full);
        }
    }

    /// Show or hide every column of one view. Without extras, all base and
    /// optional columns are listed.
    pub fn toggle_all_columns(
        &mut self,
        scope: &str,
        defaults: &[&str],
        extras: &[&str],
        visible: bool,
    ) {
        let mut seen: Vec<&str> = Vec::new();
        for key in defaults.iter().chain(extras.iter()) {
            if seen.contains(key) {
                continue;
            }
            seen.push(key);
            let full = format!("{scope}.{key}");
            self.hidden_columns.retain(|k| k != &full && k != *key);
            if extras.contains(key) {
                self.extra_columns.retain(|k| k != &full && k != *key);
            }
            if visible {
                if extras.contains(key) {
                    self.extra_columns.push(full);
                }
            } else {
                self.hidden_columns.push(full);
            }
        }
    }

    /// Full column order for one view, including hidden columns. Saved order
    /// is kept for known keys; new keys are appended in their default order.
    pub fn column_order_for(&self, scope: &str, defaults: &[&str], extras: &[&str]) -> Vec<String> {
        let mut order = Vec::new();
        let mut add = |key: &str| {
            if (defaults.contains(&key) || extras.contains(&key)) && !order.iter().any(|k| k == key)
            {
                order.push(key.to_string());
            }
        };
        if let Some(saved) = self.column_order.get(scope) {
            for key in saved {
                add(key);
            }
        }
        for key in defaults.iter().chain(extras.iter()) {
            add(key);
        }
        // ID always sits immediately after Name when both are present.
        if let (Some(name_pos), Some(id_pos)) = (
            order.iter().position(|k| k == "name"),
            order.iter().position(|k| k == "id"),
        ) && id_pos != name_pos + 1
        {
            let id = order.remove(id_pos);
            order.insert(name_pos + 1, id);
        }
        order
    }

    /// Visible columns for one view, in saved order.
    pub fn visible_columns_for(
        &self,
        scope: &str,
        defaults: &[&str],
        extras: &[&str],
    ) -> Vec<String> {
        self.column_order_for(scope, defaults, extras)
            .into_iter()
            .filter(|key| self.is_column_visible(scope, key, extras.contains(&key.as_str())))
            .collect()
    }

    /// Move a column one place up or down in the saved order for one view.
    /// Move `key` to just before `target` in the saved order for `scope`
    /// (drag-and-drop reordering in the Columns popover).
    pub fn move_column_before(
        &mut self,
        scope: &str,
        defaults: &[&str],
        extras: &[&str],
        key: &str,
        target: &str,
    ) {
        if key == target {
            return;
        }
        let mut order = self.column_order_for(scope, defaults, extras);
        let (Some(from), Some(mut to)) = (
            order.iter().position(|k| k == key),
            order.iter().position(|k| k == target),
        ) else {
            return;
        };
        let item = order.remove(from);
        if from < to {
            to -= 1;
        }
        order.insert(to, item);
        self.column_order.insert(scope.to_string(), order);
    }

    /// Saved width for a table column, namespaced per view with an unscoped
    /// fallback for configs from older versions.
    pub fn column_width(&self, scope: &str, key: &str) -> Option<f32> {
        self.column_widths
            .get(&format!("{scope}.{key}"))
            .or_else(|| self.column_widths.get(key))
            .copied()
    }

    /// Save a column width for one view.
    pub fn set_column_width(&mut self, scope: &str, key: &str, width: f32) {
        self.column_widths
            .insert(format!("{scope}.{key}"), (width * 10.0).round() / 10.0);
    }

    pub fn is_hidden(&self, source: &str, id: &str) -> bool {
        self.hidden_packages
            .iter()
            .any(|p| p.source == source && p.id == id)
    }

    pub fn hide_package(&mut self, pkg: &Package) {
        if !self.is_hidden(&pkg.source, &pkg.id) {
            self.hidden_packages.push(HiddenPackage {
                name: pkg.name.clone(),
                id: pkg.id.clone(),
                source: pkg.source.clone(),
            });
        }
    }

    pub fn restore_package(&mut self, source: &str, id: &str) {
        self.hidden_packages
            .retain(|p| !(p.source == source && p.id == id));
    }
}

#[cfg(test)]
mod tests {
    use super::{BackdropMaterial, ColorScheme, Config};

    #[test]
    fn old_config_defaults_to_run_as_admin() {
        let old = r#"{"enabled_managers":["winget"],"auto_select":"none","confirm_before_update":true,"stop_on_error":false}"#;
        let parsed = serde_json::from_str::<Config>(old);
        assert!(parsed.is_ok());
        assert!(parsed.is_ok_and(|c| c.run_as_admin
            && c.min_release_age_days == 0
            && c.supply_chain_days.is_empty()));
    }

    #[test]
    fn old_config_gets_new_safe_defaults() {
        let old = r#"{"enabled_managers":["winget"],"auto_select":"none","confirm_before_update":true,"stop_on_error":false}"#;
        let parsed = serde_json::from_str::<Config>(old).unwrap_or_default();
        assert!(parsed.confirm_before_uninstall);
        assert!(parsed.backup_before_delete);
        assert_eq!(parsed.backup_retention_days, 5);
        assert!(!parsed.auto_save_logs);
        assert_eq!(parsed.log_retention_days, 5);
        assert!(!parsed.show_system_components);
        assert_eq!(parsed.column_order.len(), 0);
        assert_eq!(parsed.hidden_columns.len(), 0);
        assert_eq!(parsed.extra_columns.len(), 0);
    }

    #[test]
    fn backup_retention_roundtrip() {
        let mut config = Config::default();
        assert_eq!(config.backup_retention_days, 5);
        config.backup_retention_days = 30;
        let text = serde_json::to_string(&config).unwrap_or_default();
        let loaded: Config = serde_json::from_str(&text).unwrap_or_default();
        assert_eq!(loaded.backup_retention_days, 30);
        config.backup_retention_days = 0;
        let loaded: Config =
            serde_json::from_str(&serde_json::to_string(&config).unwrap_or_default())
                .unwrap_or_default();
        assert_eq!(loaded.backup_retention_days, 0);
    }

    #[test]
    fn log_settings_roundtrip() {
        let mut config = Config::default();
        assert!(!config.auto_save_logs);
        assert_eq!(config.log_retention_days, 5);
        config.auto_save_logs = true;
        config.log_retention_days = 30;
        let text = serde_json::to_string(&config).unwrap_or_default();
        let loaded: Config = serde_json::from_str(&text).unwrap_or_default();
        assert!(loaded.auto_save_logs);
        assert_eq!(loaded.log_retention_days, 30);
        config.log_retention_days = 0;
        let loaded: Config =
            serde_json::from_str(&serde_json::to_string(&config).unwrap_or_default())
                .unwrap_or_default();
        assert_eq!(loaded.log_retention_days, 0);
    }

    #[test]
    fn release_age_policy_roundtrip() {
        let config = Config {
            min_release_age_days: 7,
            supply_chain_days: vec![4, 0, 30],
            ..Config::default()
        };
        let text = serde_json::to_string(&config).unwrap_or_default();
        let loaded: Config = serde_json::from_str(&text).unwrap_or_default();
        assert_eq!(loaded.min_release_age_days, 7);
        assert_eq!(loaded.supply_chain_days, vec![4, 0, 30]);
    }

    #[test]
    fn supply_chain_days_clamped_on_normalize() {
        let mut config = Config {
            supply_chain_days: vec![4, 99_999],
            ..Config::default()
        };
        config.normalize();
        assert_eq!(
            config.supply_chain_days,
            vec![4, super::MAX_RELEASE_AGE_DAYS]
        );
    }

    #[test]
    fn font_scale_roundtrip_and_clamp() {
        let config = Config {
            font_scale_percent: 120,
            ..Config::default()
        };
        let text = serde_json::to_string(&config).unwrap_or_default();
        let loaded: Config = serde_json::from_str(&text).unwrap_or_default();
        assert_eq!(loaded.font_scale_percent, 120);

        let mut config = Config {
            font_scale_percent: 500,
            ..Config::default()
        };
        config.normalize();
        assert_eq!(config.font_scale_percent, 130);

        let mut config = Config {
            font_scale_percent: 0,
            ..Config::default()
        };
        config.normalize();
        assert_eq!(config.font_scale_percent, 100);

        let old = r#"{"enabled_managers":["winget"],"auto_select":"none","confirm_before_update":true,"stop_on_error":false}"#;
        let parsed: Config = serde_json::from_str(old).unwrap_or_default();
        assert_eq!(parsed.font_scale_percent, 100);
    }

    #[test]
    fn hidden_packages_roundtrip() {
        use crate::base::model::Package;
        let mut config = Config::default();
        let pkg = Package {
            name: "PowerShell".to_string(),
            id: "Microsoft.PowerShell".to_string(),
            current: "7.6".to_string(),
            available: "7.7".to_string(),
            source: "winget".to_string(),
            selected: false,
        };
        config.hide_package(&pkg);
        let text = serde_json::to_string(&config).unwrap_or_default();
        let loaded: Config = serde_json::from_str(&text).unwrap_or_default();
        assert!(loaded.is_hidden("winget", "Microsoft.PowerShell"));
        config.restore_package("winget", "Microsoft.PowerShell");
        assert!(!config.is_hidden("winget", "Microsoft.PowerShell"));
    }

    #[test]
    fn default_sources_include_programs_and_store() {
        let config = Config::default();
        assert!(config.is_manager_enabled("programs"));
        assert!(config.is_manager_enabled("ms_store"));
    }

    #[test]
    fn scoped_columns_do_not_collide() {
        let mut config = Config::default();
        config.set_column_width("installed", "name", 210.0);
        config.set_column_width("updates", "name", 120.0);
        assert_eq!(config.column_width("installed", "name"), Some(210.0));
        assert_eq!(config.column_width("updates", "name"), Some(120.0));
        assert_eq!(config.column_width("caches", "name"), None);
        config.set_column_visible("installed", "scope", true, true);
        assert!(config.is_extra_column_in("installed", "scope"));
        assert!(!config.is_extra_column_in("autorun", "scope"));
    }

    #[test]
    fn column_order_and_hidden_roundtrip() {
        let mut config = Config::default();
        config.move_column_before(
            "updates",
            &["name", "id", "version"],
            &["publisher"],
            "version",
            "id",
        );
        config.set_column_visible("updates", "id", false, false);
        config.set_column_visible("updates", "publisher", true, true);
        let text = serde_json::to_string(&config).unwrap_or_default();
        let loaded: Config = serde_json::from_str(&text).unwrap_or_default();
        // ID is enforced immediately after Name even though it was saved last.
        assert_eq!(
            loaded.column_order_for("updates", &["name", "id", "version"], &["publisher"]),
            vec!["name", "id", "version", "publisher"]
        );
        assert!(loaded.is_column_hidden("updates", "id"));
        assert!(!loaded.is_column_visible("updates", "id", false));
        assert!(loaded.is_column_visible("updates", "publisher", true));
        assert_eq!(
            loaded.visible_columns_for("updates", &["name", "id", "version"], &["publisher"]),
            vec!["name", "version", "publisher"]
        );
    }

    #[test]
    fn new_columns_append_to_saved_order() {
        let mut config = Config::default();
        config.column_order.insert(
            "updates".to_string(),
            vec!["version".to_string(), "name".to_string()],
        );
        let order = config.column_order_for("updates", &["name", "id", "version"], &["publisher"]);
        assert_eq!(order, vec!["version", "name", "id", "publisher"]);
    }

    #[test]
    fn toggle_all_columns_shows_and_hides_every_column() {
        let mut config = Config::default();
        config.toggle_all_columns("installed", &["name", "id"], &["scope"], false);
        assert!(!config.is_column_visible("installed", "name", false));
        assert!(!config.is_column_visible("installed", "scope", true));
        assert!(!config.is_extra_column_in("installed", "scope"));
        config.toggle_all_columns("installed", &["name", "id"], &["scope"], true);
        assert!(config.is_column_visible("installed", "name", false));
        assert!(config.is_column_visible("installed", "scope", true));
        assert!(config.is_extra_column_in("installed", "scope"));
        assert!(
            config
                .visible_columns_for("installed", &["name", "id"], &["scope"])
                .iter()
                .all(|k| k != "other")
        );
        assert!(!config.is_column_visible("autorun", "scope", true));
    }

    #[test]
    fn update_check_defaults_on_and_roundtrips() {
        let old: Config = serde_json::from_str(
            r#"{"enabled_managers":[],"auto_select":"none","confirm_before_update":true,"stop_on_error":false}"#,
        )
        .unwrap_or_default();
        assert!(old.check_updates_on_start);
        let config = Config {
            check_updates_on_start: false,
            ..Config::default()
        };
        let loaded: Config =
            serde_json::from_str(&serde_json::to_string(&config).unwrap_or_default())
                .unwrap_or_default();
        assert!(!loaded.check_updates_on_start);
    }

    #[test]
    fn sidebar_collapsed_defaults_false_and_roundtrips() {
        let old: Config = serde_json::from_str(
            r#"{"enabled_managers":[],"auto_select":"none","confirm_before_update":true,"stop_on_error":false}"#,
        )
        .unwrap_or_default();
        assert!(!old.sidebar_collapsed);
        let config = Config {
            sidebar_collapsed: true,
            ..Config::default()
        };
        let loaded: Config =
            serde_json::from_str(&serde_json::to_string(&config).unwrap_or_default())
                .unwrap_or_default();
        assert!(loaded.sidebar_collapsed);
    }

    #[test]
    fn relocate_theme_paths_moves_imported_themes_only() {
        use std::path::Path;
        let mut config = Config {
            theme_light: Some(r"C:\old\themes\light.json".to_string()),
            theme_dark: Some(r"C:\vscode\dark.json".to_string()),
            ..Config::default()
        };
        config.relocate_theme_paths(Path::new(r"C:\old\themes"), Path::new(r"C:\new\themes"));
        assert_eq!(
            config.theme_light.as_deref(),
            Some(r"C:\new\themes\light.json")
        );
        assert_eq!(config.theme_dark.as_deref(), Some(r"C:\vscode\dark.json"));
    }

    #[test]
    fn window_size_roundtrips_and_clamps() {
        use super::{DEFAULT_WINDOW_SIZE, MIN_WINDOW_SIZE};
        let old: Config = serde_json::from_str(
            r#"{"enabled_managers":[],"auto_select":"none","confirm_before_update":true,"stop_on_error":false}"#,
        )
        .unwrap_or_default();
        assert_eq!(old.saved_window_size(), None);
        assert_eq!(DEFAULT_WINDOW_SIZE, [1180.0, 760.0]);
        let config = Config {
            window_size: Some([1400.0, 900.0]),
            ..Config::default()
        };
        let loaded: Config =
            serde_json::from_str(&serde_json::to_string(&config).unwrap_or_default())
                .unwrap_or_default();
        assert_eq!(loaded.saved_window_size(), Some([1400.0, 900.0]));
        let small = Config {
            window_size: Some([400.0, 200.0]),
            ..Config::default()
        };
        assert_eq!(small.saved_window_size(), Some(MIN_WINDOW_SIZE));
        let bad = Config {
            window_size: Some([f32::NAN, 800.0]),
            ..Config::default()
        };
        assert_eq!(bad.saved_window_size(), None);
    }

    #[test]
    fn fit_window_size_caps_to_usable_area() {
        use super::{DEFAULT_WINDOW_SIZE, MIN_WINDOW_SIZE, fit_window_size};
        // Large display: the requested size stands.
        assert_eq!(
            fit_window_size(DEFAULT_WINDOW_SIZE, [2560.0, 1440.0]),
            DEFAULT_WINDOW_SIZE
        );
        // 14 inch laptop at 150% scaling: 1280 px wide, about 672 px usable
        // above the taskbar. The window keeps a margin on every side instead
        // of filling the usable area.
        let fitted = fit_window_size(DEFAULT_WINDOW_SIZE, [1280.0, 672.0]);
        assert!((fitted[0] - 1088.0).abs() < 0.01, "{fitted:?}");
        assert!((fitted[1] - 571.2).abs() < 0.01, "{fitted:?}");
        // Usable area below the minimum window size: never exceed it.
        assert_eq!(
            fit_window_size(DEFAULT_WINDOW_SIZE, [800.0, 500.0]),
            [800.0, 500.0]
        );
        // No display reported: fall back to the clamped request.
        assert_eq!(
            fit_window_size(DEFAULT_WINDOW_SIZE, [0.0, 0.0]),
            DEFAULT_WINDOW_SIZE
        );
        assert_eq!(
            fit_window_size([100.0, 100.0], [0.0, f32::NAN]),
            MIN_WINDOW_SIZE
        );
    }

    #[test]
    fn cargo_source_migrates_once_for_old_configs() {
        // Config saved before cargo had a checkbox: gains it, enabled.
        let old: Config = serde_json::from_str(
            r#"{"enabled_managers":["winget"],"auto_select":"none","confirm_before_update":true,"stop_on_error":false}"#,
        )
        .unwrap_or_default();
        assert!(!old.cargo_source_migrated);
        let mut migrated = old;
        migrated.normalize();
        assert!(migrated.cargo_source_migrated);
        assert!(migrated.is_manager_enabled("cargo"));
        // Unticking it afterwards sticks: the migration does not re-add.
        migrated.enabled_managers.retain(|name| name != "cargo");
        migrated.normalize();
        assert!(!migrated.is_manager_enabled("cargo"));
        // Fresh configs start with cargo enabled and migrated.
        let fresh = Config::default();
        assert!(fresh.cargo_source_migrated);
        assert!(fresh.is_manager_enabled("cargo"));
    }

    #[test]
    fn appearance_fields_roundtrip_and_legacy_theme_parses() {
        let old: Config = serde_json::from_str(
            r#"{"theme":"C:\\themes\\x.json","enabled_managers":[],"auto_select":"none","confirm_before_update":true,"stop_on_error":false}"#,
        )
        .unwrap_or_default();
        assert_eq!(old.theme.as_deref(), Some(r"C:\themes\x.json"));
        assert_eq!(old.color_scheme, ColorScheme::System);
        assert_eq!(old.backdrop, BackdropMaterial::Acrylic);
        assert_eq!(old.glass_opacity, None);

        let config = Config {
            color_scheme: ColorScheme::Dark,
            backdrop: BackdropMaterial::Mica,
            glass_opacity: Some(0.7),
            theme_light: Some("light.json".to_string()),
            ..Config::default()
        };
        let loaded: Config =
            serde_json::from_str(&serde_json::to_string(&config).unwrap_or_default())
                .unwrap_or_default();
        assert_eq!(loaded.color_scheme, ColorScheme::Dark);
        assert_eq!(loaded.backdrop, BackdropMaterial::Mica);
        assert_eq!(loaded.glass_opacity, Some(0.7));
        assert_eq!(loaded.theme_light.as_deref(), Some("light.json"));
    }
}
