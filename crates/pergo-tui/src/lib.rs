//! Terminal UI state and rendering, plus the interactive run loop the
//! `pergo` binary dispatches to for `--tui`.

pub mod app;
pub mod ui;

use app::App;
use crossterm::ExecutableCommand;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::io;
use std::time::Duration;

/// Run the interactive TUI until the user quits.
pub fn run() -> anyhow::Result<()> {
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
        terminal.draw(|f| ui::render(f, app))?;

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
