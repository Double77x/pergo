//! Plan/apply mutations for the agent interface.
//!
//! A mutating command never runs directly. `create_plan` validates
//! the targets against a fresh scan, stores the plan in the data
//! folder (`agent-plans.json`) under a random single-use token, and
//! returns the token with a summary. `apply_plan` checks the token
//! and its 15-minute expiry, revalidates every target against a new
//! scan, and only then executes through the same core calls the GUI
//! workers use. Plans are consumed by applying, whether the
//! execution succeeds or fails per item.
//!
//! Two guards wrap everything: mutations are off unless
//! `agent_allow_mutations` is set in the config, and Chocolatey
//! targets while unelevated fail with an `elevation_required` error
//! (the token stays valid) instead of ever prompting for UAC from a
//! headless agent process.

use super::{AgentError, collect_updates, installed_rows, parse_clean_kind};
use crate::base::cancel;
use crate::base::config::Config;
use crate::base::elevate;
use crate::base::model::{InstalledItem, Package};
use crate::base::package_options::PackageOptions;
use crate::base::util;
use crate::cleanup::cleaner::{self, CleanKind};
use crate::cleanup::disk_usage::guard;
use crate::cleanup::{junk, leftover};
use crate::managers;
use crate::sources::{cache as source_cache, programs, store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// How long a plan token stays valid, in seconds.
pub const PLAN_TTL_SECS: i64 = 15 * 60;

/// The kind of mutation a plan describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanKind {
    /// Clear manager caches and/or junk groups by name/id.
    Caches,
    /// Apply available upgrades by `source:id`.
    Updates,
    /// Uninstall installed items by `source:id`.
    Installed,
    /// Recycle one path through the Recycle Bin.
    Disk,
    /// Run history cleaner items by id.
    Cleaners,
}

impl PlanKind {
    /// Stable lowercase name used in JSON and on the CLI.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Caches => "caches",
            Self::Updates => "updates",
            Self::Installed => "installed",
            Self::Disk => "disk",
            Self::Cleaners => "cleaners",
        }
    }

    /// Parse a plan kind from CLI/MCP text.
    pub fn parse(text: &str) -> Result<Self, AgentError> {
        match text.to_lowercase().as_str() {
            "caches" => Ok(Self::Caches),
            "updates" => Ok(Self::Updates),
            "installed" => Ok(Self::Installed),
            "disk" => Ok(Self::Disk),
            "cleaners" => Ok(Self::Cleaners),
            _ => Err(AgentError::usage(format!(
                "unknown plan kind '{text}' (use caches, updates, installed, disk or cleaners)"
            ))),
        }
    }
}

/// One validated mutation request, before it becomes a stored plan.
#[derive(Clone, Debug)]
pub struct PlanRequest {
    /// What kind of mutation.
    pub kind: PlanKind,
    /// Targets: cache names/ids, `source:id` pairs, cleaner item ids.
    pub targets: Vec<String>,
    /// Path to recycle (disk plans only).
    pub path: Option<PathBuf>,
    /// Also remove the program's leftovers (installed plans only).
    pub leftovers: bool,
    /// Cleaner kind (cleaners plans only).
    pub clean_kind: Option<CleanKind>,
}

/// What `create_plan` returns: the token an agent confirms with.
#[derive(Clone, Debug, Serialize)]
pub struct PlanSummary {
    /// Single-use plan token for `apply`.
    pub token: String,
    /// Plan kind name.
    pub kind: &'static str,
    /// One-line human summary of what will happen.
    pub summary: String,
    /// Unix seconds when the token expires.
    pub expires_at: i64,
    /// Validated specifics (sizes, ids, paths) for the agent to show.
    pub details: Value,
}

/// What `apply_plan` returns: per-run output plus an overall verdict.
#[derive(Clone, Debug, Serialize)]
pub struct ApplyResult {
    /// The consumed plan token.
    pub token: String,
    /// Plan kind name.
    pub kind: &'static str,
    /// True when every step succeeded.
    pub ok: bool,
    /// Output lines from the executed commands, in order.
    pub output: Vec<String>,
}

