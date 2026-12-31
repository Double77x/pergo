//! Leftover cleanup, junk files, cleaners, and free-space cleanup.

pub mod cleaner;
pub mod disk_usage;
pub mod free_space;
pub mod junk;
pub mod junk_rules;
mod junk_targets;
pub mod leftover;
mod leftover_data;
pub mod leftover_scan;
mod purge;
pub mod unrecoverable;
