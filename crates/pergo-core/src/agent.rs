//! Machine-readable agent interface: structured commands over the
//! same core scans the GUI uses, for users' coding agents driving
//! Pergo from a terminal. Read-only commands run directly; mutating
//! commands go through the plan/apply flow in `plan` (an expiring
//! single-use token, revalidated at apply time, gated on the
//! `agent_allow_mutations` config permission), also exposed as MCP
//! tools over stdio by `mcp`.
//!
//! The catalogue derives from the existing registries wherever one
//! exists (`CACHE_MANAGERS`, `inventory::SOURCES`, junk targets and
//! categories), so new managers, sources and cache locations flow in
//! without a parallel list to maintain. The completeness tests at
//! the bottom of this file plus the command list in `AGENTS.md`
//! (checked by test) keep the surface in sync with feature releases.
//!
//! Every result is a JSON envelope (`pergo.agent.v1`): success
//! carries `data`, failure carries `error { code, message }`.

use crate::base::config::Config;
use crate::base::model::{CleanItem, InstalledItem, Package};
use crate::cleanup::cleaner::{self, CleanKind};
use crate::cleanup::disk_usage::{self, ScanOptions, ScanProgress};
use crate::cleanup::{free_space, junk};
use crate::managers;
use crate::messages::AppMsg;
use crate::sources::{catalog, inventory, scan};
use crate::system::autorun;
use crate::system::dead_registry;
use rayon::prelude::*;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

mod mcp;
mod plan;

pub use mcp::serve_stdio as run_mcp_stdio;
pub use plan::{ApplyResult, PlanKind, PlanRequest, PlanSummary};

/// Envelope schema version emitted by every agent command.
pub const SCHEMA: &str = "pergo.agent.v1";

/// Every agent command, in help order. Keep in sync with the Agent
/// mode section of `AGENTS.md` (enforced by test below).
pub const COMMANDS: &[&str] = &[
    "updates",
    "installed",
    "search",
    "caches",
    "junk",
    "disk",
    "broken",
    "autorun",
    "cleaners",
    "diagnose",
    "plan",
    "apply",
    "plans",
    "mcp",
];

/// A failed agent command, with a stable machine-readable code.
#[derive(Clone, Debug)]
pub struct AgentError {
    /// Stable error code: `usage`, `not_found`, `scan_failed`, ...
    pub code: &'static str,
    /// Human-readable detail.
    pub message: String,
}

impl AgentError {
    fn usage(message: String) -> Self {
        Self {
            code: "usage",
            message,
        }
    }

    fn coded(code: &'static str, message: String) -> Self {
        Self { code, message }
    }
}

impl std::fmt::Display for AgentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for AgentError {}

/// Success envelope as one JSON line.
pub fn success_json(data: &Value) -> String {
    json!({ "schema": SCHEMA, "ok": true, "data": data }).to_string()
}

/// Error envelope as one JSON line.
pub fn error_json(error: &AgentError) -> String {
    json!({
        "schema": SCHEMA,
        "ok": false,
        "error": { "code": error.code, "message": error.message }
    })
    .to_string()
}

/// Plain-text usage for `pergo agent --help`.
pub fn usage_text() -> String {
    let mut text = String::from(
        "pergo agent <command> [args]  (machine-readable JSON, schema pergo.agent.v1)\n\nCommands:\n",
    );
    {
        use std::fmt::Write as _;
        for command in COMMANDS {
            let _ = writeln!(text, "  {command:<10} {}", command_description(command));
        }
    }
    text.push_str(
        "\nMutations go through plan -> apply (single-use token, 15 minutes) and\n\
         need \"agent_allow_mutations\": true in pergo.config.json. `mcp` starts\n\
         an MCP server on stdio instead of answering one command.\n\
         Exit codes: 0 ok, 2 usage error, 1 other failure. Errors are JSON on stdout.\n",
    );
    text
}