/// A stored plan. Only validated, canonical targets are kept, so
/// `apply` trusts the record, never fresh client input.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct PlanRecord {
    token: String,
    kind: PlanKind,
    targets: Vec<String>,
    path: Option<String>,
    root: Option<String>,
    leftovers: bool,
    clean_kind: Option<String>,
    created_unix: i64,
    expires_unix: i64,
    summary: String,
}

/// Parse `pergo agent plan ...` arguments into a request.
pub fn parse_request(args: &[String]) -> Result<PlanRequest, AgentError> {
    let Some(kind_text) = args.first() else {
        return Err(AgentError::usage(
            "plan needs a kind: caches, updates, installed, disk or cleaners".to_string(),
        ));
    };
    let kind = PlanKind::parse(kind_text)?;
    let rest = &args[1..];
    let mut request = PlanRequest {
        kind,
        targets: Vec::new(),
        path: None,
        leftovers: false,
        clean_kind: None,
    };
    match kind {
        PlanKind::Disk => {
            let Some(path) = rest.first() else {
                return Err(AgentError::usage(
                    "plan disk needs a path: pergo agent plan disk <path>".to_string(),
                ));
            };
            request.path = Some(PathBuf::from(path));
        }
        PlanKind::Installed => {
            request.leftovers = rest.iter().any(|arg| arg == "--leftovers");
            request.targets = rest
                .iter()
                .filter(|arg| *arg != "--leftovers")
                .cloned()
                .collect();
        }
        PlanKind::Cleaners => {
            let Some(kind_text) = rest.first() else {
                return Err(AgentError::usage(
                    "plan cleaners needs a kind and item ids: \
                     pergo agent plan cleaners <browsers|office|windows> <id>..."
                        .to_string(),
                ));
            };
            request.clean_kind = Some(parse_clean_kind(kind_text)?);
            request.targets = rest[1..].to_vec();
        }
        PlanKind::Caches | PlanKind::Updates => {
            request.targets = rest.to_vec();
        }
    }
    Ok(request)
}

/// The on-disk plans file in the data folder.
fn plans_path() -> PathBuf {
    Config::dir().join("agent-plans.json")
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_secs().try_into().unwrap_or(i64::MAX)
        })
}

fn new_token() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let seed = format!(
        "pergo-agent-plan:{}:{}:{}",
        nanos,
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let hash = |salt: u8| {
        let mut hasher = DefaultHasher::new();
        hasher.write(seed.as_bytes());
        hasher.write_u8(salt);
        hasher.finish()
    };
    format!("{:016x}{:016x}", hash(0), hash(1))
}

fn load_plans(path: &Path) -> Vec<PlanRecord> {
    let now = now_unix();
    let plans: Vec<PlanRecord> = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    plans
        .into_iter()
        .filter(|record| record.expires_unix > now)
        .collect()
}

fn save_plans(path: &Path, plans: &[PlanRecord]) -> Result<(), AgentError> {
    if util::write_json_atomic_pretty(path, &plans.to_vec()) {
        Ok(())
    } else {
        Err(AgentError::coded(
            "io",
            format!("could not write the plans file {}", path.display()),
        ))
    }
}

fn require_mutations_allowed(config: &Config) -> Result<(), AgentError> {
    if config.agent_allow_mutations {
        Ok(())
    } else {
        Err(AgentError::coded(
            "mutations_disabled",
            "Agent mutations are disabled. Set \"agent_allow_mutations\": true \
             in pergo.config.json to enable plan/apply."
                .to_string(),
        ))
    }
}

fn clean_kind_name(kind: CleanKind) -> &'static str {
    match kind {
        CleanKind::Browsers => "browsers",
        CleanKind::Office => "office",
        CleanKind::Windows => "windows",
    }
}

