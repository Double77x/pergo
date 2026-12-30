//! Global minimum-release-age (cooldown) policies for the Settings
//! Sources page: probe what each capable manager currently enforces, and
//! apply or remove Pergo's configured age in that manager's own global
//! configuration, in its own units.
//!
//! npm and pnpm go through their `config` commands. The rest have no
//! user-level config command, so their global files are edited in place,
//! preserving everything else in them:
//! - Yarn: `~/.yarnrc.yml`, `npmMinimalAgeGate` in bare minutes (the
//!   duration-string form needs Yarn 4.11+; numbers work since 4.10).
//! - Bun: `~/.bunfig.toml`, `[install] minimumReleaseAge` in seconds.
//! - Deno: `~/deno.json`, `minimumDependencyAge` as an ISO-8601 `P<n>D`.
//! - uv: `%APPDATA%\uv\uv.toml`, top-level `exclude-newer = "<n> days"`.
//! - pip: `%APPDATA%\pip\pip.ini`, `[global] uploaded-prior-to = P<n>D`.

use crate::base::util;
use crate::managers::command;
use serde_json::{Map, Value};
use std::path::PathBuf;

/// One manager that can enforce a global minimum release age.
#[derive(Clone, Copy, Debug)]
pub struct PolicyDef {
    pub manager: &'static str,
    pub label: &'static str,
    pub program: &'static str,
    /// First version with minimum-release-age support.
    pub min_version: &'static str,
}

/// Managers with a global cooldown setting, in Settings row order.
pub const POLICIES: &[PolicyDef] = &[
    PolicyDef {
        manager: "npm",
        label: "npm",
        program: "npm",
        min_version: "11.10.0",
    },
    PolicyDef {
        manager: "pnpm",
        label: "pnpm",
        program: "pnpm",
        min_version: "10.16.0",
    },
    PolicyDef {
        manager: "yarn",
        label: "Yarn",
        program: "yarn",
        min_version: "4.10.0",
    },
    PolicyDef {
        manager: "bun",
        label: "Bun",
        program: "bun",
        min_version: "1.3.0",
    },
    PolicyDef {
        manager: "deno",
        label: "Deno",
        program: "deno",
        min_version: "2.6.0",
    },
    PolicyDef {
        manager: "uv",
        label: "uv",
        program: "uv",
        min_version: "0.9.17",
    },
    PolicyDef {
        manager: "pip",
        label: "pip",
        program: "pip",
        min_version: "26.1.0",
    },
];

/// What a manager currently enforces globally.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PolicyState {
    /// The program is not installed or does not answer `--version`.
    NotFound,
    /// Installed, but older than the first version with the setting.
    TooOld,
    /// Nothing configured (or configured to 0/off).
    Unset,
    /// A duration is configured; the value is its length in minutes.
    Set(u64),
    /// Something is configured that is not a duration (a fixed date).
    Other(String),
}

/// Probe result for one manager row.
#[derive(Clone, Debug)]
pub struct PolicyStatus {
    pub def: &'static PolicyDef,
    pub found_version: Option<String>,
    pub state: PolicyState,
}

/// Probe every policy-capable manager: version first, then its current
/// global setting. Runs each manager's `--version` plus, for npm and
/// pnpm, one config read; callers cache the result.
pub fn probe() -> Vec<PolicyStatus> {
    POLICIES
        .iter()
        .filter_map(|def| probe_one(def.manager))
        .collect()
}

/// Probe one manager row (version, then its current global setting), so
/// an Apply/Remove re-checks only the row it changed instead of every
/// manager. `None` for a manager with no policy.
pub fn probe_one(manager: &str) -> Option<PolicyStatus> {
    let def = POLICIES.iter().find(|def| def.manager == manager)?;
    let found_version = version_of(def.program);
    let state = match &found_version {
        None => PolicyState::NotFound,
        Some(version) if version_lt(version, def.min_version) => PolicyState::TooOld,
        Some(_) => current_minutes(def.manager).unwrap_or(PolicyState::Unset),
    };
    Some(PolicyStatus {
        def,
        found_version,
        state,
    })
}

