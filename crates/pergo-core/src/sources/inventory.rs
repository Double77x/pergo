//! Installed inventory: scan every source and merge duplicate rows.
//!
//! `dedupe` merges manager rows with matching registry rows, then matching
//! Store rows by package family. Unmatched Store rows share one row per
//! package family; unmatched registry rows stay. Match keys (lowercase names,
//! publishers, paths, and uninstaller executables) are computed once per row
//! before the manager loop.

use crate::base::model::{InstalledItem, RegistryRef};
use crate::base::util;
use crate::managers;
use crate::sources::programs;
use crate::sources::store;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// Source names in sidebar order.
pub const SOURCES: &[&str] = &[
    "winget", "scoop", "choco", "npm", "pnpm", "yarn", "bun", "pip", "uv", "pipx", "uvtool",
    "dotnet", "cargo", "vscode", "programs", "ms_store",
];

/// Sources that list through a package manager (same names as the managers
/// registered in `managers::all_managers`).
const MANAGER_SOURCES: &[&str] = &[
    "winget", "scoop", "choco", "npm", "pnpm", "yarn", "bun", "pip", "uv", "pipx", "uvtool",
    "dotnet", "cargo", "vscode",
];

/// True when a source lists through a package manager.
pub fn is_manager_source(source: &str) -> bool {
    MANAGER_SOURCES.contains(&source)
}

/// Scan one source and return its rows, without dedupe or icons.
pub fn scan_source(source: &str, show_system: bool) -> Result<Vec<InstalledItem>, String> {
    match source {
        "programs" => Ok(programs::scan_registry()
            .iter()
            .filter(|p| show_system || !p.system_component)
            .map(InstalledItem::from_program)
            .collect()),
        "ms_store" => Ok(store::scan()
            .iter()
            .filter(|p| show_system || !p.system_component)
            .map(InstalledItem::from_program)
            .collect()),
        other => scan_manager(other),
    }
}

fn scan_manager(source: &str) -> Result<Vec<InstalledItem>, String> {
    let Some(manager) = managers::all_managers()
        .into_iter()
        .find(|m| m.name() == source)
    else {
        return Err(format!("unknown source: {source}"));
    };
    if !managers::manager_available(manager.as_ref()) {
        return Ok(Vec::new());
    }
    manager.list_installed_details()
}

