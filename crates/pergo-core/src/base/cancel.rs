//! Cooperative cancellation for jobs and child processes.
//!
//! The GUI calls [`stop`] from the Stop button. Workers check [`is_cancelled`]
//! between items, and [`run_streaming`](crate::managers::run_streaming) kills
//! the active child process tree so a stuck command cannot hold a job open.

use crate::base::util;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

struct State {
    cancelled: AtomicBool,
    child: Mutex<Option<u32>>,
}

fn state() -> &'static State {
    static STATE: OnceLock<State> = OnceLock::new();
    STATE.get_or_init(|| State {
        cancelled: AtomicBool::new(false),
        child: Mutex::new(None),
    })
}

/// Clear cancellation before a new job starts.
pub fn reset() {
    let state = state();
    state.cancelled.store(false, Ordering::SeqCst);
    let mut child = state
        .child
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *child = None;
}

/// True when the user asked the current job to stop.
pub fn is_cancelled() -> bool {
    state().cancelled.load(Ordering::SeqCst)
}

/// Request cancellation and kill the active child process tree, if any.
pub fn stop() {
    let state = state();
    state.cancelled.store(true, Ordering::SeqCst);
    let pid = {
        let mut child = state
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        child.take()
    };
    if let Some(pid) = pid {
        kill_tree(pid);
    }
}

/// Remember the active child process. Returns `true` when cancellation is
/// already requested; the caller must then reap the child and stop.
pub fn set_child(pid: u32) -> bool {
    let state = state();
    {
        let mut child = state
            .child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *child = Some(pid);
    }
    let cancelled = state.cancelled.load(Ordering::SeqCst);
    if cancelled {
        kill_tree(pid);
    }
    cancelled
}

/// True when a child process is registered as active. Used by tests.
#[cfg(test)]
pub fn has_active_child() -> bool {
    let state = state();
    let child = state
        .child
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    child.is_some()
}

/// Lock that serializes tests which change the global cancellation state.
/// Feature-gated (not just `cfg(test)`) so other crates' test builds can
/// serialize against the same lock through the `test-utils` feature.
#[cfg(any(test, feature = "test-utils"))]
pub static TEST_LOCK: Mutex<()> = Mutex::new(());

/// Forget the active child once it has exited.
pub fn clear_child(pid: u32) {
    let state = state();
    let mut child = state
        .child
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *child == Some(pid) {
        *child = None;
    }
}

#[cfg(windows)]
pub(crate) fn kill_tree(pid: u32) {
    let pid = pid.to_string();
    let _ = util::hidden_command("taskkill")
        .args(["/T", "/F", "/PID", pid.as_str()])
        .output();
}

#[cfg(not(windows))]
pub(crate) fn kill_tree(_pid: u32) {}

#[cfg(test)]
mod tests {
    use super::{is_cancelled, reset, stop};

    #[test]
    fn reset_and_stop_toggle_cancelled_flag() {
        let _guard = super::TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reset();
        assert!(!is_cancelled());
        stop();
        assert!(is_cancelled());
        reset();
        assert!(!is_cancelled());
    }
}
