//! 5 Live run (and the log view, which milestone 5 turns into the failure screen).
//! Driven only by core events, as `peermatrix run --json` prints them.
use super::{verdict_style, App, Screen};
use peermatrix_core::events::Event as Ev;
use peermatrix_core::runner::TestResult;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Gauge, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

impl App {
    /// Apply one event from the core stream to the run screen's state.
    pub fn feed(&mut self, ev: Ev) -> bool {
        match ev {
            Ev::SessionStarted { .. } => self.phase = "Getting images".into(),
            Ev::ImageStarted { id, .. } => self.phase = format!("Getting images: {id}..."),
            Ev::Log { message, .. } => self.phase = message,
            Ev::ImageReady { image } => {
                self.phase = format!("Getting images: {} {}", image.id, super::outcome_words(&image.outcome));
                self.images.push(image)
            }
            Ev::ImagesDone { wall_s, .. } => self.phase = format!("Running (images ready in {wall_s:.0} s)"),
            Ev::TestStarted { index, .. } => {
                self.running.insert(index);
            }
            Ev::TestFinished { index, result, .. } => {
                self.running.remove(&index);
                if let Some(r) = result {
                    self.results.insert(index, *r);
                }
                if self.follow {
                    self.run_cursor = index;
                }
            }
            Ev::Resources { cpu_pct, mem_used_mb, mem_total_mb, .. } => self.load = Some((cpu_pct, mem_used_mb, mem_total_mb)),
            Ev::RunFinished { counts, cancelled, .. } => {
                self.finished = self.started.map(|s| s.elapsed());
                self.phase = if cancelled {
                    format!("Stopped. Results so far in {}", self.opts.out)
                } else {
                    format!("Finished. Results in {}", self.opts.out)
                };
                self.done_msg = Some(format!("{counts:?}"));
                return true;
            }
            Ev::Failed { message } => {
                self.finished = self.started.map(|s| s.elapsed());
                self.phase = format!("Stopped: {message}");
                self.done_msg = Some(message);
                return true;
            }
        }
        false
    }

    fn open_log(&mut self) {
        let Some(r) = self.results.get(&self.run_cursor) else { return };
        let Some(a) = r.attempts.last() else { return };
        let path = if self.log_which == 0 { &a.dialer_log } else { &a.listener_log };
        let body = std::fs::read_to_string(path).unwrap_or_else(|_| format!("(no log: {})", a.note.clone().unwrap_or_default()));
        self.log_title = format!("{} [{}] {}  (Tab: {}, Esc: back)", r.planned.test.name, r.verdict, if self.log_which == 0 { "dialer" } else { "listener" }, if self.log_which == 0 { "listener" } else { "dialer" });
        self.log_text = format!("verdict {}{}\n{}\n\n{body}", r.verdict, r.failed_phase.as_ref().map(|p| format!(", failed phase {p}")).unwrap_or_default(), a.note.clone().or(a.evidence.clone()).unwrap_or_default());
        self.log_scroll = 0;
        self.screen = Screen::Log;
    }

    pub(super) fn key_run(&mut self, code: KeyCode) {
        let n = self.run_tests.len();
        match code {
            KeyCode::Char('q') | KeyCode::Esc => {
                if self.running_job {
                    self.cancel.store(true, Ordering::Relaxed);
                    self.phase = "Stopping after the tests already running...".into();
                } else {
                    self.screen = Screen::Impls;
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.follow = false;
                self.run_cursor = (self.run_cursor + 1).min(n.saturating_sub(1))
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.follow = false;
                self.run_cursor = self.run_cursor.saturating_sub(1)
            }
            KeyCode::PageDown => {
                self.follow = false;
                self.run_cursor = (self.run_cursor + 15).min(n.saturating_sub(1))
            }
            KeyCode::PageUp => {
                self.follow = false;
                self.run_cursor = self.run_cursor.saturating_sub(15)
            }
            KeyCode::Char('F') => self.follow = true,
            KeyCode::Char('x') => {
                // jump to the next test that did not pass
                let bad = |r: &TestResult| !matches!(r.verdict.as_str(), "pass" | "known-fail");
                if let Some((&i, _)) = self
                    .results
                    .range(self.run_cursor + 1..)
                    .find(|(_, r)| bad(r))
                    .or_else(|| self.results.iter().find(|(_, r)| bad(r)))
                {
                    self.follow = false;
                    self.run_cursor = i;
                }
            }
            KeyCode::Enter => {
                self.log_which = 0;
                self.open_log()
            }
            _ => {}
        }
    }

    pub(super) fn key_log(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.screen = Screen::Run,
            KeyCode::Tab => {
                self.log_which = 1 - self.log_which;
                self.open_log()
            }
            KeyCode::Down | KeyCode::Char('j') => self.log_scroll = self.log_scroll.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => self.log_scroll = self.log_scroll.saturating_sub(1),
            KeyCode::PageDown | KeyCode::Char(' ') => self.log_scroll = self.log_scroll.saturating_add(20),
            KeyCode::PageUp => self.log_scroll = self.log_scroll.saturating_sub(20),
            KeyCode::End | KeyCode::Char('G') => self.log_scroll = self.log_text.lines().count().saturating_sub(10) as u16,
            KeyCode::Home | KeyCode::Char('g') => self.log_scroll = 0,
            _ => {}
        }
    }
}

