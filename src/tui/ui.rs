use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Wrap,
};

use crate::tui::app::{App, ProjectRow};
use crate::types::{Tab, format_bytes, truncate_str};

const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub fn draw(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2), // Compact top bar (tabs + RAM meter, no heavy box)
            Constraint::Min(8),    // Spacious main panel
            Constraint::Length(2), // Clean status + colored key hints
        ])
        .split(f.area());

    draw_topbar(f, app, chunks[0]);

    match app.tab {
        Tab::Ports => draw_ports(f, app, chunks[1]),
        Tab::Docker => draw_docker(f, app, chunks[1]),
        Tab::Projects => draw_projects(f, app, chunks[1]),
    }

    draw_footer(f, app, chunks[2]);

    if app.pending_kill.is_some() {
        draw_kill_modal(f, app);
    }
}

fn draw_topbar(f: &mut Frame, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(44), Constraint::Length(44)])
        .split(area);

    let tab_pill = |active: bool, num: &str, label: &str, count: usize| -> Vec<Span<'static>> {
        if active {
            vec![
                Span::styled(
                    format!(" {num} {label} ({count}) "),
                    Style::default()
                        .bg(Color::Cyan)
                        .fg(Color::Black)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
            ]
        } else {
            vec![
                Span::styled(
                    format!(" {num} {label} ({count}) "),
                    Style::default().fg(Color::Gray),
                ),
                Span::raw(" "),
            ]
        }
    };

    let mut left_spans = vec![
        Span::styled(
            " portguard ",
            Style::default()
                .fg(Color::LightCyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("│ ", Style::default().fg(Color::DarkGray)),
    ];
    left_spans.extend(tab_pill(app.tab == Tab::Ports, "1", "Ports", app.ports.len()));
    left_spans.extend(tab_pill(
        app.tab == Tab::Docker,
        "2",
        "Docker",
        app.containers.len(),
    ));
    left_spans.extend(tab_pill(
        app.tab == Tab::Projects,
        "3",
        "Projects",
        app.services.projects.len(),
    ));

    let pct = app.mem.ram_percent();
    let ram_color = if pct >= 85.0 {
        Color::LightRed
    } else if pct >= 65.0 {
        Color::Yellow
    } else {
        Color::LightGreen
    };
    let filled = ((pct / 100.0) * 10.0).round() as usize;
    let bar = format!(
        "{}{}",
        "█".repeat(filled.min(10)),
        "░".repeat(10usize.saturating_sub(filled.min(10)))
    );

    let right_line = Line::from(vec![
        Span::styled("RAM ", Style::default().fg(Color::DarkGray)),
        Span::styled(bar, Style::default().fg(ram_color)),
        Span::raw(" "),
        Span::styled(
            format!(
                "{}/{} ({:.0}%) ",
                format_bytes(app.mem.ram_used),
                format_bytes(app.mem.ram_total),
                pct
            ),
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        ),
    ]);

    let left_bar = Paragraph::new(Line::from(left_spans)).block(
        Block::default()
            .borders(Borders::BOTTOM)
            .border_style(Style::default().fg(Color::DarkGray)),
    );
    let right_bar = Paragraph::new(right_line)
        .alignment(Alignment::Right)
        .block(
            Block::default()
                .borders(Borders::BOTTOM)
                .border_style(Style::default().fg(Color::DarkGray)),
        );

    f.render_widget(left_bar, cols[0]);
    f.render_widget(right_bar, cols[1]);
}

fn draw_ports(f: &mut Frame, app: &App, area: Rect) {
    let vis = app.visible_port_indices();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(Span::styled(
            format!(" Active Listening Ports ({}) ", vis.len()),
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        ));

    if vis.is_empty() {
        let msg = Paragraph::new("\nNo listening ports matching filter.")
            .alignment(Alignment::Center)
            .style(Style::default().fg(Color::DarkGray))
            .block(block);
        f.render_widget(msg, area);
        return;
    }

    let header = Row::new(vec!["PROTO", "PORT", "PID", "PROCESS", "RAM", "BIND", "COMMAND"])
        .style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
        .bottom_margin(1);

    let cmd_max = area.width.saturating_sub(72).max(16) as usize;
    let rows: Vec<Row> = vis
        .iter()
        .map(|&idx| {
            let p = &app.ports[idx];
            let pid_str = p
                .pid
                .map(|v| v.to_string())
                .unwrap_or_else(|| "root".to_string());
            let ram_str = if p.ram_bytes > 0 {
                format_bytes(p.ram_bytes)
            } else {
                "-".to_string()
            };
            let ram_color = if p.ram_bytes >= 400 * 1024 * 1024 {
                Color::LightRed
            } else if p.ram_bytes >= 120 * 1024 * 1024 {
                Color::Yellow
            } else {
                Color::LightGreen
            };

            Row::new(vec![
                Cell::from(p.proto.clone()).style(Style::default().fg(Color::DarkGray)),
                Cell::from(format!(":{}", p.port))
                    .style(Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD)),
                Cell::from(pid_str).style(Style::default().fg(Color::Gray)),
                Cell::from(truncate_str(&p.process, 15)).style(Style::default().fg(Color::LightBlue)),
                Cell::from(ram_str).style(Style::default().fg(ram_color)),
                Cell::from(truncate_str(&p.addr, 14)).style(Style::default().fg(Color::DarkGray)),
                Cell::from(truncate_str(&p.cmdline, cmd_max)).style(Style::default().fg(Color::Gray)),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(6),
            Constraint::Length(7),
            Constraint::Length(8),
            Constraint::Length(16),
            Constraint::Length(10),
            Constraint::Length(15),
            Constraint::Min(16),
        ],
    )
    .header(header)
    .block(block)
    .row_highlight_style(
        Style::default()
            .bg(Color::Indexed(236))
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    );

    let mut state = TableState::default();
    state.select(Some(app.ports_cursor));
    f.render_stateful_widget(table, area, &mut state);
}

fn draw_docker(f: &mut Frame, app: &App, area: Rect) {
    if let Some(ref err) = app.docker_error {
        let msg = Paragraph::new(format!(
            "\nDocker unavailable: {err}\n\nStart daemon: sudo systemctl start docker"
        ))
        .alignment(Alignment::Center)
        .wrap(Wrap { trim: true })
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::DarkGray))
                .title(" Docker "),
        );
        f.render_widget(msg, area);
        return;
    }

    let split_logs = app.show_logs && app.docker_logs_target.is_some();
    let panes = if split_logs {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(60), Constraint::Percentage(40)])
            .split(area)
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(100)])
            .split(area)
    };

    let running = app.containers.iter().filter(|c| c.state == "running").count();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(Span::styled(
            format!(" Docker Containers ({running} running / {} total) ", app.containers.len()),
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        ));

    if app.containers.is_empty() {
        let msg = Paragraph::new("\nNo Docker containers found.")
            .alignment(Alignment::Center)
            .style(Style::default().fg(Color::DarkGray))
            .block(block);
        f.render_widget(msg, panes[0]);
        return;
    }

    let header = Row::new(vec!["STATE", "NAME", "IMAGE", "STATUS", "PORTS"])
        .style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
        .bottom_margin(1);

    let rows: Vec<Row> = app
        .containers
        .iter()
        .map(|c| {
            let (badge, color) = if c.state == "running" {
                ("● UP", Color::LightGreen)
            } else {
                ("○ OFF", Color::DarkGray)
            };
            Row::new(vec![
                Cell::from(badge).style(Style::default().fg(color).add_modifier(Modifier::BOLD)),
                Cell::from(truncate_str(&c.name, 26)).style(Style::default().fg(Color::White)),
                Cell::from(truncate_str(&c.image, 24)).style(Style::default().fg(Color::Gray)),
                Cell::from(truncate_str(&c.status, 22)).style(Style::default().fg(Color::DarkGray)),
                Cell::from(truncate_str(&c.ports, 28)).style(Style::default().fg(Color::Yellow)),
            ])
        })
        .collect();

    let table = Table::new(
        rows,
        [
            Constraint::Length(7),
            Constraint::Length(27),
            Constraint::Length(25),
            Constraint::Length(23),
            Constraint::Min(14),
        ],
    )
    .header(header)
    .block(block)
    .row_highlight_style(
        Style::default()
            .bg(Color::Indexed(236))
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    );

    let mut state = TableState::default();
    state.select(Some(app.docker_cursor));
    f.render_stateful_widget(table, panes[0], &mut state);

    if split_logs {
        let target = app.docker_logs_target.as_deref().unwrap_or("");
        let max_lines = panes[1].height.saturating_sub(2) as usize;
        let log_lines: Vec<Line> = app
            .docker_logs
            .iter()
            .rev()
            .take(max_lines)
            .rev()
            .map(|l| Line::from(l.as_str()))
            .collect();
        let logs = Paragraph::new(log_lines)
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::DarkGray))
                    .title(format!(" Logs: {target} (l to hide) ")),
            );
        f.render_widget(logs, panes[1]);
    }
}

