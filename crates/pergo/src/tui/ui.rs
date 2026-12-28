use crate::base::util;
use crate::tui::app::App;
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Gauge, Paragraph, Row, Table, TableState};

fn source_color(src: &str) -> Color {
    match src {
        "winget" => Color::Cyan,
        "scoop" => Color::Green,
        "choco" => Color::Magenta,
        "uv" => Color::Yellow,
        "npm" => Color::Red,
        "pnpm" => Color::Blue,
        "pip" => Color::LightYellow,
        _ => Color::White,
    }
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect {
        x,
        y,
        width: w.min(area.width),
        height: h.min(area.height),
    }
}

pub fn render(f: &mut Frame, app: &mut App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(5),
            Constraint::Length(9),
            Constraint::Length(3),
        ])
        .split(f.area());

    // Title / status
    let managers = if app.managers_found.is_empty() {
        "detecting...".to_string()
    } else {
        app.managers_found.join(", ")
    };
    let title_lines = vec![
        Line::from(Span::styled(
            "Pergo",
            Style::default()
                .fg(Color::Rgb(251, 146, 60))
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(format!("Managers: {}   {}", managers, app.status)),
    ];
    let title =
        Paragraph::new(title_lines).block(Block::default().borders(Borders::ALL).title("pergo"));
    f.render_widget(title, chunks[0]);

    // Progress gauge in title? put in footer area top? We'll overlay gauge in table block title maybe.
    if app.mode == crate::tui::app::Mode::Scanning {
        let g = Gauge::default()
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(format!("Scan progress · Managers: {managers}")),
            )
            .gauge_style(Style::default().fg(Color::Rgb(251, 146, 60)))
            .ratio(if app.scan_progress.1 == 0 {
                0.0
            } else {
                app.scan_progress.0 as f64 / app.scan_progress.1 as f64
            })
            .label(format!("{}/{}", app.scan_progress.0, app.scan_progress.1));
        f.render_widget(g, chunks[0]);
    }

    // Table or settings
    let idxs = app.filtered_indices();
    if app.cursor >= idxs.len() && !idxs.is_empty() {
        app.cursor = idxs.len() - 1;
    }

    if app.mode == crate::tui::app::Mode::Settings {
        render_settings(f, app, chunks[1]);
    } else {
        render_table(f, app, &idxs, chunks[1]);
    }

    // Log
    let filtered_log: Vec<String> = app
        .log
        .iter()
        .filter(|s| !s.starts_with("PROGRESS "))
        .cloned()
        .collect();
    let log_text: Vec<Line> = filtered_log
        .iter()
        .rev()
        .take(7)
        .rev()
        .map(|s| {
            let style = if s.starts_with("    FAIL") {
                Style::default().fg(Color::Red)
            } else if s.starts_with("    ok:") {
                Style::default().fg(Color::Green)
            } else {
                Style::default()
            };
            Line::from(Span::styled(s.clone(), style))
        })
        .collect();
    let log = Paragraph::new(log_text).block(Block::default().borders(Borders::ALL).title("Log"));
    f.render_widget(log, chunks[2]);

    // Footer
    let filter_line = if app.editing_filter {
        format!("Filter: {}_", app.filter)
    } else if !app.filter.is_empty() {
        format!("Filter: {} (press / to edit, Esc to clear)", app.filter)
    } else if app.mode == crate::tui::app::Mode::Updating {
        let (cur, tot) = app.progress;
        format!(
            "Updating {cur}/{tot}  Space toggle  u update  r refresh  / filter  s settings  ? help  q quit"
        )
    } else {
        "Keys: Up/Down navigate  Space toggle  a toggle all  u update  r refresh  / filter  s settings  ? help  q quit".to_string()
    };
    if app.mode == crate::tui::app::Mode::Updating {
        let (cur, tot) = app.progress;
        let ratio = if tot == 0 {
            0.0
        } else {
            cur as f64 / tot as f64
        };
        let g = Gauge::default()
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title("Update progress"),
            )
            .gauge_style(Style::default().fg(Color::Green))
            .ratio(ratio)
            .label(format!(
                "{}/{}",
                util::format_count(cur),
                util::format_count(tot)
            ));
        f.render_widget(g, chunks[3]);
    } else {
        let footer = Paragraph::new(filter_line).block(Block::default().borders(Borders::ALL));
        f.render_widget(footer, chunks[3]);
    }

    // Update progress gauge overlay in footer? Use chunks[3] replaced? Instead draw gauge in log? Let's add gauge as chunk split? Keep simple.

    // Overlays
    if app.show_help {
        render_help(f, f.area());
    }
    if app.mode == crate::tui::app::Mode::Confirm {
        render_confirm(f, app, f.area());
    }
}

