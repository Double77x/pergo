//! Registry backups stored in the `backups` folder in the Pergo data folder.

use super::retention;
use crate::base::config::Config;
use crate::base::model::BackupEntry;
use crate::base::util;
use std::fs;
use std::path::PathBuf;

/// Folder that holds backup files and the index.
pub fn backups_dir() -> PathBuf {
    Config::dir().join("backups")
}

fn index_path() -> PathBuf {
    backups_dir().join("backups.json")
}

/// Saved backups that still exist on disk, newest first.
pub fn list() -> Vec<BackupEntry> {
    let dir = backups_dir();
    let mut entries: Vec<BackupEntry> = fs::read_to_string(index_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    entries.retain(|e| dir.join(&e.file).is_file());
    entries.sort_by_key(|e| std::cmp::Reverse(e.created_at));
    entries
}

fn write_index(dir: &std::path::Path, entries: &[BackupEntry]) {
    let _ = fs::create_dir_all(dir);
    if let Ok(text) = serde_json::to_string_pretty(entries) {
        let _ = fs::write(dir.join("backups.json"), text);
    }
}

fn save_index(entries: &[BackupEntry]) {
    write_index(&backups_dir(), entries);
}

/// Delete backups older than `days` days. `0` keeps every backup.
/// Returns the number of deleted backup files.
pub fn prune_older_than_days(days: u32) -> usize {
    prune_older_than(util::now_secs(), &backups_dir(), days)
}

fn prune_older_than(now: u64, dir: &std::path::Path, days: u32) -> usize {
    if days == 0 {
        return 0;
    }
    let cutoff = retention::cutoff_secs(now, days);
    let mut entries: Vec<BackupEntry> = fs::read_to_string(dir.join("backups.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let mut keep = Vec::new();
    let mut kept_files = std::collections::HashSet::new();
    let mut removed = 0usize;
    for entry in entries.drain(..) {
        if entry.created_at < cutoff {
            let path = dir.join(&entry.file);
            if path.is_file() && fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        } else {
            kept_files.insert(entry.file.clone());
            keep.push(entry);
        }
    }
    removed += retention::prune_old_files(dir, ".reg", cutoff, &kept_files);
    if removed > 0 {
        write_index(dir, &keep);
    }
    removed
}

/// Export a registry key to a `.reg` file and add it to the backup index.
pub fn create_registry_backup(key: &str, label: &str) -> Result<BackupEntry, String> {
    let dir = backups_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("could not create the backup folder: {e}"))?;
    let now = util::now_secs();
    let file = format!("{now}-{}.reg", util::sanitize_file_name(label));
    let path = dir.join(&file);
    let path_text = path.to_string_lossy().into_owned();
    util::run_hidden("reg.exe", &["export", key, &path_text, "/y"])?;
    let entry = BackupEntry {
        name: label.to_string(),
        source: key.to_string(),
        file,
        created_at: now,
    };
    let mut entries = list();
    entries.retain(|e| e.file != entry.file);
    entries.push(entry.clone());
    save_index(&entries);
    Ok(entry)
}

/// Save a text backup (for example a scheduled task's XML) into the
/// backups folder and add it to the backup index, mirroring
/// [`create_registry_backup`]. `source` names where the text came from;
/// stores `text` verbatim as `{now}-{label}.{extension}`.
pub fn create_text_backup(
    label: &str,
    source: &str,
    extension: &str,
    text: &str,
) -> Result<BackupEntry, String> {
    let dir = backups_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("could not create the backup folder: {e}"))?;
    let now = util::now_secs();
    let file = format!("{now}-{}.{}", util::sanitize_file_name(label), extension);
    let path = dir.join(&file);
    fs::write(&path, text).map_err(|e| format!("could not write the backup file: {e}"))?;
    let entry = BackupEntry {
        name: label.to_string(),
        source: source.to_string(),
        file,
        created_at: now,
    };
    let mut entries = list();
    entries.retain(|e| e.file != entry.file);
    entries.push(entry.clone());
    save_index(&entries);
    Ok(entry)
}

/// Restore a `.reg` backup.
pub fn restore(entry: &BackupEntry) -> Result<(), String> {
    if entry.file.to_ascii_lowercase().ends_with(".xml") {
        return Err(
            "Scheduled-task backups cannot be restored from here. Import the XML with Task Scheduler."
                .to_string(),
        );
    }
    let path = backups_dir().join(&entry.file);
    if !path.is_file() {
        return Err("The backup file is missing.".to_string());
    }
    let path_text = path.to_string_lossy().into_owned();
    util::run_hidden("reg.exe", &["import", &path_text])
}

/// Delete a `.reg` backup file and remove it from the index.
pub fn remove(entry: &BackupEntry) -> Result<(), String> {
    let path = backups_dir().join(&entry.file);
    if path.is_file() {
        fs::remove_file(&path).map_err(|e| format!("could not delete the backup: {e}"))?;
    }
    let mut entries = list();
    entries.retain(|e| e.file != entry.file);
    save_index(&entries);
    Ok(())
}

/// Open the backup folder in Explorer.
pub fn open_backup_folder() {
    let dir = backups_dir();
    let _ = fs::create_dir_all(&dir);
    let _ = util::open_folder(&dir);
}

#[cfg(test)]
mod tests {
    #[test]
    fn prunes_backups_older_than_retention() {
        use super::{BackupEntry, prune_older_than};
        let dir = std::env::temp_dir().join(format!("pergo-backup-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let now = crate::base::util::now_secs();
        let old = BackupEntry {
            name: "Old".to_string(),
            source: "HKCU\\Old".to_string(),
            file: "old.reg".to_string(),
            created_at: now - 6 * 86_400,
        };
        let new = BackupEntry {
            name: "New".to_string(),
            source: "HKCU\\New".to_string(),
            file: "new.reg".to_string(),
            created_at: now - 86_400,
        };
        assert!(std::fs::write(dir.join("old.reg"), "old").is_ok());
        assert!(std::fs::write(dir.join("new.reg"), "new").is_ok());
        let entries = vec![old, new];
        super::write_index(&dir, &entries);
        assert_eq!(prune_older_than(now, &dir, 5), 1);
        assert!(!dir.join("old.reg").exists());
        assert!(dir.join("new.reg").is_file());
        assert_eq!(prune_older_than(now, &dir, 0), 0);
        assert_eq!(prune_older_than(now, &dir, 5), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
