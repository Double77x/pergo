//! Background icon extraction and installed folder size workers.

use crate::base::model::{InstalledItem, Package};
use crate::base::util;
use crate::tui::app::AppMsg;
use crate::ui::icons::{self, IconRequest};
use std::sync::mpsc::Sender;

/// Resolve application icons on background threads and send them in batches.
/// Disk-cached icons are served first; misses are extracted in parallel and
/// stored to the cache. Installed rows and Updates packages arrive unbuilt:
/// building their requests probes the filesystem, so it happens here, not on
/// the UI thread.
pub(in crate::gui) fn spawn_icons(
    tx: Sender<AppMsg>,
    requests: Vec<IconRequest>,
    items: Vec<InstalledItem>,
    packages: Vec<(Package, Option<InstalledItem>)>,
) {
    std::thread::spawn(move || {
        let mut pending: Vec<IconRequest> = Vec::new();
        let mut batch: Vec<(String, Vec<u8>)> = Vec::new();
        for request in requests {
            match icons::cached_icon(&request.key) {
                Some(bytes) => batch.push((request.key, bytes)),
                None if icons::icon_cache_negative(&request.key) => {}
                None => pending.push(request),
            }
        }
        for item in &items {
            let key = icons::item_key(item);
            if let Some(bytes) = icons::cached_icon(&key) {
                batch.push((key, bytes));
            } else if !icons::icon_cache_negative(&key) {
                match icons::item_request(item)
                    .or_else(|| icons::package_request_for(&item.source, &item.id, &item.name))
                {
                    Some(request) => pending.push(request),
                    None => icons::store_negative_icon(&key),
                }
            }
        }
        for (pkg, installed) in &packages {
            let key = icons::package_key(pkg);
            if let Some(bytes) = icons::cached_icon(&key) {
                batch.push((key, bytes));
            } else if !icons::icon_cache_negative(&key) || installed.is_some() {
                match icons::package_request_with_item(pkg, installed.as_ref()) {
                    Some(request) => pending.push(request),
                    None => icons::store_negative_icon(&key),
                }
            }
        }
        if batch.len() >= 64 {
            let ready = std::mem::take(&mut batch);
            for chunk in ready.chunks(64) {
                let _ = tx.send(AppMsg::ProgramIcons(chunk.to_vec()));
            }
        }
        if pending.is_empty() {
            if !batch.is_empty() {
                let _ = tx.send(AppMsg::ProgramIcons(batch));
            }
            return;
        }
        let workers = pending
            .len()
            .min(8)
            .min(std::thread::available_parallelism().map_or(1, std::num::NonZero::get));
        let next = std::sync::atomic::AtomicUsize::new(0);
        let (done_tx, done_rx) = std::sync::mpsc::channel::<(String, Vec<u8>)>();
        let pending_ref = &pending;
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let done_tx = done_tx.clone();
                let next = &next;
                let pending = pending_ref;
                scope.spawn(move || {
                    loop {
                        let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(request) = pending.get(idx) else {
                            break;
                        };
                        match icons::load_icon(request) {
                            Some(bytes) => {
                                icons::store_icon(&request.key, &bytes);
                                let _ = done_tx.send((request.key.clone(), bytes));
                            }
                            None => icons::store_negative_icon(&request.key),
                        }
                    }
                });
            }
            drop(done_tx);
            for pair in done_rx {
                batch.push(pair);
                if batch.len() >= 64 {
                    let _ = tx.send(AppMsg::ProgramIcons(std::mem::take(&mut batch)));
                }
            }
        });
        if !batch.is_empty() {
            let _ = tx.send(AppMsg::ProgramIcons(batch));
        }
    });
}

/// Compute folder sizes for Installed rows whose size is still unknown, in
/// parallel, and report them in batches. Runs off the scan's critical path:
/// rows render with an unknown size until their batch arrives.
pub(in crate::gui) fn spawn_size_fill(
    tx: Sender<AppMsg>,
    jobs: Vec<((String, String), std::path::PathBuf)>,
) {
    std::thread::spawn(move || {
        let workers = jobs
            .len()
            .min(8)
            .min(std::thread::available_parallelism().map_or(1, std::num::NonZero::get));
        let next = std::sync::atomic::AtomicUsize::new(0);
        let (done_tx, done_rx) = std::sync::mpsc::channel::<((String, String), u64)>();
        let drives = util::drive_letters();
        let jobs_ref = &jobs;
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let done_tx = done_tx.clone();
                let next = &next;
                let jobs = jobs_ref;
                let drives = &drives;
                scope.spawn(move || {
                    loop {
                        let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((key, path)) = jobs.get(idx) else {
                            break;
                        };
                        let resolved =
                            util::find_across_drives(path, drives, |p| p.is_dir() || p.is_file());
                        let path = resolved.as_ref().unwrap_or(path);
                        let size_kb = if path.is_dir() {
                            util::dir_stats_serial(path).0 / 1024
                        } else {
                            std::fs::metadata(path).map_or(0, |meta| meta.len() / 1024)
                        };
                        let _ = done_tx.send((key.clone(), size_kb));
                    }
                });
            }
            drop(done_tx);
            let mut batch: Vec<((String, String), u64)> = Vec::new();
            for pair in done_rx {
                batch.push(pair);
                if batch.len() >= 32 {
                    let _ = tx.send(AppMsg::InstalledSizes(std::mem::take(&mut batch)));
                }
            }
            if !batch.is_empty() {
                let _ = tx.send(AppMsg::InstalledSizes(batch));
            }
        });
    });
}
