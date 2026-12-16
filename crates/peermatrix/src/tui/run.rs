//! 5 Live run (and the log view, which milestone 5 turns into the failure screen).
//! Driven only by core events, as `peermatrix run --json` prints them: progress and time left,
//! verdicts, CPU and memory gauges, what each worker runs now and what is queued, then results.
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
use std::time::Instant;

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
                let now = Instant::now();
                self.started_at.insert(index, now);
                self.first_start.get_or_insert(now);
            }
            Ev::TestFinished { index, result, .. } => {
                self.running.remove(&index);
                self.started_at.remove(&index);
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
            KeyCode::Char('f') => {
                if self.running_job {
                    self.flash = Some("Wait for the run to end, then f reruns what failed".into());
                    return;
                }
                let failed: Vec<_> = self.results.values().filter(|r| is_failure(&r.verdict)).map(|r| r.planned.test.clone()).collect();
                if failed.is_empty() {
                    self.flash = Some("Nothing failed in this run".into());
                } else {
                    self.start_run(failed);
                }
            }
            _ => {}
        }
    }

    /// Seconds left: from the pace so far once every worker finished a test, before that from
    /// this machine's last run (or the default pace).
    pub fn secs_left(&self) -> Option<f64> {
        if !self.running_job {
            return None;
        }
        let total = self.run_tests.len();
        let done = self.results.len();
        let left = total.saturating_sub(done) as f64;
        let workers = self.budget.workers.max(1);
        match self.first_start {
            Some(t) if done >= workers => Some(t.elapsed().as_secs_f64() / done as f64 * left),
            _ => Some(left * self.secs_per_test().0 / workers as f64),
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

/// A verdict that rerunning could change (not an expected failure).
pub fn is_failure(v: &str) -> bool {
    matches!(v, "fail" | "timeout" | "infra")
}

pub fn draw_run(f: &mut Frame, area: Rect, app: &App) {
    let workers = app.budget.workers.max(1);
    let worker_h = (workers.min(8) + 3) as u16;
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Length(3), Constraint::Length(worker_h), Constraint::Min(5), Constraint::Length(1)])
        .split(area);
    let total = app.run_tests.len().max(1);
    let done = app.results.len();
    let secs = app.finished.or(app.started.map(|s| s.elapsed())).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    let left = app.secs_left().map(|l| format!(" · about {} left", super::dur(l))).unwrap_or_default();
    let g = Gauge::default()
        .block(Block::default().borders(Borders::ALL).title(format!(" {} ", app.phase)))
        .gauge_style(Style::default().fg(Color::Cyan))
        .ratio(done as f64 / total as f64)
        .label(format!("{done}/{} tests · {} running · {}{left}", app.run_tests.len(), app.running.len(), super::dur(secs)));
    f.render_widget(g, rows[0]);

    // verdicts, CPU, memory
    let mid = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Min(30), Constraint::Length(24), Constraint::Length(30)]).split(rows[1]);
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
        spans.push(Span::styled(format!("  images: {}", ic.iter().map(|(k, v)| format!("{v} {}", super::outcome_words(k))).collect::<Vec<_>>().join(", ")), super::dim()));
    }
    f.render_widget(Paragraph::new(Line::from(spans)).block(Block::default().borders(Borders::ALL).title(" Verdicts ")), mid[0]);
    let load_style = |r: f64| Style::default().fg(if r > 0.9 { Color::Red } else if r > 0.75 { Color::Yellow } else { Color::Green });
    let (cpu, mem) = match app.load {
        Some((c, u, t)) => {
            let r = (c / 100.0).clamp(0.0, 1.0);
            let m = if t > 0 { (u as f64 / t as f64).clamp(0.0, 1.0) } else { 0.0 };
            (
                Gauge::default().ratio(r).gauge_style(load_style(r)).label(format!("CPU {c:.0}%")),
                Gauge::default().ratio(m).gauge_style(load_style(m)).label(format!("{:.1} of {:.1} GB", u as f64 / 1024.0, t as f64 / 1024.0)),
            )
        }
        None => (Gauge::default().ratio(0.0).label("CPU not read yet"), Gauge::default().ratio(0.0).label("not read yet")),
    };
    f.render_widget(cpu.block(Block::default().borders(Borders::ALL).title(" CPU ")), mid[1]);
    f.render_widget(mem.block(Block::default().borders(Borders::ALL).title(" Memory ")), mid[2]);

    // what each worker runs now, then the queue
    let mut busy: Vec<(usize, Option<Instant>)> = app.running.iter().map(|i| (*i, app.started_at.get(i).copied())).collect();
    busy.sort_by_key(|(i, t)| (*t, *i));
    let mut wl = vec![];
    for w in 0..workers.min(8) {
        let line = match busy.get(w) {
            Some((i, t)) => {
                let el = t.map(|t| super::dur(t.elapsed().as_secs_f64())).unwrap_or_default();
                Line::from(vec![Span::styled(format!(" {:>2} ", w + 1), super::dim()), Span::styled(format!("{el:>7}  "), Style::default().fg(Color::Cyan)), Span::raw(app.run_tests.get(*i).map(|t| t.name.clone()).unwrap_or_default())])
            }
            None => Line::from(vec![Span::styled(format!(" {:>2} ", w + 1), super::dim()), Span::styled(if app.running_job { "   idle" } else { "   done" }, super::dim())]),
        };
        wl.push(line);
    }
    if busy.len() > 8 {
        wl.push(Line::from(Span::styled(format!(" and {} more running", busy.len() - 8), super::dim())));
    }
    let queued: Vec<&str> = app.run_tests.iter().enumerate().filter(|(i, _)| !app.results.contains_key(i) && !app.running.contains(i)).map(|(_, t)| t.name.as_str()).collect();
    let q = if queued.is_empty() {
        Line::from(Span::styled(" Queue empty", super::dim()))
    } else {
        Line::from(vec![Span::raw(format!(" {} queued", queued.len())), Span::styled(format!(", next: {}", queued.iter().take(2).copied().collect::<Vec<_>>().join(", ")), super::dim())])
    };
    wl.push(q);
    f.render_widget(Paragraph::new(wl).block(Block::default().borders(Borders::ALL).title(format!(" Workers ({workers}) "))), rows[2]);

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
    f.render_stateful_widget(list, rows[3], &mut st);
    let failed = app.results.values().filter(|r| is_failure(&r.verdict)).count();
    let help = if app.running_job {
        " q stops the run: tests already started finish first".to_string()
    } else if failed > 0 {
        format!(" Run over · f reruns the {failed} failed · q back")
    } else {
        " Run over · q back · R on Home runs these tests again".to_string()
    };
    f.render_widget(Paragraph::new(Span::styled(help, super::dim())), rows[4]);
}

pub fn draw_log(f: &mut Frame, area: Rect, app: &App) {
    let p = Paragraph::new(app.log_text.as_str())
        .block(Block::default().borders(Borders::ALL).title(app.log_title.as_str()))
        .wrap(Wrap { trim: false })
        .scroll((app.log_scroll, 0));
    f.render_widget(p, area);
}