/// Merge duplicate rows from several sources into one row per app.
/// Manager rows absorb matching registry rows; Store rows use the package
/// family as their key. Matching works on precomputed lowercase keys so a
/// scan with every source enabled does not rebuild strings for each pair.
pub fn dedupe(items: &[InstalledItem]) -> Vec<InstalledItem> {
    let mut registry: Vec<usize> = Vec::new();
    let mut store_rows: Vec<usize> = Vec::new();
    let mut manager_rows: Vec<usize> = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        if item.source == "programs" {
            registry.push(idx);
        } else if item.source == "ms_store" || item.store_app {
            store_rows.push(idx);
        } else if is_manager_source(&item.source) {
            manager_rows.push(idx);
        } else {
            registry.push(idx);
        }
    }
    let reg_keys: Vec<MatchKeys<'_>> = registry.iter().map(|&i| registry_keys(&items[i])).collect();
    let mut used = vec![false; registry.len()];
    let mut used_store = vec![false; store_rows.len()];
    // Exact-match indexes over registry positions. The manager loop still
    // visits positions in registry order, running the full predicate only
    // for indexed candidates and the substring fallbacks for the rest, so
    // the first-unused-match semantics are unchanged.
    let mut by_ref: HashMap<&RegistryRef, Vec<usize>> = HashMap::new();
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut by_publisher_version: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    let mut by_location: HashMap<&str, Vec<usize>> = HashMap::new();
    for (pos, keys) in reg_keys.iter().enumerate() {
        if let Some(reference) = keys.registry_ref {
            by_ref.entry(reference).or_default().push(pos);
        }
        if !keys.name.is_empty() {
            by_name.entry(keys.name.as_str()).or_default().push(pos);
        }
        if !keys.publisher.is_empty() && !keys.version.is_empty() {
            by_publisher_version
                .entry((keys.publisher.as_str(), keys.version))
                .or_default()
                .push(pos);
        }
        if keys.location.len() > 3 {
            by_location
                .entry(keys.location.as_str())
                .or_default()
                .push(pos);
        }
    }
    let mut store_by_key: HashMap<String, Vec<usize>> = HashMap::new();
    for (pos, &idx) in store_rows.iter().enumerate() {
        let item = &items[idx];
        for raw in [
            item.package_family_name.trim(),
            item.package_full_name.trim(),
        ] {
            if !raw.is_empty() {
                store_by_key
                    .entry(raw.to_ascii_lowercase())
                    .or_default()
                    .push(pos);
            }
        }
    }
    let mut out: Vec<InstalledItem> = Vec::with_capacity(items.len());
    for &manager_idx in &manager_rows {
        let mut manager = items[manager_idx].clone();
        let manager_key = manager_keys(&manager);
        let mut candidates: Vec<usize> = Vec::new();
        if let Some(reference) = manager_key.registry_ref
            && let Some(positions) = by_ref.get(reference)
        {
            candidates.extend(positions.iter().copied());
        }
        for needle in [&manager_key.name, &manager_key.id] {
            if !needle.is_empty()
                && let Some(positions) = by_name.get(needle.as_str())
            {
                candidates.extend(positions.iter().copied());
            }
        }
        if !manager_key.publisher.is_empty()
            && !manager_key.version.is_empty()
            && let Some(positions) =
                by_publisher_version.get(&(manager_key.publisher.as_str(), manager_key.version))
        {
            candidates.extend(positions.iter().copied());
        }
        if manager_key.location.len() > 3
            && let Some(positions) = by_location.get(manager_key.location.as_str())
        {
            candidates.extend(positions.iter().copied());
        }
        candidates.sort_unstable();
        candidates.dedup();
        let pos = (0..registry.len()).find(|&pos| {
            if used[pos] {
                return false;
            }
            if candidates.binary_search(&pos).is_ok() {
                matches_registry_keys(&manager_key, &reg_keys[pos])
            } else {
                fallback_matches_registry(&manager_key, &reg_keys[pos])
            }
        });
        if let Some(pos) = pos {
            used[pos] = true;
            merge_registry(&mut manager, &items[registry[pos]]);
        }
        let mut store_candidates: Vec<usize> = Vec::new();
        for raw in [
            manager.package_family_name.trim(),
            manager.package_full_name.trim(),
        ] {
            if !raw.is_empty()
                && let Some(positions) = store_by_key.get(&raw.to_ascii_lowercase())
            {
                store_candidates.extend(positions.iter().copied());
            }
        }
        store_candidates.sort_unstable();
        store_candidates.dedup();
        let found = store_candidates
            .into_iter()
            .find(|&pos| !used_store[pos] && matches_store(&manager, &items[store_rows[pos]]));
        if let Some(pos) = found {
            used_store[pos] = true;
            merge_store(&mut manager, &items[store_rows[pos]]);
        }
        out.push(manager);
    }
    let mut seen_families: HashSet<String> = HashSet::new();
    for (pos, &idx) in store_rows.iter().enumerate() {
        if used_store[pos] {
            continue;
        }
        let item = &items[idx];
        let family = item.package_family_name.trim().to_ascii_lowercase();
        let key = if family.is_empty() {
            format!("{}|{}", item.source, item.id)
        } else {
            family
        };
        if seen_families.insert(key) {
            out.push(item.clone());
        }
    }
    for (pos, &idx) in registry.iter().enumerate() {
        if !used[pos] {
            out.push(items[idx].clone());
        }
    }
    out.sort_by(|a, b| {
        util::cmp_ascii_lowercase(&a.name, &b.name)
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| a.id.cmp(&b.id))
    });
    out
}