fn summary_of(record: &PlanRecord, details: Value) -> PlanSummary {
    PlanSummary {
        token: record.token.clone(),
        kind: record.kind.as_str(),
        summary: record.summary.clone(),
        expires_at: record.expires_unix,
        details,
    }
}

/// The stored-plan details for `plans` listings (no fresh scan).
fn stored_details(record: &PlanRecord) -> Value {
    json!({
        "targets": record.targets,
        "path": record.path,
        "leftovers": record.leftovers,
        "clean_kind": record.clean_kind,
    })
}

/// Canonical stored fields plus summary details from `validate`:
/// (targets, path, root, summary text, JSON details).
type Validated = (Vec<String>, Option<String>, Option<String>, String, Value);

/// Validate a request against fresh scans, returning the canonical
/// stored fields plus the summary details. Nothing is mutated here.
#[allow(clippy::too_many_lines)]
fn validate(config: &Config, request: &PlanRequest) -> Result<Validated, AgentError> {
    match request.kind {
        PlanKind::Caches => {
            if request.targets.is_empty() {
                return Err(AgentError::usage(
                    "plan caches needs at least one cache name or junk group id".to_string(),
                ));
            }
            let groups = junk::scan();
            let mut resolved = Vec::new();
            let mut items = Vec::new();
            for target in &request.targets {
                if managers::CACHE_MANAGERS.contains(&target.as_str()) {
                    let (bytes, files) = managers::cache_stats(target);
                    resolved.push(format!("manager:{target}"));
                    items.push(json!({
                        "target": target, "kind": "manager",
                        "bytes": bytes, "files": files,
                    }));
                } else if let Some(group) = groups
                    .iter()
                    .find(|group| &group.id == target || group.name.eq_ignore_ascii_case(target))
                {
                    resolved.push(format!("junk:{}", group.id));
                    items.push(json!({
                        "target": group.id, "kind": "junk", "name": group.name,
                        "bytes": group.size, "files": group.files,
                        "paths": group.paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
                    }));
                } else {
                    return Err(AgentError::coded(
                        "not_found",
                        format!("unknown cache '{target}' (see pergo agent caches)"),
                    ));
                }
            }
            let names: Vec<&str> = request.targets.iter().map(String::as_str).collect();
            Ok((
                resolved,
                None,
                None,
                format!(
                    "Clear {} cache target(s): {}",
                    names.len(),
                    names.join(", ")
                ),
                json!({ "targets": items }),
            ))
        }
        PlanKind::Updates => {
            if request.targets.is_empty() {
                return Err(AgentError::usage(
                    "plan updates needs <source>:<id> targets".to_string(),
                ));
            }
            let available = collect_updates(config);
            let mut resolved = Vec::new();
            let mut items = Vec::new();
            for target in &request.targets {
                let (source, id) = split_source_id(target)?;
                let Some(pkg) = available
                    .iter()
                    .find(|pkg| pkg.source == source && pkg.id == id)
                else {
                    return Err(AgentError::coded(
                        "not_found",
                        format!("no available update for '{target}' (see pergo agent updates)"),
                    ));
                };
                resolved.push(format!("{source}:{id}"));
                items.push(json!({
                    "source": pkg.source, "id": pkg.id, "name": pkg.name,
                    "current": pkg.current, "available": pkg.available,
                }));
            }
            let needs_elevation = resolved.iter().any(|t| t.starts_with("choco:"));
            Ok((
                resolved,
                None,
                None,
                format!(
                    "Update {} package(s){}",
                    items.len(),
                    if needs_elevation {
                        " (includes Chocolatey, needs administrator rights)"
                    } else {
                        ""
                    }
                ),
                json!({ "targets": items, "requires_elevation": needs_elevation }),
            ))
        }
        PlanKind::Installed => {
            if request.targets.is_empty() {
                return Err(AgentError::usage(
                    "plan installed needs <source>:<id> targets".to_string(),
                ));
            }
            let items = installed_rows(config, None);
            let mut resolved = Vec::new();
            let mut detail_items = Vec::new();
            for target in &request.targets {
                let (source, id) = split_source_id(target)?;
                let Some(item) = items
                    .iter()
                    .find(|item| item.source == source && item.id == id)
                else {
                    return Err(AgentError::coded(
                        "not_found",
                        format!("no installed item '{target}' (see pergo agent installed)"),
                    ));
                };
                resolved.push(format!("{source}:{id}"));
                detail_items.push(json!({
                    "source": item.source, "id": item.id,
                    "name": item.name, "version": item.version,
                }));
            }
            let needs_elevation = resolved.iter().any(|t| t.starts_with("choco:"));
            Ok((
                resolved,
                None,
                None,
                format!(
                    "Uninstall {} item(s){}{}",
                    detail_items.len(),
                    if request.leftovers {
                        " and remove their leftovers"
                    } else {
                        ""
                    },
                    if needs_elevation {
                        " (includes Chocolatey, needs administrator rights)"
                    } else {
                        ""
                    }
                ),
                json!({ "targets": detail_items, "leftovers": request.leftovers }),
            ))
        }
        PlanKind::Disk => {
            let Some(path) = &request.path else {
                return Err(AgentError::usage(
                    "plan disk needs a path: pergo agent plan disk <path>".to_string(),
                ));
            };
            if std::fs::symlink_metadata(path).is_err() {
                return Err(AgentError::coded(
                    "not_found",
                    format!("path does not exist: {}", path.display()),
                ));
            }
            let Some(root) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
                return Err(AgentError::coded(
                    "refused",
                    format!("{} has no parent folder to recycle it from", path.display()),
                ));
            };
            if let Some(reason) = guard::refuse_reason(path, root) {
                return Err(AgentError::coded("refused", reason));
            }
            let bytes = if path.is_dir() {
                util::dir_stats_with_empty(path).0
            } else {
                std::fs::metadata(path).map_or(0, |meta| meta.len())
            };
            Ok((
                Vec::new(),
                Some(path.display().to_string()),
                Some(root.display().to_string()),
                format!("Recycle {} ({})", path.display(), util::format_bytes(bytes)),
                json!({
                    "path": path.display().to_string(),
                    "root": root.display().to_string(),
                    "bytes": bytes,
                }),
            ))
        }
        PlanKind::Cleaners => {
            let Some(kind) = request.clean_kind else {
                return Err(AgentError::usage(
                    "plan cleaners needs a kind: browsers, office or windows".to_string(),
                ));
            };
            if request.targets.is_empty() {
                return Err(AgentError::usage(
                    "plan cleaners needs at least one item id".to_string(),
                ));
            }
            let scanned = cleaner::scan(kind);
            let mut items = Vec::new();
            for target in &request.targets {
                let Some(item) = scanned.iter().find(|item| &item.id == target) else {
                    return Err(AgentError::coded(
                        "not_found",
                        format!(
                            "no cleaner item '{target}' (see pergo agent cleaners {})",
                            clean_kind_name(kind)
                        ),
                    ));
                };
                items.push(json!({
                    "id": item.id, "name": item.name,
                    "bytes": item.size, "files": item.files,
                }));
            }
            Ok((
                request.targets.clone(),
                None,
                None,
                format!("Clean {} {} item(s)", items.len(), clean_kind_name(kind)),
                json!({ "clean_kind": clean_kind_name(kind), "targets": items }),
            ))
        }
    }
}