fn command_description(command: &str) -> &'static str {
    match command {
        "updates" => "Packages with available upgrades",
        "installed" => "Installed packages, optionally filtered by a query",
        "search" => "Search package catalogs: search <query>",
        "caches" => "Package-manager caches and junk groups with sizes",
        "junk" => "Junk groups only (the Caches tab junk side)",
        "disk" => "Disk usage summary for a folder: disk <path> [--top N]",
        "broken" => "Broken uninstall registry entries",
        "autorun" => "Startup entries and services",
        "cleaners" => "History cleaner items: cleaners <browsers|office|windows>",
        "diagnose" => "Storage hygiene summary: drives, caches, broken entries",
        "plan" => "Plan a mutation: plan <caches|updates|installed|disk|cleaners> ...",
        "apply" => "Apply a planned mutation by token: apply <token>",
        "plans" => "List pending (unexpired) plans",
        "mcp" => "MCP server on stdio: pergo agent mcp",
        _ => "",
    }
}

/// Run one agent command and return its `data` payload.
pub fn run(command: &str, args: &[String]) -> Result<Value, AgentError> {
    let config = Config::load();
    match command {
        "updates" => to_value(collect_updates(&config)),
        "installed" => {
            let query = args.first().map(String::as_str);
            to_value(installed_rows(&config, query))
        }
        "search" => {
            let Some(query) = args.first() else {
                return Err(AgentError::usage(
                    "search needs a query: pergo agent search <query>".to_string(),
                ));
            };
            to_value(collect_search(&config, query))
        }
        "caches" => to_value(cache_rows()),
        "junk" => to_value(junk_rows()),
        "disk" => {
            let (path, top) = parse_disk_args(args)?;
            to_value(disk_summary(&config, &path, top)?)
        }
        "broken" => to_value(broken_rows()),
        "autorun" => to_value(autorun_rows()),
        "cleaners" => {
            let Some(kind) = args.first() else {
                return Err(AgentError::usage(
                    "cleaners needs a kind: browsers, office or windows".to_string(),
                ));
            };
            let kind = parse_clean_kind(kind)?;
            to_value(cleaner_rows(kind))
        }
        "diagnose" => to_value(diagnose()),
        "plan" => {
            let request = plan::parse_request(args)?;
            to_value(plan::create_plan(&config, &request)?)
        }
        "apply" => {
            let Some(token) = args.first() else {
                return Err(AgentError::usage(
                    "apply needs a plan token: pergo agent apply <token>".to_string(),
                ));
            };
            to_value(plan::apply_plan(&config, token)?)
        }
        "plans" => to_value(plan::list_plans(&config)),
        "mcp" => Err(AgentError::usage(
            "mcp is a stdio server, not a one-shot command: run `pergo agent mcp`".to_string(),
        )),
        _ => Err(AgentError::usage(format!(
            "unknown agent command '{command}' (try: {})",
            COMMANDS.join(", ")
        ))),
    }
}

fn to_value<T: Serialize>(value: T) -> Result<Value, AgentError> {
    serde_json::to_value(value)
        .map_err(|error| AgentError::coded("internal", format!("could not encode result: {error}")))
}

pub(super) fn collect_updates(config: &Config) -> Vec<Package> {
    let (tx, rx) = mpsc::channel();
    scan::spawn_update_scan(tx, config.enabled_managers.clone());
    let mut packages = Vec::new();
    while let Ok(msg) = rx.recv() {
        match msg {
            AppMsg::Packages(pkgs) => packages.extend(pkgs),
            AppMsg::ScanDone => break,
            _ => {}
        }
    }
    // Saved Hide, Skip version, and Skip major rules apply here too.
    packages.retain(|p| crate::sources::update_rules::held_in_config(config, p).is_none());
    packages
}

