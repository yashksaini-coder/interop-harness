//! TUI: pick implementations and transports, see the test count live, run, watch verdicts
//! arrive, and open any test's dialer/listener logs. Same pipeline as `peermatrix run`.
use peermatrix_core::build::ImageResult;
use peermatrix_core::model::{self, TestCase};
use peermatrix_core::resources::{self, Budget};
use peermatrix_core::events::Event as Ev;
use peermatrix_core::runner::{self, TestResult};
use peermatrix_core::suite::{RunOpts, Suite};
use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Gauge, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    Impls,
    Transports,
    Secure,
    Muxers,
}

const PANELS: [Panel; 4] = [Panel::Impls, Panel::Transports, Panel::Secure, Panel::Muxers];

#[derive(PartialEq, Eq, Debug)]
pub enum Screen {
    Select,
    Run,
    Log,
}

pub struct App {
    pub suite: Arc<Suite>,
    pub opts: RunOpts,
    pub budget: Budget,
    pub screen: Screen,
    pub panel: Panel,
    pub cursor: [usize; 4],
    pub items: [Vec<String>; 4],
    pub on: [BTreeSet<String>; 4],
    pub local: BTreeSet<String>,
    pub skip_failing: bool,
    failing: Vec<String>,
    pub tests: Vec<TestCase>,
    // run state
    rx: Option<Receiver<Ev>>,
    cancel: Arc<AtomicBool>,
    pub phase: String,
    pub images: Vec<ImageResult>,
    pub results: BTreeMap<usize, TestResult>,
    pub running: BTreeSet<usize>,
    pub run_tests: Vec<TestCase>,
    pub run_cursor: usize,
    pub follow: bool,
    pub started: Option<Instant>,
    pub finished: Option<Duration>,
    pub done_msg: Option<String>,
    /// Latest machine load from the event stream: CPU %, used MB, total MB
    pub load: Option<(f64, u64, u64)>,
    // log view
    pub log_text: String,
    pub log_title: String,
    pub log_scroll: u16,
    pub log_which: usize,
}

fn idx(p: Panel) -> usize {
    PANELS.iter().position(|x| *x == p).unwrap()
}

impl App {
    pub fn new(suite: Suite, opts: RunOpts) -> App {
        let im = &suite.images;
        let ids = im.ids();
        let local: BTreeSet<String> = runner::image_ids(&suite.repo.image_template, &ids).into_keys().collect();
        let failing = peermatrix_core::filter::expand("~failing", &im.alias_map(), &ids).unwrap_or_default();
        // start from the latest version of each family that is not legacy, plus their transports
        let anchors: BTreeSet<String> = model::default_anchors(im).into_iter().collect();
        let items = [ids.clone(), im.all_transports(), im.all_secure(), im.all_muxers()];
        let on = [anchors, items[1].iter().cloned().collect(), items[2].iter().cloned().collect(), items[3].iter().cloned().collect()];
        let budget = resources::budget(opts.workers);
        let mut a = App {
            suite: Arc::new(suite),
            opts,
            budget,
            screen: Screen::Select,
            panel: Panel::Impls,
            cursor: [0; 4],
            items,
            on,
            local,
            skip_failing: true,
            failing,
            tests: vec![],
            rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            phase: String::new(),
            images: vec![],
            results: BTreeMap::new(),
            running: BTreeSet::new(),
            run_tests: vec![],
            run_cursor: 0,
            follow: true,
            started: None,
            finished: None,
            done_msg: None,
            load: None,
            log_text: String::new(),
            log_title: String::new(),
            log_scroll: 0,
            log_which: 0,
        };
        a.recount();
        a
    }

    /// Tests for the current choice: exact ids (no substring surprises), then the failing alias.
    pub fn recount(&mut self) {
        let [i, t, s, m] = &self.on;
        self.tests = model::enumerate(&self.suite.images)
            .into_iter()
            .filter(|x| i.contains(&x.dialer) && i.contains(&x.listener) && t.contains(&x.transport))
            .filter(|x| x.secure.as_ref().map(|v| s.contains(v)).unwrap_or(true) && x.muxer.as_ref().map(|v| m.contains(v)).unwrap_or(true))
            .filter(|x| !self.skip_failing || !peermatrix_core::filter::matches(&x.name, &self.failing))
            .collect();
    }

