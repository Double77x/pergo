//! Safe process execution wrapper.

use crate::config::XtaskError;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Resolves program name for Windows compatibility.
#[must_use]
pub fn resolve_program(program: &str) -> String {
    if std::env::consts::OS == "windows" && program == "markdownlint-cli2" {
        return format!("{program}.cmd");
    }
    if std::env::consts::OS == "windows"
        && program == "bash"
        && let Some(bash) = find_git_bash()
    {
        return bash;
    }
    program.to_string()
}

/// Finds Git Bash on Windows.
///
/// A bare `bash` spawned from a native Windows process can resolve to the WSL
/// launcher in `System32` before Git Bash. The quality scripts need Git Bash
/// (with `cargo`, `rustc`, and Git's POSIX tools on PATH), so point at Git's
/// bash when it is installed.
fn find_git_bash() -> Option<String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(base) = std::env::var(var) {
            let git = PathBuf::from(base).join("Git");
            candidates.push(git.join("bin").join("bash.exe"));
            candidates.push(git.join("usr").join("bin").join("bash.exe"));
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join("Programs")
                .join("Git")
                .join("bin")
                .join("bash.exe"),
        );
    }
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned())
}

/// Safely execute a command without shell interpretation.
/// Captures status and returns `XtaskError::CommandFailure` if not successful.
///
/// # Errors
/// Returns `XtaskError::CommandFailure` if the command fails to spawn or returns non-zero.
pub fn execute(program: &str, args: &[&str]) -> Result<(), XtaskError> {
    let resolved = resolve_program(program);
    println!("  → {resolved} {}", args.join(" "));
    let status =
        Command::new(&resolved)
            .args(args)
            .status()
            .map_err(|_e| XtaskError::CommandFailure {
                command: format!("{resolved} {}", args.join(" ")),
                exit_code: None,
            })?;

    if status.success() {
        Ok(())
    } else {
        Err(XtaskError::CommandFailure {
            command: format!("{resolved} {}", args.join(" ")),
            exit_code: status.code(),
        })
    }
}

/// Safely execute a command with extra environment variables set.
///
/// # Errors
/// Returns `XtaskError::CommandFailure` if the command fails to spawn or returns non-zero.
pub fn execute_with_env(
    program: &str,
    args: &[&str],
    env: &[(&str, &str)],
) -> Result<(), XtaskError> {
    let resolved = resolve_program(program);
    let rendered = args.join(" ");
    println!("  → {resolved} {rendered}");
    let status = Command::new(&resolved)
        .args(args)
        .envs(env.iter().copied())
        .status()
        .map_err(|_e| XtaskError::CommandFailure {
            command: format!("{resolved} {rendered}"),
            exit_code: None,
        })?;

    if status.success() {
        Ok(())
    } else {
        Err(XtaskError::CommandFailure {
            command: format!("{resolved} {rendered}"),
            exit_code: status.code(),
        })
    }
}

/// Safely execute a command and capture its stdout as a String.
///
/// # Errors
/// Returns `XtaskError::CommandFailure` if the command fails to spawn or returns non-zero.
pub fn execute_captured(program: &str, args: &[&str]) -> Result<String, XtaskError> {
    execute_captured_bytes_in(None, program, args)
        .map(|stdout| String::from_utf8_lossy(&stdout).into_owned())
}

/// Safely execute a command in an optional working directory and capture raw stdout bytes.
///
/// # Errors
/// Returns `XtaskError::CommandFailure` if the command fails to spawn or returns non-zero.
pub fn execute_captured_bytes_in(
    dir: Option<&Path>,
    program: &str,
    args: &[&str],
) -> Result<Vec<u8>, XtaskError> {
    let resolved = resolve_program(program);
    let mut command = Command::new(&resolved);
    command.args(args);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let output = command.output().map_err(|_e| XtaskError::CommandFailure {
        command: format!("{resolved} {}", args.join(" ")),
        exit_code: None,
    })?;

    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(XtaskError::CommandFailure {
            command: format!("{resolved} {}", args.join(" ")),
            exit_code: output.status.code(),
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "unit tests assert on known-good fixtures, so panicking is the failure signal"
    )]

    use super::*;

    #[test]
    fn test_resolve_program() {
        let prog = "markdownlint-cli2";
        let resolved = resolve_program(prog);
        if std::env::consts::OS == "windows" {
            assert_eq!(resolved, "markdownlint-cli2.cmd");
        } else {
            assert_eq!(resolved, "markdownlint-cli2");
        }
    }

    #[test]
    fn test_execute_echo() {
        // Ensure running a simple standard command works
        let res = execute("git", &["--version"]);
        assert!(res.is_ok());
    }

    #[test]
    fn test_execute_captured() {
        let res = execute_captured("git", &["--version"]);
        assert!(res.is_ok());
        assert!(res.unwrap().contains("git version"));
    }

    #[test]
    fn test_execute_fail() {
        let res = execute("git", &["non-existent-subcommand"]);
        assert!(res.is_err());
    }
}