pub(super) fn installed_rows(config: &Config, query: Option<&str>) -> Vec<InstalledItem> {
    let scans: Vec<Vec<InstalledItem>> = inventory::SOURCES
        .par_iter()
        .filter_map(|source| {
            if !config.is_manager_enabled(source) {
                return None;
            }
            Some(inventory::scan_source(source, config.show_system_components).unwrap_or_default())
        })
        .collect();
    let items: Vec<InstalledItem> = scans.into_iter().flatten().collect();
    let items = inventory::dedupe(&items);
    let Some(query) = query else {
        return items;
    };
    let needle = query.to_lowercase();
    items
        .into_iter()
        .filter(|item| {
            item.name.to_lowercase().contains(&needle)
                || item.id.to_lowercase().contains(&needle)
                || item.publisher.to_lowercase().contains(&needle)
                || item.source.to_lowercase().contains(&needle)
        })
        .collect()
}

fn collect_search(config: &Config, query: &str) -> Vec<catalog::InstallCandidate> {
    let (tx, rx) = mpsc::channel();
    catalog::spawn_search(tx, 1, query.to_string(), config.enabled_managers.clone());
    let mut candidates = Vec::new();
    while let Ok(msg) = rx.recv() {
        match msg {
            AppMsg::InstallSearchChunk { results, .. } => candidates.extend(results),
            AppMsg::InstallSearchDone { .. } => break,
            _ => {}
        }
    }
    candidates.sort_by(|a, b| a.source.cmp(&b.source).then_with(|| a.name.cmp(&b.name)));
    candidates
}

/// One cache or junk row with its size, for `caches` and `diagnose`.
#[derive(Serialize)]
pub struct AgentCacheRow {
    /// Manager name, or junk group id.
    pub name: String,
    /// `manager` or `junk`.
    pub kind: &'static str,
    /// Display label (cache label for managers, detail for junk).
    pub label: String,
    /// Clear command for manager rows, when the manager has one.
    pub command: Option<String>,
    /// Junk category label for junk rows.
    pub category: Option<String>,
    /// Total bytes the clear would remove (apparent sizes).
    pub bytes: u64,
    /// File count.
    pub files: u64,
    /// Junk target paths (empty for manager rows; cleared by name).
    pub paths: Vec<String>,
    /// True for the Recycle Bin group.
    pub recycle: bool,
}

fn cache_rows() -> Vec<AgentCacheRow> {
    let manager_rows = || {
        managers::CACHE_MANAGERS
            .par_iter()
            .filter_map(|name| {
                let (bytes, files) = managers::cache_stats(name);
                if bytes == 0 && files == 0 {
                    return None;
                }
                let (label, command) = managers::cache_info(name).unwrap_or((name, ""));
                Some(AgentCacheRow {
                    name: (*name).to_string(),
                    kind: "manager",
                    label: label.to_string(),
                    command: (!command.is_empty()).then(|| command.to_string()),
                    category: None,
                    bytes,
                    files: files as u64,
                    paths: Vec::new(),
                    recycle: false,
                })
            })
            .collect::<Vec<_>>()
    };
    let (mut rows, junk) = rayon::join(manager_rows, junk_rows);
    rows.extend(junk);
    rows
}

fn junk_rows() -> Vec<AgentCacheRow> {
    junk::scan()
        .iter()
        .map(|group| AgentCacheRow {
            name: group.name.clone(),
            kind: "junk",
            label: group.detail.clone(),
            command: None,
            category: Some(group.category.label().to_string()),
            bytes: group.size,
            files: group.files as u64,
            paths: group
                .paths
                .iter()
                .map(|path| path.display().to_string())
                .collect(),
            recycle: group.recycle,
        })
        .collect()
}

/// Disk usage summary payload for one folder.
#[derive(Serialize)]
pub struct AgentDiskSummary {
    /// Scan root as given.
    pub root: String,
    /// File count under the root.
    pub files: u64,
    /// Folder count under the root, root included.
    pub folders: u64,
    /// Allocated bytes under the root.
    pub allocated_bytes: u64,
    /// Apparent bytes under the root.
    pub apparent_bytes: u64,
    /// Unreadable entries encountered.
    pub errors: u64,
    /// Links not followed.
    pub links_not_followed: u64,
    /// Allocated bytes per data category.
    pub categories: Vec<AgentCategoryTotal>,
    /// Largest reclaimable folders ("Worth a look").
    pub findings: Vec<AgentFinding>,
    /// Largest top-level entries, largest first.
    pub largest: Vec<AgentLargest>,
}