    pub fn needed(&self) -> Vec<String> {
        peermatrix_core::suite::needed(self.tests.iter())
    }

    /// The same selection as a command line, for CI or a colleague.
    pub fn command_line(&self) -> String {
        let mut c = format!("peermatrix run --ids {}", self.on[0].iter().cloned().collect::<Vec<_>>().join(","));
        let dims = [("--transport-select", 1), ("--secure-select", 2), ("--muxer-select", 3)];
        for (flag, k) in dims {
            if self.on[k].len() < self.items[k].len() {
                c += &format!(" {flag} '{}'", self.on[k].iter().cloned().collect::<Vec<_>>().join("|"));
            }
        }
        if self.skip_failing {
            c += " --test-ignore '~failing'";
        }
        c
    }

    fn toggle(&mut self) {
        let k = idx(self.panel);
        if let Some(v) = self.items[k].get(self.cursor[k]).cloned() {
            if !self.on[k].remove(&v) {
                self.on[k].insert(v);
            }
        }
        self.recount();
    }

    fn start(&mut self) {
        if self.tests.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.images.clear();
        self.results.clear();
        self.running.clear();
        self.run_tests = self.tests.clone();
        self.run_cursor = 0;
        self.follow = true;
        self.started = Some(Instant::now());
        self.finished = None;
        self.done_msg = None;
        self.phase = "Getting images".into();
        self.screen = Screen::Run;
        let suite = self.suite.clone();
        let opts = self.opts.clone();
        let budget = self.budget.clone();
        let cancel = self.cancel.clone();
        let tests = self.run_tests.clone();
        std::thread::spawn(move || {
            let sel = model::Selection { selected: tests, ignored: vec![], impls: vec![], transports: vec![], secure: vec![], muxers: vec![] };
            let plan = suite.plan(&sel, None);
            let tx = std::sync::Mutex::new(tx);
            // The same pipeline and events as `peermatrix run`; the TUI only draws them.
            suite.session(&opts, &plan, &budget, &|e: Ev| {
                let _ = tx.lock().unwrap().send(e);
            }, &cancel);
        });
    }

