//! Color theme files: load VS Code themes and simple flat themes, import theme
//! files, and list installed VS Code themes.
//!
//! Supported files:
//! - VS Code color themes (JSON or JSONC, with optional `include` chain and a
//!   `colors` map). Theme colors are mapped to the Pergo [`Palette`].
//! - Flat Pergo themes: `{ "name": "...", "background": "#...", "card": "#...",
//!   "overlay": "#...", "text": "#...", "accent": "#...", "danger": "#...",
//!   "success": "#..." }`. Missing keys keep the built-in values. Optional
//!   `dataCode`, `dataToolchain`, `dataApps`, `dataSystem`, `dataSynced`,
//!   `dataGit`, `dataMedia`, `dataDocuments`, `dataCache`,
//!   `dataAgentScratch` and `dataOther` keys set treemap data colours;
//!   unset slots derive from the theme anchors.

use super::theme_data::{
    BASE_DARK, BASE_LIGHT, BUILTIN_THEMES, BuiltinThemeSpec, CARD_KEYS, DANGER_KEYS, GROUND_KEYS,
    INK_KEYS, ON_SIGNAL_KEYS, OVERLAY_KEYS, SIGNAL_KEYS, SYNCED_KEYS,
};
use crate::ui::theme::{Palette, best_on, contrast_ratio, ensure_contrast, ensure_pair, luminance};
use pergo_core::base::config::{ColorScheme, Config};
pub use pergo_core::base::model::ThemeEntry;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Name shown for the built-in default theme.
pub const DEFAULT_THEME_NAME: &str = "Default";

/// Prefix of the config path for a built-in theme (`builtin:nord`). Built-in
/// themes live in code, not in files, so the config stores this id instead of
/// a path on disk and [`load_theme_with_kind`] resolves it from the table.
pub const BUILTIN_PREFIX: &str = "builtin:";

/// Flat-theme treemap data colour keys, in `Category::index` order.
const DATA_KEYS: [[&str; 2]; 16] = [
    ["dataCode", "data_code"],
    ["dataToolchain", "data_toolchain"],
    ["dataApps", "data_apps"],
    ["dataSystem", "data_system"],
    ["dataSynced", "data_synced"],
    ["dataGit", "data_git"],
    ["dataMedia", "data_media"],
    ["dataDocuments", "data_documents"],
    ["dataCache", "data_cache"],
    ["dataAgentScratch", "data_agent_scratch"],
    ["dataOther", "data_other"],
    ["dataGames", "data_games"],
    ["dataPhotos", "data_photos"],
    ["dataVirtualMachines", "data_virtual_machines"],
    ["dataDownloads", "data_downloads"],
    ["dataBackups", "data_backups"],
];

fn builtin_palette(spec: &BuiltinThemeSpec) -> Palette {
    finalize_palette(Palette {
        ground: spec.ground,
        card: spec.card,
        overlay: spec.overlay,
        ink: spec.ink,
        signal: spec.signal,
        on_signal: spec.on_signal,
        danger: spec.danger,
        on_danger: spec.on_danger,
        synced: spec.synced,
        data_colors: [0; 16],
        card_alpha: Palette::default_card_alpha(false),
        frame_alpha: Palette::default_frame_alpha(false),
    })
}

/// Built-in theme by id (the part after [`BUILTIN_PREFIX`]), when it exists.
pub fn builtin_theme(id: &str) -> Option<LoadedTheme> {
    BUILTIN_THEMES
        .iter()
        .find(|spec| spec.id == id)
        .map(|spec| LoadedTheme {
            name: spec.name.to_string(),
            palette: builtin_palette(spec),
        })
}

/// The built-in staple themes as picker entries.
pub fn builtin_themes() -> Vec<ThemeEntry> {
    BUILTIN_THEMES
        .iter()
        .map(|spec| {
            let palette = builtin_palette(spec);
            ThemeEntry {
                name: spec.name.to_string(),
                detail: "Built in".to_string(),
                path: PathBuf::from(format!("{BUILTIN_PREFIX}{}", spec.id)),
                kind: Some(spec.kind.to_string()),
                swatch: Some((palette.ground, palette.signal)),
            }
        })
        .collect()
}

/// One picker card: a light/dark variant pair when both exist (matched by
/// swapping the variant word in the label), else single entries.
#[derive(Clone, Debug)]
pub struct ThemeGroup {
    pub label: String,
    pub light: Option<ThemeEntry>,
    pub dark: Option<ThemeEntry>,
    pub other: Vec<ThemeEntry>,
}

fn entry_is_light(entry: &ThemeEntry) -> Option<bool> {
    if let Some((ground, _)) = entry.swatch {
        return Some(luminance(ground) > 0.55);
    }
    let lower = entry.name.to_lowercase();
    if lower
        .split_whitespace()
        .any(|w| w == "light" || w == "dawn")
    {
        Some(true)
    } else if lower.split_whitespace().any(|w| w == "dark" || w == "moon") {
        Some(false)
    } else {
        None
    }
}

/// Word pairs that name the two variants of one theme family: the generic
/// Light/Dark spelling, and Catppuccin's Latte (its light flavour) / Mocha
/// (its dark flavour) names.
const VARIANT_WORD_PAIRS: &[(&str, &str)] = &[("light", "dark"), ("latte", "mocha")];

fn variant_counterpart(word: &str) -> Option<&'static str> {
    VARIANT_WORD_PAIRS.iter().find_map(|&(a, b)| {
        if word.eq_ignore_ascii_case(a) {
            Some(b)
        } else if word.eq_ignore_ascii_case(b) {
            Some(a)
        } else {
            None
        }
    })
}

fn is_variant_word(word: &str) -> bool {
    variant_counterpart(word).is_some() || word.eq_ignore_ascii_case("dawn")
}

/// Rosé Pine-style asymmetric pair: `<family> Dawn` is the light variant
/// of the bare family name, which carries no variant word to swap.
fn dawn_counterpart(name: &str) -> String {
    let lower = name.to_lowercase();
    match lower.strip_suffix(" dawn") {
        Some(_) => name[..name.len() - " dawn".len()].to_lowercase(),
        None => format!("{lower} dawn"),
    }
}

fn counterpart_name(name: &str) -> Option<String> {
    let mut swapped = false;
    let parts: Vec<String> = name
        .split_whitespace()
        .map(|word| {
            if let Some(other) = variant_counterpart(word) {
                swapped = true;
                other.to_string()
            } else {
                word.to_string()
            }
        })
        .collect();
    swapped.then(|| parts.join(" ").to_lowercase())
}