fn split_source_id(target: &str) -> Result<(String, String), AgentError> {
    target.split_once(':').map_or_else(
        || {
            Err(AgentError::usage(format!(
                "target '{target}' needs <source>:<id> form (see pergo agent updates/installed)"
            )))
        },
        |(source, id)| Ok((source.to_string(), id.to_string())),
    )
}

/// Create and store a plan for a validated mutation request.
pub fn create_plan(config: &Config, request: &PlanRequest) -> Result<PlanSummary, AgentError> {
    create_plan_at(config, &plans_path(), request)
}

fn create_plan_at(
    config: &Config,
    path: &Path,
    request: &PlanRequest,
) -> Result<PlanSummary, AgentError> {
    require_mutations_allowed(config)?;
    let (targets, plan_path, root, summary, details) = validate(config, request)?;
    let now = now_unix();
    let record = PlanRecord {
        token: new_token(),
        kind: request.kind,
        targets,
        path: plan_path,
        root,
        leftovers: request.leftovers,
        clean_kind: request.clean_kind.map(clean_kind_name).map(str::to_string),
        created_unix: now,
        expires_unix: now.saturating_add(PLAN_TTL_SECS),
        summary,
    };
    let mut plans = load_plans(path);
    plans.push(record.clone());
    save_plans(path, &plans)?;
    Ok(summary_of(&record, details))
}