/// Apply `days` as the manager's global minimum release age.
pub fn apply(manager: &str, days: u32) -> Result<String, String> {
    if days == 0 {
        return Err("Set a minimum release age first.".to_string());
    }
    let minutes = u64::from(days) * 1440;
    match manager {
        "npm" => run_config_command(
            "npm",
            &[
                "config",
                "set",
                "min-release-age",
                &days.to_string(),
                "--location=user",
            ],
        ),
        "pnpm" => run_config_command(
            "pnpm",
            &[
                "config",
                "set",
                "--global",
                "minimumReleaseAge",
                &minutes.to_string(),
            ],
        ),
        "yarn" => {
            let path = yarnrc_path().ok_or("No home folder found.".to_string())?;
            let content = read_or_empty(&path);
            let updated = yaml_kv_set(&content, "npmMinimalAgeGate", &minutes.to_string());
            write_file(&path, &updated)?;
            Ok(format!(
                "Yarn minimum age gate set to {minutes} minutes in {}",
                path.display()
            ))
        }
        "bun" => {
            let path = bunfig_path().ok_or("No home folder found.".to_string())?;
            let content = read_or_empty(&path);
            let seconds = minutes * 60;
            let updated = section_set(
                &content,
                "install",
                "minimumReleaseAge",
                &seconds.to_string(),
            );
            write_file(&path, &updated)?;
            Ok(format!(
                "Bun minimum release age set to {days} days in {}",
                path.display()
            ))
        }
        "deno" => {
            let path = deno_json_path().ok_or("No home folder found.".to_string())?;
            let content = read_or_empty(&path);
            let updated = deno_json_set(&content, &format!("P{days}D"))?;
            write_file(&path, &updated)?;
            Ok(format!(
                "Deno minimum dependency age set to {days} days in {}",
                path.display()
            ))
        }
        "uv" => {
            let path = uv_toml_path().ok_or("No APPDATA folder found.".to_string())?;
            let content = read_or_empty(&path);
            let updated = top_level_set(&content, "exclude-newer", &format!("\"{days} days\""));
            write_file(&path, &updated)?;
            Ok(format!(
                "uv exclude-newer set to {days} days in {}",
                path.display()
            ))
        }
        "pip" => {
            let path = pip_ini_path().ok_or("No APPDATA folder found.".to_string())?;
            let content = read_or_empty(&path);
            let updated = section_set(
                &content,
                "global",
                "uploaded-prior-to",
                &format!("P{days}D"),
            );
            write_file(&path, &updated)?;
            Ok(format!(
                "pip uploaded-prior-to set to {days} days in {}",
                path.display()
            ))
        }
        other => Err(format!("Unknown manager: {other}")),
    }
}

/// Remove the manager's global minimum release age setting.
pub fn remove(manager: &str) -> Result<String, String> {
    match manager {
        "npm" => run_config_command(
            "npm",
            &["config", "delete", "min-release-age", "--location=user"],
        ),
        "pnpm" => run_config_command(
            "pnpm",
            &["config", "delete", "--global", "minimumReleaseAge"],
        ),
        "yarn" => {
            let path = yarnrc_path().ok_or("No home folder found.".to_string())?;
            let updated = yaml_kv_remove(&read_or_empty(&path), "npmMinimalAgeGate");
            write_file(&path, &updated)?;
            Ok(format!(
                "Yarn minimum age gate removed from {}",
                path.display()
            ))
        }
        "bun" => {
            let path = bunfig_path().ok_or("No home folder found.".to_string())?;
            let updated = section_remove(&read_or_empty(&path), "install", "minimumReleaseAge");
            write_file(&path, &updated)?;
            Ok(format!(
                "Bun minimum release age removed from {}",
                path.display()
            ))
        }
        "deno" => {
            let path = deno_json_path().ok_or("No home folder found.".to_string())?;
            let updated = deno_json_remove(&read_or_empty(&path))?;
            write_file(&path, &updated)?;
            Ok(format!(
                "Deno minimum dependency age removed from {}",
                path.display()
            ))
        }
        "uv" => {
            let path = uv_toml_path().ok_or("No APPDATA folder found.".to_string())?;
            let updated = top_level_remove(&read_or_empty(&path), "exclude-newer");
            write_file(&path, &updated)?;
            Ok(format!("uv exclude-newer removed from {}", path.display()))
        }
        "pip" => {
            let path = pip_ini_path().ok_or("No APPDATA folder found.".to_string())?;
            let updated = section_remove(&read_or_empty(&path), "global", "uploaded-prior-to");
            write_file(&path, &updated)?;
            Ok(format!(
                "pip uploaded-prior-to removed from {}",
                path.display()
            ))
        }
        other => Err(format!("Unknown manager: {other}")),
    }
}