fn draw_projects(f: &mut Frame, app: &App, area: Rect) {
    let rows_meta = app.visible_project_rows();

    let split_logs = app.show_logs;
    let panes = if split_logs {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(62), Constraint::Percentage(38)])
            .split(area)
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(100)])
            .split(area)
    };

    let total_running = app.services.running.len();
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray))
        .title(Span::styled(
            format!(
                " Project Stacks ({} projects, {} running) ",
                app.services.projects.len(),
                total_running
            ),
            Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
        ));

    if rows_meta.is_empty() {
        let msg = Paragraph::new(
            "\nNo projects found. Press [d] to auto-discover ~/My Profile & ~/Coding.",
        )
        .alignment(Alignment::Center)
        .style(Style::default().fg(Color::DarkGray))
        .block(block);
        f.render_widget(msg, panes[0]);
        return;
    }

    let header = Row::new(vec!["PROJECT / SERVICE", "STATUS", "PORT", "COMMAND"])
        .style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
        .bottom_margin(1);

    let table_rows: Vec<Row> = rows_meta
        .iter()
        .map(|&row| match row {
            ProjectRow::Project(p_idx) => {
                let proj = &app.services.projects[p_idx];
                let run_cnt = app.services.running_count(p_idx);
                let total_cnt = proj.services.len();
                let arrow = if proj.expanded { "▾" } else { "▸" };
                let label = format!("{arrow} {}", proj.name);
                let status = format!("{run_cnt}/{total_cnt} active");
                let status_color = if run_cnt > 0 {
                    Color::LightGreen
                } else {
                    Color::DarkGray
                };
                let root_disp = proj
                    .root
                    .strip_prefix(&app.home)
                    .map(|p| format!("~/{}", p.display()))
                    .unwrap_or_else(|_| proj.root.display().to_string());

                Row::new(vec![
                    Cell::from(truncate_str(&label, 30)).style(
                        Style::default()
                            .fg(Color::LightCyan)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Cell::from(status).style(Style::default().fg(status_color)),
                    Cell::from("").style(Style::default().fg(Color::DarkGray)),
                    Cell::from(truncate_str(&root_disp, 38))
                        .style(Style::default().fg(Color::DarkGray)),
                ])
            }
            ProjectRow::Service(p_idx, s_idx) => {
                let proj = &app.services.projects[p_idx];
                let svc = &proj.services[s_idx];
                let (dot, status_str, status_color) =
                    match app.services.is_running(&proj.name, &svc.name) {
                        Some(pid) => ("●", format!("RUN ({pid})"), Color::LightGreen),
                        None => ("○", "STOPPED".to_string(), Color::DarkGray),
                    };
                let name_cell = format!("    {dot} {}", svc.name);
                let live_port = app.services.active_port(&proj.name, &svc.name, svc.port);
                let port_str = live_port
                    .map(|p| format!(":{p}"))
                    .unwrap_or_else(|| "-".to_string());

                Row::new(vec![
                    Cell::from(truncate_str(&name_cell, 30)).style(Style::default().fg(Color::White)),
                    Cell::from(status_str).style(
                        Style::default()
                            .fg(status_color)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Cell::from(port_str).style(Style::default().fg(Color::Yellow)),
                    Cell::from(truncate_str(&svc.command, 38))
                        .style(Style::default().fg(Color::Gray)),
                ])
            }
        })
        .collect();

    let table = Table::new(
        table_rows,
        [
            Constraint::Length(31),
            Constraint::Length(14),
            Constraint::Length(8),
            Constraint::Min(20),
        ],
    )
    .header(header)
    .block(block)
    .row_highlight_style(
        Style::default()
            .bg(Color::Indexed(236))
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    );

    let mut state = TableState::default();
    if !rows_meta.is_empty() {
        state.select(Some(app.proj_cursor.min(rows_meta.len() - 1)));
    }
    f.render_stateful_widget(table, panes[0], &mut state);

    if split_logs {
        let (title, raw_logs) = match rows_meta.get(app.proj_cursor) {
            Some(&ProjectRow::Project(p_idx)) => {
                let pname = &app.services.projects[p_idx].name;
                (
                    format!(" Combined Logs: {pname} (press l to hide) "),
                    app.services.get_project_logs(pname),
                )
            }
            Some(&ProjectRow::Service(p_idx, s_idx)) => {
                let proj = &app.services.projects[p_idx];
                let svc = &proj.services[s_idx];
                (
                    format!(" Logs: {}/{} (press l to hide) ", proj.name, svc.name),
                    app.services.get_service_logs(&proj.name, &svc.name),
                )
            }
            None => (" Logs ".to_string(), Vec::new()),
        };

        let max_lines = panes[1].height.saturating_sub(2) as usize;
        let log_lines: Vec<Line> = raw_logs
            .iter()
            .rev()
            .take(max_lines)
            .rev()
            .map(|l| {
                let low = l.to_ascii_lowercase();
                let style = if l.starts_with(">>>") {
                    Style::default().fg(Color::Cyan)
                } else if low.contains("http://localhost:")
                    || low.contains("http://127.0.0.1:")
                    || low.contains("ready in")
                {
                    Style::default()
                        .fg(Color::LightGreen)
                        .add_modifier(Modifier::BOLD)
                } else if low.contains("npm notice") || low.contains("--trace-deprecation") {
                    Style::default().fg(Color::DarkGray)
                } else if low.contains("warning") || low.contains("warn ") {
                    Style::default().fg(Color::Yellow)
                } else if low.contains("err!")
                    || low.contains("error:")
                    || low.contains("panic")
                    || low.contains("failed")
                {
                    Style::default().fg(Color::LightRed)
                } else {
                    Style::default().fg(Color::Gray)
                };
                Line::from(Span::styled(l.as_str(), style))
            })
            .collect();

        let logs = Paragraph::new(log_lines)
            .wrap(Wrap { trim: false })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(Style::default().fg(Color::DarkGray))
                    .title(title),
            );
        f.render_widget(logs, panes[1]);
    }
}

