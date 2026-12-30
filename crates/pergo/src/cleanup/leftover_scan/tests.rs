use super::guard::{Guard, guard_key};
use super::scan::Scan;
use super::tokens::{Tokens, token_matches};
use super::*;
use crate::base::model::InstalledProgram;
use crate::cleanup::leftover::norm_path;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Default)]
struct FakeKey {
    subkeys: Vec<String>,
    values: Vec<(String, String)>,
}

struct FakeRegistry {
    keys: HashMap<String, FakeKey>,
}

impl FakeRegistry {
    fn new() -> Self {
        Self {
            keys: HashMap::new(),
        }
    }

    fn id(root: Root, path: &str) -> String {
        format!("{}|{}", root.short(), path.to_lowercase())
    }

    fn add_key(&mut self, root: Root, path: &str, values: &[(&str, &str)]) {
        let parts: Vec<&str> = path.split('\\').filter(|p| !p.is_empty()).collect();
        let mut current = String::new();
        for (index, part) in parts.iter().enumerate() {
            let parent = current.clone();
            if !current.is_empty() {
                current.push('\\');
            }
            current.push_str(part);
            let id = Self::id(root, &current);
            self.keys.entry(id.clone()).or_default();
            if index > 0 {
                let parent_id = Self::id(root, &parent);
                let part_name = (*part).to_string();
                if let Some(parent_key) = self.keys.get_mut(&parent_id)
                    && !parent_key.subkeys.contains(&part_name)
                {
                    parent_key.subkeys.push(part_name);
                }
            }
        }
        let leaf = Self::id(root, &current);
        if let Some(key) = self.keys.get_mut(&leaf) {
            key.values = values
                .iter()
                .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
                .collect();
        }
    }
}

impl RegistryAccess for FakeRegistry {
    fn open(&self, root: Root, path: &str, _view: View) -> Option<RegHandle> {
        let id = Self::id(root, path);
        self.keys.contains_key(&id).then(|| RegHandle::Fake(id))
    }

    fn subkeys(&self, key: &RegHandle) -> Vec<String> {
        match key {
            RegHandle::Fake(id) => self.keys.get(id).map_or_default(|key| key.subkeys.clone()),
            RegHandle::Real(_) => Vec::new(),
        }
    }

    fn values(&self, key: &RegHandle) -> Vec<(String, String)> {
        match key {
            RegHandle::Fake(id) => self.keys.get(id).map_or_default(|key| key.values.clone()),
            RegHandle::Real(_) => Vec::new(),
        }
    }

    fn get_string(&self, key: &RegHandle, name: &str) -> Option<String> {
        match key {
            RegHandle::Fake(id) => self.keys.get(id).and_then(|key| {
                key.values
                    .iter()
                    .find(|(value_name, _)| value_name.eq_ignore_ascii_case(name))
                    .map(|(_, value)| value.clone())
            }),
            RegHandle::Real(_) => None,
        }
    }
}

fn artcraft_target() -> CleanupTarget {
    CleanupTarget {
        source: "programs".to_string(),
        name: "ArtCraft Launcher".to_string(),
        publisher: "Learning Machines LLC".to_string(),
        ..CleanupTarget::default()
    }
}