    /// Apply one event from the core stream to the run screen's state.
    pub fn feed(&mut self, ev: Ev) -> bool {
        match ev {
            Ev::SessionStarted { .. } => self.phase = "Getting images".into(),
            Ev::Log { message, .. } => self.phase = message,
            Ev::ImageReady { image } => {
                self.phase = format!("Getting images: {} {}", image.id, image.outcome);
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
                self.phase = if cancelled { format!("Stopped. Results so far in {}", self.opts.out) } else { format!("Finished. Results in {}", self.opts.out) };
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

    pub fn pump(&mut self) {
        let Some(rx) = self.rx.take() else { return };
        let mut done = false;
        while let Ok(e) = rx.try_recv() {
            done |= self.feed(e);
        }
        if done {
            self.local = runner::image_ids(&self.suite.repo.image_template, &self.suite.images.ids()).into_keys().collect();
        } else {
            self.rx = Some(rx);
        }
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

    /// Returns false to quit.
    pub fn key(&mut self, code: KeyCode, mods: KeyModifiers) -> bool {
        if code == KeyCode::Char('c') && mods.contains(KeyModifiers::CONTROL) {
            self.cancel.store(true, Ordering::Relaxed);
            return false;
        }
        match self.screen {
            Screen::Select => {
                let k = idx(self.panel);
                let n = self.items[k].len();
                match code {
                    KeyCode::Char('q') | KeyCode::Esc => return false,
                    KeyCode::Tab | KeyCode::Right => self.panel = PANELS[(k + 1) % 4],
                    KeyCode::BackTab | KeyCode::Left => self.panel = PANELS[(k + 3) % 4],
                    KeyCode::Down | KeyCode::Char('j') => self.cursor[k] = (self.cursor[k] + 1).min(n.saturating_sub(1)),
                    KeyCode::Up | KeyCode::Char('k') => self.cursor[k] = self.cursor[k].saturating_sub(1),
                    KeyCode::PageDown => self.cursor[k] = (self.cursor[k] + 10).min(n.saturating_sub(1)),
                    KeyCode::PageUp => self.cursor[k] = self.cursor[k].saturating_sub(10),
                    KeyCode::Char(' ') => self.toggle(),
                    KeyCode::Char('a') => {
                        self.on[k] = self.items[k].iter().cloned().collect();
                        self.recount()
                    }
                    KeyCode::Char('n') => {
                        self.on[k].clear();
                        self.recount()
                    }
                    KeyCode::Char('l') => {
                        self.on[0] = model::default_anchors(&self.suite.images).into_iter().collect();
                        self.recount()
                    }
                    KeyCode::Char('h') => {
                        self.on[0] = self.local.clone();
                        self.recount()
                    }
                    KeyCode::Char('f') => {
                        self.skip_failing = !self.skip_failing;
                        self.recount()
                    }
                    KeyCode::Enter | KeyCode::Char('r') => self.start(),
                    KeyCode::Char('v') if !self.results.is_empty() => self.screen = Screen::Run,
                    _ => {}
                }
            }
            Screen::Run => {
                let n = self.run_tests.len();
                match code {
                    KeyCode::Char('q') | KeyCode::Esc => {
                        if self.rx.is_some() {
                            self.cancel.store(true, Ordering::Relaxed);
                            self.phase = "Stopping after the tests already running...".into();
                        } else {
                            self.screen = Screen::Select;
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
                        if let Some((&i, _)) = self.results.range(self.run_cursor + 1..).find(|(_, r)| bad(r)).or_else(|| self.results.iter().find(|(_, r)| bad(r))) {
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
            Screen::Log => match code {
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
            },
        }
        true
    }
}

fn verdict_style(v: &str) -> Style {
    match v {
        "pass" => Style::default().fg(Color::Green),
        "flaky" | "xpass" => Style::default().fg(Color::Yellow),
        "known-fail" | "unsupported" => Style::default().fg(Color::DarkGray),
        _ => Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
    }
}

fn panel_list(f: &mut Frame, area: Rect, app: &App, p: Panel, title: &str) {
    let k = idx(p);
    let focused = app.panel == p;
    let im = &app.suite.images;
    let items: Vec<ListItem> = app.items[k]
        .iter()
        .map(|v| {
            let mark = if app.on[k].contains(v) { "[x] " } else { "[ ] " };
            let mut spans = vec![Span::raw(mark), Span::raw(v.clone())];
            if p == Panel::Impls {
                if let Some(i) = im.implementations.iter().find(|i| &i.id == v) {
                    let img = if app.local.contains(v) { Span::styled("  local", Style::default().fg(Color::Green)) } else { Span::styled("  pull/build", Style::default().fg(Color::DarkGray)) };
                    spans.push(Span::styled(format!("  {}", i.source_type()), Style::default().fg(Color::Blue)));
                    spans.push(img);
                    if i.legacy {
                        spans.push(Span::styled("  legacy", Style::default().fg(Color::Magenta)));
                    }
                }
            }
            ListItem::new(Line::from(spans))
        })
        .collect();
    let border = if focused { Style::default().fg(Color::Cyan) } else { Style::default() };
    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).border_style(border).title(format!("{title} ({}/{})", app.on[k].len(), app.items[k].len())))
        .highlight_style(if focused { Style::default().add_modifier(Modifier::REVERSED) } else { Style::default() });
    let mut st = ListState::default();
    st.select(Some(app.cursor[k]));
    f.render_stateful_widget(list, area, &mut st);
}

pub fn draw(f: &mut Frame, app: &App) {
    match app.screen {
        Screen::Select => draw_select(f, app),
        Screen::Run => draw_run(f, app),
        Screen::Log => {
            let p = Paragraph::new(app.log_text.as_str()).block(Block::default().borders(Borders::ALL).title(app.log_title.as_str())).wrap(Wrap { trim: false }).scroll((app.log_scroll, 0));
            f.render_widget(p, f.area());
        }
    }
}

fn draw_select(f: &mut Frame, app: &App) {
    let rows = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Min(8), Constraint::Length(6)]).split(f.area());
    let needed = app.needed();
    let missing = needed.iter().filter(|i| !app.local.contains(*i)).count();
    let head = Line::from(vec![
        Span::styled(format!(" {} tests ", app.tests.len()), Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)),
        Span::raw(format!("  {} images needed, {} not local", needed.len(), missing)),
        Span::raw(format!("   workers {} ({})", app.budget.workers, app.budget.reason)),
        Span::raw(format!("   images: {:?}{}", app.opts.images, app.opts.registry.as_ref().map(|r| format!(" from {r}")).unwrap_or_else(|| ", no registry".into()))),
        Span::styled(if app.skip_failing { "   known-failing skipped" } else { "   known-failing included" }, Style::default().fg(Color::Yellow)),
    ]);
    f.render_widget(Paragraph::new(head).block(Block::default().borders(Borders::ALL).title(" peermatrix: libp2p interop ")), rows[0]);
    let cols = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Percentage(55), Constraint::Percentage(45)]).split(rows[1]);
    panel_list(f, cols[0], app, Panel::Impls, "Implementations");
    let right = Layout::default().direction(Direction::Vertical).constraints([Constraint::Percentage(40), Constraint::Percentage(30), Constraint::Percentage(30)]).split(cols[1]);
    panel_list(f, right[0], app, Panel::Transports, "Transports");
    panel_list(f, right[1], app, Panel::Secure, "Secure channels");
    panel_list(f, right[2], app, Panel::Muxers, "Muxers");
    let help = vec![
        Line::from("Tab switch list · ↑↓ move · Space toggle · a all · n none · l latest per family · h only local images · f known-failing on/off"),
        Line::from("Enter run · v last results · q quit"),
        Line::from(Span::styled(format!("Same run from a shell: {}", app.command_line()), Style::default().fg(Color::DarkGray))),
    ];
    f.render_widget(Paragraph::new(help).block(Block::default().borders(Borders::ALL)).wrap(Wrap { trim: false }), rows[2]);
}

fn draw_run(f: &mut Frame, app: &App) {
    let rows = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(3), Constraint::Length(3), Constraint::Min(6), Constraint::Length(3)]).split(f.area());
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
            app.load.map(|(c, u, t)| format!(" · CPU {c:.0}% · mem {:.1}/{:.1} GB", u as f64 / 1024.0, t as f64 / 1024.0)).unwrap_or_default()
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
        spans.push(Span::raw(format!("   images: {}", ic.iter().map(|(k, v)| format!("{v} {k}")).collect::<Vec<_>>().join(", "))));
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
                    let lat = a.and_then(|a| a.handshake_plus_one_rtt_ms).map(|x| format!("  hs+rtt {x:.1} ms")).unwrap_or_default();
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
    let list = List::new(items).block(Block::default().borders(Borders::ALL).title(" Tests ")).highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    let mut st = ListState::default();
    st.select(Some(app.run_cursor));
    f.render_stateful_widget(list, rows[2], &mut st);
    let help = if app.rx.is_some() { "↑↓ move · x next failure · Enter logs · F follow · q stop the run" } else { "↑↓ move · x next failure · Enter logs · q back to selection" };
    f.render_widget(Paragraph::new(help).block(Block::default().borders(Borders::ALL)), rows[3]);
}

