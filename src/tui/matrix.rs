//! 4 Matrix: a dialer × listener grid for one transport. Each cell sums up the tests of that
//! pair (one per secure channel and muxer) from the result store: the newest verdict of each.
//! Rows are dialers, columns listeners, both numbered in images.yaml order.
use super::{dim, verdict_style, App};
use peermatrix::selection::model::TestCase;
use peermatrix::results::store::StoredResult;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::Frame;
use std::collections::HashMap;

/// What one cell shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cell {
    /// The pair has no common transport here
    None,
    /// Only known-failing tests, and those are skipped (f)
    Skipped,
    /// Tests exist, none has a result yet
    NotRun,
    Pass,
    /// Every result so far passed, but some tests here have no result yet
    Partial,
    /// A flaky pass or an unexpected pass, nothing worse
    Flaky,
    /// Known failure or unsupported, nothing worse
    Expected,
    Fail,
}

impl Cell {
    pub fn glyph(self) -> &'static str {
        match self {
            Cell::None => " ",
            Cell::Skipped => "k",
            Cell::NotRun => "·",
            Cell::Pass => "✓",
            Cell::Partial => "◐",
            Cell::Flaky => "~",
            Cell::Expected => "-",
            Cell::Fail => "✗",
        }
    }
    fn style(self) -> Style {
        match self {
            Cell::Pass | Cell::Partial => verdict_style("pass"),
            Cell::Flaky => verdict_style("flaky"),
            Cell::Fail => verdict_style("fail"),
            _ => dim(),
        }
    }
}

fn rank(v: &str) -> Cell {
    match v {
        "pass" => Cell::Pass,
        "flaky" | "xpass" => Cell::Flaky,
        "known-fail" | "unsupported" => Cell::Expected,
        _ => Cell::Fail,
    }
}

fn worse(a: Cell, b: Cell) -> Cell {
    let order = |c: Cell| match c {
        Cell::Fail => 4,
        Cell::Flaky => 3,
        Cell::Expected => 2,
        Cell::Pass => 1,
        _ => 0,
    };
    if order(b) > order(a) {
        b
    } else {
        a
    }
}

/// "12-16 17:09" (UTC)
fn when(unix: f64) -> String {
    let s = peermatrix::results::report::iso(unix);
    s.get(5..16).map(|x| x.replace('T', " ")).unwrap_or(s)
}

impl App {
    pub fn mx_transport(&self) -> Option<&String> {
        self.items[1].get(self.mx_t)
    }

    /// The implementations on both axes: the pick from screen 2, or every one (a).
    pub fn mx_ids(&self) -> Vec<String> {
        self.items[0].iter().filter(|id| self.mx_all || self.on[0].contains(*id)).cloned().collect()
    }

    /// Tests of one cell: this pair, this transport, the secure channels and muxers picked on
    /// screen 2, without known-failing tests while those are skipped. Also returns how many
    /// known-failing tests were left out.
    pub fn cell_tests(&self, d: &str, l: &str) -> (Vec<TestCase>, usize) {
        let Some(t) = self.mx_transport() else { return (vec![], 0) };
        let (s, m) = (&self.on[2], &self.on[3]);
        let mut skipped = 0;
        let v = self
            .universe
            .iter()
            .filter(|x| x.dialer == d && x.listener == l && &x.transport == t)
            .filter(|x| x.secure.as_ref().map(|v| s.contains(v)).unwrap_or(true) && x.muxer.as_ref().map(|v| m.contains(v)).unwrap_or(true))
            .filter(|x| {
                let skip = self.skip_failing && peermatrix::selection::filter::matches(&x.name, &self.failing);
                skipped += skip as usize;
                !skip
            })
            .cloned()
            .collect();
        (v, skipped)
    }