/// List pending (unexpired) plans.
pub fn list_plans(config: &Config) -> Vec<PlanSummary> {
    let _ = config;
    list_plans_at(&plans_path())
}

fn list_plans_at(path: &Path) -> Vec<PlanSummary> {
    load_plans(path)
        .iter()
        .map(|record| summary_of(record, stored_details(record)))
        .collect()
}

/// Whether a stored plan includes Chocolatey work (the only
/// operation here that needs elevation; headless agents never
/// prompt, so apply refuses with `elevation_required` instead).
fn needs_elevation(record: &PlanRecord) -> bool {
    matches!(record.kind, PlanKind::Updates | PlanKind::Installed)
        && record.targets.iter().any(|t| t.starts_with("choco:"))
}

/// Saved options for a package, or the defaults when none are set.
fn options_for(config: &Config, source: &str, id: &str) -> PackageOptions {
    config
        .package_options_for(source, id)
        .cloned()
        .unwrap_or_default()
}

/// Apply a stored plan by token: revalidate, then execute.
pub fn apply_plan(config: &Config, token: &str) -> Result<ApplyResult, AgentError> {
    apply_plan_at(config, &plans_path(), token)
}

fn apply_plan_at(config: &Config, path: &Path, token: &str) -> Result<ApplyResult, AgentError> {
    require_mutations_allowed(config)?;
    let mut plans = load_plans(path);
    let Some(index) = plans.iter().position(|record| record.token == token) else {
        return Err(AgentError::coded(
            "not_found",
            "unknown plan token (create one with pergo agent plan)".to_string(),
        ));
    };
    let record = plans[index].clone();
    if record.expires_unix <= now_unix() {
        plans.remove(index);
        let _ = save_plans(path, &plans);
        return Err(AgentError::coded(
            "expired",
            "plan expired; create a new plan".to_string(),
        ));
    }
    if needs_elevation(&record) && !elevate::is_elevated() {
        return Err(AgentError::coded(
            "elevation_required",
            "This plan includes Chocolatey operations, which need administrator \
             rights. Re-run from an elevated terminal and apply again before \
             the plan expires."
                .to_string(),
        ));
    }
    // Single-use: consume the token before executing, so a failed or
    // interrupted run cannot be replayed.
    plans.remove(index);
    save_plans(path, &plans)?;
    cancel::reset();
    let mut lines: Vec<String> = Vec::new();
    let ok = execute(config, &record, &mut lines);
    Ok(ApplyResult {
        token: record.token.clone(),
        kind: record.kind.as_str(),
        ok,
        output: lines,
    })
}

fn find_manager<'a>(
    managers: &'a [Box<dyn managers::PackageManager>],
    source: &str,
) -> Option<&'a dyn managers::PackageManager> {
    managers.iter().map(AsRef::as_ref).find(|manager| {
        manager.name() == source || (manager.name() == "winget" && source == "msstore")
    })
}

fn installed_package(item: &InstalledItem) -> Package {
    Package {
        name: item.name.clone(),
        id: item.id.clone(),
        current: item.version.clone(),
        available: String::new(),
        source: item.source.clone(),
        selected: false,
    }
}

