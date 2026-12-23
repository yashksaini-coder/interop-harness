//! 7 History: every test in the result store across runs. Which are flaky (mixed results on
//! the same images), which broke or got fixed and whether an image change flipped them, each
//! test's verdict trail, and its runs one by one with the image fingerprints they used.
//! Actions: rerun the selected test, or every test the filter shows (say, all flaky ones).
use super::{dim, verdict_style, App};
use peermatrix::results::history::{self, Kind, Status, TestHistory};
use peermatrix::selection::model::TestCase;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph};
use ratatui::Frame;
use std::rc::Rc;

pub const FILTERS: [&str; 4] = ["needs a look", "flaky", "changed", "every test"];

fn shown(s: Status, filter: u8) -> bool {
    match filter {
        0 => matches!(s, Status::Flaky | Status::Broke | Status::Failing),
        1 => s == Status::Flaky,
        2 => matches!(s, Status::Broke | Status::Fixed),
        _ => true,
    }
}

fn status_style(s: Status) -> Style {
    match s {
        Status::Flaky => verdict_style("flaky"),
        Status::Broke | Status::Failing => verdict_style("fail"),
        Status::Fixed | Status::Passing => verdict_style("pass"),
        Status::Expected => dim(),
    }
}

/// One character per verdict for the trail.
pub fn glyph(v: &str) -> &'static str {
    match (history::kind(v), v) {
        (_, "timeout") => "t",
        (_, "infra") => "!",
        (Kind::Good, _) => "✓",
        (Kind::Retried, _) => "~",
        (Kind::Bad, _) => "✗",
        (Kind::Neutral, _) => "-",
    }
}

/// "12-16 17:09" (UTC)
fn when(unix: f64) -> String {
    let s = peermatrix::results::report::iso(unix);
    s.get(5..16).map(|x| x.replace('T', " ")).unwrap_or(s)
}

fn fp(x: &Option<String>) -> String {
    x.as_deref().map(|s| s.chars().take(8).collect()).unwrap_or_else(|| "-".into())
}

/// The list's short note: what flipped it, if anything.
fn note(h: &TestHistory) -> String {
    match (h.status, &h.flip) {
        (Status::Broke | Status::Fixed, Some(f)) => format!("since {}, {}", when(f.at), history::cause(f, h.test.as_ref()).trim_start_matches("when ")),
        (Status::Flaky, _) => h.flaky_why().into(),
        _ => String::new(),
    }
}

/// One line on where the test stands.
pub fn summary(h: &TestHistory) -> String {
    let t = h.test.as_ref();
    match h.status {
        Status::Flaky => {
            let (b, n) = h.flake_rate.unwrap_or((0, 0));
            format!("{}: {b} of {n} run{} on these images did not pass cleanly", h.flaky_why(), if n == 1 { "" } else { "s" })
        }
        Status::Broke => {
            let f = h.flip.as_ref().expect("broke has a flip");
            format!("{} since {}, {}", history::verdict_word(&f.to), when(f.at), history::cause(f, t))
        }
        Status::Fixed => {
            let f = h.flip.as_ref().expect("fixed has a flip");
            format!("passing since {}, {}", when(f.at), history::cause(f, t))
        }
        Status::Failing => "failed every time it ran".into(),
        Status::Passing => "passed every time it ran".into(),
        Status::Expected => "only known-fail or unsupported results".into(),
    }
}

impl App {
    /// Every test's history, worked out again only when the store has changed (it only grows,
    /// so its length and newest line say whether it has).
    pub fn histories(&self) -> Rc<Vec<Rc<TestHistory>>> {
        let key = (self.store.all.len(), self.store.all.last().map(|r| r.finished_unix.to_bits()).unwrap_or(0), self.store.path.clone());
        if let Some((k, v)) = self.hist_cache.borrow().as_ref() {
            if *k == key {
                return v.clone();
            }
        }
        let v: Rc<Vec<Rc<TestHistory>>> = Rc::new(history::all(&self.store).into_iter().map(Rc::new).collect());
        *self.hist_cache.borrow_mut() = Some((key, v.clone()));
        v
    }

