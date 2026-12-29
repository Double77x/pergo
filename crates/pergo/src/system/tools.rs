//! Built-in Windows tools shown on the Tools tab.

use crate::base::util;

/// One Windows tool that can be launched from the app.
pub struct WinTool {
    /// Tool name.
    pub name: &'static str,
    /// Short description.
    pub detail: &'static str,
    /// Executable or URI.
    pub target: &'static str,
    /// Command-line parameters.
    pub params: &'static str,
    /// True for console tools that run hidden and write to the app log.
    pub run_in_app: bool,
    /// True when the tool needs administrator rights.
    pub needs_admin: bool,
}

/// System tools, in display order. The first block lists core Windows
/// administration tools; the second block adds common modern Windows tools.
pub const TOOLS: &[WinTool] = &[
    WinTool {
        name: "System Restore",
        detail: "Restore system files and settings to an earlier point",
        target: "rstrui.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Network Diagnostics",
        detail: "Test network connectivity and show adapter details",
        target: "cmd.exe",
        params: "/C ping -n 4 1.1.1.1 & ipconfig /all",
        run_in_app: true,
        needs_admin: false,
    },
    WinTool {
        name: "Network Information",
        detail: "Show TCP/IP configuration for all adapters",
        target: "ipconfig.exe",
        params: "/all",
        run_in_app: true,
        needs_admin: false,
    },
    WinTool {
        name: "Security Center",
        detail: "Firewall, update, and malware protection status",
        target: "control.exe",
        params: "wscui.cpl",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "System Properties",
        detail: "Computer name, hardware, and performance settings",
        target: "control.exe",
        params: "sysdm.cpl",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "System Information",
        detail: "Hardware and software summary",
        target: "msinfo32.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "TCP/IP Netstat Command",
        detail: "Show active connections and listening ports",
        target: "netstat.exe",
        params: "-an",
        run_in_app: true,
        needs_admin: false,
    },
    WinTool {
        name: "On-Screen Keyboard",
        detail: "Type with the mouse or a pointing device",
        target: "osk.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Disk Defragmenter",
        detail: "Optimize and defragment drives",
        target: "dfrgui.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Services",
        detail: "Manage Windows services",
        target: "services.msc",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Shared Folders",
        detail: "Manage shared resources and open sessions",
        target: "fsmgmt.msc",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Group Policy",
        detail: "Edit Local Group Policy settings",
        target: "gpedit.msc",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Add or Remove Windows Components",
        detail: "Turn Windows optional features on or off",
        target: "optionalfeatures.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Malicious Software Removal Tool",
        detail: "Scan for and remove common malware",
        target: "mrt.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Backup and Restore",
        detail: "Back up files or restore from a backup",
        target: "sdclt.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Task Scheduler",
        detail: "View and manage scheduled tasks",
        target: "taskschd.msc",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Check Disk",
        detail: "Scan the system drive for file system errors",
        target: "chkdsk.exe",
        params: "{system_drive} /scan",
        run_in_app: true,
        needs_admin: true,
    },
    WinTool {
        name: "System File Checker",
        detail: "Scan and repair protected Windows system files",
        target: "sfc.exe",
        params: "/scannow",
        run_in_app: true,
        needs_admin: true,
    },
    WinTool {
        name: "DISM Check Health",
        detail: "Check if the Windows component store can be repaired",
        target: "DISM.exe",
        params: "/Online /Cleanup-Image /CheckHealth",
        run_in_app: true,
        needs_admin: true,
    },
    WinTool {
        name: "DISM Scan Health",
        detail: "Scan the Windows component store for corruption",
        target: "DISM.exe",
        params: "/Online /Cleanup-Image /ScanHealth",
        run_in_app: true,
        needs_admin: true,
    },
    WinTool {
        name: "DISM Restore Health",
        detail: "Repair corruption in the Windows component store",
        target: "DISM.exe",
        params: "/Online /Cleanup-Image /RestoreHealth",
        run_in_app: true,
        needs_admin: true,
    },
    WinTool {
        name: "DISM Component Cleanup",
        detail: "Remove superseded components to free space",
        target: "DISM.exe",
        params: "/Online /Cleanup-Image /StartComponentCleanup",
        run_in_app: true,
        needs_admin: true,
    },
    WinTool {
        name: "Programs and Features",
        detail: "Uninstall or change installed programs",
        target: "control.exe",
        params: "appwiz.cpl",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Task Manager",
        detail: "Running processes and startup impact",
        target: "taskmgr.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Registry Editor",
        detail: "Browse and edit the Windows registry",
        target: "regedit.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Disk Cleanup",
        detail: "Free space on a drive",
        target: "cleanmgr.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Device Manager",
        detail: "Hardware devices and drivers",
        target: "devmgmt.msc",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Resource Monitor",
        detail: "CPU, memory, disk and network use",
        target: "resmon.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Windows Update",
        detail: "Check for Windows updates",
        target: "ms-settings:windowsupdate",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Windows Security",
        detail: "Virus and threat protection",
        target: "windowsdefender:",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
    WinTool {
        name: "Command Prompt",
        detail: "Open a command prompt",
        target: "cmd.exe",
        params: "",
        run_in_app: false,
        needs_admin: false,
    },
];

impl WinTool {
    /// Arguments with `{system_drive}` set to the Windows system drive.
    fn args(&self) -> Vec<String> {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
        self.params
            .split_whitespace()
            .map(|arg| arg.replace("{system_drive}", &drive))
            .collect()
    }

    /// Command line shown in the log before the tool runs.
    pub fn command_line(&self) -> String {
        let args = self.args();
        if args.is_empty() {
            self.target.to_string()
        } else {
            format!("{} {}", self.target, args.join(" "))
        }
    }
}

/// True when `tool` matches the search text in its name, detail, target, or
/// parameters. Matching ignores case.
pub fn matches(tool: &WinTool, filter: &str) -> bool {
    let f = filter.trim().to_lowercase();
    f.is_empty()
        || tool.name.to_lowercase().contains(&f)
        || tool.detail.to_lowercase().contains(&f)
        || tool.target.to_lowercase().contains(&f)
        || tool.params.to_lowercase().contains(&f)
}

/// Run one console tool hidden and send each output line to `out`.
pub fn run_in_app(tool: &WinTool, out: &mut dyn FnMut(String)) -> Result<(), String> {
    if tool.needs_admin && !crate::base::elevate::is_elevated() {
        return Err(
            "administrator rights are required. Restart Pergo as administrator.".to_string(),
        );
    }
    let mut cmd = util::hidden_command(tool.target);
    cmd.args(tool.args());
    let status = crate::managers::run_streaming(&mut cmd, out)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "failed with exit code {}",
            status.code().unwrap_or(-1)
        ))
    }
}

