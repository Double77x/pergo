//! Runtime manager workers: detection, remote version lists, and actions
//! (install / uninstall / set default) on background threads.

use super::{finish_history, send_output};
use pergo_core::base::cancel;
use pergo_core::messages::AppMsg;
use pergo_core::sources::runtimes::{self, RuntimeAction};
use pergo_core::system::history::{self, OperationItem, OperationKind};
use std::sync::mpsc::Sender;

/// Detect installed runtime managers, one thread per tool, so a slow
/// or hanging manager delays only its own row, never the others.
pub(in crate::gui) fn spawn_runtime_scan(tx: &Sender<AppMsg>) {
    for tool in runtimes::TOOL_IDS {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let state = runtimes::detect_tool(tool);
            let _ = tx.send(AppMsg::RuntimeToolLoaded { tool, state });
        });
    }
}

/// Fetch one manager's installable versions, grouped into sections.
pub(in crate::gui) fn spawn_runtime_available(tx: Sender<AppMsg>, tool: String) {
    std::thread::spawn(move || {
        let sections = runtimes::available_sections(&tool);
        let _ = tx.send(AppMsg::RuntimeAvailable { tool, sections });
    });
}

/// Run one runtime action, streaming its output to the log, then report
/// the outcome. The GUI re-scans on completion.
pub(in crate::gui) fn spawn_runtime_action(
    tx: Sender<AppMsg>,
    job_id: u64,
    tool: String,
    action: RuntimeAction,
) {
    let label = action.label();
    std::thread::spawn(move || {
        let mut capture = history::Capture::new();
        let mut line = |text: String| {
            capture.line(&text);
            send_output(&tx, &text);
        };
        let result = runtimes::run_action(&tool, &action, &mut line);
        drop(line);
        let ok = usize::from(result.is_ok());
        let fail = usize::from(result.is_err());
        let item = OperationItem {
            source: "runtime".to_string(),
            id: tool.clone(),
            name: label.clone(),
            ok: result.is_ok(),
            error: result.as_ref().err().cloned(),
            from_version: None,
            to_version: None,
        };
        let _ = tx.send(AppMsg::RuntimeActionDone {
            label: label.clone(),
            result,
        });
        let _ = tx.send(AppMsg::UpdateFinished { job_id, ok, fail });
        finish_history(
            &tx,
            capture.finish(
                OperationKind::Runtime,
                label,
                ok,
                fail,
                cancel::is_cancelled(),
                vec![item],
            ),
        );
    });
}