    /// The cell's summary and whether any result in it ran on images that have changed since.
    pub fn cell(&self, latest: &HashMap<String, &StoredResult>, d: &str, l: &str) -> (Cell, bool) {
        let (tests, skipped) = self.cell_tests(d, l);
        if tests.is_empty() {
            return (if skipped > 0 { Cell::Skipped } else { Cell::None }, false);
        }
        let mut c = Cell::NotRun;
        let mut stale = false;
        let mut missing = false;
        for t in &tests {
            if let Some(r) = latest.get(&t.name) {
                c = if c == Cell::NotRun { rank(&r.verdict) } else { worse(c, rank(&r.verdict)) };
                stale |= !r.current(&self.suite.fps);
            } else {
                missing = true;
            }
        }
        // A ✓ would claim the whole pair works; say instead that part of it is untested.
        if c == Cell::Pass && missing {
            c = Cell::Partial;
        }
        (c, stale)
    }

    fn mx_cell_ids(&self) -> Option<(String, String)> {
        let ids = self.mx_ids();
        Some((ids.get(self.mx_r)?.clone(), ids.get(self.mx_c)?.clone()))
    }

    fn mx_run(&mut self, cells: Vec<(String, String)>) {
        let tests: Vec<TestCase> = cells.iter().flat_map(|(d, l)| self.cell_tests(d, l).0).collect();
        if tests.is_empty() {
            self.flash = Some("No tests there for this transport".into());
            return;
        }
        self.mx_marked.clear();
        self.start_run(tests);
    }

    pub(super) fn key_matrix(&mut self, code: KeyCode) {
        let n = self.mx_ids().len();
        let nt = self.items[1].len().max(1);
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.mx_r = (self.mx_r + 1).min(n.saturating_sub(1)),
            KeyCode::Up | KeyCode::Char('k') => self.mx_r = self.mx_r.saturating_sub(1),
            KeyCode::Right | KeyCode::Char('l') => self.mx_c = (self.mx_c + 1).min(n.saturating_sub(1)),
            KeyCode::Left | KeyCode::Char('h') => self.mx_c = self.mx_c.saturating_sub(1),
            KeyCode::Home => (self.mx_r, self.mx_c) = (0, 0),
            KeyCode::Char('t') | KeyCode::Tab => self.mx_t = (self.mx_t + 1) % nt,
            KeyCode::Char('T') | KeyCode::BackTab => self.mx_t = (self.mx_t + nt - 1) % nt,
            KeyCode::Char('a') => {
                // keep the cursor on the same pair if it is still on the grid
                let here = self.mx_cell_ids();
                self.mx_all = !self.mx_all;
                let ids = self.mx_ids();
                let pos = |id: &String| ids.iter().position(|x| x == id).unwrap_or(0);
                (self.mx_r, self.mx_c) = here.map(|(d, l)| (pos(&d), pos(&l))).unwrap_or((0, 0));
            }
            KeyCode::Char('f') => {
                self.skip_failing = !self.skip_failing;
                self.recount();
            }
            KeyCode::Char(' ') => {
                if let Some(c) = self.mx_cell_ids() {
                    if !self.mx_marked.remove(&c) {
                        self.mx_marked.insert(c);
                    }
                }
            }
            KeyCode::Char('n') => self.mx_marked.clear(),
            KeyCode::Enter => {
                let cells = if self.mx_marked.is_empty() { self.mx_cell_ids().into_iter().collect() } else { self.mx_marked.iter().cloned().collect() };
                self.mx_run(cells);
            }
            KeyCode::Char('r') => {
                let ids = self.mx_ids();
                if let Some(d) = ids.get(self.mx_r) {
                    let cells = ids.iter().map(|l| (d.clone(), l.clone())).collect();
                    self.mx_run(cells);
                }
            }
            KeyCode::Char('c') => {
                let ids = self.mx_ids();
                if let Some(l) = ids.get(self.mx_c) {
                    let cells = ids.iter().map(|d| (d.clone(), l.clone())).collect();
                    self.mx_run(cells);
                }
            }
            _ => {}
        }
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &App) {
    let latest = app.store.latest_by_name();
    let ids = app.mx_ids();
    let tname = app.mx_transport().cloned().unwrap_or_default();
    let rows = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(5)]).split(area);

    // counts over the whole grid for the header
    let mut counts: [usize; 8] = [0; 8];
    let mut stale_n = 0;
    let grid: Vec<Vec<(Cell, bool)>> = ids
        .iter()
        .map(|d| {
            ids.iter()
                .map(|l| {
                    let c = app.cell(&latest, d, l);
                    counts[c.0 as usize] += 1;
                    stale_n += c.1 as usize;
                    c
                })
                .collect()
        })
        .collect();
    let tcount: Vec<Span> = app.items[1]
        .iter()
        .enumerate()
        .flat_map(|(i, t)| {
            let st = if i == app.mx_t { Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD | Modifier::REVERSED) } else { dim() };
            [Span::styled(format!(" {t} "), st), Span::raw(" ")]
        })
        .collect();
    let mut head = vec![Line::from([vec![Span::raw(" Transport (t): ")], tcount].concat())];
    let mut summary = vec![Span::raw(format!(
        " {} x {} implementations ({})   ",
        ids.len(),
        ids.len(),
        if app.mx_all { "all; a for the pick" } else { "the pick; a for all" }
    ))];
    for (c, label) in [(Cell::Pass, "pass"), (Cell::Partial, "partly run"), (Cell::Flaky, "flaky"), (Cell::Fail, "fail"), (Cell::Expected, "expected to fail"), (Cell::NotRun, "not run"), (Cell::Skipped, "known failing, skipped")] {
        let n = counts[c as usize];
        if n > 0 {
            summary.push(Span::styled(format!("{} {n} {label}   ", c.glyph()), c.style()));
        }
    }
    if stale_n > 0 {
        summary.push(Span::styled(format!("{stale_n} on older images"), dim().add_modifier(Modifier::ITALIC)));
    }
    head.push(Line::from(summary));
    f.render_widget(Paragraph::new(head), rows[0]);

    let cols = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Min(30), Constraint::Length(54)]).split(rows[1]);
    draw_grid(f, cols[0], app, &ids, &grid, &tname);
    draw_cell(f, cols[1], app, &ids, &latest, &tname);
}