/// Allocated bytes for one data category.
#[derive(Serialize)]
pub struct AgentCategoryTotal {
    /// Category label.
    pub category: String,
    /// Allocated bytes.
    pub bytes: u64,
}

/// One reclaimable finding.
#[derive(Serialize)]
pub struct AgentFinding {
    /// Full path.
    pub path: String,
    /// Why its space can be had back.
    pub reason: String,
    /// Allocated bytes.
    pub bytes: u64,
}

/// One largest top-level entry under the scan root.
#[derive(Serialize)]
pub struct AgentLargest {
    /// Leaf name.
    pub name: String,
    /// Full path.
    pub path: String,
    /// `folder`, `file`, `link` or `item`.
    pub kind: &'static str,
    /// Allocated bytes.
    pub bytes: u64,
    /// Share of the root's allocated bytes (0..1).
    pub share: f64,
}

fn parse_disk_args(args: &[String]) -> Result<(PathBuf, usize), AgentError> {
    let mut path: Option<PathBuf> = None;
    let mut top = 20usize;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--top" {
            let Some(value) = iter.next() else {
                return Err(AgentError::usage("--top needs a number".to_string()));
            };
            top = value
                .parse::<usize>()
                .map_err(|_| AgentError::usage(format!("--top needs a number, got '{value}'")))?;
            top = top.clamp(1, 100);
        } else if path.is_none() {
            path = Some(PathBuf::from(arg));
        } else {
            return Err(AgentError::usage(format!("unexpected argument '{arg}'")));
        }
    }
    path.ok_or_else(|| AgentError::usage("disk needs a path: pergo agent disk <path>".to_string()))
        .map(|path| (path, top))
}

fn disk_summary(
    config: &Config,
    root: &std::path::Path,
    top: usize,
) -> Result<AgentDiskSummary, AgentError> {
    let options = ScanOptions {
        include_hidden: config.disk_include_hidden,
        ..ScanOptions::default()
    };
    let progress = Arc::new(ScanProgress::new());
    let tree = disk_usage::scan(root, &options, &progress)
        .map_err(|message| AgentError::coded("scan_failed", message))?;
    let total = tree.allocated(0);
    let floor = if total > 10 * 1024 * 1024 * 1024 {
        100 * 1024 * 1024
    } else {
        10 * 1024 * 1024
    };
    let findings = disk_usage::findings(&tree, floor, 10)
        .iter()
        .map(|finding| AgentFinding {
            path: tree.path_of(finding.node).display().to_string(),
            reason: finding.reason.label().to_string(),
            bytes: finding.bytes,
        })
        .collect();
    let largest = tree
        .children(0)
        .take(top)
        .map(|id| {
            let bytes = tree.allocated(id);
            AgentLargest {
                name: tree.name(id).to_string(),
                path: tree.path_of(id).display().to_string(),
                kind: match tree.kind(id) {
                    disk_usage::NodeKind::Directory => "folder",
                    disk_usage::NodeKind::File => "file",
                    disk_usage::NodeKind::Link => "link",
                    disk_usage::NodeKind::Other => "item",
                },
                bytes,
                share: if total > 0 {
                    bytes as f64 / total as f64
                } else {
                    0.0
                },
            }
        })
        .collect();
    Ok(AgentDiskSummary {
        root: root.display().to_string(),
        files: u64::from(tree.files(0)),
        folders: u64::from(tree.dirs(0)),
        allocated_bytes: total,
        apparent_bytes: tree.apparent_bytes(0),
        errors: u64::from(tree.errors(0)),
        links_not_followed: u64::from(tree.links(0)),
        categories: disk_usage::category_totals(&tree)
            .into_iter()
            .map(|(category, bytes)| AgentCategoryTotal {
                category: category.label().to_string(),
                bytes,
            })
            .collect(),
        findings,
        largest,
    })
}