fn group_label(name: &str) -> String {
    let kept: Vec<&str> = name
        .split_whitespace()
        .filter(|word| !is_variant_word(word))
        .collect();
    if kept.is_empty() {
        name.trim().to_string()
    } else {
        kept.join(" ")
    }
}

fn place_entry(group: &mut ThemeGroup, entry: ThemeEntry) {
    match entry_is_light(&entry) {
        Some(true) if group.light.is_none() => group.light = Some(entry),
        Some(false) if group.dark.is_none() => group.dark = Some(entry),
        _ => group.other.push(entry),
    }
}

/// Group discovered themes into light/dark picker cards.
pub fn theme_groups(entries: &[ThemeEntry]) -> Vec<ThemeGroup> {
    let mut used = vec![false; entries.len()];
    let mut groups = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let mut group = ThemeGroup {
            label: group_label(&entry.name),
            light: None,
            dark: None,
            other: Vec::new(),
        };
        place_entry(&mut group, entry.clone());
        let wants = [
            counterpart_name(&entry.name),
            Some(dawn_counterpart(&entry.name)),
        ];
        for want in wants.into_iter().flatten() {
            if let Some((j, partner)) = entries
                .iter()
                .enumerate()
                .find(|(j, e)| !used[*j] && e.name.to_lowercase() == want)
            {
                used[j] = true;
                place_entry(&mut group, partner.clone());
                break;
            }
        }
        groups.push(group);
    }
    groups
}

/// Name and palette read from a theme file.
#[derive(Clone, Debug)]
pub struct LoadedTheme {
    /// Display name from the theme file.
    pub name: String,
    /// Mapped palette.
    pub palette: Palette,
}

#[derive(Clone, Debug, Default)]
struct RawTheme {
    name: Option<String>,
    kind: String,
    colors: HashMap<String, String>,
}

/// Folder for imported theme files, in the Pergo data folder.
pub fn imported_dir() -> PathBuf {
    Config::dir().join("themes")
}

/// Read one theme file. Returns an error when the file is missing, is not JSON,
/// or has no colors.
pub fn load_theme(path: &Path) -> Result<LoadedTheme, String> {
    load_theme_with_kind(path, None)
}

/// Read one theme file, using `kind_hint` (a VS Code `uiTheme` value from the
/// contributing `package.json`) when the theme file itself declares no usable
/// `type`. The hint selects the base default colours and light/dark mode,
/// mirroring how VS Code resolves undefined theme colours.
pub fn load_theme_with_kind(path: &Path, kind_hint: Option<&str>) -> Result<LoadedTheme, String> {
    // Built-in themes are stored in config as `builtin:<id>`, not as files.
    if let Some(id) = path.to_str().and_then(|s| s.strip_prefix(BUILTIN_PREFIX)) {
        return builtin_theme(id).ok_or_else(|| format!("unknown theme: {id}"));
    }
    let text = read_text(path)?;
    let stripped = strip_jsonc(&text);
    let probe: ThemeProbe =
        serde_json::from_str(&stripped).map_err(|e| format!("invalid JSON: {e}"))?;
    let is_vscode = probe.colors.as_ref().is_some_and(Value::is_object) || probe.include.is_some();
    if is_vscode {
        let raw = resolve_vscode_raw(path, &probe, 0)?;
        let palette = palette_from_vscode(&raw, kind_hint);
        return Ok(LoadedTheme {
            name: raw.name.unwrap_or_else(|| file_stem(path)),
            palette,
        });
    }
    let value: Value = serde_json::from_str(&stripped).map_err(|e| format!("invalid JSON: {e}"))?;
    let Some(obj) = value.as_object() else {
        return Err("theme file is not a JSON object".to_string());
    };
    load_flat_theme(obj, &file_stem(path))
}

/// (ground, signal) colours of one theme file for picker cards.
fn theme_swatch(path: &Path, kind: Option<&str>) -> Option<(u32, u32)> {
    load_theme_with_kind(path, kind)
        .ok()
        .map(|loaded| (loaded.palette.ground, loaded.palette.signal))
}

static SYSTEM_LIGHT_CACHE: std::sync::OnceLock<
    std::sync::Mutex<Option<(bool, std::time::Instant)>>,
> = std::sync::OnceLock::new();

/// Windows light/dark mode from `AppsUseLightTheme`, cached for a few
/// seconds (no live change notification is registered).
pub fn system_is_light() -> bool {
    let cache = SYSTEM_LIGHT_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    let now = std::time::Instant::now();
    if let Ok(guard) = cache.lock()
        && let Some((light, at)) = *guard
        && at.elapsed() < std::time::Duration::from_secs(5)
    {
        return light;
    }
    let light = read_system_is_light();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((light, now));
    }
    light
}

/// Drop the cached system light/dark reading so the next check re-reads it.
pub fn refresh_system_is_light() {
    if let Some(cache) = SYSTEM_LIGHT_CACHE.get()
        && let Ok(mut guard) = cache.lock()
    {
        *guard = None;
    }
}

fn read_system_is_light() -> bool {
    use pergo_core::system::registry::{self, Root, View};
    let Some(key) = registry::open(
        Root::Hkcu,
        r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
        View::Bit64,
    ) else {
        return false;
    };
    registry::get_dword(&key, "AppsUseLightTheme") == Some(1)
}

/// Effective glass opacity as a fraction (`0.2..=1.0`), using the per-mode
/// default when no override is configured.
pub fn glass_opacity(config: &Config) -> f32 {
    config
        .glass_opacity
        .unwrap_or_else(|| Palette::default_card_alpha(effective_is_light(config)))
}

/// Effective glass opacity as a percentage, for display in settings.
pub fn glass_opacity_percent(config: &Config) -> i32 {
    (glass_opacity(config) * 100.).round() as i32
}

/// Whether the effective palette should be the light variant.
pub fn effective_is_light(config: &Config) -> bool {
    match config.color_scheme {
        ColorScheme::Light => true,
        ColorScheme::Dark => false,
        ColorScheme::System => system_is_light(),
    }
}

/// Palette and display name for the config's active variant: the selected
/// theme file for the effective mode, else the built-in palette for that
/// mode. A configured glass opacity overrides the per-mode alphas.
pub fn effective_palette(config: &Config) -> (Palette, String) {
    let light = effective_is_light(config);
    let slot = if light {
        &config.theme_light
    } else {
        &config.theme_dark
    };
    let loaded = slot
        .as_deref()
        .and_then(|path| load_theme(Path::new(path)).ok())
        .filter(|theme| theme.palette.is_light() == light);
    let (mut palette, name) = match loaded {
        Some(theme) => (theme.palette.clone(), theme.name.clone()),
        None => (
            if light {
                Palette::light_default()
            } else {
                Palette::default()
            },
            DEFAULT_THEME_NAME.to_string(),
        ),
    };
    if let Some(opacity) = config.glass_opacity {
        palette = palette.with_glass_opacity(opacity);
    }
    (palette, name)
}

