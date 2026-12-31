//! Log line formatting: classify raw lines, strip worker indentation, and
//! build readable result messages for package jobs.

use super::JobKind;
use pergo_core::base::model::{InstalledItem, Package};

/// Visual style category of one log line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gui) enum LogKind {
    Blank,
    /// Divider and coloured marker that starts one run section.
    Run,
    Header,
    Output,
    Info,
    Success,
    Error,
}

/// One parsed log line ready for display and export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::gui) struct LogLine {
    pub(in crate::gui) kind: LogKind,
    pub(in crate::gui) text: String,
}

impl LogLine {
    /// An empty separator line.
    pub(in crate::gui) fn blank() -> Self {
        Self {
            kind: LogKind::Blank,
            text: String::new(),
        }
    }

    /// A run marker with a short label such as a tool name or command.
    pub(in crate::gui) fn run(label: String) -> Self {
        Self {
            kind: LogKind::Run,
            text: label,
        }
    }

    /// Text for Copy log, Save log, and auto-saved session logs. Run markers
    /// become a plain `== label ==` divider line.
    pub(in crate::gui) fn export_text(&self) -> String {
        match self.kind {
            LogKind::Run => format!("== {} ==", self.text),
            _ => self.text.clone(),
        }
    }

    /// Classify one raw log line and remove the four-space worker indent, so
    /// command output keeps its own relative indentation.
    pub(in crate::gui) fn parse(mut raw: String) -> Self {
        let end = raw.trim_end().len();
        raw.truncate(end);
        let indented = raw.starts_with("    ");
        if indented {
            raw.drain(..4);
        }
        if raw.trim().is_empty() {
            return Self::blank();
        }
        let lead = raw.trim_start();
        let kind = if is_header(&raw) {
            LogKind::Header
        } else if is_error(lead) {
            LogKind::Error
        } else if is_success(lead) {
            LogKind::Success
        } else if indented {
            LogKind::Output
        } else {
            LogKind::Info
        };
        Self { kind, text: raw }
    }
}

fn is_header(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('[') else {
        return false;
    };
    let Some((index, _)) = rest.split_once(']') else {
        return false;
    };
    let Some((cur, total)) = index.split_once('/') else {
        return false;
    };
    !cur.is_empty()
        && !total.is_empty()
        && cur.bytes().all(|b| b.is_ascii_digit())
        && total.bytes().all(|b| b.is_ascii_digit())
}

const ERROR_PREFIXES: [&str; 10] = [
    "FAIL",
    "Failed",
    "ERR:",
    "ERROR",
    "Error:",
    "error:",
    "Fatal",
    "fatal",
    "Traceback",
    "Exception",
];

fn is_error(text: &str) -> bool {
    ERROR_PREFIXES.iter().any(|prefix| text.starts_with(prefix))
}

const SUCCESS_PREFIXES: [&str; 12] = [
    "Updated ",
    "Moved ",
    "Uninstalled ",
    "Installed ",
    "Reinstalled ",
    "Removed ",
    "Deleted ",
    "Restored ",
    "Cleared ",
    "Cleaned ",
    "Saved ",
    "Erased ",
];

fn is_success(text: &str) -> bool {
    SUCCESS_PREFIXES
        .iter()
        .any(|prefix| text.starts_with(prefix))
}

/// Name to show for a package or installed row: its name, else its id.
pub(in crate::gui) fn display_name<'a>(name: &'a str, id: &'a str) -> &'a str {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        id.trim()
    } else {
        trimmed
    }
}

/// Header for one job item, omitting the id when it repeats the name.
pub(in crate::gui) fn item_header(
    index: usize,
    total: usize,
    verb: &str,
    name: &str,
    id: &str,
    source: &str,
) -> String {
    let label = display_name(name, id);
    if label == id.trim() {
        format!("[{index}/{total}] {verb} {label} via {source}")
    } else {
        format!("[{index}/{total}] {verb} {label} ({id}) via {source}")
    }
}

/// Past-tense success line for one package job item.
pub(in crate::gui) fn done_message(kind: JobKind, pkg: &Package) -> String {
    let label = display_name(&pkg.name, &pkg.id);
    match kind {
        JobKind::Upgrade | JobKind::Reinstall => {
            let past = if kind == JobKind::Upgrade {
                "Updated"
            } else {
                "Reinstalled"
            };
            let current = pkg.current.trim();
            let next = pkg.available.trim();
            match (current.is_empty(), next.is_empty()) {
                (false, false) => format!("{past} {label} from {current} to {next}"),
                (_, false) => format!("{past} {label} to {next}"),
                _ => format!("{past} {label}"),
            }
        }
        JobKind::Uninstall => format!("Uninstalled {label}"),
        JobKind::Install => {
            let version = pkg.available.trim();
            if version.is_empty() {
                format!("Installed {label}")
            } else {
                format!("Installed {label} {version}")
            }
        }
        JobKind::ReinstallPnpm => format!("Reinstalled {label} with pnpm"),
        JobKind::Swap => format!("Moved {label}"),
        _ => format!("Finished {label}"),
    }
}

