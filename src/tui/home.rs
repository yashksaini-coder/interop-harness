//! 1 Home: this machine, Docker and registry health, images here or missing, the last run.
use super::{dim, dur, gb, verdict_style, App, Screen};
use peermatrix::run::doctor::Status;
use peermatrix::images::inventory::Local;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::Frame;
use std::collections::BTreeSet;

fn status_span(s: Status) -> Span<'static> {
    match s {
        Status::Ok => Span::styled("ok  ", Style::default().fg(Color::Green)),
        Status::Warn => Span::styled("warn", Style::default().fg(Color::Yellow)),
        Status::Fail => Span::styled("FAIL", Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)),
        Status::Note => Span::styled("note", Style::default().fg(Color::Blue)),
    }
}

impl App {
    pub(super) fn key_home(&mut self, code: KeyCode) {
        match code {
            KeyCode::Enter => self.go(Screen::Impls),
            KeyCode::Char('p') => self.open_presets(),
            KeyCode::Char('o') => self.open_report(),
            KeyCode::Char('R') => match &self.last {
                Some(l) if !l.tests.is_empty() => {
                    let names: BTreeSet<&str> = l.tests.iter().map(|s| s.as_str()).collect();
                    let tests: Vec<_> = peermatrix::selection::model::enumerate(&self.suite.images).into_iter().filter(|t| names.contains(t.name.as_str())).collect();
                    if tests.len() < names.len() {
                        self.flash = Some(format!("{} of the last run's tests no longer exist in images.yaml", names.len() - tests.len()));
                    }
                    self.start_run(tests);
                }
                _ => self.flash = Some("No earlier run found in the output folder".into()),
            },
            KeyCode::Char('d') => {
                let (suite, registry, tx) = (self.suite.clone(), self.opts.registry.clone(), self.tx.clone());
                self.doctor = None;
                std::thread::spawn(move || {
                    let _ = tx.send(super::Msg::Doctor(peermatrix::run::doctor::run(Some(&suite), None, registry.as_deref())));
                });
                self.rescan();
            }
            _ => {}
        }
    }