/// Short human text for a duration in minutes: `7 days`, `90 minutes`.
pub fn format_age(minutes: u64) -> String {
    if minutes == 0 {
        return "0 minutes".to_string();
    }
    if minutes % 1440 == 0 {
        let days = minutes / 1440;
        return if days == 1 {
            "1 day".to_string()
        } else {
            format!("{days} days")
        };
    }
    if minutes % 60 == 0 {
        let hours = minutes / 60;
        return if hours == 1 {
            "1 hour".to_string()
        } else {
            format!("{hours} hours")
        };
    }
    if minutes == 1 {
        "1 minute".to_string()
    } else {
        format!("{minutes} minutes")
    }
}

fn run_config_command(program: &str, args: &[&str]) -> Result<String, String> {
    let out = command(program)
        .args(args)
        .output()
        .map_err(|e| format!("Could not run {program}: {e}"))?;
    if out.status.success() {
        return Ok(format!("Ran {} {}", program, args.join(" ")));
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let detail = stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("command failed");
    Err(format!("{program} failed: {detail}"))
}

fn version_of(program: &str) -> Option<String> {
    let out = command(program).arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for token in text.split_whitespace() {
        let token = token.trim_matches(|c: char| c == 'v' || c == '(' || c == ')');
        let version: String = token
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        if version.contains('.') && version.starts_with(|c: char| c.is_ascii_digit()) {
            return Some(version.trim_end_matches('.').to_string());
        }
    }
    None
}

fn version_tuple(version: &str) -> [u64; 3] {
    let mut parts = [0u64; 3];
    for (i, part) in version.split('.').take(3).enumerate() {
        parts[i] = part.parse().unwrap_or(0);
    }
    parts
}

fn version_lt(found: &str, minimum: &str) -> bool {
    version_tuple(found) < version_tuple(minimum)
}

fn home_dir() -> Option<PathBuf> {
    util::env_path("USERPROFILE").or_else(|| util::env_path("HOME"))
}

fn yarnrc_path() -> Option<PathBuf> {
    home_dir().map(|d| d.join(".yarnrc.yml"))
}

fn bunfig_path() -> Option<PathBuf> {
    if let Some(xdg) = util::env_path("XDG_CONFIG_HOME") {
        return Some(xdg.join(".bunfig.toml"));
    }
    home_dir().map(|d| d.join(".bunfig.toml"))
}

fn deno_json_path() -> Option<PathBuf> {
    home_dir().map(|d| d.join("deno.json"))
}

fn appdata_dir() -> Option<PathBuf> {
    util::env_path("APPDATA").or_else(|| home_dir().map(|d| d.join("AppData").join("Roaming")))
}

fn uv_toml_path() -> Option<PathBuf> {
    appdata_dir().map(|d| d.join("uv").join("uv.toml"))
}

fn pip_ini_path() -> Option<PathBuf> {
    appdata_dir().map(|d| d.join("pip").join("pip.ini"))
}

fn npmrc_path() -> Option<PathBuf> {
    util::env_path("NPM_CONFIG_USERCONFIG").or_else(|| home_dir().map(|d| d.join(".npmrc")))
}

fn read_or_empty(path: &PathBuf) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn write_file(path: &PathBuf, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    }
    std::fs::write(path, content).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// The manager's currently configured age, normalized to minutes.
/// `None` is reported to the caller as [`PolicyState::Unset`] or
/// [`PolicyState::Other`] where the raw file probe found one.
fn current_minutes(manager: &str) -> Option<PolicyState> {
    match manager {
        "npm" => {
            let path = npmrc_path()?;
            let raw = ini_top_get(&read_or_empty(&path), "min-release-age")?;
            let days: u64 = raw.trim().parse().ok()?;
            Some(state_from_minutes(days.saturating_mul(1440)))
        }
        "pnpm" => {
            let out = command("pnpm")
                .args(["config", "get", "--global", "minimumReleaseAge"])
                .output()
                .ok()?;
            if !out.status.success() {
                return None;
            }
            let text = String::from_utf8_lossy(&out.stdout);
            let minutes: u64 = text.trim().parse().ok()?;
            Some(state_from_minutes(minutes))
        }
        "yarn" => {
            let path = yarnrc_path()?;
            let raw = yaml_kv_get(&read_or_empty(&path), "npmMinimalAgeGate")?;
            parse_duration_minutes(&raw).map(state_from_minutes)
        }
        "bun" => {
            let path = bunfig_path()?;
            let raw = section_get(&read_or_empty(&path), "install", "minimumReleaseAge")?;
            let seconds = parse_duration_seconds(&raw)?;
            Some(state_from_minutes(seconds / 60))
        }
        "deno" => deno_current_minutes(&read_or_empty(&deno_json_path()?)),
        "uv" => {
            let path = uv_toml_path()?;
            let raw = toml_unquote(&top_level_get(&read_or_empty(&path), "exclude-newer")?);
            Some(match parse_duration_minutes(&raw) {
                Some(minutes) => state_from_minutes(minutes),
                None => PolicyState::Other(raw),
            })
        }
        "pip" => {
            let path = pip_ini_path()?;
            let raw = section_get(&read_or_empty(&path), "global", "uploaded-prior-to")?;
            Some(match parse_duration_minutes(&raw) {
                Some(minutes) => state_from_minutes(minutes),
                None => PolicyState::Other(raw),
            })
        }
        _ => None,
    }
}

fn state_from_minutes(minutes: u64) -> PolicyState {
    if minutes == 0 {
        PolicyState::Unset
    } else {
        PolicyState::Set(minutes)
    }
}

fn deno_current_minutes(content: &str) -> Option<PolicyState> {
    if content.trim().is_empty() {
        return None;
    }
    let value: Value = serde_json::from_str(content).ok()?;
    let raw = value.get("minimumDependencyAge")?;
    match raw {
        Value::Number(n) => n.as_u64().map(state_from_minutes),
        Value::String(s) => match parse_duration_minutes(s) {
            Some(minutes) => Some(state_from_minutes(minutes)),
            None => Some(PolicyState::Other(s.clone())),
        },
        Value::Object(obj) => {
            let age = obj.get("age")?;
            match age {
                Value::Number(n) => n.as_u64().map(state_from_minutes),
                Value::String(s) => match parse_duration_minutes(s) {
                    Some(minutes) => Some(state_from_minutes(minutes)),
                    None => Some(PolicyState::Other(s.clone())),
                },
                _ => None,
            }
        }
        _ => None,
    }
}

/// Parse a duration to minutes. Accepts bare numbers (minutes), compact
/// suffixes (`90m`, `12h`, `7d`, `2w`, `45s`), friendly forms (`7 days`,
/// `1 week`), and ISO-8601 durations (`P7D`, `PT72H`, `P1DT2H`).
/// Timestamps and dates return `None`.
fn parse_duration_minutes(raw: &str) -> Option<u64> {
    let text = raw.trim().trim_matches('"').trim_matches('\'');
    if text.is_empty() {
        return None;
    }
    if let Ok(value) = text.parse::<f64>() {
        return (value >= 0.0).then_some(value.round() as u64);
    }
    if text.starts_with('P') {
        return parse_iso8601_minutes(text);
    }
    let (number, unit) = text.split_at(text.find(|c: char| !c.is_ascii_digit() && c != '.')?);
    let amount: f64 = number.parse().ok()?;
    let unit = unit.trim().to_lowercase();
    let minutes = match unit.as_str() {
        "" | "m" | "min" | "mins" | "minute" | "minutes" => amount,
        "ms" | "millisecond" | "milliseconds" => amount / 60_000.0,
        "s" | "sec" | "secs" | "second" | "seconds" => amount / 60.0,
        "h" | "hr" | "hour" | "hours" => amount * 60.0,
        "d" | "day" | "days" => amount * 1440.0,
        "w" | "week" | "weeks" => amount * 10_080.0,
        _ => return None,
    };
    (minutes >= 0.0).then_some(minutes.round() as u64)
}

fn parse_duration_seconds(raw: &str) -> Option<u64> {
    let text = raw.trim().trim_matches('"').trim_matches('\'');
    if let Ok(seconds) = text.parse::<u64>() {
        return Some(seconds);
    }
    parse_duration_minutes(text).map(|m| m.saturating_mul(60))
}

fn parse_iso8601_minutes(text: &str) -> Option<u64> {
    let mut days = 0u64;
    let mut minutes_part = 0u64;
    let mut in_time = false;
    let mut number = String::new();
    for ch in text[1..].chars() {
        match ch {
            'T' => {
                in_time = true;
            }
            'D' if !in_time => {
                days = take_number(&mut number)?;
            }
            'H' if in_time => {
                minutes_part += take_number(&mut number)?.saturating_mul(60);
            }
            'M' if in_time => {
                minutes_part += take_number(&mut number)?;
            }
            'S' if in_time => {
                let _ = take_number(&mut number)?;
            }
            '0'..='9' => number.push(ch),
            _ => return None,
        }
    }
    if !number.is_empty() {
        return None;
    }
    Some(days.saturating_mul(1440).saturating_add(minutes_part))
}

fn take_number(buffer: &mut String) -> Option<u64> {
    let value: u64 = buffer.parse().ok()?;
    buffer.clear();
    Some(value)
}

fn strip_quotes(value: &str) -> String {
    value
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .to_string()
}

fn toml_unquote(value: &str) -> String {
    strip_quotes(value)
}

/// First `key: value` line in YAML text, value unquoted.
fn yaml_kv_get(content: &str, key: &str) -> Option<String> {
    for line in content.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        if k.trim() == key {
            return Some(strip_quotes(v.trim()));
        }
    }
    None
}