/// Launch one tool with the Windows shell.
pub fn launch(tool: &WinTool) -> Result<(), String> {
    util::shell_open(tool.target, tool.params)
}

#[cfg(test)]
mod tests {
    use super::{TOOLS, WinTool, matches};

    fn tool(name: &str) -> Option<&'static WinTool> {
        TOOLS.iter().find(|t| t.name == name)
    }

    fn matches_name(name: &str, filter: &str) -> bool {
        tool(name).is_some_and(|t| matches(t, filter))
    }

    #[test]
    fn tools_include_core_and_modern_tools() {
        assert!(TOOLS.len() >= 30);
        assert!(TOOLS.iter().any(|t| t.name == "Registry Editor"));
        assert!(TOOLS.iter().any(|t| t.name == "Task Scheduler"));
        assert!(TOOLS.iter().any(|t| t.name == "System File Checker"));
        assert!(TOOLS.iter().any(|t| t.name == "Group Policy"));
        assert!(TOOLS.iter().any(|t| t.name == "DISM Restore Health"));
    }

    #[test]
    fn console_tools_run_in_the_app() {
        for name in [
            "Network Diagnostics",
            "Network Information",
            "TCP/IP Netstat Command",
            "Check Disk",
            "System File Checker",
            "DISM Check Health",
            "DISM Scan Health",
            "DISM Restore Health",
            "DISM Component Cleanup",
        ] {
            let Some(found) = tool(name) else {
                panic!("{name} is missing");
            };
            assert!(found.run_in_app, "{name} must run in the app");
            assert!(
                !found.params.contains("/K"),
                "{name} must not keep a console open"
            );
        }
        assert_eq!(
            tool("TCP/IP Netstat Command").map(WinTool::command_line),
            Some("netstat.exe -an".to_string())
        );
        assert_eq!(
            tool("Network Information").map(WinTool::command_line),
            Some("ipconfig.exe /all".to_string())
        );
        assert!(
            tool("Network Diagnostics")
                .is_some_and(|t| t.command_line().starts_with("cmd.exe /C ping"))
        );
        assert!(!tool("Network Information").is_some_and(|t| t.needs_admin));
        assert!(!tool("Task Manager").is_some_and(|t| t.run_in_app));
    }

    #[test]
    fn repair_tools_need_administrator_rights() {
        for name in [
            "Check Disk",
            "System File Checker",
            "DISM Check Health",
            "DISM Scan Health",
            "DISM Restore Health",
            "DISM Component Cleanup",
        ] {
            let Some(found) = tool(name) else {
                panic!("{name} is missing");
            };
            assert!(found.needs_admin, "{name} must need administrator rights");
        }
        assert_eq!(
            tool("System File Checker").map(WinTool::command_line),
            Some("sfc.exe /scannow".to_string())
        );
        assert!(
            tool("Check Disk")
                .map(WinTool::command_line)
                .is_some_and(|line| line.starts_with("chkdsk.exe ") && line.ends_with(" /scan"))
        );
    }

    #[test]
    fn search_matches_name_detail_target_and_params() {
        assert!(matches_name("System File Checker", "sfc"));
        assert!(matches_name("System File Checker", "scannow"));
        assert!(matches_name("DISM Restore Health", "dism"));
        assert!(matches_name("Check Disk", "chkdsk"));
        assert!(matches_name("Task Manager", "taskmgr"));
        assert!(matches_name("Task Manager", ""));
        assert!(!matches_name("Task Manager", "dism"));
    }
}