/// One broken registry entry, agent shape.
#[derive(Serialize)]
pub struct AgentBrokenEntry {
    /// Display name.
    pub name: String,
    /// Publisher, when present.
    pub publisher: String,
    /// Installed version, when present.
    pub version: String,
    /// Why the entry is treated as broken.
    pub reason: String,
    /// Full registry path.
    pub registry_key: String,
}

fn broken_rows() -> Vec<AgentBrokenEntry> {
    dead_registry::scan()
        .iter()
        .map(|entry| AgentBrokenEntry {
            name: entry.name.clone(),
            publisher: entry.publisher.clone(),
            version: entry.version.clone(),
            reason: entry.reason.clone(),
            registry_key: entry.registry_key.clone(),
        })
        .collect()
}

/// One autorun entry, agent shape.
#[derive(Serialize)]
pub struct AgentAutorunEntry {
    /// Stable identifier.
    pub id: String,
    /// Entry name.
    pub name: String,
    /// Command, file path, or service image path.
    pub command: String,
    /// Registry key path or startup folder.
    pub location: String,
    /// Entry kind label.
    pub kind: String,
    /// `All users` or `Current user`.
    pub user: String,
    /// Description shown in the Autorun table.
    pub description: String,
    /// Publisher or owner.
    pub publisher: String,
    /// Running, stopped, or invalid status.
    pub status: String,
    /// Service start type label, or empty for non-services.
    pub start: String,
    /// Scheduled tasks: whether the task is enabled.
    pub enabled: bool,
    /// Scheduled tasks: trigger summary, empty for other kinds.
    pub trigger: String,
    /// Scheduled tasks: next run time label, empty when none is known.
    pub next_run: String,
}

fn autorun_rows() -> Vec<AgentAutorunEntry> {
    autorun::scan()
        .iter()
        .map(|entry| AgentAutorunEntry {
            id: entry.id.clone(),
            name: entry.name.clone(),
            command: entry.command.clone(),
            location: entry.location.clone(),
            kind: format!("{:?}", entry.kind),
            user: entry.user.clone(),
            description: entry.description.clone(),
            publisher: entry.publisher.clone(),
            status: entry.status.clone(),
            start: entry.start_label(),
            enabled: entry.enabled,
            trigger: entry.trigger.clone(),
            next_run: entry.next_run.clone(),
        })
        .collect()
}

/// One cleaner item, agent shape (the clean action is not exposed).
#[derive(Serialize)]
pub struct AgentCleanItem {
    /// Stable identifier.
    pub id: String,
    /// Row name.
    pub name: String,
    /// Short description.
    pub detail: String,
    /// Size in bytes of removable files.
    pub bytes: u64,
    /// Number of files or registry values found.
    pub files: u64,
}

pub(super) fn parse_clean_kind(text: &str) -> Result<CleanKind, AgentError> {
    match text.to_lowercase().as_str() {
        "browsers" => Ok(CleanKind::Browsers),
        "office" => Ok(CleanKind::Office),
        "windows" => Ok(CleanKind::Windows),
        _ => Err(AgentError::usage(format!(
            "unknown cleaner kind '{text}' (use browsers, office or windows)"
        ))),
    }
}

fn cleaner_rows(kind: CleanKind) -> Vec<AgentCleanItem> {
    cleaner::scan(kind)
        .iter()
        .map(|item: &CleanItem| AgentCleanItem {
            id: item.id.clone(),
            name: item.name.clone(),
            detail: item.detail.clone(),
            bytes: item.size,
            files: item.files as u64,
        })
        .collect()
}