fn yaml_kv_set(content: &str, key: &str, value: &str) -> String {
    let mut replaced = false;
    let mut out: Vec<String> = Vec::new();
    for line in content.lines() {
        let hit = line.split_once(':').is_some_and(|(k, _)| k.trim() == key);
        if hit && !replaced {
            out.push(format!("{key}: {value}"));
            replaced = true;
        } else if !hit {
            out.push(line.to_string());
        }
    }
    if !replaced {
        out.push(format!("{key}: {value}"));
    }
    join_lines(&out)
}

fn yaml_kv_remove(content: &str, key: &str) -> String {
    let out: Vec<String> = content
        .lines()
        .filter(|line| line.split_once(':').is_none_or(|(k, _)| k.trim() != key))
        .map(str::to_string)
        .collect();
    join_lines(&out)
}

/// First `key = value` entry in any section (used for `.npmrc` lines).
fn ini_top_get(content: &str, key: &str) -> Option<String> {
    section_key_value(content, None, key)
}

fn section_get(content: &str, section: &str, key: &str) -> Option<String> {
    section_key_value(content, Some(section), key)
}

fn section_key_value(content: &str, section: Option<&str>, key: &str) -> Option<String> {
    let mut current: Option<String> = None;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            current = Some(trimmed[1..trimmed.len() - 1].trim().to_string());
            continue;
        }
        if current.as_deref() != section {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == key
        {
            return Some(strip_quotes(v.trim()));
        }
    }
    None
}