/// Groups of rows (from the raw, pre-dedupe scan) that install the same
/// app more than once: a manager row absorbing a matching registry or
/// Store row (the pairs [`dedupe`] merges away), and the same app listed
/// by two managers. A group needs at least two rows from at least two
/// sources and at least one manager row. Cross-manager matching requires
/// agreement beyond the name: the same normalized id with compatible
/// versions, or the same name at the same install location. Rows are
/// cloned and sorted deterministically (groups by their first row).
pub fn duplicate_groups(items: &[InstalledItem]) -> Vec<Vec<InstalledItem>> {
    fn find(parent: &mut [usize], mut node: usize) -> usize {
        while parent[node] != node {
            let next = parent[node];
            parent[node] = parent[next];
            node = next;
        }
        node
    }
    fn union(parent: &mut [usize], a: usize, b: usize) {
        let (ra, rb) = (find(parent, a), find(parent, b));
        if ra != rb {
            parent[rb] = ra;
        }
    }

    let mut parent: Vec<usize> = (0..items.len()).collect();
    let mut managers: Vec<usize> = Vec::new();
    let mut registry: Vec<usize> = Vec::new();
    let mut store_rows: Vec<usize> = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        if item.source == "programs" {
            registry.push(idx);
        } else if item.source == "ms_store" || item.store_app {
            store_rows.push(idx);
        } else if is_manager_source(&item.source) {
            managers.push(idx);
        } else {
            registry.push(idx);
        }
    }
    // Manager rows absorbing registry/Store rows, with the same match
    // predicates dedupe uses (but every match unions, not first-unused).
    let manager_keys: Vec<MatchKeys<'_>> =
        managers.iter().map(|&i| manager_keys(&items[i])).collect();
    let reg_keys: Vec<MatchKeys<'_>> = registry.iter().map(|&i| registry_keys(&items[i])).collect();
    for (mi, &manager_idx) in managers.iter().enumerate() {
        for (ri, &reg_idx) in registry.iter().enumerate() {
            if matches_registry_keys(&manager_keys[mi], &reg_keys[ri]) {
                union(&mut parent, manager_idx, reg_idx);
            }
        }
        for &store_idx in &store_rows {
            if matches_store(&items[manager_idx], &items[store_idx]) {
                union(&mut parent, manager_idx, store_idx);
            }
        }
    }
    // Cross-manager duplicates: same normalized id with compatible
    // versions, or same normalized name at the same install location.
    for a in 0..managers.len() {
        for b in (a + 1)..managers.len() {
            let (left, right) = (&items[managers[a]], &items[managers[b]]);
            if left.source == right.source {
                continue;
            }
            let same_id = !manager_keys[a].id.is_empty()
                && manager_keys[a].id == manager_keys[b].id
                && (left.version.is_empty()
                    || right.version.is_empty()
                    || left.version.eq_ignore_ascii_case(&right.version));
            let same_place = !manager_keys[a].name.is_empty()
                && manager_keys[a].name == manager_keys[b].name
                && manager_keys[a].location.len() > 3
                && manager_keys[a].location == manager_keys[b].location;
            if same_id || same_place {
                union(&mut parent, managers[a], managers[b]);
            }
        }
    }
    let mut by_root: HashMap<usize, Vec<usize>> = HashMap::new();
    for idx in 0..items.len() {
        let root = find(&mut parent, idx);
        by_root.entry(root).or_default().push(idx);
    }
    let mut groups: Vec<Vec<InstalledItem>> = by_root
        .into_values()
        .filter(|group| {
            group.len() >= 2
                && group.iter().any(|&i| is_manager_source(&items[i].source))
                && group
                    .iter()
                    .map(|&i| items[i].source.as_str())
                    .collect::<HashSet<_>>()
                    .len()
                    >= 2
        })
        .map(|group| {
            let mut rows: Vec<InstalledItem> =
                group.into_iter().map(|i| items[i].clone()).collect();
            rows.sort_by(|a, b| {
                util::cmp_ascii_lowercase(&a.name, &b.name)
                    .then_with(|| a.source.cmp(&b.source))
                    .then_with(|| a.id.cmp(&b.id))
            });
            rows
        })
        .collect();
    groups.sort_by(|a, b| {
        let (Some(x), Some(y)) = (a.first(), b.first()) else {
            return Ordering::Equal;
        };
        util::cmp_ascii_lowercase(&x.name, &y.name)
            .then_with(|| x.source.cmp(&y.source))
            .then_with(|| x.id.cmp(&y.id))
    });
    groups
}