    /// `o` on Home and Live run: the last run's report.html in the browser. A run from before
    /// reports existed gets one written from its results.json first.
    pub(super) fn open_report(&mut self) {
        if self.running_job {
            self.flash = Some("The report is written when the run finishes".into());
            return;
        }
        let dir = self.opts.out.trim_end_matches('/').to_string();
        let path = format!("{dir}/report.html");
        if !std::path::Path::new(&path).exists() {
            if let Err(e) = peermatrix::results::export::rewrite(&dir) {
                self.flash = Some(format!("No report yet: {e:#}"));
                return;
            }
        }
        self.flash = Some(match (self.open_file)(&path) {
            Ok(()) => format!("Opened {path} in the browser"),
            Err(e) => format!("{e:#}"),
        });
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &App) {
    // top: machine | images; then the last run and the checks, full width (their lines are long)
    let rows = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(8), Constraint::Length(7), Constraint::Min(4)]).split(area);
    let top = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Percentage(42), Constraint::Percentage(58)]).split(rows[0]);

    // This machine
    let b = &app.budget;
    let mut m = vec![
        Line::from(vec![Span::raw("CPUs    "), Span::styled(b.cpus.to_string(), Style::default().add_modifier(Modifier::BOLD)), Span::raw(format!("    memory {}", gb(b.mem_mb as f64)))]),
        Line::from(vec![Span::raw("Workers "), Span::styled(b.workers.to_string(), Style::default().add_modifier(Modifier::BOLD)), Span::styled(format!("    tests at once, set by {}", b.reason), dim())]),
    ];
    match &app.doctor {
        Some(d) => {
            m.push(Line::from(format!("Docker  {}", d.docker.clone().unwrap_or_else(|| "not reachable".into()))));
            m.push(Line::from(format!("Disk    {} free", d.disk_free_gb.map(|g| format!("{g:.1} GB")).unwrap_or_else(|| "unknown".into()))));
        }
        None => m.push(Line::from(Span::styled("Checking Docker, disk and registry...", dim()))),
    }
    f.render_widget(Paragraph::new(m).block(Block::default().borders(Borders::ALL).title(" This machine ")), top[0]);

    // Checks
    let checks: Vec<Line> = match &app.doctor {
        Some(d) => d.checks.iter().map(|c| Line::from(vec![status_span(c.status), Span::raw(format!(" {:<12} ", c.name)), Span::styled(c.detail.clone(), dim())])).collect(),
        None => vec![Line::from(Span::styled("running...", dim()))],
    };
    let title = match &app.doctor {
        Some(d) if !d.ok() => " Checks: something needs fixing ",
        _ => " Checks ",
    };
    f.render_widget(Paragraph::new(checks).wrap(Wrap { trim: true }).block(Block::default().borders(Borders::ALL).title(title)), rows[2]);

    // Images
    let n = app.inv.len();
    let ready = app.inv.iter().filter(|s| s.local == Local::Current).count();
    let stale = app.inv.iter().filter(|s| s.local == Local::Stale).count();
    let size: f64 = app.inv.iter().filter(|s| s.local != Local::Missing).filter_map(|s| s.size_mb).fold(0.0, |a, b| a + b);
    let needed = app.needed();
    let ready_set = app.ready();
    let missing_needed = needed.iter().filter(|i| !ready_set.contains(*i)).count();
    let reg = match (&app.opts.registry, app.doctor.as_ref().and_then(|d| d.registry_reachable)) {
        (None, _) => Span::styled("none set: missing images are built from source".to_string(), Style::default().fg(Color::Yellow)),
        (Some(r), Some(true)) => Span::styled(format!("{r} (reachable)"), Style::default().fg(Color::Green)),
        (Some(r), Some(false)) => Span::styled(format!("{r} (not reachable)"), Style::default().fg(Color::Red)),
        (Some(r), None) => Span::raw(r.clone()),
    };
    let img = vec![
        Line::from(vec![Span::styled(format!("{ready}"), Style::default().fg(Color::Green).add_modifier(Modifier::BOLD)), Span::raw(format!(" of {n} ready here, {}", gb(size)))]),
        Line::from(format!("{stale} out of date, {} not here", n - ready - stale)),
        Line::from(format!("Current pick: {} implementations, {} tests", app.on[0].len(), app.tests.len())),
        Line::from(if missing_needed == 0 { Span::styled("all its images are here".to_string(), Style::default().fg(Color::Green)) } else { Span::styled(format!("{missing_needed} of its {} images still to get (3 Images)", needed.len()), Style::default().fg(Color::Yellow)) }),
        Line::from(vec![Span::raw("Registry: "), reg]),
    ];
    f.render_widget(Paragraph::new(img).block(Block::default().borders(Borders::ALL).title(" Images ")), top[1]);

    // Last run
    let last: Vec<Line> = match &app.last {
        Some(l) => {
            let spt = l.secs_per_test().map(|s| format!(", {s:.1} s per test per worker (used for time estimates)")).unwrap_or_default();
            vec![
                Line::from(format!("{} UTC: {} tests in {} on {} workers", peermatrix::results::report::iso(l.started_unix).replace('T', " ").trim_end_matches('Z'), l.total(), dur(l.wall_s), l.workers)),
                Line::from(l.counts.iter().map(|(k, n)| Span::styled(format!("{k} {n}  "), verdict_style(k))).collect::<Vec<_>>()),
                Line::from(Span::styled(format!("Results in {}{spt}", l.dir), dim())),
                Line::from(vec![Span::styled("R", Style::default().fg(Color::Cyan)), Span::raw(" runs the same tests again")]),
            ]
        }
        None => vec![Line::from(Span::styled(format!("No run yet in {}", app.opts.out), dim())), Line::from(""), Line::from(vec![Span::styled("Enter", Style::default().fg(Color::Cyan)), Span::raw(" picks implementations to test")])],
    };
    f.render_widget(Paragraph::new(last).wrap(Wrap { trim: true }).block(Block::default().borders(Borders::ALL).title(" Last run ")), rows[1]);
}