/// Set `key = value` inside `[section]`, preserving all other lines.
/// Creates the section at the end when it is missing.
fn section_set(content: &str, section: &str, key: &str, value: &str) -> String {
    let new_line = format!("{key} = {value}");
    let mut out: Vec<String> = Vec::new();
    let mut current: Option<String> = None;
    let mut replaced = false;
    let mut inserted = false;
    for line in content.lines() {
        let trimmed = line.trim();
        let is_header = trimmed.starts_with('[') && trimmed.ends_with(']');
        if is_header {
            if current.as_deref() == Some(section) && !inserted {
                out.push(new_line.clone());
                inserted = true;
            }
            current = Some(trimmed[1..trimmed.len() - 1].trim().to_string());
            out.push(line.to_string());
            continue;
        }
        let hit = current.as_deref() == Some(section)
            && trimmed
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == key);
        if hit {
            if !replaced {
                out.push(new_line.clone());
                replaced = true;
            }
        } else {
            out.push(line.to_string());
        }
    }
    if !replaced && !inserted {
        if out.last().is_some_and(|l| !l.is_empty()) {
            out.push(String::new());
        }
        out.push(format!("[{section}]"));
        out.push(new_line);
    }
    join_lines(&out)
}

fn section_remove(content: &str, section: &str, key: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut current: Option<String> = None;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            current = Some(trimmed[1..trimmed.len() - 1].trim().to_string());
            out.push(line.to_string());
            continue;
        }
        let hit = current.as_deref() == Some(section)
            && trimmed
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == key);
        if !hit {
            out.push(line.to_string());
        }
    }
    join_lines(&out)
}