/// The fields of a VS Code theme file this loader needs. Everything else
/// (notably the usually large `tokenColors`) is skipped without building a DOM.
#[derive(serde::Deserialize)]
struct ThemeProbe {
    name: Option<Value>,
    #[serde(rename = "type", default)]
    kind: Option<Value>,
    include: Option<Value>,
    colors: Option<Value>,
}

/// Import a theme file into the data folder's `themes` folder and return its new path
/// and loaded palette. Invalid theme files are rejected. The file is saved in
/// the flat Pergo format so `include` chains stay self-contained.
pub fn import_theme(src: &Path) -> Result<(PathBuf, LoadedTheme), String> {
    let loaded = load_theme(src)?;
    let dir = imported_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("could not create theme folder: {e}"))?;
    let dest = dir.join(import_name(src));
    let p = &loaded.palette;
    let theme = serde_json::json!({
        "name": &loaded.name,
        "background": hex(p.ground),
        "card": hex(p.card),
        "overlay": hex(p.overlay),
        "text": hex(p.ink),
        "accent": hex(p.signal),
        "onAccent": hex(p.on_signal),
        "danger": hex(p.danger),
        "onDanger": hex(p.on_danger),
        "success": hex(p.synced),
    });
    let text = serde_json::to_string_pretty(&theme)
        .map_err(|e| format!("could not write theme file: {e}"))?;
    fs::write(&dest, text).map_err(|e| format!("could not write theme file: {e}"))?;
    Ok((dest, loaded))
}

fn hex(value: u32) -> String {
    format!("#{:06x}", value & 0x00ff_ffff)
}

/// Display name from a theme file, used for the Settings row.
pub fn theme_title(path: &Path) -> String {
    theme_name(path).unwrap_or_else(|| file_stem(path))
}

/// List built-in themes, imported theme files and VS Code themes found on
/// this PC. A VS Code theme whose name matches a built-in staple is hidden:
/// the built-in card covers it, and showing both would duplicate the row.
/// Imported files stay listed (they are the user's own deletable copies).
pub fn all_themes() -> Vec<ThemeEntry> {
    let mut out = builtin_themes();
    let builtin_names: HashSet<String> = out
        .iter()
        .map(|entry| entry.name.trim().to_lowercase())
        .collect();
    out.extend(imported_themes());
    out.extend(
        vscode_themes()
            .into_iter()
            .filter(|entry| !builtin_names.contains(&entry.name.trim().to_lowercase())),
    );
    sort_theme_entries(&mut out);
    out
}

/// Sort theme rows by display name, then by source.
pub fn sort_theme_entries(entries: &mut [ThemeEntry]) {
    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.detail.cmp(&b.detail))
    });
}

/// Theme files in the data folder's `themes` folder.
pub fn imported_themes() -> Vec<ThemeEntry> {
    let dir = imported_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        if !is_json || !path.is_file() {
            continue;
        }
        let loaded = load_theme(&path).ok();
        let name = loaded
            .as_ref()
            .map_or_else(|| theme_title(&path), |theme| theme.name.clone());
        let swatch = loaded
            .as_ref()
            .map(|theme| (theme.palette.ground, theme.palette.signal));
        out.push(ThemeEntry {
            name,
            detail: "Imported".to_string(),
            path,
            kind: None,
            swatch,
        });
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// Themes from VS Code and common VS Code forks installed for this user.
pub fn vscode_themes() -> Vec<ThemeEntry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for root in vscode_extension_roots() {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let hidden = dir
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'));
            if hidden {
                continue;
            }
            collect_extension_themes(&dir, &mut seen, &mut out);
        }
    }
    sort_theme_entries(&mut out);
    out
}

fn collect_extension_themes(dir: &Path, seen: &mut HashSet<PathBuf>, out: &mut Vec<ThemeEntry>) {
    let pkg_path = dir.join("package.json");
    let Ok(text) = fs::read_to_string(&pkg_path) else {
        return;
    };
    let Ok(json) = serde_json::from_str::<Value>(&strip_jsonc(&text)) else {
        return;
    };
    let Some(themes) = json
        .pointer("/contributes/themes")
        .and_then(Value::as_array)
    else {
        return;
    };
    let nls = load_nls(dir);
    let display = json.get("displayName").and_then(Value::as_str).map_or_else(
        || {
            json.get("name")
                .and_then(Value::as_str)
                .unwrap_or("VS Code")
                .to_string()
        },
        |v| localize(v, &nls).to_string(),
    );
    for theme in themes {
        let Some(rel) = theme.get("path").and_then(Value::as_str) else {
            continue;
        };
        let path = dir.join(rel);
        if !path.is_file() || !seen.insert(path.clone()) {
            continue;
        }
        let label = theme
            .get("label")
            .and_then(Value::as_str)
            .map(|v| localize(v, &nls).to_string())
            .or_else(|| theme.get("id").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| file_stem(&path));
        let kind = theme
            .get("uiTheme")
            .and_then(Value::as_str)
            .or_else(|| theme.get("type").and_then(Value::as_str))
            .map(str::to_string);
        let swatch = theme_swatch(&path, kind.as_deref());
        out.push(ThemeEntry {
            name: label,
            detail: format!("VS Code · {display}"),
            path,
            kind,
            swatch,
        });
    }
}

fn load_nls(dir: &Path) -> Map<String, Value> {
    let path = dir.join("package.nls.json");
    let Ok(text) = fs::read_to_string(path) else {
        return Map::new();
    };
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn localize<'a>(text: &'a str, nls: &'a Map<String, Value>) -> &'a str {
    let Some(key) = text.strip_prefix('%').and_then(|s| s.strip_suffix('%')) else {
        return text;
    };
    nls.get(key).and_then(Value::as_str).unwrap_or(text)
}

fn vscode_extension_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut add = |path: PathBuf| {
        if path.is_dir() && !roots.contains(&path) {
            roots.push(path);
        }
    };
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let home = PathBuf::from(home);
        for dir in [
            ".vscode/extensions",
            ".vscode-insiders/extensions",
            ".cursor/extensions",
            ".windsurf/extensions",
            ".vscode-oss/extensions",
        ] {
            add(home.join(dir));
        }
    }
    let install_names = [
        "Microsoft VS Code",
        "Microsoft VS Code Insiders",
        "Cursor",
        "Windsurf",
        "VSCodium",
    ];
    for base_env in ["LOCALAPPDATA", "PROGRAMFILES", "PROGRAMFILES(X86)"] {
        let Some(base) = std::env::var_os(base_env) else {
            continue;
        };
        let base = PathBuf::from(base);
        let parent = if base_env == "LOCALAPPDATA" {
            base.join("Programs")
        } else {
            base
        };
        for name in install_names {
            let install = parent.join(name);
            let direct = install.join("resources").join("app").join("extensions");
            if direct.is_dir() {
                add(direct);
                continue;
            }
            // Newer VS Code builds keep the app in a version folder.
            let Ok(entries) = fs::read_dir(&install) else {
                continue;
            };
            for entry in entries.flatten() {
                let candidate = entry
                    .path()
                    .join("resources")
                    .join("app")
                    .join("extensions");
                if candidate.is_dir() {
                    add(candidate);
                    break;
                }
            }
        }
    }
    roots
}