/// Success line for uninstalling one Installed row.
pub(in crate::gui) fn installed_done_message(item: &InstalledItem) -> String {
    format!("Uninstalled {}", display_name(&item.name, &item.id))
}

/// Lower-case action verb for failure messages.
pub(in crate::gui) fn action_verb(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Upgrade => "update",
        JobKind::Uninstall => "uninstall",
        JobKind::Install => "install",
        JobKind::ReinstallPnpm | JobKind::Reinstall => "reinstall",
        JobKind::Swap => "move",
        _ => "finish",
    }
}

/// Failure line for one item, for example `Failed to update numpy: ...`.
pub(in crate::gui) fn fail_message(verb: &str, name: &str, id: &str, error: &str) -> String {
    format!("Failed to {verb} {}: {error}", display_name(name, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(name: &str, id: &str, current: &str, available: &str) -> Package {
        Package {
            name: name.to_string(),
            id: id.to_string(),
            current: current.to_string(),
            available: available.to_string(),
            source: "pip".to_string(),
            selected: false,
        }
    }

    #[test]
    fn run_marker_exports_as_a_divider() {
        let run = LogLine::run("Running Network Diagnostics · ipconfig /all".to_string());
        assert_eq!(run.kind, LogKind::Run);
        assert_eq!(
            run.export_text(),
            "== Running Network Diagnostics · ipconfig /all =="
        );
        assert_eq!(
            LogLine::parse("Running Network Diagnostics".to_string()).export_text(),
            "Running Network Diagnostics"
        );
    }

    #[test]
    fn strips_worker_indent_and_keeps_command_indent() {
        let header = LogLine::parse("[1/2] Updating numpy via pip".to_string());
        assert_eq!(header.kind, LogKind::Header);
        let output = LogLine::parse("    Collecting numpy==2.6.0".to_string());
        assert_eq!(output.kind, LogKind::Output);
        assert_eq!(output.text, "Collecting numpy==2.6.0");
        let nested = LogLine::parse("      Downloading numpy-2.6.0.whl".to_string());
        assert_eq!(nested.kind, LogKind::Output);
        assert_eq!(nested.text, "  Downloading numpy-2.6.0.whl");
    }

    #[test]
    fn classifies_success_and_errors() {
        assert_eq!(
            LogLine::parse("Updated numpy from 2.5.5 to 2.6.0".to_string()).kind,
            LogKind::Success
        );
        let error = LogLine::parse("    ERROR: pip's dependency resolver failed".to_string());
        assert_eq!(error.kind, LogKind::Error);
        assert_eq!(error.text, "ERROR: pip's dependency resolver failed");
        assert_eq!(
            LogLine::parse("    FAIL pip: boom".to_string()).kind,
            LogKind::Error
        );
        assert_eq!(
            LogLine::parse("Moved typescript from npm to pnpm".to_string()).kind,
            LogKind::Success
        );
        assert_eq!(action_verb(JobKind::Swap), "move");
        assert_eq!(
            LogLine::parse("ERR: winget: timed out".to_string()).kind,
            LogKind::Error
        );
        assert_eq!(LogLine::parse("    ".to_string()).kind, LogKind::Blank);
    }

    #[test]
    fn job_messages_are_readable() {
        assert_eq!(
            item_header(1, 2, "Updating", "numpy", "numpy", "pip"),
            "[1/2] Updating numpy via pip"
        );
        assert_eq!(
            item_header(1, 2, "Updating", "7-Zip", "7zip.7zip", "winget"),
            "[1/2] Updating 7-Zip (7zip.7zip) via winget"
        );
        let upgrade = pkg("numpy", "numpy", "2.5.5", "2.6.0");
        assert_eq!(
            done_message(JobKind::Upgrade, &upgrade),
            "Updated numpy from 2.5.5 to 2.6.0"
        );
        assert_eq!(
            done_message(JobKind::Uninstall, &upgrade),
            "Uninstalled numpy"
        );
        assert_eq!(
            done_message(JobKind::Reinstall, &upgrade),
            "Reinstalled numpy from 2.5.5 to 2.6.0"
        );
        assert_eq!(action_verb(JobKind::Reinstall), "reinstall");
        assert_eq!(
            fail_message("update", "numpy", "numpy", "boom"),
            "Failed to update numpy: boom"
        );
    }
}