/// Execute a consumed plan, revalidating each target against a
/// fresh scan first. Returns true when every step succeeded;
/// per-step failures are reported in `lines` and do not stop the
/// remaining steps.
#[allow(clippy::too_many_lines)]
fn execute(config: &Config, record: &PlanRecord, lines: &mut Vec<String>) -> bool {
    lines.push(record.summary.clone());
    let mut ok = true;
    match record.kind {
        PlanKind::Caches => {
            let groups = junk::scan();
            for target in &record.targets {
                if let Some(name) = target.strip_prefix("manager:") {
                    let result = {
                        let mut log = |line: String| lines.push(line);
                        managers::clear_cache(name, &mut log)
                    };
                    match result {
                        Ok(true) => lines.push(format!("Cleared {name} cache.")),
                        Ok(false) => {
                            ok = false;
                            lines.push(format!("{name} has no cache command; skipped."));
                        }
                        Err(error) => {
                            ok = false;
                            lines.push(format!("Failed to clear {name} cache: {error}"));
                        }
                    }
                } else if let Some(id) = target.strip_prefix("junk:") {
                    if let Some(group) = groups.iter().find(|group| group.id == id) {
                        let mut group = group.clone();
                        group.selected = true;
                        let (files, bytes, errors) = {
                            let mut log = |line: String| lines.push(line);
                            junk::clean(std::slice::from_ref(&group), &mut log)
                        };
                        if errors > 0 {
                            ok = false;
                        }
                        lines.push(format!(
                            "Cleaned junk {id}: {} files ({}), {} errors.",
                            util::format_count(files),
                            util::format_bytes(bytes),
                            util::format_count(errors)
                        ));
                    } else {
                        ok = false;
                        lines.push(format!("Junk group {id} no longer exists; skipped."));
                    }
                }
            }
        }
        PlanKind::Updates => {
            let available = collect_updates(config);
            let all = managers::all_managers();
            for target in &record.targets {
                let Ok((source, id)) = split_source_id(target) else {
                    ok = false;
                    lines.push(format!("Skipping malformed target '{target}'."));
                    continue;
                };
                let Some(pkg) = available
                    .iter()
                    .find(|pkg| pkg.source == source && pkg.id == id)
                else {
                    ok = false;
                    lines.push(format!(
                        "{target} no longer has an update available; skipped."
                    ));
                    continue;
                };
                if let Some(manager) = find_manager(&all, &source) {
                    let opts = options_for(config, &pkg.source, &pkg.id);
                    let result = {
                        let mut log = |line: String| lines.push(line);
                        manager.upgrade_with(pkg, &opts, &mut log)
                    };
                    match result {
                        Ok(()) => lines.push(format!("Updated {} ({id}).", pkg.name)),
                        Err(error) => {
                            ok = false;
                            lines.push(format!("Failed to update {}: {error}", pkg.name));
                        }
                    }
                } else {
                    ok = false;
                    lines.push(format!("No manager for source {source}; skipped."));
                }
            }
        }
        PlanKind::Installed => {
            let items = installed_rows(config, None);
            let all = managers::all_managers();
            let mut succeeded: Vec<InstalledItem> = Vec::new();
            for target in &record.targets {
                let Ok((source, id)) = split_source_id(target) else {
                    ok = false;
                    lines.push(format!("Skipping malformed target '{target}'."));
                    continue;
                };
                let Some(item) = items
                    .iter()
                    .find(|item| item.source == source && item.id == id)
                else {
                    ok = false;
                    lines.push(format!("{target} is no longer installed; skipped."));
                    continue;
                };
                let item = item.clone();
                let result = {
                    let mut log = |line: String| lines.push(line);
                    match item.source.as_str() {
                        "programs" => programs::uninstall_program(&item.to_program(), &mut log),
                        "ms_store" => store::uninstall(&item.to_program(), &mut log),
                        src => match find_manager(&all, src) {
                            Some(manager) => {
                                let pkg = installed_package(&item);
                                let opts = options_for(config, &pkg.source, &pkg.id);
                                match manager.uninstall_with(&pkg, &opts, &mut log) {
                                    Err(error)
                                        if error.starts_with(
                                            managers::winget::WINGET_UNINSTALL_FAILED_MESSAGE,
                                        ) =>
                                    {
                                        programs::uninstall_program(&item.to_program(), &mut log)
                                    }
                                    other => other,
                                }
                            }
                            None => Err(format!("no manager for source {src}")),
                        },
                    }
                };
                match result {
                    Ok(()) => {
                        lines.push(format!("Uninstalled {}.", item.name));
                        succeeded.push(item);
                    }
                    Err(error) => {
                        ok = false;
                        lines.push(format!("Failed to uninstall {}: {error}", item.name));
                    }
                }
            }
            if !succeeded.is_empty() {
                let _ = source_cache::record_uninstalled(&succeeded);
            }
            if record.leftovers {
                for item in &succeeded {
                    let target = leftover::target_for(item);
                    let found = leftover::scan_targets(std::slice::from_ref(&target));
                    if found.is_empty() {
                        lines.push(format!("No leftover items found for {}.", item.name));
                        continue;
                    }
                    for found_item in &found {
                        let result = {
                            let mut log = |line: String| lines.push(line);
                            leftover::delete_item(found_item, config.backup_before_delete, &mut log)
                        };
                        if let Err(error) = result {
                            ok = false;
                            lines.push(format!(
                                "Failed to remove leftover {}: {error}",
                                found_item.path
                            ));
                        }
                    }
                }
            }
        }
        PlanKind::Disk => {
            let (Some(path_text), Some(root_text)) = (&record.path, &record.root) else {
                return false;
            };
            let path = PathBuf::from(path_text);
            let root = PathBuf::from(root_text);
            match guard::validate_at_delete(&path, &root) {
                Err(reason) => {
                    ok = false;
                    lines.push(format!("Left alone {}: {reason}", path.display()));
                }
                Ok(validated) => match util::recycle_only(&validated) {
                    Ok(()) => lines.push(format!("Recycled {}.", path.display())),
                    Err(error) => {
                        ok = false;
                        lines.push(format!("Failed to recycle {}: {error}", path.display()));
                    }
                },
            }
        }
        PlanKind::Cleaners => {
            let Some(kind) = record
                .clean_kind
                .as_deref()
                .and_then(|text| parse_clean_kind(text).ok())
            else {
                return false;
            };
            let scanned = cleaner::scan(kind);
            let mut selected = Vec::new();
            for target in &record.targets {
                if let Some(item) = scanned.iter().find(|item| &item.id == target) {
                    selected.push(item.clone());
                } else {
                    ok = false;
                    lines.push(format!(
                        "Cleaner item {target} is no longer listed; skipped."
                    ));
                }
            }
            if !selected.is_empty() {
                let (removed, errors) = {
                    let mut log = |line: String| lines.push(line);
                    cleaner::clean(&selected, &mut log)
                };
                if errors > 0 {
                    ok = false;
                }
                lines.push(format!(
                    "Cleaned {} item(s), {} errors.",
                    util::format_count(removed),
                    util::format_count(errors)
                ));
            }
        }
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_plans_path() -> PathBuf {
        // Unique per call: tests run in parallel threads and must not
        // share (and delete) each other's plans folder.
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!("pergo-agent-plans-test-{}-{n}", std::process::id()))
            .join("plans.json")
    }

    fn test_disk_dir() -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!("pergo-agent-disk-{}-{n}", std::process::id()))
    }

    fn allowing_config() -> Config {
        Config {
            agent_allow_mutations: true,
            ..Config::default()
        }
    }

    #[test]
    fn plan_apply_uses_saved_options_for_the_package() {
        let mut config = Config::default();
        let options = PackageOptions {
            source: "winget".to_string(),
            id: "Git.Git".to_string(),
            version: Some("2.50.0".to_string()),
            ..PackageOptions::default()
        };
        assert!(config.set_package_options(options).is_ok());
        let found = options_for(&config, "winget", "Git.Git");
        assert_eq!(found.version.as_deref(), Some("2.50.0"));
        assert!(options_for(&config, "winget", "Other.Tool").is_empty());
    }

    #[test]
    fn disk_plan_round_trip_recycles_the_file() {
        let _guard = crate::base::cancel::TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        cancel::reset();
        let plans = test_plans_path();
        let _ = std::fs::remove_dir_all(plans.parent().unwrap_or(&plans));
        let dir = test_disk_dir();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let file = dir.join("victim.txt");
        assert!(std::fs::write(&file, b"to recycle").is_ok());

        let summary = create_plan_at(
            &allowing_config(),
            &plans,
            &PlanRequest {
                kind: PlanKind::Disk,
                targets: Vec::new(),
                path: Some(file.clone()),
                leftovers: false,
                clean_kind: None,
            },
        )
        .unwrap_or_else(|error| panic!("create disk plan: {error}"));
        assert_ne!(summary.token, "");
        assert!(file.exists());

        let applied = apply_plan_at(&allowing_config(), &plans, &summary.token)
            .unwrap_or_else(|error| panic!("apply disk plan: {error}"));
        assert!(applied.ok, "output: {:?}", applied.output);
        assert!(!file.exists(), "file was recycled");

        // Single-use: the same token cannot apply again.
        let again = apply_plan_at(&allowing_config(), &plans, &summary.token);
        assert!(matches!(again, Err(error) if error.code == "not_found"));

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(plans.parent().unwrap_or(&plans));
        cancel::reset();
    }

    #[test]
    fn mutations_require_the_config_permission() {
        let plans = test_plans_path();
        let dir = test_disk_dir();
        let _ = std::fs::create_dir_all(&dir);
        let result = create_plan_at(
            &Config::default(),
            &plans,
            &PlanRequest {
                kind: PlanKind::Disk,
                targets: Vec::new(),
                path: Some(dir.clone()),
                leftovers: false,
                clean_kind: None,
            },
        );
        assert!(matches!(result, Err(error) if error.code == "mutations_disabled"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_cache_and_missing_path_are_not_found() {
        let plans = test_plans_path();
        let bogus_cache = create_plan_at(
            &allowing_config(),
            &plans,
            &PlanRequest {
                kind: PlanKind::Caches,
                targets: vec!["no-such-cache-xyz".to_string()],
                path: None,
                leftovers: false,
                clean_kind: None,
            },
        );
        assert!(matches!(bogus_cache, Err(error) if error.code == "not_found"));

        let missing = std::env::temp_dir().join("pergo-agent-definitely-absent-7f3a9.bin");
        let missing_plan = create_plan_at(
            &allowing_config(),
            &plans,
            &PlanRequest {
                kind: PlanKind::Disk,
                targets: Vec::new(),
                path: Some(missing),
                leftovers: false,
                clean_kind: None,
            },
        );
        assert!(matches!(missing_plan, Err(error) if error.code == "not_found"));
    }

    #[test]
    fn expired_plans_are_pruned_from_listings() {
        let plans = test_plans_path();
        let _ = std::fs::remove_dir_all(plans.parent().unwrap_or(&plans));
        let now = now_unix();
        let stale = PlanRecord {
            token: "stale-token".to_string(),
            kind: PlanKind::Disk,
            targets: Vec::new(),
            path: Some("C:\\somewhere\\file.txt".to_string()),
            root: Some("C:\\somewhere".to_string()),
            leftovers: false,
            clean_kind: None,
            created_unix: now - PLAN_TTL_SECS - 1,
            expires_unix: now - 1,
            summary: "Recycle a file".to_string(),
        };
        assert!(save_plans(&plans, &[stale]).is_ok());
        assert!(list_plans_at(&plans).is_empty());
        let _ = std::fs::remove_dir_all(plans.parent().unwrap_or(&plans));
    }
}
