//! Manager maintenance actions: winget source repair and Scoop cleanup.

use std::time::Duration;

/// One maintenance action shown on Tools > Managers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaintenanceAction {
    /// Stable action id saved for confirmation dialogs and history.
    pub id: &'static str,
    /// Button and dialog label.
    pub label: &'static str,
    /// One-line explanation shown in the confirm modal.
    pub detail: &'static str,
    /// Manager this action belongs to.
    pub manager: &'static str,
    /// True when the action needs an elevated Pergo process.
    pub needs_admin: bool,
    /// True when the action asks for confirmation.
    pub destructive: bool,
}

/// Longest a maintenance command may run, in seconds (15 minutes).
pub const MAINTENANCE_TIMEOUT_SECS: u64 = 15 * 60;

/// Maintenance actions offered in this version.
pub const ACTIONS: &[MaintenanceAction] = &[
    MaintenanceAction {
        id: "winget-update-sources",
        label: "Update WinGet sources",
        detail: "Refresh the WinGet source catalog before scanning again.",
        manager: "winget",
        needs_admin: false,
        destructive: false,
    },
    MaintenanceAction {
        id: "winget-reset-sources",
        label: "Reset WinGet sources",
        detail: "Reset the WinGet sources to their defaults. Custom sources are removed.",
        manager: "winget",
        needs_admin: true,
        destructive: true,
    },
    MaintenanceAction {
        id: "scoop-cleanup",
        label: "Clean old Scoop versions",
        detail: "Remove old versions of installed Scoop packages. The current version stays.",
        manager: "scoop",
        needs_admin: false,
        destructive: true,
    },
];

/// One concrete maintenance button: a static action or a manager's
/// cache-clear action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagerAction {
    pub id: String,
    pub label: &'static str,
    pub detail: String,
    pub manager: String,
    pub needs_admin: bool,
    pub destructive: bool,
}

impl From<&'static MaintenanceAction> for ManagerAction {
    fn from(action: &'static MaintenanceAction) -> Self {
        Self {
            id: action.id.to_string(),
            label: action.label,
            detail: action.detail.to_string(),
            manager: action.manager.to_string(),
            needs_admin: action.needs_admin,
            destructive: action.destructive,
        }
    }
}

/// Maintenance actions that apply to a manager.
pub fn actions_for(manager: &str) -> Vec<&'static MaintenanceAction> {
    ACTIONS
        .iter()
        .filter(|action| action.manager == manager)
        .collect()
}

/// Find one action by its id.
pub fn action(id: &str) -> Option<&'static MaintenanceAction> {
    ACTIONS.iter().find(|action| action.id == id)
}

/// Every maintenance action offered for one manager, including the generic
/// `clear-cache:<manager>` action when the manager has a cache command.
pub fn manager_actions(manager: &str) -> Vec<ManagerAction> {
    let mut out: Vec<ManagerAction> = actions_for(manager).into_iter().map(Into::into).collect();
    if let Some((cache_label, _)) = crate::managers::cache_info(manager) {
        out.push(ManagerAction {
            id: format!("clear-cache:{manager}"),
            label: "Clear cache",
            detail: format!("Clear the {}.", cache_label.to_lowercase()),
            manager: manager.to_string(),
            needs_admin: false,
            destructive: false,
        });
    }
    out
}

/// Find one concrete action by its id, including `clear-cache:<manager>`.
pub fn find_action(id: &str) -> Option<ManagerAction> {
    if let Some(manager) = id.strip_prefix("clear-cache:") {
        return manager_actions(manager).into_iter().find(|a| a.id == id);
    }
    action(id).map(Into::into)
}

/// Program and arguments for one action. `None` for an unknown action id.
pub fn command_args(id: &str) -> Option<(&'static str, Vec<String>)> {
    match id {
        "winget-update-sources" => {
            Some(("winget", vec!["source".to_string(), "update".to_string()]))
        }
        "winget-reset-sources" => Some((
            "winget",
            vec![
                "source".to_string(),
                "reset".to_string(),
                "--force".to_string(),
            ],
        )),
        "scoop-cleanup" => Some(("scoop", vec!["cleanup".to_string(), "*".to_string()])),
        _ => None,
    }
}