    /// `history::runs`, cached the same way.
    pub fn hist_runs(&self) -> (usize, Option<f64>) {
        let key = (self.store.all.len(), self.store.all.last().map(|r| r.finished_unix.to_bits()).unwrap_or(0), self.store.path.clone());
        if let Some((k, v)) = self.runs_cache.borrow().as_ref() {
            if *k == key {
                return *v;
            }
        }
        let v = history::runs(&self.store);
        *self.runs_cache.borrow_mut() = Some((key, v));
        v
    }

    pub fn hi_list(&self) -> (Vec<Rc<TestHistory>>, usize) {
        let all = self.histories();
        (all.iter().filter(|h| shown(h.status, self.hi_filter)).cloned().collect(), all.len())
    }

    fn hi_index(&self, list: &[Rc<TestHistory>]) -> usize {
        self.hi_name.as_ref().and_then(|n| list.iter().position(|h| &h.name == n)).unwrap_or(0)
    }

    fn hi_move(&mut self, d: isize) {
        let (list, _) = self.hi_list();
        if list.is_empty() {
            return;
        }
        let i = (self.hi_index(&list) as isize + d).clamp(0, list.len() as isize - 1) as usize;
        self.hi_name = Some(list[i].name.clone());
    }

    fn hi_rerun(&mut self, hs: Vec<Rc<TestHistory>>) {
        let n = hs.len();
        let tests: Vec<TestCase> = hs.iter().filter_map(|h| h.test.clone()).collect();
        if tests.len() < n {
            self.flash = Some(format!("{} of these results come from before milestone 4 and don't say which test to run", n - tests.len()));
            if tests.is_empty() {
                return;
            }
        }
        self.start_run(tests);
    }

