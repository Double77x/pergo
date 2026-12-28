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
}

/// System tools, in display order. The first block lists core Windows
/// administration tools; the second block adds common modern Windows tools.
pub const TOOLS: &[WinTool] = &[
    WinTool {
        name: "System Restore",
        detail: "Restore system files and settings to an earlier point",
        target: "rstrui.exe",
        params: "",
    },
    WinTool {
        name: "Network Diagnostics",
        detail: "Test network connectivity and show adapter details",
        target: "cmd.exe",
        params: "/K ping -n 4 1.1.1.1 & ipconfig /all",
    },
    WinTool {
        name: "Network Information",
        detail: "Show TCP/IP configuration for all adapters",
        target: "cmd.exe",
        params: "/K ipconfig /all",
    },
    WinTool {
        name: "Security Center",
        detail: "Firewall, update, and malware protection status",
        target: "control.exe",
        params: "wscui.cpl",
    },
    WinTool {
        name: "System Properties",
        detail: "Computer name, hardware, and performance settings",
        target: "control.exe",
        params: "sysdm.cpl",
    },
    WinTool {
        name: "System Information",
        detail: "Hardware and software summary",
        target: "msinfo32.exe",
        params: "",
    },
    WinTool {
        name: "TCP/IP Netstat Command",
        detail: "Show active connections and listening ports",
        target: "cmd.exe",
        params: "/K netstat -an",
    },
    WinTool {
        name: "On-Screen Keyboard",
        detail: "Type with the mouse or a pointing device",
        target: "osk.exe",
        params: "",
    },
    WinTool {
        name: "Disk Defragmenter",
        detail: "Optimize and defragment drives",
        target: "dfrgui.exe",
        params: "",
    },
    WinTool {
        name: "Services",
        detail: "Manage Windows services",
        target: "services.msc",
        params: "",
    },
    WinTool {
        name: "Shared Folders",
        detail: "Manage shared resources and open sessions",
        target: "fsmgmt.msc",
        params: "",
    },
    WinTool {
        name: "Group Policy",
        detail: "Edit Local Group Policy settings",
        target: "gpedit.msc",
        params: "",
    },
    WinTool {
        name: "Add or Remove Windows Components",
        detail: "Turn Windows optional features on or off",
        target: "optionalfeatures.exe",
        params: "",
    },
    WinTool {
        name: "Malicious Software Removal Tool",
        detail: "Scan for and remove common malware",
        target: "mrt.exe",
        params: "",
    },
    WinTool {
        name: "Backup and Restore",
        detail: "Back up files or restore from a backup",
        target: "sdclt.exe",
        params: "",
    },
    WinTool {
        name: "Task Scheduler",
        detail: "View and manage scheduled tasks",
        target: "taskschd.msc",
        params: "",
    },
    WinTool {
        name: "Check Disk",
        detail: "Check a drive for file system errors",
        target: "cmd.exe",
        params: "/K chkdsk",
    },
    WinTool {
        name: "System File Checker",
        detail: "Scan and repair protected Windows system files",
        target: "cmd.exe",
        params: "/K sfc /scannow",
    },
    WinTool {
        name: "Programs and Features",
        detail: "Uninstall or change installed programs",
        target: "control.exe",
        params: "appwiz.cpl",
    },
    WinTool {
        name: "Task Manager",
        detail: "Running processes and startup impact",
        target: "taskmgr.exe",
        params: "",
    },
    WinTool {
        name: "Registry Editor",
        detail: "Browse and edit the Windows registry",
        target: "regedit.exe",
        params: "",
    },
    WinTool {
        name: "Disk Cleanup",
        detail: "Free space on a drive",
        target: "cleanmgr.exe",
        params: "",
    },
    WinTool {
        name: "Device Manager",
        detail: "Hardware devices and drivers",
        target: "devmgmt.msc",
        params: "",
    },
    WinTool {
        name: "Resource Monitor",
        detail: "CPU, memory, disk and network use",
        target: "resmon.exe",
        params: "",
    },
    WinTool {
        name: "Windows Update",
        detail: "Check for Windows updates",
        target: "ms-settings:windowsupdate",
        params: "",
    },
    WinTool {
        name: "Windows Security",
        detail: "Virus and threat protection",
        target: "windowsdefender:",
        params: "",
    },
    WinTool {
        name: "Command Prompt",
        detail: "Open a command prompt",
        target: "cmd.exe",
        params: "",
    },
];

/// Launch one tool with the Windows shell.
pub fn launch(tool: &WinTool) -> Result<(), String> {
    util::shell_open(tool.target, tool.params)
}

#[cfg(test)]
mod tests {
    use super::TOOLS;

    #[test]
    fn tools_include_core_and_modern_tools() {
        assert!(TOOLS.len() >= 25);
        assert!(TOOLS.iter().any(|t| t.name == "Registry Editor"));
        assert!(TOOLS.iter().any(|t| t.name == "Task Scheduler"));
        assert!(TOOLS.iter().any(|t| t.name == "System File Checker"));
        assert!(TOOLS.iter().any(|t| t.name == "Group Policy"));
    }
}