fn resolve_vscode_raw(path: &Path, probe: &ThemeProbe, depth: usize) -> Result<RawTheme, String> {
    if depth > 8 {
        return Err("theme include chain is too deep".to_string());
    }
    let mut raw = match probe.include.as_ref().and_then(Value::as_str) {
        Some(include) => {
            let base = path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join(include);
            let base_probe: ThemeProbe = serde_json::from_str(&strip_jsonc(&read_text(&base)?))
                .map_err(|e| format!("invalid JSON: {e}"))?;
            resolve_vscode_raw(&base, &base_probe, depth + 1)?
        }
        None => RawTheme::default(),
    };
    if let Some(name) = probe.name.as_ref().and_then(Value::as_str) {
        raw.name = Some(name.to_string());
    }
    if let Some(kind) = probe.kind.as_ref().and_then(Value::as_str) {
        raw.kind = kind.to_string();
    }
    if let Some(colors) = probe.colors.as_ref().and_then(Value::as_object) {
        for (key, value) in colors {
            match value {
                Value::String(text) => {
                    raw.colors.insert(key.clone(), text.clone());
                }
                // VS Code: null unsets the colour, so a theme on an include
                // chain can remove a base value; the base defaults then apply.
                Value::Null => {
                    raw.colors.remove(key);
                }
                _ => {}
            }
        }
    }
    Ok(raw)
}

/// Light/dark flavour of a VS Code theme, from its `uiTheme` package.json
/// value (`vs`, `vs-dark`, `hc-black`, `hc-light`) or its file `type`
/// (`light`, `dark`, ...). Both spellings are accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ThemeKind {
    Light,
    Dark,
    HcLight,
    HcBlack,
}

impl ThemeKind {
    fn is_light(self) -> bool {
        matches!(self, Self::Light | Self::HcLight)
    }
}

fn theme_kind(value: &str) -> Option<ThemeKind> {
    let normalized: String = value
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect();
    if normalized.contains("hclight") {
        Some(ThemeKind::HcLight)
    } else if normalized.contains("hcblack") {
        Some(ThemeKind::HcBlack)
    } else if normalized == "vs" || normalized.starts_with("light") {
        Some(ThemeKind::Light)
    } else if normalized == "vsdark" || normalized.starts_with("dark") {
        Some(ThemeKind::Dark)
    } else {
        None
    }
}

fn base_color(key: &str, light: bool) -> Option<u32> {
    let table = if light { BASE_LIGHT } else { BASE_DARK };
    table
        .iter()
        .find(|(k, _)| *k == key)
        .and_then(|(_, v)| parse_color(v))
}

/// Apply readability floors that VS Code themes do not guarantee on their
/// own: surface separation, body-text contrast, and text-on-accent pairs.
fn finalize_palette(mut p: Palette) -> Palette {
    let light = p.is_light();
    p.card_alpha = Palette::default_card_alpha(light);
    p.frame_alpha = Palette::default_frame_alpha(light);
    if contrast_ratio(p.card, p.ground) < 1.02 {
        p.card = shift(p.card, if light { -0.06 } else { 0.06 });
    }
    if contrast_ratio(p.overlay, p.card) < 1.02 {
        p.overlay = shift(p.overlay, if light { -0.06 } else { 0.06 });
    }
    for _ in 0..2 {
        p.ink = ensure_contrast(p.ink, p.ground, 4.5);
        p.ink = ensure_contrast(p.ink, p.card, 4.5);
    }
    p.signal = ensure_contrast(p.signal, p.ground, 3.0);
    let (fg, bg) = ensure_pair(p.on_signal, p.signal, 4.5);
    p.on_signal = fg;
    p.signal = bg;
    p.danger = ensure_contrast(p.danger, p.ground, 3.0);
    let (fg, bg) = ensure_pair(p.on_danger, p.danger, 4.5);
    p.on_danger = fg;
    p.danger = bg;
    p.synced = ensure_contrast(p.synced, p.ground, 4.5);
    // Treemap data colours: keep explicit slots (flat themes), derive
    // the rest from the finished anchors so every theme's data
    // palette sits in its own hue family.
    let derived = Palette::derive_data_colors(p.signal, p.danger, p.synced, light);
    for (slot, fallback) in p.data_colors.iter_mut().zip(derived) {
        if *slot == 0 {
            *slot = fallback;
        }
    }
    p
}

fn palette_from_vscode(raw: &RawTheme, kind_hint: Option<&str>) -> Palette {
    let default = Palette::default();
    let kind = kind_hint
        .and_then(theme_kind)
        .or_else(|| theme_kind(&raw.kind));
    let raw_rgba = |key: &str| raw.colors.get(key).and_then(|v| parse_color_rgba(v));
    // First usable chain colour: every theme value in the chain wins over
    // every base default (alpha below 0.15 counts as unset); base defaults
    // only fill in when the theme defines none of the chain.
    let pick = |chain: &[&str], light: bool, backdrop: u32| -> Option<u32> {
        for key in chain {
            if let Some((color, alpha)) = raw_rgba(key).filter(|(_, a)| *a >= 0.15) {
                return Some(blend_over(color, alpha, backdrop));
            }
        }
        for key in chain {
            if let Some(color) = base_color(key, light) {
                return Some(color);
            }
        }
        None
    };
    let tentative_light = kind.map_or_else(
        || {
            GROUND_KEYS
                .iter()
                .find_map(|k| raw_rgba(k).filter(|(_, a)| *a >= 0.15))
                .is_some_and(|(c, _)| luminance(c) > 0.55)
        },
        ThemeKind::is_light,
    );
    let ground_backdrop = if tentative_light {
        0x00ff_ffff
    } else {
        0x0000_0000
    };
    let ground =
        pick(GROUND_KEYS, tentative_light, ground_backdrop).unwrap_or(if tentative_light {
            0x00f3_f3f3
        } else {
            default.ground
        });
    let light = kind.map_or_else(|| luminance(ground) > 0.55, ThemeKind::is_light);
    let card = pick(CARD_KEYS, light, ground)
        .unwrap_or_else(|| shift(ground, if light { -0.05 } else { 0.05 }));
    let overlay = pick(OVERLAY_KEYS, light, ground).unwrap_or(card);
    let ink =
        pick(INK_KEYS, light, ground).unwrap_or(if light { 0x001a_1a1a } else { default.ink });
    let signal = pick(SIGNAL_KEYS, light, ground).unwrap_or(default.signal);
    let on_signal = pick(ON_SIGNAL_KEYS, light, ground).unwrap_or_else(|| best_on(signal));
    let danger = pick(DANGER_KEYS, light, ground).unwrap_or(default.danger);
    let synced = pick(SYNCED_KEYS, light, ground).unwrap_or(default.synced);
    finalize_palette(Palette {
        ground,
        card,
        overlay,
        ink,
        signal,
        on_signal,
        danger,
        on_danger: best_on(danger),
        synced,
        data_colors: [0; 16],
        card_alpha: Palette::default_card_alpha(false),
        frame_alpha: Palette::default_frame_alpha(false),
    })
}