fn render_table(f: &mut Frame, app: &mut App, idxs: &[usize], area: ratatui::layout::Rect) {
    let header = Row::new(vec![
        Cell::from("Sel"),
        Cell::from("Name"),
        Cell::from("Id"),
        Cell::from("Version"),
        Cell::from("Available"),
        Cell::from("Source"),
    ])
    .style(Style::default().add_modifier(Modifier::BOLD))
    .bottom_margin(0);

    let rows: Vec<Row> = idxs
        .iter()
        .map(|&i| {
            let p = &app.packages[i];
            let sel = if p.selected { "[x]" } else { "[ ]" };
            let src_color = source_color(&p.source);
            Row::new(vec![
                Cell::from(sel),
                Cell::from(p.name.clone()),
                Cell::from(p.id.clone()),
                Cell::from(p.current.clone()),
                Cell::from(p.available.clone()),
                Cell::from(p.source.clone()).style(Style::default().fg(src_color)),
            ])
        })
        .collect();

    let widths = [
        Constraint::Length(5),
        Constraint::Percentage(26),
        Constraint::Percentage(26),
        Constraint::Length(14),
        Constraint::Length(14),
        Constraint::Length(10),
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!("Updates ({})", util::format_count(idxs.len()))),
        )
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol(">> ");
    let mut state = TableState::default();
    state.select(Some(app.cursor));
    f.render_stateful_widget(table, area, &mut state);

    if idxs.is_empty() && app.mode != crate::tui::app::Mode::Scanning {
        let empty = Paragraph::new("No upgrades found. Press r to refresh.")
            .style(Style::default().fg(Color::DarkGray));
        f.render_widget(empty, area);
    }
}

fn render_settings(f: &mut Frame, app: &mut App, area: ratatui::layout::Rect) {
    let rows = app.settings_rows();
    let items: Vec<Line> = rows
        .iter()
        .enumerate()
        .map(|(i, (label, on))| {
            let marker = if i == app.settings_cursor {
                ">> "
            } else {
                "   "
            };
            let val = if *on { "[x]" } else { "[ ]" };
            let style = if i == app.settings_cursor {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Line::from(Span::styled(format!("{marker}{val}  {label}"), style))
        })
        .collect();
    let mut text = items;
    text.push(Line::from(""));
    text.push(Line::from(
        "Up/Down navigate  Space/Enter toggle  Esc/q back  (saved automatically)",
    ));
    let p = Paragraph::new(text).block(Block::default().borders(Borders::ALL).title("Settings"));
    f.render_widget(p, area);
}

fn render_help(f: &mut Frame, area: Rect) {
    let help = vec![
        "Pergo · Keys",
        "",
        "Up/Down    navigate table",
        "Space      toggle current",
        "a          toggle all (filtered)",
        "u          update selected",
        "r          refresh scan",
        "/          filter",
        "Esc        clear filter / close",
        "s          settings",
        "?          toggle this help",
        "q          quit",
        "",
        "Run from an admin terminal to",
        "avoid UAC prompts.",
    ];
    let lines: Vec<Line> = help.iter().map(|s| Line::from(*s)).collect();
    let popup = centered(area, 40, (help.len() as u16) + 2);
    f.render_widget(Clear, popup);
    let p = Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Help"));
    f.render_widget(p, popup);
}

fn render_confirm(f: &mut Frame, app: &App, area: Rect) {
    let n = app.packages.iter().filter(|p| p.selected).count();
    let lines = vec![
        Line::from(format!(
            "Update {} selected package(s)?",
            util::format_count(n)
        )),
        Line::from(""),
        Line::from("y = confirm,  n / Esc = cancel"),
    ];
    let popup = centered(area, 44, 6);
    f.render_widget(Clear, popup);
    let p = Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Confirm"));
    f.render_widget(p, popup);
}