/// A top-level TOML key (lines before the first `[section]` header).
fn top_level_get(content: &str, key: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            break;
        }
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == key
        {
            return Some(strip_quotes(v.trim()));
        }
    }
    None
}

fn top_level_set(content: &str, key: &str, value: &str) -> String {
    let new_line = format!("{key} = {value}");
    let mut out: Vec<String> = Vec::new();
    let mut replaced = false;
    let mut in_header = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_header = true;
        }
        let hit = !in_header
            && trimmed
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == key);
        if hit {
            if !replaced {
                out.push(new_line.clone());
                replaced = true;
            }
        } else {
            out.push(line.to_string());
        }
    }
    if !replaced {
        out.insert(0, new_line);
    }
    join_lines(&out)
}

fn top_level_remove(content: &str, key: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_header = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_header = true;
        }
        let hit = !in_header
            && trimmed
                .split_once('=')
                .is_some_and(|(k, _)| k.trim() == key);
        if !hit {
            out.push(line.to_string());
        }
    }
    join_lines(&out)
}

fn deno_json_set(content: &str, value: &str) -> Result<String, String> {
    let mut object = deno_object(content)?;
    object.insert(
        "minimumDependencyAge".to_string(),
        Value::String(value.to_string()),
    );
    serde_json::to_string_pretty(&Value::Object(object))
        .map(|s| format!("{s}\n"))
        .map_err(|e| e.to_string())
}

fn deno_json_remove(content: &str) -> Result<String, String> {
    let mut object = deno_object(content)?;
    object.remove("minimumDependencyAge");
    serde_json::to_string_pretty(&Value::Object(object))
        .map(|s| format!("{s}\n"))
        .map_err(|e| e.to_string())
}

fn deno_object(content: &str) -> Result<Map<String, Value>, String> {
    if content.trim().is_empty() {
        return Ok(Map::new());
    }
    let value: Value = serde_json::from_str(content)
        .map_err(|_| "deno.json is not valid JSON. Not overwriting it.".to_string())?;
    match value {
        Value::Object(map) => Ok(map),
        _ => Err("deno.json is not a JSON object. Not overwriting it.".to_string()),
    }
}