fn load_flat_theme(obj: &Map<String, Value>, fallback_name: &str) -> Result<LoadedTheme, String> {
    let default = Palette::default();
    let get = |keys: &[&str]| -> Option<u32> {
        keys.iter()
            .find_map(|key| obj.get(*key).and_then(Value::as_str).and_then(parse_color))
    };
    let has_any = [
        "background",
        "ground",
        "card",
        "overlay",
        "text",
        "ink",
        "foreground",
        "signal",
        "accent",
        "primary",
        "danger",
        "error",
        "synced",
        "success",
    ]
    .iter()
    .any(|key| obj.contains_key(*key));
    if !has_any {
        return Err("No colours found in theme file".to_string());
    }
    let ground_given = get(&["background", "ground"]);
    let card_given = get(&["card"]);
    // Missing surfaces derive from the ground so a light flat theme does not
    // end up with the dark built-in card colours.
    let light = ground_given
        .or(card_given)
        .is_some_and(|c| luminance(c) > 0.55);
    let ground = ground_given.unwrap_or(if light { 0x00f3_f3f3 } else { default.ground });
    let card = card_given.unwrap_or_else(|| shift(ground, if light { -0.05 } else { 0.05 }));
    let overlay = get(&["overlay"]).unwrap_or(card);
    let ink = get(&["text", "ink", "foreground"]).unwrap_or(if light {
        0x001a_1a1a
    } else {
        default.ink
    });
    let signal = get(&["signal", "accent", "primary"]).unwrap_or(default.signal);
    let on_signal = get(&["onSignal", "on_signal", "onAccent"]).unwrap_or_else(|| best_on(signal));
    let danger = get(&["danger", "error"]).unwrap_or(default.danger);
    let on_danger =
        get(&["onDanger", "on_danger", "dangerForeground"]).unwrap_or_else(|| best_on(danger));
    let synced = get(&["synced", "success"]).unwrap_or(default.synced);
    // Optional treemap data colours per category (Category::index
    // order); missing slots derive in finalize_palette.
    let mut data_colors = [0u32; 16];
    for (slot, keys) in data_colors.iter_mut().zip(DATA_KEYS) {
        *slot = get(&keys).unwrap_or(0);
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .map_or_else(|| fallback_name.to_string(), str::to_string);
    Ok(LoadedTheme {
        name,
        palette: finalize_palette(Palette {
            ground,
            card,
            overlay,
            ink,
            signal,
            on_signal,
            danger,
            on_danger,
            synced,
            data_colors,
            card_alpha: Palette::default_card_alpha(light),
            frame_alpha: Palette::default_frame_alpha(light),
        }),
    })
}

fn read_text(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("could not read theme file: {e}"))
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Theme")
        .to_string()
}

fn theme_name(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&strip_jsonc(&text)).ok()?;
    value
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn import_name(src: &Path) -> String {
    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("theme");
    let cleaned: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('_');
    let cleaned = if cleaned.is_empty() { "theme" } else { cleaned };
    format!("{cleaned}.json")
}

/// Parse `#RGB`, `#RGBA`, `#RRGGBB` and `#RRGGBBAA` values; alpha is ignored.
pub fn parse_color(text: &str) -> Option<u32> {
    parse_color_rgba(text).map(|(color, _)| color)
}

/// Parse a hex colour with its alpha (1.0 when the value has none).
fn parse_color_rgba(text: &str) -> Option<(u32, f32)> {
    let hex = text.trim().strip_prefix('#')?;
    if !hex.is_ascii() {
        return None;
    }
    let pair =
        |start: usize| -> Option<u32> { u32::from_str_radix(&hex[start..start + 2], 16).ok() };
    let nibble = |start: usize| -> Option<u32> {
        u32::from_str_radix(&hex[start..=start], 16)
            .ok()
            .map(|v| v * 17)
    };
    match hex.len() {
        3 | 4 => {
            let r = nibble(0)?;
            let g = nibble(1)?;
            let b = nibble(2)?;
            let a = if hex.len() == 4 {
                nibble(3)? as f32 / 255.0
            } else {
                1.0
            };
            Some(((r << 16) | (g << 8) | b, a))
        }
        6 | 8 => {
            let r = pair(0)?;
            let g = pair(2)?;
            let b = pair(4)?;
            let a = if hex.len() == 8 {
                pair(6)? as f32 / 255.0
            } else {
                1.0
            };
            Some(((r << 16) | (g << 8) | b, a))
        }
        _ => None,
    }
}