/// Run one maintenance action, streaming each output line to `out`. Unknown
/// ids return an error. The command runs hidden and is stopped after
/// [`MAINTENANCE_TIMEOUT_SECS`].
pub fn run(id: &str, out: &mut dyn FnMut(String)) -> Result<(), String> {
    if let Some(manager) = id.strip_prefix("clear-cache:") {
        if crate::managers::cache_info(manager).is_none() {
            return Err(format!("manager '{manager}' has no cache command"));
        }
        return crate::managers::clear_cache(manager, out).map(|_| ());
    }
    let Some((program, args)) = command_args(id) else {
        return Err(format!("unknown maintenance action '{id}'"));
    };
    let mut cmd = crate::managers::command(program);
    cmd.args(&args);
    let status = crate::managers::run_streaming_with_timeout(
        &mut cmd,
        out,
        Duration::from_secs(MAINTENANCE_TIMEOUT_SECS),
    )?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("exit code {:?}", status.code()))
    }
}

#[cfg(test)]
mod tests {
    use super::{ACTIONS, MAINTENANCE_TIMEOUT_SECS, action, actions_for, command_args};

    #[test]
    fn actions_are_grouped_by_manager() {
        let winget = actions_for("winget");
        assert_eq!(winget.len(), 2);
        assert!(winget.iter().all(|a| a.manager == "winget"));
        let scoop = actions_for("scoop");
        assert_eq!(scoop.len(), 1);
        assert_eq!(scoop[0].id, "scoop-cleanup");
        assert_eq!(actions_for("npm").len(), 0);
        for entry in ACTIONS {
            assert!(command_args(entry.id).is_some(), "{}", entry.id);
            assert!(action(entry.id).is_some());
        }
    }

    #[test]
    fn admin_and_confirm_flags_match_the_plan() {
        let reset = action("winget-reset-sources");
        assert!(reset.is_some_and(|a| a.needs_admin && a.destructive));
        let update = action("winget-update-sources");
        assert!(update.is_some_and(|a| !a.needs_admin && !a.destructive));
        let cleanup = action("scoop-cleanup");
        assert!(cleanup.is_some_and(|a| !a.needs_admin && a.destructive));
    }

    #[test]
    fn command_arguments_are_fixed() {
        let update = command_args("winget-update-sources");
        assert_eq!(
            update,
            Some(("winget", vec!["source".to_string(), "update".to_string()]))
        );
        let reset = command_args("winget-reset-sources");
        assert_eq!(
            reset,
            Some((
                "winget",
                vec![
                    "source".to_string(),
                    "reset".to_string(),
                    "--force".to_string()
                ]
            ))
        );
        let cleanup = command_args("scoop-cleanup");
        assert_eq!(
            cleanup,
            Some(("scoop", vec!["cleanup".to_string(), "*".to_string()]))
        );
        assert_eq!(command_args("no-such-action"), None);
    }

    #[test]
    fn unknown_action_is_an_error() {
        let result = super::run("no-such-action", &mut |_| {});
        assert_eq!(
            result.err().as_deref(),
            Some("unknown maintenance action 'no-such-action'")
        );
    }

    #[test]
    fn maintenance_runs_under_a_fifteen_minute_cap() {
        assert_eq!(MAINTENANCE_TIMEOUT_SECS, 900);
    }

    #[test]
    fn manager_actions_add_cache_clear_only_with_a_cache_command() {
        let scoop = super::manager_actions("scoop");
        assert!(scoop.iter().any(|a| a.id == "scoop-cleanup"));
        assert!(scoop.iter().any(|a| a.id == "clear-cache:scoop"));
        let pip = super::manager_actions("pip");
        assert_eq!(pip.len(), 1);
        assert_eq!(pip[0].id, "clear-cache:pip");
        assert!(
            super::manager_actions("winget")
                .iter()
                .all(|a| !a.id.starts_with("clear-cache:"))
        );
        assert_eq!(super::manager_actions("uvtool").len(), 0);
        assert_eq!(
            super::find_action("clear-cache:pip").map(|a| a.label),
            Some("Clear cache")
        );
        assert!(super::find_action("clear-cache:uvtool").is_none());
        assert!(super::find_action("scoop-cleanup").is_some());
    }

    #[test]
    fn clear_cache_for_a_manager_without_a_cache_is_an_error() {
        let result = super::run("clear-cache:uvtool", &mut |_| {});
        assert_eq!(
            result.err().as_deref(),
            Some("manager 'uvtool' has no cache command")
        );
    }
}
