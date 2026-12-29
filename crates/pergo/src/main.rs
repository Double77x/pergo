#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod base;
mod cleanup;
mod gui;
mod managers;
mod sources;
mod system;
mod tui;
mod ui;

use base::{console, elevate};
use crossterm::ExecutableCommand;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use sources::{inventory, scan, update};
use std::io;
use std::sync::mpsc;
use std::time::Duration;
use tui::app::{self, App, AppMsg};
use tui::ui as tui_ui;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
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
        return tui_mode();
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
    gui::run();
    Ok(())
}

fn tui_mode() -> anyhow::Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    stdout.execute(EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new();
    let result = run_loop(&mut terminal, &mut app);

    disable_raw_mode()?;
    terminal.backend_mut().execute(LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    result
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    app: &mut App,
) -> anyhow::Result<()> {
    loop {
        app.drain_messages();
        terminal.draw(|f| tui_ui::render(f, app))?;

        if app.should_quit {
            break;
        }

        if event::poll(Duration::from_millis(100))?
            && let Event::Key(key) = event::read()?
        {
            if key.kind != KeyEventKind::Press {
                continue;
            }
            // filter editing mode
            if app.editing_filter {
                match key.code {
                    KeyCode::Esc => {
                        app.editing_filter = false;
                        app.filter.clear();
                    }
                    KeyCode::Enter => {
                        app.editing_filter = false;
                    }
                    KeyCode::Backspace => {
                        app.filter.pop();
                    }
                    KeyCode::Char(c) => {
                        app.filter.push(c);
                    }
                    _ => {}
                }
                continue;
            }
            // help overlay
            if app.show_help {
                app.show_help = false;
                continue;
            }
            // settings mode
            if app.mode == app::Mode::Settings {
                match key.code {
                    KeyCode::Up => {
                        if app.settings_cursor > 0 {
                            app.settings_cursor -= 1;
                        }
                    }
                    KeyCode::Down => {
                        let n = app.settings_rows().len();
                        if app.settings_cursor + 1 < n {
                            app.settings_cursor += 1;
                        }
                    }
                    KeyCode::Char(' ') | KeyCode::Enter => app.toggle_setting(),
                    KeyCode::Esc | KeyCode::Char('q' | 'Q') => app.close_settings(),
                    _ => {}
                }
                continue;
            }
            // confirm mode
            if app.mode == app::Mode::Confirm {
                match key.code {
                    KeyCode::Char('y' | 'Y') => app.confirm_update(),
                    KeyCode::Char('n' | 'N') | KeyCode::Esc => app.cancel_confirm(),
                    _ => {}
                }
                continue;
            }
            match key.code {
                KeyCode::Char('q' | 'Q') => app.should_quit = true,
                KeyCode::Up => app.move_cursor(-1),
                KeyCode::Down => app.move_cursor(1),
                KeyCode::Char(' ') => app.toggle_current(),
                KeyCode::Char('a' | 'A') => app.toggle_all(),
                KeyCode::Char('u' | 'U') => app.start_update(),
                KeyCode::Char('r' | 'R') => app.refresh(),
                KeyCode::Char('/') => {
                    app.editing_filter = true;
                    app.filter.clear();
                }
                KeyCode::Char('s' | 'S') => app.open_settings(),
                KeyCode::Char('?') => app.show_help = !app.show_help,
                KeyCode::Esc => {
                    app.filter.clear();
                }
                _ => {}
            }
        }
    }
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
            AppMsg::ScanError(e) => eprintln!("ERR {e}"),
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
            base::util::date_label(&p.install_date),
            p.scope,
            p.registry_key
        );
    }
    eprintln!("{} programs installed.", items.len());
}

fn print_help() {
    println!(
        "pergo {}\n\nA fast, portable package updater and Windows cleanup tool.\n\nUSAGE:\n    pergo                    Open the desktop app\n    pergo --tui              Open the terminal updater\n    pergo --list             Print available updates\n    pergo --list-programs    Print installed programs and Store apps\n    pergo --version          Print the version\n    pergo --help             Show this help",
        env!("CARGO_PKG_VERSION")
    );
}