/// Composite a translucent colour over an opaque backdrop.
fn blend_over(color: u32, alpha: f32, backdrop: u32) -> u32 {
    if alpha >= 0.999 {
        return color;
    }
    let channel = |shift: u32| -> u32 {
        let fg = ((color >> shift) & 0xff) as f32;
        let bg = ((backdrop >> shift) & 0xff) as f32;
        (fg * alpha + bg * (1.0 - alpha)).round().clamp(0.0, 255.0) as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// Change brightness by `amount` (positive lightens, negative darkens).
fn shift(hex: u32, amount: f32) -> u32 {
    let mix = |channel: u32| -> u32 {
        let value = channel as f32;
        let target = if amount >= 0.0 { 255.0 } else { 0.0 };
        (value + (target - value) * amount.abs()).clamp(0.0, 255.0) as u32
    };
    (mix((hex >> 16) & 0xff) << 16) | (mix((hex >> 8) & 0xff) << 8) | mix(hex & 0xff)
}

/// Remove JSONC comments and trailing commas so `serde_json` can read the file.
/// Works on bytes: every marker is ASCII, and ASCII bytes never occur inside
/// a multi-byte UTF-8 sequence, so string contents stay intact.
fn strip_jsonc(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            out.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => {
                in_string = true;
                out.push(b);
                i += 1;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
            }
            b',' if trailing_comma_follow(bytes, i) => {
                i += 1; // drop the comma; following space/comments are handled next
            }
            _ => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

/// True when the comma at `i` is followed only by whitespace and comments
/// before a closing bracket.
fn trailing_comma_follow(bytes: &[u8], i: usize) -> bool {
    let mut j = i + 1;
    while j < bytes.len() {
        match bytes[j] {
            b if b.is_ascii_whitespace() => j += 1,
            b'/' if bytes.get(j + 1) == Some(&b'/') => {
                j += 2;
                while j < bytes.len() && bytes[j] != b'\n' {
                    j += 1;
                }
            }
            b'/' if bytes.get(j + 1) == Some(&b'*') => {
                j += 2;
                while j + 1 < bytes.len() && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                    j += 1;
                }
                j = (j + 2).min(bytes.len());
            }
            b'}' | b']' => return true,
            _ => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{
        RawTheme, ThemeKind, load_theme, palette_from_vscode, parse_color, strip_jsonc, theme_kind,
    };
    use crate::ui::theme::contrast_ratio;
    use std::collections::HashMap;

    #[test]
    fn parses_hex_colors() {
        assert_eq!(parse_color("#fff"), Some(0x00ff_ffff));
        assert_eq!(parse_color("#1e1f22"), Some(0x001e_1f22));
        assert_eq!(parse_color("#7cafffaa"), Some(0x007c_afff));
        assert_eq!(parse_color("#0000"), Some(0x0000_0000));
        assert_eq!(parse_color("nope"), None);
    }

    #[test]
    fn strips_jsonc_comments_and_trailing_commas() {
        let raw = r##"{
            // line comment
            "name": "Test", /* block */
            "colors": { "editor.background": "#123456", },
            "list": [1, 2,],
        }"##;
        let value: serde_json::Value =
            serde_json::from_str(&strip_jsonc(raw)).unwrap_or(serde_json::Value::Null);
        assert_eq!(
            value.get("colors").and_then(|c| c.get("editor.background")),
            Some(&serde_json::Value::String("#123456".to_string()))
        );
    }

    #[test]
    fn maps_vscode_colors_to_palette() {
        let mut colors = HashMap::new();
        for (key, value) in [
            ("editor.background", "#222436"),
            ("sideBar.background", "#1e2030"),
            ("menu.background", "#191a2a"),
            ("editor.foreground", "#c8d3f5"),
            ("activityBarBadge.background", "#3b63cf"),
            ("activityBarBadge.foreground", "#ffffff"),
            ("errorForeground", "#ff757f"),
            ("gitDecoration.addedResourceForeground", "#c3e88d"),
        ] {
            colors.insert(key.to_string(), value.to_string());
        }
        let raw = RawTheme {
            name: Some("Moonlight".to_string()),
            kind: "dark".to_string(),
            colors,
        };
        let p = palette_from_vscode(&raw, None);
        assert_eq!(p.ground, 0x0022_2436);
        assert_eq!(p.card, 0x001e_2030);
        assert_eq!(p.overlay, 0x0019_1a2a);
        assert_eq!(p.ink, 0x00c8_d3f5);
        // Badge colour lightened one 5% step so it reaches 3:1 on the ground.
        assert_eq!(p.signal, 0x0045_6bd1);
        assert_eq!(p.on_signal, 0x00ff_ffff);
        assert_eq!(p.danger, 0x00ff_757f);
        assert_eq!(p.synced, 0x00c3_e88d);
        assert!(!p.is_light());
    }

    fn raw_theme(kind: &str, pairs: &[(&str, &str)]) -> RawTheme {
        RawTheme {
            name: None,
            kind: kind.to_string(),
            colors: pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        }
    }

    #[test]
    fn theme_kind_accepts_uithme_and_file_spellings() {
        assert_eq!(theme_kind("vs"), Some(ThemeKind::Light));
        assert_eq!(theme_kind("VS"), Some(ThemeKind::Light));
        assert_eq!(theme_kind("vs-dark"), Some(ThemeKind::Dark));
        assert_eq!(theme_kind("hc-black"), Some(ThemeKind::HcBlack));
        assert_eq!(theme_kind("hc-light"), Some(ThemeKind::HcLight));
        assert_eq!(theme_kind("light"), Some(ThemeKind::Light));
        assert_eq!(theme_kind("dark"), Some(ThemeKind::Dark));
        assert_eq!(theme_kind(""), None);
    }

    #[test]
    fn minimal_light_theme_uses_light_base_defaults() {
        let raw = raw_theme(
            "",
            &[
                ("editor.background", "#FFFFFF"),
                ("editor.foreground", "#111111"),
            ],
        );
        let p = palette_from_vscode(&raw, Some("vs"));
        assert!(p.is_light());
        assert_eq!(p.ground, 0x00ff_ffff);
        assert_eq!(p.card, 0x00f8_f8f8);
        assert_eq!(p.signal, 0x0000_5fb8);
        assert!(contrast_ratio(p.synced, p.ground) >= 4.5);
        assert!(contrast_ratio(p.on_danger, p.danger) >= 4.5);
    }

    #[test]
    fn minimal_dark_theme_uses_dark_base_defaults() {
        let raw = raw_theme("", &[("editor.background", "#101010")]);
        let p = palette_from_vscode(&raw, Some("vs-dark"));
        assert!(!p.is_light());
        assert_eq!(p.ground, 0x0010_1010);
        assert_eq!(p.ink, 0x00cc_cccc);
        assert_eq!(p.signal, 0x0000_78d4);
    }

    #[test]
    fn hc_light_hint_classifies_light_without_a_file_type() {
        let raw = raw_theme("", &[]);
        let p = palette_from_vscode(&raw, Some("hc-light"));
        assert!(p.is_light());
        assert_eq!(p.ground, 0x00ff_ffff);
    }

    #[test]
    fn alpha_colours_blend_over_the_ground() {
        let raw = raw_theme(
            "dark",
            &[
                ("editor.background", "#202020"),
                ("sideBar.background", "#FFFFFF80"),
            ],
        );
        let p = palette_from_vscode(&raw, None);
        assert_eq!(p.card, 0x0090_9090);
    }

    #[test]
    fn near_transparent_colours_fall_back_to_base_defaults() {
        let raw = raw_theme(
            "dark",
            &[
                ("editor.background", "#202020"),
                ("sideBar.background", "#FFFFFF08"),
            ],
        );
        let p = palette_from_vscode(&raw, None);
        assert_eq!(p.card, 0x0018_1818);
    }

    #[test]
    fn unreadable_pairs_are_tuned_to_contrast() {
        let raw = raw_theme(
            "dark",
            &[
                ("editor.background", "#808080"),
                ("sideBar.background", "#787878"),
                ("foreground", "#828282"),
                ("errorForeground", "#7F7F7F"),
                ("button.background", "#7F7F7F"),
            ],
        );
        let p = palette_from_vscode(&raw, None);
        assert!(contrast_ratio(p.ink, p.ground) >= 4.5);
        assert!(contrast_ratio(p.on_signal, p.signal) >= 4.5);
        assert!(contrast_ratio(p.on_danger, p.danger) >= 4.5);
    }

    #[test]
    fn strip_jsonc_preserves_string_contents() {
        let raw = r#"{"a": "text, } // kept", "b": [1,], "c": "say \"hi\", ]"}"#;
        let value: serde_json::Value =
            serde_json::from_str(&strip_jsonc(raw)).unwrap_or(serde_json::Value::Null);
        assert_eq!(
            value.get("a").and_then(serde_json::Value::as_str),
            Some("text, } // kept")
        );
        assert_eq!(
            value.get("c").and_then(serde_json::Value::as_str),
            Some("say \"hi\", ]")
        );
        assert_eq!(
            value
                .get("b")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len),
            1
        );
    }

    #[test]
    fn include_null_removes_the_base_colour() {
        let dir = std::env::temp_dir().join(format!("pergo-theme-include-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            std::fs::create_dir_all(&dir).is_ok(),
            "create theme test dir"
        );
        let base = dir.join("base.json");
        let child = dir.join("child.json");
        assert!(
            std::fs::write(
                &base,
                r##"{"name":"Base","type":"dark","colors":{"editor.background":"#112233","sideBar.background":"#445566"}}"##,
            )
            .is_ok(),
            "write base theme"
        );
        assert!(
            std::fs::write(
                &child,
                r##"{"name":"Child","include":"./base.json","colors":{"editor.background":null,"sideBar.background":"#667788"}}"##,
            )
            .is_ok(),
            "write child theme"
        );
        let loaded = load_theme(&child).unwrap_or_else(|e| panic!("load child theme: {e}"));
        assert_eq!(loaded.name, "Child");
        // Null removed the base file's #112233 (otherwise the ground would be
        // that colour); the ground falls to the child's sidebar colour, and
        // the card takes the child's sidebar override too.
        assert_eq!(loaded.palette.ground, 0x0066_7788);
        // Card started at the same colour and was nudged apart for elevation.
        assert_eq!(loaded.palette.card, 0x006f_7f8f);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn groups_light_dark_pairs_by_swapped_label() {
        use super::{ThemeEntry, theme_groups};
        use std::path::PathBuf;
        let entry = |name: &str, ground: u32| ThemeEntry {
            name: name.to_string(),
            detail: "VS Code · Test".to_string(),
            path: PathBuf::from(name),
            kind: None,
            swatch: Some((ground, 0x0000_0000)),
        };
        let entries = vec![
            entry("Dark Modern", 0x001f_1f1f),
            entry("Light Modern", 0x00ff_ffff),
            entry("Catppuccin Latte", 0x00ef_f1f5),
            entry("Catppuccin Mocha", 0x001e_1e2e),
            entry("Catppuccin Frappé", 0x0030_3446),
            entry("Catppuccin Macchiato", 0x0024_273a),
            entry("Rosé Pine", 0x0019_1724),
            entry("Rosé Pine Dawn", 0x00fa_f4ed),
            entry("Moonlight", 0x0022_2436),
            entry("Solo Light", 0x00ff_ffff),
        ];
        let groups = theme_groups(&entries);
        let paired = groups
            .iter()
            .find(|g| g.label == "Modern")
            .unwrap_or_else(|| panic!("expected a Modern pair group: {groups:?}"));
        assert!(paired.light.is_some());
        assert!(paired.dark.is_some());
        // Catppuccin's Latte/Mocha flavour names pair up like Light/Dark.
        let catppuccin = groups
            .iter()
            .find(|g| g.label == "Catppuccin")
            .unwrap_or_else(|| panic!("expected a Catppuccin pair group: {groups:?}"));
        assert_eq!(
            catppuccin.light.as_ref().map(|e| e.name.as_str()),
            Some("Catppuccin Latte")
        );
        assert_eq!(
            catppuccin.dark.as_ref().map(|e| e.name.as_str()),
            Some("Catppuccin Mocha")
        );
        // The extra Catppuccin flavours are dark-only cards of their own:
        // pairing them into the Latte/Mocha card would make one flavour
        // silently overwrite the others when the card is picked.
        for flavour in ["Frappé", "Macchiato"] {
            let label = format!("Catppuccin {flavour}");
            let group = groups
                .iter()
                .find(|g| g.label == label)
                .unwrap_or_else(|| panic!("expected a {label} group: {groups:?}"));
            assert!(group.dark.is_some() && group.light.is_none(), "{label}");
        }
        // Rosé Pine Dawn is the light variant of the bare Rosé Pine name.
        let rose_pine = groups
            .iter()
            .find(|g| g.label == "Rosé Pine")
            .unwrap_or_else(|| panic!("expected a Rosé Pine pair group: {groups:?}"));
        assert_eq!(
            rose_pine.light.as_ref().map(|e| e.name.as_str()),
            Some("Rosé Pine Dawn")
        );
        assert_eq!(
            rose_pine.dark.as_ref().map(|e| e.name.as_str()),
            Some("Rosé Pine")
        );
        assert!(
            groups
                .iter()
                .any(|g| g.label == "Moonlight" && g.dark.is_some())
        );
        assert!(
            groups
                .iter()
                .any(|g| g.label == "Solo" && g.light.is_some())
        );
    }

    #[test]
    fn builtin_staple_themes_load_with_readable_contrast() {
        use super::{builtin_theme, builtin_themes, load_theme};
        use std::collections::HashSet;
        use std::path::Path;

        let entries = builtin_themes();
        assert!(
            entries.len() >= 10,
            "expected the staple set, got {entries:?}"
        );
        let mut names = HashSet::new();
        for entry in &entries {
            assert!(names.insert(entry.name.clone()), "duplicate {}", entry.name);
            let suffix = entry
                .path
                .to_str()
                .and_then(|s| s.strip_prefix(super::BUILTIN_PREFIX))
                .unwrap_or_else(|| panic!("builtin path for {}", entry.name));
            let loaded = load_theme(&entry.path)
                .unwrap_or_else(|e| panic!("load built-in {}: {e}", entry.name));
            assert_eq!(loaded.name, entry.name);
            assert_eq!(
                builtin_theme(suffix).map(|theme| theme.palette),
                Some(loaded.palette.clone())
            );
            let p = &loaded.palette;
            assert!(
                contrast_ratio(p.ink, p.ground) >= 4.49,
                "{} ink on ground",
                entry.name
            );
            assert!(
                contrast_ratio(p.ink, p.card) >= 4.49,
                "{} ink on card",
                entry.name
            );
            assert!(
                contrast_ratio(p.on_signal, p.signal) >= 4.49,
                "{} text on signal",
                entry.name
            );
            assert!(
                contrast_ratio(p.on_danger, p.danger) >= 4.49,
                "{} text on danger",
                entry.name
            );
            assert!(
                contrast_ratio(p.synced, p.ground) >= 4.49,
                "{} synced on ground",
                entry.name
            );
            assert!(
                p.data_colors.iter().all(|color| *color != 0),
                "{} data colours derived",
                entry.name
            );
            assert_eq!(entry.swatch, Some((p.ground, p.signal)), "{}", entry.name);
            let expect_light = matches!(
                entry.name.as_str(),
                "Catppuccin Latte" | "Gruvbox Light" | "Solarized Light" | "Rosé Pine Dawn"
            );
            assert_eq!(p.is_light(), expect_light, "{}", entry.name);
            assert_eq!(
                entry.kind.as_deref(),
                Some(if expect_light { "vs" } else { "vs-dark" }),
                "{}",
                entry.name
            );
        }
        // The paired families (Catppuccin by flavour name, the others by
        // Light/Dark) group into one card each with both variants.
        let groups = super::theme_groups(&entries);
        for label in ["Catppuccin", "Gruvbox", "Solarized", "Rosé Pine"] {
            let group = groups
                .iter()
                .find(|g| g.label == label)
                .unwrap_or_else(|| panic!("missing {label} pair group"));
            assert!(
                group.light.is_some() && group.dark.is_some(),
                "{label} pair"
            );
        }
        for label in ["Catppuccin Frappé", "Catppuccin Macchiato"] {
            let group = groups
                .iter()
                .find(|g| g.label == label)
                .unwrap_or_else(|| panic!("missing {label} card"));
            assert!(
                group.dark.is_some() && group.light.is_none() && group.other.is_empty(),
                "{label} stands alone as a dark-only card"
            );
        }
        // Official background colours survive the readability tuning.
        for (id, ground) in [
            ("nord", 0x002e_3440),
            ("catppuccin-mocha", 0x001e_1e2e),
            ("catppuccin-latte", 0x00ef_f1f5),
            ("catppuccin-frappe", 0x0030_3446),
            ("catppuccin-macchiato", 0x0024_273a),
            ("dracula", 0x0028_2a36),
            ("gruvbox-dark", 0x0028_2828),
            ("gruvbox-light", 0x00fb_f1c7),
            ("solarized-dark", 0x0000_2b36),
            ("solarized-light", 0x00fd_f6e3),
            ("tokyo-night", 0x001a_1b26),
            ("rose-pine", 0x0019_1724),
            ("rose-pine-dawn", 0x00fa_f4ed),
            ("one-dark", 0x0028_2c34),
        ] {
            let loaded = load_theme(Path::new(&format!("builtin:{id}")))
                .unwrap_or_else(|e| panic!("load builtin:{id}: {e}"));
            assert_eq!(loaded.palette.ground, ground, "builtin:{id}");
        }
        assert!(load_theme(Path::new("builtin:no-such-theme")).is_err());

        // A `builtin:` config path resolves through the startup palette path.
        let mut config = pergo_core::base::config::Config::default();
        config.color_scheme = pergo_core::base::config::ColorScheme::Dark;
        config.theme_dark = Some("builtin:nord".to_string());
        let (palette, name) = super::effective_palette(&config);
        assert_eq!(name, "Nord");
        assert_eq!(palette.ground, 0x002e_3440);
    }

    #[test]
    fn flat_theme_data_colours_override_and_derive() {
        let obj = serde_json::json!({
            "name": "Data Test",
            "background": "#101012",
            "accent": "#fb923c",
            "dataCode": "#112233",
            "data_cache": "#445566"
        });
        let loaded = super::load_flat_theme(
            obj.as_object().unwrap_or_else(|| panic!("object")),
            "fallback",
        )
        .unwrap_or_else(|e| panic!("flat theme: {e}"));
        let colors = loaded.palette.data_colors;
        assert_eq!(colors[0], 0x0011_2233, "explicit dataCode slot kept");
        assert_eq!(colors[8], 0x0044_5566, "explicit data_cache slot kept");
        assert!(
            colors.iter().all(|color| *color != 0),
            "unset slots derived: {colors:06x?}"
        );
    }

    #[test]
    fn glass_opacity_scales_frame_with_card_and_reaches_solid_cards() {
        use crate::ui::theme::Palette;

        let dark = Palette::default().with_glass_opacity(0.58);
        assert!((dark.card_alpha - 0.58).abs() < 1e-6);
        assert!((dark.frame_alpha - 0.38).abs() < 1e-6);
        let light = Palette::light_default().with_glass_opacity(0.76);
        assert!((light.card_alpha - 0.76).abs() < 1e-6);
        assert!((light.frame_alpha - 0.50).abs() < 1e-6);
        let solid = Palette::light_default().with_glass_opacity(1.0);
        assert!((solid.card_alpha - 1.0).abs() < 1e-6);
        assert!(solid.frame_alpha > 0.6 && solid.frame_alpha < 0.7);
    }

    #[test]
    fn glass_opacity_defaults_and_override_follow_color_scheme() {
        use super::{effective_palette, glass_opacity_percent};
        use pergo_core::base::config::{ColorScheme, Config};

        let mut config = Config {
            color_scheme: ColorScheme::Dark,
            ..Config::default()
        };
        assert_eq!(glass_opacity_percent(&config), 58);
        config.color_scheme = ColorScheme::Light;
        assert_eq!(glass_opacity_percent(&config), 76);
        config.color_scheme = ColorScheme::Dark;
        config.glass_opacity = Some(0.7);
        assert_eq!(glass_opacity_percent(&config), 70);
        let (palette, _) = effective_palette(&config);
        assert!((palette.card_alpha - 0.7).abs() < 1e-6);
        let expected_frame = 0.7 * (0.38 / 0.58);
        assert!((palette.frame_alpha - expected_frame).abs() < 1e-6);
    }
}