pub fn run(suite: Suite, opts: RunOpts) -> Result<()> {
    let mut app = App::new(suite, opts);
    let mut term = ratatui::try_init()?;
    let res = (|| -> Result<()> {
        loop {
            app.pump();
            term.draw(|f| draw(f, &app))?;
            if event::poll(Duration::from_millis(150))? {
                if let Event::Key(k) = event::read()? {
                    if k.kind == KeyEventKind::Press && !app.key(k.code, k.modifiers) {
                        break;
                    }
                }
            }
        }
        Ok(())
    })();
    ratatui::restore();
    // a run in flight stops taking new tests; the ones started finish and clean up
    app.cancel.store(true, Ordering::Relaxed);
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn suite() -> Suite {
        let y = r#"
test-aliases:
  - alias: failing
    value: "rust-v0.56 x go-v0.45 (quic-v1)"
implementations:
  - id: go-v0.45
    source: {type: github, repo: libp2p/go-libp2p, commit: abc, dockerfile: Dockerfile}
    transports: [tcp, quic-v1]
    secureChannels: [noise, tls]
    muxers: [yamux]
    legacy: true
  - id: go-v0.52
    source: {type: github, repo: libp2p/go-libp2p, commit: def, dockerfile: Dockerfile}
    transports: [tcp, quic-v1]
    secureChannels: [noise, tls]
    muxers: [yamux]
  - id: rust-v0.56
    source: {type: local, path: images/rust/v0.56}
    transports: [tcp, quic-v1]
    secureChannels: [noise]
    muxers: [yamux, mplex]
"#;
        let images = model::load_images(y).unwrap();
        let fps = images.ids().into_iter().map(|i| (i, "0".repeat(16))).collect();
        Suite { repo: peermatrix_core::suite::RepoArgs { repo: ".".into(), test_dir: "transport".into(), image_template: "t-{id}".into() }, images, fps }
    }

    fn opts() -> RunOpts {
        use clap::Parser;
        #[derive(Parser)]
        struct P {
            #[command(flatten)]
            o: RunOpts,
        }
        P::parse_from(["x"]).o
    }

    #[test]
    fn select_screen_counts_and_renders() {
        let mut app = App::new(suite(), opts());
        // anchors = latest non-legacy per family: go-v0.52, rust-v0.56
        assert_eq!(app.on[0].len(), 2);
        // go-v0.52 x go-v0.52: tcp noise/tls x yamux (2) + quic (1) = 3; rust x rust: tcp noise x 2 muxers + quic = 3;
        // go x rust and rust x go: tcp noise yamux + quic = 2 each -> 10
        assert_eq!(app.tests.len(), 10);
        app.key(KeyCode::Char('a'), KeyModifiers::NONE); // all impls
        let all = app.tests.len();
        app.key(KeyCode::Char('f'), KeyModifiers::NONE); // include known-failing
        assert_eq!(app.tests.len(), all + 1);
        app.key(KeyCode::Tab, KeyModifiers::NONE);
        app.key(KeyCode::Char(' '), KeyModifiers::NONE); // transports: drop the first (quic-v1)
        assert!(app.tests.iter().all(|t| t.transport == "tcp"));
        assert!(app.command_line().contains("--transport-select 'tcp'"));
        let mut term = Terminal::new(TestBackend::new(140, 30)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let text: String = term.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        assert!(text.contains("Implementations (3/3)"));
        assert!(text.contains("legacy"));
    }

    #[test]
    fn run_screen_is_driven_by_core_events() {
        use peermatrix_core::events::TestSummary;
        use peermatrix_core::planner::PlannedTest;
        use peermatrix_core::runner::{judge, Attempt};
        let mut app = App::new(suite(), opts());
        app.run_tests = app.tests.clone();
        app.screen = Screen::Run;
        app.started = Some(Instant::now());
        let img = ImageResult { id: "go-v0.52".into(), fingerprint: "f".into(), outcome: "local-hit".into(), seconds: 0.1, size_mb: None, note: None };
        assert!(!app.feed(Ev::SessionStarted { schema: "s", tests: 10, images: 2, workers: 2, cpus: 2, mem_mb: 8192, budget_reason: "cpus".into(), out_dir: "o".into() }));
        app.feed(Ev::ImageReady { image: img });
        app.feed(Ev::ImagesDone { wall_s: 1.0, counts: BTreeMap::new() });
        app.feed(Ev::TestStarted { index: 0, name: app.run_tests[0].name.clone(), running: 1 });
        assert_eq!(app.running.len(), 1);
        let pt = PlannedTest { test: app.run_tests[0].clone(), expect: None, legacy: None };
        let r = judge(&pt, vec![Attempt { outcome: "pass".into(), total_ms: 900.0, ..Default::default() }], &BTreeMap::new());
        app.feed(Ev::TestFinished { index: 0, done: 1, total: 10, test: TestSummary::of(&r), result: Some(Box::new(r)) });
        app.feed(Ev::Resources { elapsed_s: 2.0, cpu_pct: 37.5, mem_used_mb: 3072, mem_total_mb: 8192, running: 0, done: 1, total: 10 });
        assert!(app.running.is_empty());
        assert_eq!(app.results[&0].verdict, "pass");
        let mut term = Terminal::new(TestBackend::new(140, 30)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let text: String = term.backend().buffer().content().iter().map(|c| c.symbol()).collect();
        assert!(text.contains("1/10 tests"), "{text}");
        assert!(text.contains("CPU 38%"), "{text}");
        assert!(text.contains("1 local-hit"), "{text}");
        let mut c = BTreeMap::new();
        c.insert("pass".to_string(), 1);
        assert!(app.feed(Ev::RunFinished { wall_s: 3.0, counts: c, failed_by_phase: BTreeMap::new(), out_dir: "o".into(), cancelled: false, exit_code: 0 }));
        assert!(app.phase.starts_with("Finished"));
    }
}