/// One drive row for `diagnose`.
#[derive(Serialize)]
pub struct AgentDrive {
    /// Drive root such as `C:\`.
    pub root: String,
    /// Total bytes.
    pub total_bytes: u64,
    /// Free bytes.
    pub free_bytes: u64,
    /// True for removable drives.
    pub removable: bool,
    /// Drive type label.
    pub kind: String,
}

/// Storage hygiene summary payload.
#[derive(Serialize)]
pub struct AgentDiagnose {
    /// Local drives with free space.
    pub drives: Vec<AgentDrive>,
    /// Manager cache and junk rows (same as `caches`).
    pub caches: Vec<AgentCacheRow>,
    /// Sum of manager cache bytes.
    pub manager_cache_bytes: u64,
    /// Sum of junk group bytes.
    pub junk_bytes: u64,
    /// Broken registry entries found.
    pub broken_entries: usize,
}

fn diagnose() -> AgentDiagnose {
    let caches = cache_rows();
    AgentDiagnose {
        drives: free_space::drives()
            .iter()
            .map(|drive| AgentDrive {
                root: drive.root.clone(),
                total_bytes: drive.total_bytes,
                free_bytes: drive.free_bytes,
                removable: drive.removable,
                kind: drive.kind.label(drive.removable).to_string(),
            })
            .collect(),
        manager_cache_bytes: caches
            .iter()
            .filter(|row| row.kind == "manager")
            .map(|row| row.bytes)
            .sum(),
        junk_bytes: caches
            .iter()
            .filter(|row| row.kind == "junk")
            .map(|row| row.bytes)
            .sum(),
        broken_entries: dead_registry::scan().len(),
        caches,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::model::JunkCategory;
    use std::collections::HashSet;
    use std::path::Path;

    #[test]
    fn every_command_is_documented_in_agents_md() {
        let agents = include_str!("../../../AGENTS.md");
        for command in COMMANDS {
            assert!(
                agents.contains(&format!("pergo agent {command}")),
                "AGENTS.md does not document `pergo agent {command}`"
            );
        }
    }

    #[test]
    fn every_cache_manager_has_agent_cache_info() {
        for name in managers::CACHE_MANAGERS {
            assert!(
                managers::cache_info(name).is_some(),
                "cache manager {name} has no cache_info mapping"
            );
        }
    }

    #[test]
    fn junk_categories_are_complete_and_distinct() {
        let seen: HashSet<JunkCategory> = JunkCategory::ALL.iter().copied().collect();
        assert_eq!(seen.len(), JunkCategory::ALL.len());
        for category in JunkCategory::ALL {
            assert_ne!(category.label(), "");
        }
    }

    #[test]
    fn unknown_command_and_bad_kind_are_usage_errors() {
        let expect_usage = |result: Result<Value, AgentError>| {
            let error = result
                .err()
                .unwrap_or_else(|| panic!("expected a usage error"));
            assert_eq!(error.code, "usage");
        };
        expect_usage(run("nope", &[]));
        expect_usage(run("cleaners", &["bogus".to_string()]));
        expect_usage(run("disk", &[]));
    }

    #[test]
    fn disk_summary_reports_fixture_totals() {
        let root = Path::new("target")
            .join("test-agent-disk")
            .join(std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::create_dir_all(root.join("alpha"));
        let _ = std::fs::write(root.join("alpha/big.bin"), vec![b'x'; 9000]);
        let _ = std::fs::write(root.join("small.bin"), vec![b'x'; 500]);
        let data = run(
            "disk",
            &[
                root.display().to_string(),
                "--top".to_string(),
                "5".to_string(),
            ],
        )
        .unwrap_or_else(|error| panic!("disk run: {error}"));
        assert!(data["allocated_bytes"].as_u64().unwrap_or(0) > 0, "{data}");
        assert_eq!(data["largest"][0]["name"], "alpha", "{data}");
        assert!(
            data["largest"][0]["share"].as_f64().unwrap_or(0.0) > 0.5,
            "{data}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