pub fn draw_run(f: &mut Frame, area: Rect, app: &App) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Length(3), Constraint::Min(6), Constraint::Length(3)])
        .split(area);
    let total = app.run_tests.len().max(1);
    let done = app.results.len();
    let secs = app.finished.or(app.started.map(|s| s.elapsed())).map(|d| d.as_secs()).unwrap_or(0);
    let g = Gauge::default()
        .block(Block::default().borders(Borders::ALL).title(format!(" {} ", app.phase)))
        .gauge_style(Style::default().fg(Color::Cyan))
        .ratio(done as f64 / total as f64)
        .label(format!(
            "{done}/{} tests · {} running · {}m{:02}s{}",
            app.run_tests.len(),
            app.running.len(),
            secs / 60,
            secs % 60,
            app.load
                .map(|(c, u, t)| format!(" · CPU {c:.0}% · mem {:.1}/{:.1} GB", u as f64 / 1024.0, t as f64 / 1024.0))
                .unwrap_or_default()
        ));
    f.render_widget(g, rows[0]);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for r in app.results.values() {
        *counts.entry(r.verdict.as_str()).or_insert(0) += 1;
    }
    let mut spans = vec![];
    for (v, n) in &counts {
        spans.push(Span::styled(format!(" {v} {n} "), verdict_style(v)));
    }
    if !app.images.is_empty() {
        let mut ic: BTreeMap<&str, usize> = BTreeMap::new();
        for i in &app.images {
            *ic.entry(i.outcome.as_str()).or_insert(0) += 1;
        }
        spans.push(Span::raw(format!("   images: {}", ic.iter().map(|(k, v)| format!("{v} {}", super::outcome_words(k))).collect::<Vec<_>>().join(", "))));
    }
    f.render_widget(Paragraph::new(Line::from(spans)).block(Block::default().borders(Borders::ALL).title(" Verdicts ")), rows[1]);
    let items: Vec<ListItem> = app
        .run_tests
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let (v, extra) = match app.results.get(&i) {
                Some(r) => {
                    let a = r.attempts.last();
                    let ms = a.map(|a| a.total_ms / 1000.0).unwrap_or(0.0);
                    let lat = a
                        .and_then(|a| a.handshake_plus_one_rtt_ms)
                        .map(|x| format!("  hs+rtt {x:.1} ms"))
                        .unwrap_or_default();
                    let ph = r.failed_phase.as_ref().map(|p| format!("  phase: {p}")).unwrap_or_default();
                    (r.verdict.clone(), format!("{ms:>5.1} s{lat}{ph}"))
                }
                None if app.running.contains(&i) => ("running".into(), String::new()),
                None => ("queued".into(), String::new()),
            };
            let st = match v.as_str() {
                "running" => Style::default().fg(Color::Cyan),
                "queued" => Style::default().fg(Color::DarkGray),
                x => verdict_style(x),
            };
            ListItem::new(Line::from(vec![Span::styled(format!("{v:<11}"), st), Span::raw(format!(" {:<70} ", t.name)), Span::styled(extra, Style::default().fg(Color::DarkGray))]))
        })
        .collect();
    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(" Tests "))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    let mut st = ListState::default();
    st.select(Some(app.run_cursor));
    f.render_stateful_widget(list, rows[2], &mut st);
    let help = if app.running_job {
        "q stops the run: tests already started finish first"
    } else {
        "Run over · q back to implementations · R on Home runs these tests again"
    };
    f.render_widget(Paragraph::new(help).block(Block::default().borders(Borders::ALL)), rows[3]);
}

pub fn draw_log(f: &mut Frame, area: Rect, app: &App) {
    let p = Paragraph::new(app.log_text.as_str())
        .block(Block::default().borders(Borders::ALL).title(app.log_title.as_str()))
        .wrap(Wrap { trim: false })
        .scroll((app.log_scroll, 0));
    f.render_widget(p, area);
}