fn normalized(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect()
}

fn norm_path_text(text: &str) -> String {
    crate::base::util::expand_env(text.trim().trim_matches('"'))
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

struct MatchKeys<'a> {
    registry_ref: Option<&'a crate::base::model::RegistryRef>,
    name: String,
    id: String,
    publisher: String,
    version: &'a str,
    location: String,
    command: String,
    exe: String,
}

fn manager_keys(item: &InstalledItem) -> MatchKeys<'_> {
    MatchKeys {
        registry_ref: item.registry_ref.as_ref(),
        name: normalized(&item.name),
        id: normalized(&item.id),
        publisher: normalized(&item.publisher),
        version: &item.version,
        location: norm_path_text(&item.install_location),
        command: String::new(),
        exe: String::new(),
    }
}

fn registry_keys(item: &InstalledItem) -> MatchKeys<'_> {
    let command = format!("{} {}", item.uninstall_command, item.install_location);
    let program = item.to_program();
    let effective = crate::sources::programs::effective_command(&program);
    let (exe, _) = crate::base::util::parse_command_line(&effective);
    let exe = norm_path_text(&exe);
    MatchKeys {
        registry_ref: item.registry_ref.as_ref(),
        name: normalized(&item.name),
        id: String::new(),
        publisher: normalized(&item.publisher),
        version: &item.version,
        location: norm_path_text(&item.install_location),
        command: norm_path_text(&command),
        exe,
    }
}

fn matches_registry_keys(manager: &MatchKeys<'_>, reg: &MatchKeys<'_>) -> bool {
    if let (Some(a), Some(b)) = (manager.registry_ref, reg.registry_ref)
        && a == b
    {
        return true;
    }
    if !manager.name.is_empty() && manager.name == reg.name {
        return true;
    }
    if !manager.id.is_empty() && manager.id == reg.name {
        return true;
    }
    if !manager.publisher.is_empty()
        && manager.publisher == reg.publisher
        && !manager.version.is_empty()
        && manager.version == reg.version
    {
        return true;
    }
    if manager.location.len() > 3 && manager.location == reg.location {
        return true;
    }
    fallback_matches_registry(manager, reg)
}

/// The substring fallbacks of [`matches_registry_keys`]: the manager's
/// install folder inside the registry uninstall command, or at the start of
/// the registry uninstaller executable path. These are the only branches
/// that can match a row the exact-match indexes did not surface.
fn fallback_matches_registry(manager: &MatchKeys<'_>, reg: &MatchKeys<'_>) -> bool {
    (manager.location.len() > 3 && reg.command.contains(&manager.location))
        || (!manager.location.is_empty() && exception_matches(&reg.exe, &manager.location))
}

/// True when a manager row and a registry row describe the same app.
#[cfg(test)]
pub fn matches_registry(manager: &InstalledItem, reg: &InstalledItem) -> bool {
    matches_registry_keys(&manager_keys(manager), &registry_keys(reg))
}

fn exception_matches(exe: &str, location: &str) -> bool {
    exe.len() > 3 && exe.starts_with(location)
}

/// True when a manager row refers to the same MSIX package as a Store row.
fn matches_store(manager: &InstalledItem, store: &InstalledItem) -> bool {
    if !store.store_app && store.source != "ms_store" {
        return false;
    }
    let family = manager.package_family_name.trim();
    if !family.is_empty() && family.eq_ignore_ascii_case(store.package_family_name.trim()) {
        return true;
    }
    let full = manager.package_full_name.trim();
    !full.is_empty() && full.eq_ignore_ascii_case(store.package_full_name.trim())
}

fn merge_store(manager: &mut InstalledItem, store: &InstalledItem) {
    let fill = |dst: &mut String, src: &str| {
        if dst.trim().is_empty() && !src.trim().is_empty() {
            *dst = src.to_string();
        }
    };
    fill(&mut manager.publisher, &store.publisher);
    fill(&mut manager.install_date, &store.install_date);
    fill(&mut manager.website, &store.website);
    fill(&mut manager.comment, &store.comment);
    fill(&mut manager.install_location, &store.install_location);
    fill(&mut manager.package_full_name, &store.package_full_name);
    fill(&mut manager.package_family_name, &store.package_family_name);
    fill(&mut manager.scope, &store.scope);
    fill(&mut manager.arch, &store.arch);
    if manager.size_kb == 0 {
        manager.size_kb = store.size_kb;
    }
    if manager.icon_key.is_empty() && !store.icon_key.is_empty() {
        manager.icon_key.clone_from(&store.icon_key);
    }
}