fn key_hint(key: &'static str, label: &'static str) -> Vec<Span<'static>> {
    vec![
        Span::styled(
            format!("[{key}]"),
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" {label}  "), Style::default().fg(Color::Gray)),
    ]
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    let status_line = if app.search_mode {
        Line::from(vec![
            Span::styled(
                " / Search: ",
                Style::default()
                    .fg(Color::LightGreen)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{}_", app.search_query),
                Style::default().fg(Color::White),
            ),
            Span::styled("  (Enter/Esc to finish)", Style::default().fg(Color::DarkGray)),
        ])
    } else if app.busy {
        let spin = SPINNER[app.spinner_tick % SPINNER.len()];
        Line::from(Span::styled(
            format!(" {spin} {}", app.status_msg),
            Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        ))
    } else {
        let mut spans = vec![Span::styled(
            format!(" {}", app.status_msg),
            Style::default().fg(Color::White),
        )];
        if !app.search_query.is_empty() {
            spans.push(Span::styled(
                format!("   (filter: '{}')", app.search_query),
                Style::default().fg(Color::Green),
            ));
        }
        Line::from(spans)
    };

    let mut hints: Vec<Span<'static>> = vec![Span::raw(" ")];
    match app.tab {
        Tab::Ports => {
            hints.extend(key_hint("x", "Kill"));
            hints.extend(key_hint("K", "Force"));
            hints.extend(key_hint("o", "Browser"));
            hints.extend(key_hint("/", "Filter"));
            hints.extend(key_hint("r", "Refresh"));
            hints.extend(key_hint("Tab", "Switch"));
            hints.extend(key_hint("q", "Quit"));
        }
        Tab::Docker => {
            hints.extend(key_hint("s", "Start"));
            hints.extend(key_hint("x", "Stop"));
            hints.extend(key_hint("R", "Restart"));
            hints.extend(key_hint("l", "Logs"));
            hints.extend(key_hint("r", "Refresh"));
            hints.extend(key_hint("Tab", "Switch"));
            hints.extend(key_hint("q", "Quit"));
        }
        Tab::Projects => {
            hints.extend(key_hint("Enter", "Expand"));
            hints.extend(key_hint("s", "Start/All"));
            hints.extend(key_hint("x", "Stop/All"));
            hints.extend(key_hint("l", "Logs"));
            hints.extend(key_hint("o", "Browser"));
            hints.extend(key_hint("d", "Discover"));
            hints.extend(key_hint("/", "Filter"));
            hints.extend(key_hint("q", "Quit"));
        }
    }

    let footer = Paragraph::new(vec![status_line, Line::from(hints)]);
    f.render_widget(footer, area);
}

fn draw_kill_modal(f: &mut Frame, app: &App) {
    let Some(ref pending) = app.pending_kill else {
        return;
    };

    let area = centered_rect(50, 28, f.area());
    f.render_widget(Clear, area);

    let sig = if pending.force { "SIGKILL (-9)" } else { "SIGTERM (-15)" };
    let lines = vec![
        Line::from(Span::styled(
            format!("Send {sig} to process?"),
            Style::default().fg(Color::LightRed).add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(format!("  Process : {}", pending.process)),
        Line::from(format!("  PID     : {}", pending.pid)),
        Line::from(format!("  Port    : :{}", pending.port)),
        Line::from(""),
        Line::from(Span::styled(
            "Press [y] to confirm, [n] or [Esc] to cancel",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )),
    ];

    let modal = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Confirm Kill ")
            .border_style(Style::default().fg(Color::Red)),
    );
    f.render_widget(modal, area);
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);

    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}
