//! App state, message handling, scans, and shared actions.
//!
//! Worker threads send `AppMsg` values to the channel on `PergoApp`;
//! `PergoApp::drain` handles them and updates state before views render.
//! Startup is in `init`, message handling in `messages`, installed scans in
//! `installed`, job starts in `jobs`, queueing in `queue`, tab/log/config
//! actions in `shell`, progress math in `progress`, and shared filters and
//! toolbar helpers in `toolbar`.

mod init;
mod installed;
mod jobs;
mod messages;
mod progress;
pub(super) mod queue;
mod shell;
mod toolbar;