fn test_root(tag: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("leftover-scan-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    assert!(std::fs::create_dir_all(&root).is_ok(), "create test root");
    root
}

#[test]
fn guard_blocks_keys_names_paths_and_mentions() {
    let guard = Guard::new(
        HashSet::from([guard_key(Root::Hkcu, "SOFTWARE\\Vendor\\PhotoCraft")]),
        HashSet::from(["photocraft".to_string()]),
        Arc::new(HashSet::from(["c:\\program files\\photocraft".to_string()])),
    );
    assert!(guard.is_blocked_key(Root::Hkcu, "SOFTWARE\\Vendor\\PhotoCraft"));
    assert!(guard.is_blocked_key(Root::Hkcu, "SOFTWARE\\Vendor\\PhotoCraft\\Settings"));
    assert!(!guard.is_blocked_key(Root::Hkcu, "SOFTWARE\\Vendor\\ArtCraft"));
    assert!(guard.is_installed_name("PhotoCraft"));
    assert!(guard.path_overlaps_location(Path::new("C:\\Program Files\\PhotoCraft\\data.bin")));
    assert!(!guard.path_overlaps_location(Path::new("C:\\Program Files\\ArtCraft")));
    assert!(guard.mentions_installed("C:\\Program Files\\PhotoCraft\\photo.exe"));
    assert!(guard.mentions_installed("friendly name from PhotoCraft"));
    assert!(!guard.mentions_installed("C:\\Program Files\\ArtCraft\\artcraft.exe"));
    // Slash variants normalize the same way, and a name glued to a letter
    // is not a mention (the word-boundary rule still decides).
    assert!(guard.mentions_installed("C:/Program Files/PhotoCraft/photo.exe"));
    assert!(!guard.mentions_installed("xphotocraft"));
    assert!(guard.mentions_installed("my photocraft app"));
}

#[test]
fn controlled_registry_and_filesystem_scan_filters_installed_siblings() {
    let root = test_root("scan");
    let roaming = root.join("AppData").join("Roaming");
    let local = root.join("AppData").join("Local");
    let profile = root.join("User");
    let program_files = root.join("Program Files");
    let photo_dir = program_files.join("PhotoCraft");
    let start_menu = roaming
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs");
    for dir in [
        roaming.join("ArtCraft"),
        roaming.join("PhotoCraft"),
        start_menu.clone(),
        local.join("Programs").join("ArtCraft").join("Launcher"),
        profile.join("Desktop"),
        photo_dir.clone(),
        program_files.join("ArtCraft"),
    ] {
        assert!(std::fs::create_dir_all(&dir).is_ok(), "create fixture dir");
    }
    assert!(
        std::fs::write(start_menu.join("ArtCraft Launcher.lnk"), b"").is_ok(),
        "write shortcut"
    );
    assert!(
        std::fs::write(profile.join("Desktop").join("ArtCraft.lnk"), b"").is_ok(),
        "write shortcut"
    );
    assert!(
        std::fs::write(profile.join("Desktop").join("PhotoCraft ArtCraft.lnk"), b"").is_ok(),
        "write shortcut"
    );

    let mut reg = FakeRegistry::new();
    let uninstall = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    reg.add_key(
        Root::Hkcu,
        &format!("{uninstall}\\{{ART}}"),
        &[("DisplayName", "ArtCraft Launcher")],
    );
    reg.add_key(
        Root::Hkcu,
        &format!("{uninstall}\\PhotoCraft"),
        &[("DisplayName", "PhotoCraft")],
    );
    reg.add_key(
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
        &[
            ("ArtCraft Launcher", "\"C:\\ArtCraft\\artcraft.exe\""),
            (
                "PhotoCraft Tray",
                "\"C:\\Program Files\\PhotoCraft\\PhotoCraft.exe\" --artcraft",
            ),
        ],
    );
    reg.add_key(
        Root::Hkcu,
        "SOFTWARE\\Learning Machines LLC\\ArtCraft Launcher",
        &[],
    );
    reg.add_key(Root::Hkcu, "SOFTWARE\\PhotoCraft\\PhotoCraft", &[]);
    reg.add_key(
        Root::Hkcu,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\artcraft-launcher.exe",
        &[("", "C:\\ArtCraft\\artcraft-launcher.exe")],
    );
    reg.add_key(Root::Hkcu, "SOFTWARE\\Classes\\ArtCraft.Document", &[]);
    reg.add_key(
        Root::Hkcu,
        "SOFTWARE\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\Shell\\MuiCache",
        &[
            (
                "C:\\ArtCraft\\artcraft.exe.FriendlyAppName",
                "ArtCraft Launcher",
            ),
            (
                "C:\\Program Files\\PhotoCraft\\photocraft.exe.FriendlyAppName",
                "PhotoCraft ArtCraft Viewer",
            ),
        ],
    );

    let guard = Guard::new(
        HashSet::new(),
        HashSet::from(["photocraft".to_string()]),
        Arc::new(HashSet::from([
            "c:\\program files\\photocraft".to_string(),
            norm_path(&photo_dir),
        ])),
    );
    let target = artcraft_target();
    let mut scan = Scan::with_parts(&target, guard, Box::new(reg));
    scan.scan_registry_locations();
    let roots = FsRoots {
        roaming: Some(roaming.clone()),
        local: Some(local.clone()),
        user_profile: Some(profile.clone()),
        program_files: vec![program_files.clone()],
        ..FsRoots::default()
    };
    scan.scan_filesystem_roots(&roots);

    let paths: Vec<String> = scan
        .items
        .iter()
        .map(|item| item.path.to_ascii_lowercase())
        .collect();
    let has = |needle: &str| {
        paths
            .iter()
            .any(|path| path.contains(&needle.to_lowercase()))
    };
    assert!(has(
        "HKCU\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{ART}"
    ));
    assert!(has(
        "HKCU\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run -> ArtCraft Launcher"
    ));
    assert!(has(
        "HKCU\\SOFTWARE\\Learning Machines LLC\\ArtCraft Launcher"
    ));
    assert!(has(
        "HKCU\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\artcraft-launcher.exe"
    ));
    assert!(has("HKCU\\SOFTWARE\\Classes\\ArtCraft.Document"));
    assert!(has("artcraft.exe.friendlyappname"));
    assert!(has("appdata\\roaming\\artcraft"));
    assert!(has("start menu\\programs\\artcraft launcher.lnk"));
    assert!(has("desktop\\artcraft.lnk"));
    assert!(has("programs\\artcraft"));

    assert!(!has("photocraft"));
    assert!(!has("photo craft"));
    assert!(!has("photocraft artcraft.lnk"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn tokens_use_stop_words() {
    let tokens = Tokens::for_parts("ArtCraft Launcher", "Learning Machines LLC");
    let flat = tokens.flattened();
    assert!(flat.contains(&"artcraft launcher".to_string()));
    assert!(flat.contains(&"artcraftlauncher".to_string()));
    assert!(flat.contains(&"artcraft".to_string()));
    assert!(flat.contains(&"learning".to_string()));
    assert!(flat.contains(&"machines".to_string()));
    assert!(!flat.contains(&"launcher".to_string()));
    assert!(!flat.contains(&"llc".to_string()));
    assert!(!flat.contains(&"learning machines llc".to_string()));
}

#[test]
fn tokens_ignore_short_words_and_suffixes() {
    let tokens = Tokens::for_parts("Example App Pro 2.0", "Example Corporation");
    let flat = tokens.flattened();
    assert!(flat.contains(&"example".to_string()));
    assert!(flat.contains(&"example app pro".to_string()));
    assert!(!flat.contains(&"app".to_string()));
    assert!(!flat.contains(&"pro".to_string()));
    assert!(!flat.contains(&"corporation".to_string()));
}

#[test]
fn matcher_uses_word_boundaries() {
    assert!(token_matches("ArtCraft Launcher", "artcraft", true));
    assert!(token_matches(
        "ai.storyteller.artcraft-launcher",
        "artcraft",
        true
    ));
    assert!(!token_matches("LightCraft", "artcraft", true));
    assert!(!token_matches("DepartCraft", "artcraft", true));
    assert!(token_matches(
        "ArtCraft Launcher",
        "artcraft launcher",
        true
    ));
}

#[test]
fn tokens_do_not_include_install_folder_guesses() {
    let p = InstalledProgram {
        name: "ArtCraft Launcher".to_string(),
        publisher: "Learning Machines LLC".to_string(),
        version: String::new(),
        install_date: String::new(),
        size_kb: 0,
        install_location: "C:\\Users\\A\\AppData\\Local\\Programs\\ArtCraft\\Launcher".to_string(),
        uninstall_string: String::new(),
        quiet_uninstall_string: String::new(),
        display_icon: String::new(),
        website: String::new(),
        comment: String::new(),
        installer: String::new(),
        store_app: false,
        package_full_name: String::new(),
        package_family_name: String::new(),
        registry_key: String::new(),
        key_path: String::new(),
        root: Root::Hklm,
        view: View::Bit64,
        scope: "All users",
        arch: "64-bit",
        system_component: false,
        windows_installer: false,
        selected: false,
    };
    let tokens = Tokens::for_program(&p);
    assert!(!tokens.flattened().contains(&"launcher".to_string()));
}