fn draw_grid(f: &mut Frame, area: Rect, app: &App, ids: &[String], grid: &[Vec<(Cell, bool)>], tname: &str) {
    let block = Block::default().borders(Borders::ALL).title(format!(" Dialer ↓  listener →  over {tname} "));
    let inner = block.inner(area);
    f.render_widget(block, area);
    if ids.is_empty() {
        f.render_widget(Paragraph::new("Nothing picked: pick implementations on screen 2, or press a for all of them").wrap(Wrap { trim: true }), inner);
        return;
    }
    let label_w = ids.iter().map(|s| s.len()).max().unwrap_or(4) + 4;
    let vis_c = ((inner.width as usize).saturating_sub(label_w) / 3).max(1);
    let vis_r = (inner.height as usize).saturating_sub(1).max(1);
    let off_c = app.mx_c.saturating_sub(vis_c - 1).min(app.mx_c);
    let off_r = app.mx_r.saturating_sub(vis_r - 1).min(app.mx_r);
    let mut lines = vec![];
    let mut hdr = vec![Span::raw(" ".repeat(label_w))];
    for c in off_c..(off_c + vis_c).min(ids.len()) {
        let st = if c == app.mx_c { Style::default().add_modifier(Modifier::REVERSED) } else { dim() };
        hdr.push(Span::styled(format!("{:>2} ", c + 1), st));
    }
    lines.push(Line::from(hdr));
    for r in off_r..(off_r + vis_r).min(ids.len()) {
        let st = if r == app.mx_r { Style::default().add_modifier(Modifier::REVERSED) } else { Style::default() };
        let mut spans = vec![Span::styled(format!("{:>2} {:<w$} ", r + 1, ids[r], w = label_w - 4), st)];
        for c in off_c..(off_c + vis_c).min(ids.len()) {
            let (cell, stale) = grid[r][c];
            let marked = app.mx_marked.contains(&(ids[r].clone(), ids[c].clone()));
            let mut s = cell.style();
            if stale {
                s = s.add_modifier(Modifier::DIM | Modifier::ITALIC);
            }
            if r == app.mx_r && c == app.mx_c {
                s = s.add_modifier(Modifier::REVERSED);
            }
            let (l, rr) = if marked { ("[", "]") } else { (" ", " ") };
            spans.push(Span::styled(format!("{l}{}{rr}", cell.glyph()), s));
        }
        lines.push(Line::from(spans));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_cell(f: &mut Frame, area: Rect, app: &App, ids: &[String], latest: &HashMap<String, &StoredResult>, tname: &str) {
    let mut lines: Vec<Line> = vec![];
    let (Some(d), Some(l)) = (ids.get(app.mx_r), ids.get(app.mx_c)) else {
        f.render_widget(Paragraph::new("").block(Block::default().borders(Borders::ALL).title(" Cell ")), area);
        return;
    };
    lines.push(Line::from(Span::styled(format!("{d} dials {l}"), Style::default().add_modifier(Modifier::BOLD))));
    let (tests, skipped) = app.cell_tests(d, l);
    if tests.is_empty() {
        lines.push(Line::from(if skipped > 0 {
            format!("{skipped} known-failing test(s) over {tname}, skipped. f shows them.")
        } else {
            format!("No test over {tname}: the two don't share it, or the listener only dials it.")
        }));
    } else {
        lines.push(Line::from(Span::styled(format!("{} test(s) over {tname}. Newest verdict, then up to 5 runs, newest first. Times UTC.", tests.len()), dim())));
        lines.push(Line::from(""));
        for t in &tests {
            let parts = [t.secure.clone(), t.muxer.clone()].into_iter().flatten().collect::<Vec<_>>().join(", ");
            let parts = if parts.is_empty() { tname.to_string() } else { parts };
            let hist = app.store.history(&t.name);
            match latest.get(&t.name) {
                Some(r) => {
                    let secs = r.attempts.last().map(|a| format!("{:.1} s", a.total_ms / 1000.0)).unwrap_or_default();
                    let trail: String = hist.iter().take(5).map(|h| rank(&h.verdict).glyph()).collect();
                    let mut spans = vec![Span::raw(format!("{parts:<16}")), Span::styled(format!("{:<11}", r.verdict), verdict_style(&r.verdict)), Span::styled(format!("{secs:<7} {:<6}", trail), dim())];
                    spans.push(Span::styled(when(r.finished_unix), dim()));
                    lines.push(Line::from(spans));
                    if let Some(p) = &r.failed_phase {
                        lines.push(Line::from(Span::styled(format!("{:16}failed in {p}", ""), verdict_style("fail"))));
                    }
                    if !r.current(&app.suite.fps) {
                        lines.push(Line::from(Span::styled(format!("{:16}ran on older images", ""), dim().add_modifier(Modifier::ITALIC))));
                    }
                }
                None => lines.push(Line::from(vec![Span::raw(format!("{parts:<16}")), Span::styled("not run yet", dim())])),
            }
        }
        if skipped > 0 {
            lines.push(Line::from(Span::styled(format!("{skipped} known-failing test(s) skipped (f)"), dim())));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        if app.mx_marked.is_empty() { "Enter runs this cell, r its row, c its column".to_string() } else { format!("Enter runs the {} marked cells", app.mx_marked.len()) },
        Style::default().fg(Color::Cyan),
    )));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title(" Cell ")), area);
}