fn join_lines(lines: &[String]) -> String {
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        deno_json_remove, deno_json_set, format_age, parse_duration_minutes, section_get,
        section_remove, section_set, top_level_get, top_level_remove, top_level_set, version_lt,
        yaml_kv_get, yaml_kv_remove, yaml_kv_set,
    };

    #[test]
    fn parses_durations_in_all_manager_units() {
        assert_eq!(parse_duration_minutes("7"), Some(7));
        assert_eq!(parse_duration_minutes("10080"), Some(10080));
        assert_eq!(parse_duration_minutes("7d"), Some(10080));
        assert_eq!(parse_duration_minutes("90m"), Some(90));
        assert_eq!(parse_duration_minutes("12h"), Some(720));
        assert_eq!(parse_duration_minutes("2w"), Some(20160));
        assert_eq!(parse_duration_minutes("7 days"), Some(10080));
        assert_eq!(parse_duration_minutes("1 week"), Some(10080));
        assert_eq!(parse_duration_minutes("P7D"), Some(10080));
        assert_eq!(parse_duration_minutes("PT72H"), Some(4320));
        assert_eq!(parse_duration_minutes("P1DT2H"), Some(1560));
        assert_eq!(parse_duration_minutes("\"3d\""), Some(4320));
        assert_eq!(parse_duration_minutes("2026-01-01"), None);
        assert_eq!(parse_duration_minutes("2026-01-01T00:00:00Z"), None);
    }

    #[test]
    fn compares_versions() {
        assert!(version_lt("11.9.0", "11.10.0"));
        assert!(!version_lt("11.10.0", "11.10.0"));
        assert!(!version_lt("26.1.0", "26.1.0"));
        assert!(version_lt("0.9.16", "0.9.17"));
    }

    #[test]
    fn formats_ages() {
        assert_eq!(format_age(1440), "1 day");
        assert_eq!(format_age(10080), "7 days");
        assert_eq!(format_age(90), "90 minutes");
        assert_eq!(format_age(60), "1 hour");
    }

    #[test]
    fn edits_yaml_key_lines() {
        let content = "nodeLinker: node-modules\nnpmMinimalAgeGate: 1440\n";
        assert_eq!(
            yaml_kv_get(content, "npmMinimalAgeGate").as_deref(),
            Some("1440")
        );
        let set = yaml_kv_set(content, "npmMinimalAgeGate", "10080");
        assert!(set.contains("npmMinimalAgeGate: 10080"));
        assert!(set.contains("nodeLinker: node-modules"));
        let appended = yaml_kv_set("", "npmMinimalAgeGate", "10080");
        assert_eq!(appended, "npmMinimalAgeGate: 10080\n");
        let removed = yaml_kv_remove(&set, "npmMinimalAgeGate");
        assert!(!removed.contains("npmMinimalAgeGate"));
        assert!(removed.contains("nodeLinker"));
    }

    #[test]
    fn edits_the_install_section() {
        let content = "[install]\nconcurrentScripts = 4\n";
        assert_eq!(section_get(content, "install", "minimumReleaseAge"), None);
        let set = section_set(content, "install", "minimumReleaseAge", "604800");
        assert_eq!(
            section_get(&set, "install", "minimumReleaseAge").as_deref(),
            Some("604800")
        );
        assert!(set.contains("concurrentScripts = 4"));
        let created = section_set("", "install", "minimumReleaseAge", "604800");
        assert_eq!(created, "[install]\nminimumReleaseAge = 604800\n");
        let removed = section_remove(&set, "install", "minimumReleaseAge");
        assert_eq!(section_get(&removed, "install", "minimumReleaseAge"), None);
        assert!(removed.contains("concurrentScripts = 4"));
    }

    #[test]
    fn edits_pip_ini_global_section() {
        let set = section_set(
            "[global]\nindex-url = https://pypi.org/simple\n",
            "global",
            "uploaded-prior-to",
            "P7D",
        );
        assert_eq!(
            section_get(&set, "global", "uploaded-prior-to").as_deref(),
            Some("P7D")
        );
        assert!(set.contains("index-url"));
    }

    #[test]
    fn edits_uv_top_level_key() {
        let content =
            "index = \"https://example.com/simple\"\n[build-constraints]\ndependencies = []\n";
        assert_eq!(top_level_get(content, "exclude-newer"), None);
        let set = top_level_set(content, "exclude-newer", "\"7 days\"");
        assert_eq!(
            top_level_get(&set, "exclude-newer").as_deref(),
            Some("7 days")
        );
        // The key stays above the first section header.
        let pos_key = set.find("exclude-newer").unwrap_or(usize::MAX);
        let pos_section = set.find("[build-constraints]").unwrap_or(usize::MAX);
        assert!(pos_key < pos_section);
        let removed = top_level_remove(&set, "exclude-newer");
        assert_eq!(top_level_get(&removed, "exclude-newer"), None);
        assert!(removed.contains("[build-constraints]"));
    }

    #[test]
    fn edits_deno_json_key() {
        let set = deno_json_set("{\"compilerOptions\":{}}", "P7D").unwrap_or_default();
        assert!(set.contains("\"minimumDependencyAge\": \"P7D\""));
        assert!(set.contains("compilerOptions"));
        let removed = deno_json_remove(&set).unwrap_or_default();
        assert!(!removed.contains("minimumDependencyAge"));
        assert!(deno_json_set("not json", "P7D").is_err());
    }
}
