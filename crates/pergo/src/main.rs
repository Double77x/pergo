#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

use pergo_core::base::{console, elevate, storage};
use pergo_core::managers;
use pergo_core::messages::AppMsg;
use pergo_core::sources::{inventory, scan, update};
use std::sync::mpsc;

fn main() -> anyhow::Result<()> {
    let mut args: Vec<String> = std::env::args().collect();
    // `--data-dir <path>` (or PERGO_DATA_DIR) fixes the data folder for this
    // invocation. Parse and strip it before every other dispatch so it works
    // with agent, list, TUI and elevated-helper modes alike.
    if let Err(e) = storage::init_from_args(&mut args) {
        console::attach_parent();
        eprintln!("pergo: {e}");
        std::process::exit(2);
    }
    // Hidden mode: an elevated copy of Pergo runs a choco job for the app.
    if let Some(pos) = args.iter().position(|a| a == elevate::JOB_FLAG) {
        let code = args
            .get(pos + 1)
            .map_or(2, |path| elevate::run_helper(path));
        std::process::exit(code);
    }
    // Hidden mode: the downloaded update replaces the old exe and restarts it.
    if let Some(pos) = args.iter().position(|a| a == update::APPLY_UPDATE_FLAG) {
        let pid = args
            .get(pos + 1)
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let target = args.get(pos + 2).map_or("", String::as_str);
        std::process::exit(update::run_apply_helper(pid, target));
    }
    // Machine-readable agent mode: structured JSON over the same
    // core scans, for users' coding agents driving Pergo from a
    // terminal. Read-only in this phase (see pergo_core::agent).
    if args.get(1).is_some_and(|first| first == "agent") {
        console::attach_parent();
        std::process::exit(run_agent_mode(&args[2..]));
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        console::attach_parent();
        print_help();
        return Ok(());
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        console::attach_parent();
        println!("pergo {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--list") {
        console::attach_parent();
        list_mode();
        return Ok(());
    }
    if args.iter().any(|a| a == "--list-programs") {
        console::attach_parent();
        list_programs_mode();
        return Ok(());
    }
    if args.iter().any(|a| a == "--tui") {
        console::attach_parent();
        return pergo_tui::run();
    }
    // GUI mode: ask for administrator rights first, so updates run without
    // more UAC prompts. Stay unelevated when the user says no.
    if elevate::relaunch_elevated() {
        return Ok(());
    }
    // Remove a leftover update download from an earlier update attempt.
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(update::update_path(&exe));
    }
    pergo_gui::gui::run();
    Ok(())
}

fn list_mode() {
    let enabled: Vec<String> = managers::all_managers()
        .iter()
        .map(|m| m.name().to_string())
        .collect();
    let (tx, rx) = mpsc::channel();
    scan::spawn_update_scan(tx, enabled);
    let mut total = 0usize;
    while let Ok(msg) = rx.recv() {
        match msg {
            AppMsg::Packages(pkgs) => {
                total += pkgs.len();
                for p in pkgs {
                    println!(
                        "{}	{}	{}	{}	{}	{}",
                        p.source, p.name, p.id, p.current, p.available, p.selected
                    );
                }
            }
            AppMsg::ScanError { source, error } => eprintln!("ERR {source}: {error}"),
            AppMsg::ScanDone => break,
            _ => {}
        }
    }
    eprintln!("{total} upgrades available.");
}

/// Print installed programs and Store apps as six tab-separated columns.
fn list_programs_mode() {
    let mut items = Vec::new();
    for source in ["programs", "ms_store"] {
        match inventory::scan_source(source, false) {
            Ok(rows) => items.extend(rows),
            Err(e) => eprintln!("ERR {e}"),
        }
    }
    let items = inventory::dedupe(&items);
    for p in &items {
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}",
            p.name,
            p.version,
            p.publisher,
            pergo_core::base::util::date_label(&p.install_date),
            p.scope,
            p.registry_key
        );
    }
    eprintln!("{} programs installed.", items.len());
}

/// Run one `pergo agent <command> ...` invocation and return the
/// process exit code: 0 ok, 2 usage error, 1 other failure. The
/// JSON envelope always goes to stdout, errors included, so agents
/// never have to parse stderr.
fn run_agent_mode(args: &[String]) -> i32 {
    let Some(command) = args.first() else {
        print!("{}", pergo_core::agent::usage_text());
        return 2;
    };
    if command == "--help" || command == "-h" || command == "help" {
        print!("{}", pergo_core::agent::usage_text());
        return 0;
    }
    if command == "mcp" {
        // MCP server: stdout is the protocol channel from here on.
        pergo_core::agent::run_mcp_stdio();
        return 0;
    }
    match pergo_core::agent::run(command, &args[1..]) {
        Ok(data) => {
            println!("{}", pergo_core::agent::success_json(&data));
            0
        }
        Err(error) => {
            let code = if error.code == "usage" { 2 } else { 1 };
            println!("{}", pergo_core::agent::error_json(&error));
            code
        }
    }
}

fn print_help() {
    println!(
        "pergo {}\n\nA fast, portable package updater and Windows cleanup tool.\n\nUSAGE:\n    pergo                    Open the desktop app\n    pergo --tui              Open the terminal updater\n    pergo --list             Print available updates\n    pergo --list-programs    Print installed programs and Store apps\n    pergo agent <command>    Machine-readable JSON commands for agents (pergo agent --help)\n    pergo --data-dir <path>  Use <path> as the data folder for this run (or set PERGO_DATA_DIR)\n    pergo --version          Print the version\n    pergo --help             Show this help",
        env!("CARGO_PKG_VERSION")
    );
}