fn merge_registry(manager: &mut InstalledItem, reg: &InstalledItem) {
    let fill = |dst: &mut String, src: &str| {
        if dst.trim().is_empty() && !src.trim().is_empty() {
            *dst = src.to_string();
        }
    };
    fill(&mut manager.publisher, &reg.publisher);
    fill(&mut manager.version, &reg.version);
    fill(&mut manager.install_date, &reg.install_date);
    fill(&mut manager.website, &reg.website);
    fill(&mut manager.comment, &reg.comment);
    fill(&mut manager.installer, &reg.installer);
    fill(&mut manager.install_location, &reg.install_location);
    fill(&mut manager.registry_key, &reg.registry_key);
    fill(&mut manager.display_icon, &reg.display_icon);
    fill(&mut manager.scope, &reg.scope);
    fill(&mut manager.arch, &reg.arch);
    if manager.size_kb == 0 {
        manager.size_kb = reg.size_kb;
    }
    if manager.registry_ref.is_none() {
        manager.registry_ref.clone_from(&reg.registry_ref);
    }
    if manager.icon_key.is_empty() && !reg.icon_key.is_empty() {
        manager.icon_key.clone_from(&reg.icon_key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(source: &str, name: &str, id: &str) -> InstalledItem {
        InstalledItem {
            source: source.to_string(),
            name: name.to_string(),
            id: id.to_string(),
            icon_key: format!("{source}|{id}"),
            ..InstalledItem::default()
        }
    }

    #[test]
    fn manager_row_absorbs_registry_row() {
        let mut manager = item("winget", "Example Viewer", "Example.Viewer");
        manager.uninstall_command = String::new();
        let mut registry = item("programs", "Example Viewer", "HKLM\\Uninstall\\Example");
        registry.publisher = "Example Corp".to_string();
        registry.version = "2.0".to_string();
        registry.install_location = "C:\\Program Files\\Example".to_string();
        let rows = dedupe(&[manager, registry]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, "winget");
        assert_eq!(rows[0].id, "Example.Viewer");
        assert_eq!(rows[0].publisher, "Example Corp");
        assert_eq!(rows[0].version, "2.0");
        assert_eq!(rows[0].icon_key, "winget|Example.Viewer");
    }

    #[test]
    fn unmatched_registry_row_stays() {
        let rows = dedupe(&[
            item("winget", "Example Viewer", "Example.Viewer"),
            item("programs", "Other Tool", "HKLM\\Uninstall\\Other"),
        ]);
        assert_eq!(rows.len(), 2);
        let counts: Vec<(&str, usize)> = SOURCES
            .iter()
            .map(|source| (*source, rows.iter().filter(|r| r.source == *source).count()))
            .collect();
        assert_eq!(
            counts,
            vec![
                ("winget", 1),
                ("scoop", 0),
                ("choco", 0),
                ("npm", 0),
                ("pnpm", 0),
                ("yarn", 0),
                ("bun", 0),
                ("pip", 0),
                ("uv", 0),
                ("pipx", 0),
                ("uvtool", 0),
                ("dotnet", 0),
                ("cargo", 0),
                ("vscode", 0),
                ("programs", 1),
                ("ms_store", 0),
            ]
        );
    }

    fn versioned(source: &str, name: &str, id: &str, version: &str) -> InstalledItem {
        let mut item = item(source, name, id);
        item.version = version.to_string();
        item
    }

    #[test]
    fn duplicate_groups_find_cross_manager_copies() {
        let rows = vec![
            versioned("npm", "Tool", "tool", "1.0.0"),
            versioned("pnpm", "Tool", "tool", "1.0.0"),
            versioned("yarn", "Tool", "tool", "2.0.0"),
            item("winget", "Solo", "Solo.App"),
        ];
        let groups = duplicate_groups(&rows);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].len(), 2);
        assert_eq!(groups[0][0].source, "npm");
        assert_eq!(groups[0][1].source, "pnpm");
    }

    #[test]
    fn duplicate_groups_require_id_or_location_agreement() {
        // Same display name alone never groups.
        let rows = vec![
            item("winget", "Example", "Example.One"),
            item("scoop", "Example", "example-two"),
        ];
        assert!(duplicate_groups(&rows).is_empty());

        // Same name at the same install location groups even with
        // different ids.
        let mut a = item("winget", "Example", "Example.One");
        a.install_location = "C:\\Apps\\Example".to_string();
        let mut b = item("scoop", "Example", "example-two");
        b.install_location = "c:\\apps\\example".to_string();
        let groups = duplicate_groups(&[a, b]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].len(), 2);
    }

    #[test]
    fn duplicate_groups_find_absorbed_registry_pairs() {
        let mut manager = item("winget", "Example Viewer", "Example.Viewer");
        manager.version = "2.0".to_string();
        let mut registry = item("programs", "Example Viewer", "HKLM\\Uninstall\\Example");
        registry.publisher = "Example Corp".to_string();
        registry.version = "2.0".to_string();
        registry.install_location = "C:\\Program Files\\Example".to_string();
        let groups = duplicate_groups(&[manager, registry]);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].len(), 2);
        assert!(groups[0].iter().any(|r| r.source == "winget"));
        assert!(groups[0].iter().any(|r| r.source == "programs"));
    }

    #[test]
    fn store_rows_dedupe_by_package_family() {
        let mut a = item("ms_store", "Calculator", "A");
        a.store_app = true;
        a.package_family_name = "Microsoft.WindowsCalculator_8wekyb3d8bbwe".to_string();
        let mut b = a.clone();
        b.id = "B".to_string();
        let rows = dedupe(&[a, b]);
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn winget_msix_row_absorbs_store_row() {
        let mut manager = item("winget", "Windows Terminal", "Microsoft.WindowsTerminal");
        manager.package_family_name = "Microsoft.WindowsTerminal_8wekyb3d8bbwe".to_string();
        let mut store = item(
            "ms_store",
            "Windows Terminal",
            "Microsoft.WindowsTerminal_8wekyb3d8bbwe",
        );
        store.store_app = true;
        store.package_family_name = "Microsoft.WindowsTerminal_8wekyb3d8bbwe".to_string();
        store.comment = "Store copy".to_string();
        let rows = dedupe(&[manager, store]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, "winget");
        assert_eq!(rows[0].comment, "Store copy");
    }

    #[test]
    fn registry_ref_matches_registry_row() {
        use crate::base::model::RegistryRef;
        use crate::system::registry::{Root, View};
        let mut manager = item("winget", "ArtCraft Launcher", "ArtCraft.CraftLauncher");
        manager.uninstall_command =
            "winget uninstall --id ArtCraft.CraftLauncher --silent".to_string();
        let reg_ref = RegistryRef {
            root: Root::Hklm,
            key_path: "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{GUID}".to_string(),
            view: View::Bit64,
        };
        manager.registry_ref = Some(reg_ref.clone());
        let mut registry = item("programs", "Different Name", "HKLM\\Uninstall\\{GUID}");
        registry.registry_ref = Some(reg_ref);
        registry.uninstall_command = "\"C:\\ArtCraft\\uninst.exe\"".to_string();
        let rows = dedupe(&[manager, registry]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, "winget");
        assert_eq!(
            rows[0].uninstall_command,
            "winget uninstall --id ArtCraft.CraftLauncher --silent"
        );
    }

    #[test]
    fn manager_id_matches_registry_name() {
        let manager = item("choco", "Google Chrome", "GoogleChrome");
        let registry = item("programs", "GoogleChrome", "HKLM\\Uninstall\\Chrome");
        assert!(matches_registry(&manager, &registry));
    }

    #[test]
    fn unknown_source_is_rejected() {
        assert!(scan_source("nope", false).is_err());
        assert!(SOURCES.contains(&"ms_store"));
    }
}