    pub(super) fn key_history(&mut self, code: KeyCode) {
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.hi_move(1),
            KeyCode::Up | KeyCode::Char('k') => self.hi_move(-1),
            KeyCode::PageDown => self.hi_move(10),
            KeyCode::PageUp => self.hi_move(-10),
            KeyCode::Char('v') => {
                self.hi_filter = (self.hi_filter + 1) % FILTERS.len() as u8;
                self.flash = Some(format!("Showing: {}", FILTERS[self.hi_filter as usize]));
            }
            KeyCode::Char('r') => {
                let (list, _) = self.hi_list();
                let i = self.hi_index(&list);
                if let Some(h) = list.into_iter().nth(i) {
                    self.hi_rerun(vec![h]);
                }
            }
            KeyCode::Char('R') => {
                let (list, _) = self.hi_list();
                if list.is_empty() {
                    self.flash = Some("Nothing shown to rerun".into());
                } else {
                    self.hi_rerun(list);
                }
            }
            _ => {}
        }
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &App) {
    let (list, total) = app.hi_list();
    if total == 0 {
        let p = Paragraph::new(vec![
            Line::from("No results saved yet."),
            Line::from(Span::styled(format!("Every run, from here or `peermatrix run`, adds its results to {}.", app.store.path), dim())),
        ])
        .block(Block::default().borders(Borders::ALL).title(" History "));
        f.render_widget(p, area);
        return;
    }
    let (runs, first) = app.hist_runs();
    let flaky = app.histories().iter().filter(|h| h.status == Status::Flaky).count();
    let title = format!(
        " {} of {total} tests · {runs} runs since {} · showing: {} (v) · {flaky} flaky ",
        list.len(),
        first.map(when).unwrap_or_default(),
        FILTERS[app.hi_filter as usize]
    );
    let list_h = (list.len().clamp(1, 10) + 2) as u16;
    let rows = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(list_h), Constraint::Min(6), Constraint::Length(1)]).split(area);
    if list.is_empty() {
        let p = Paragraph::new(Line::from(vec![Span::styled(" Nothing here.", Style::default().fg(Color::Green)), Span::styled(" v shows the other tests", dim())]));
        f.render_widget(p.block(Block::default().borders(Borders::ALL).title(title)), rows[0]);
        return;
    }
    let sel = app.hi_index(&list);
    let items: Vec<ListItem> = list
        .iter()
        .map(|h| {
            let word = match h.rate() {
                Some(r) if h.status == Status::Flaky => format!("flaky {r}"),
                _ => h.status.word().to_string(),
            };
            // oldest to newest, the newest at the right
            let trail: String = h.runs.iter().take(12).rev().map(|r| glyph(&r.verdict)).collect();
            ListItem::new(Line::from(vec![
                Span::styled(format!("{word:<12}"), status_style(h.status)),
                Span::raw(format!(" {:<46} ", h.name)),
                Span::raw(format!("{trail:>12} ")),
                Span::styled(format!("{:>7}  {}", h.run_words(), note(h)), dim()),
            ]))
        })
        .collect();
    let mut st = ListState::default();
    st.select(Some(sel));
    f.render_stateful_widget(List::new(items).block(Block::default().borders(Borders::ALL).title(title)).highlight_style(Style::default().add_modifier(Modifier::REVERSED)), rows[0], &mut st);

    // the selected test, run by run
    let h = &list[sel];
    let mut lines = vec![Line::from(vec![Span::styled(format!("{}: ", h.status.word()), status_style(h.status).add_modifier(Modifier::BOLD)), Span::raw(summary(h))])];
    lines.push(Line::from(Span::styled(format!("{:<13}{:<12}{:<17}{:<22}{:>8}  {:<10}{:<10}", "when (UTC)", "verdict", "phase", "attempts", "time", "dialer", "listener"), dim())));
    // inner height minus the summary and header lines; keep one for "... N older runs"
    let fit = rows[1].height.saturating_sub(4) as usize;
    let room = if h.runs.len() > fit { fit.saturating_sub(1) } else { fit };
    for (i, r) in h.runs.iter().enumerate().take(room) {
        let older = h.runs.get(i + 1);
        let d_changed = older.is_some_and(|o| o.dialer_fp.is_some() && r.dialer_fp.is_some() && o.dialer_fp != r.dialer_fp);
        let l_changed = older.is_some_and(|o| o.listener_fp.is_some() && r.listener_fp.is_some() && o.listener_fp != r.listener_fp);
        let tries = r.attempts.iter().map(|a| a.outcome.as_str()).collect::<Vec<_>>().join(", ");
        let secs = r.attempts.last().map(|a| format!("{:.1} s", a.total_ms / 1000.0)).unwrap_or_default();
        let fp_style = |c: bool| if c { Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD) } else { Style::default() };
        let mut spans = vec![
            Span::styled(format!("{:<13}", when(r.finished_unix)), dim()),
            Span::styled(format!("{:<12}", r.verdict), verdict_style(&r.verdict)),
            Span::raw(format!("{:<17}{:<22}{secs:>8}  ", r.failed_phase.clone().unwrap_or_default(), tries)),
            Span::styled(format!("{:<10}", fp(&r.dialer_fp)), fp_style(d_changed)),
            Span::styled(format!("{:<10}", fp(&r.listener_fp)), fp_style(l_changed)),
        ];
        if d_changed || l_changed {
            spans.push(Span::styled("← image changed", Style::default().fg(Color::Yellow)));
        }
        lines.push(Line::from(spans));
    }
    if h.runs.len() > room {
        lines.push(Line::from(Span::styled(format!("... {} older runs", h.runs.len() - room), dim())));
    }
    let t = h.test.as_ref();
    let pair = t.map(|t| format!(" {} · {}, newest first ", t.name, h.run_words())).unwrap_or_else(|| format!(" {} ", h.name));
    f.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title(pair)), rows[1]);
    let hint = format!(" r reruns this test · R reruns the {} shown · v shows: {}", list.len(), FILTERS[((app.hi_filter + 1) % FILTERS.len() as u8) as usize]);
    f.render_widget(Paragraph::new(Line::from(Span::styled(hint, Style::default().fg(Color::Cyan)))), rows[2]);
}
