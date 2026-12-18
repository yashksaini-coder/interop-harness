//! 6 Failures: every test of the current run (or, before one, the last run in --out) that
//! needs a look, one at a time: the test's parameters, each attempt's exit codes, phase and
//! timing, the Redis key it used, and the dialer and listener logs side by side.
//! Actions: rerun it, copy a command that reruns it from a shell, mark it as expected to fail
//! (a known-fail rule in the expectations file, which later runs read).
use super::{verdict_style, App, Screen};
use peermatrix::selection::expectations::{self, Expect};
use peermatrix::selection::model::TestCase;
use peermatrix::run::runner::{Attempt, TestResult};
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;

/// What the list shows: needs a look (fail, timeout, infra, flaky, xpass), everything that
/// did not pass, or every test.
pub const FILTERS: [&str; 3] = ["needs a look", "did not pass", "every test"];

fn rank(v: &str) -> u8 {
    match v {
        "fail" => 0,
        "timeout" => 1,
        "infra" => 2,
        "flaky" => 3,
        "xpass" => 4,
        "known-fail" => 5,
        "unsupported" => 6,
        "not-run" => 7,
        _ => 8,
    }
}

fn shown(v: &str, filter: u8) -> bool {
    match filter {
        0 => rank(v) <= 4,
        1 => rank(v) <= 7,
        _ => true,
    }
}

fn short_id(id: &str) -> String {
    let id = id.strip_prefix("sha256:").unwrap_or(id);
    id.chars().take(12).collect()
}

fn ms(x: Option<f64>) -> String {
    x.map(|x| if x >= 1000.0 { format!("{:.1} s", x / 1000.0) } else { format!("{x:.0} ms") }).unwrap_or_else(|| "-".into())
}

fn exit(x: Option<i64>) -> String {
    x.map(|c| c.to_string()).unwrap_or_else(|| "-".into())
}

/// The last `n` lines of a log file, or why there is none.
fn read_log(path: &str, n: usize) -> Vec<String> {
    if path.is_empty() {
        return vec!["(no log: the test did not start a container)".into()];
    }
    // Lossy: one bad byte in a container's output must not hide the whole log.
    match std::fs::read(path) {
        Ok(b) => {
            let s = String::from_utf8_lossy(&b);
            let v: Vec<String> = s.lines().map(String::from).collect();
            v[v.len().saturating_sub(n)..].to_vec()
        }
        Err(_) => vec![format!("(no log file at {path})")],
    }
}

/// Base64 for the terminal's clipboard escape (OSC 52); no crate for 20 lines.
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

impl App {
    /// The tests the screen draws from: this session's run, else the last run in --out.
    pub fn fl_source(&self) -> (&'static str, Vec<&TestResult>) {
        if !self.results.is_empty() {
            ("this run", self.results.values().collect())
        } else {
            ("the last run", self.last_results.iter().collect())
        }
    }

    /// The list, worst first: fail, timeout, infra, flaky, xpass, then the expected ones.
    pub fn fl_list(&self) -> Vec<&TestResult> {
        let mut v: Vec<&TestResult> = self.fl_source().1.into_iter().filter(|r| shown(&r.verdict, self.fl_filter)).collect();
        v.sort_by(|a, b| (rank(&a.verdict), &a.planned.test.name).cmp(&(rank(&b.verdict), &b.planned.test.name)));
        v
    }

    pub fn fl_index(&self, list: &[&TestResult]) -> usize {
        self.fl_name.as_ref().and_then(|n| list.iter().position(|r| &r.planned.test.name == n)).unwrap_or(0)
    }

    pub fn fl_selected(&self) -> Option<&TestResult> {
        let l = self.fl_list();
        let i = self.fl_index(&l);
        l.get(i).copied()
    }

    fn fl_attempt_of<'a>(&self, r: &'a TestResult) -> Option<(usize, &'a Attempt)> {
        let n = r.attempts.len();
        if n == 0 {
            return None;
        }
        let i = self.fl_attempt.unwrap_or(n - 1).min(n - 1);
        Some((i, &r.attempts[i]))
    }

    /// Open the screen on this test (from the run screen's Enter), widening the list if it
    /// would not show it.
    pub fn open_failure(&mut self, name: &str, verdict: &str) {
        while !shown(verdict, self.fl_filter) {
            self.fl_filter += 1;
        }
        self.fl_name = Some(name.to_string());
        self.fl_attempt = None;
        self.fl_scroll = 0;
        self.go(Screen::Failures);
    }

    /// A shell command that runs just this test again: exact ids, then the test's own name.
    pub fn repro(&self, t: &TestCase) -> String {
        let r = &self.suite.repo;
        let q = |s: &str| if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./{}:".contains(c)) { s.to_string() } else { format!("'{}'", s.replace('\'', "'\\''")) };
        let mut c = format!("peermatrix run --repo {}", q(&r.repo));
        if r.test_dir != "transport" {
            c += &format!(" --test-dir {}", q(&r.test_dir));
        }
        if r.image_template != "transport-implementations-{id}" {
            c += &format!(" --image-template {}", q(&r.image_template));
        }
        let ids = if t.dialer == t.listener { t.dialer.clone() } else { format!("{},{}", t.dialer, t.listener) };
        c += &format!(" --ids {ids} --test-select {} --retries 0 --out runs/repro", q(&t.name));
        // the settings this session runs with, where they differ from the defaults
        let o = &self.opts;
        if o.timeout != 180 {
            c += &format!(" --timeout {}", o.timeout);
        }
        if let Some(reg) = &o.registry {
            c += &format!(" --registry {}", q(reg));
        }
        if o.images != peermatrix::images::build::ImageMode::Auto {
            c += &format!(" --images {}", format!("{:?}", o.images).to_lowercase());
        }
        c
    }

    fn fl_move(&mut self, by: isize) {
        let l = self.fl_list();
        if l.is_empty() {
            return;
        }
        let i = (self.fl_index(&l) as isize + by).clamp(0, l.len() as isize - 1) as usize;
        self.fl_name = Some(l[i].planned.test.name.clone());
        self.fl_attempt = None;
        self.fl_scroll = 0;
    }

    /// m: add a known-fail rule for this test (asks once more first), or take back one that
    /// peermatrix added.
    fn fl_mark(&mut self) {
        let Some(r) = self.fl_selected() else { return };
        let (t, verdict, phase) = (r.planned.test.clone(), r.verdict.clone(), r.failed_phase.clone());
        let path = self.exp_path.clone();
        let existing = self.expectations.lookup(&t).cloned();
        match existing {
            Some(rule) if matches!(rule.expect, Some(Expect::KnownFail) | Some(Expect::Flaky)) => {
                let kind = if rule.expect == Some(Expect::Flaky) { "flaky" } else { "known-fail" };
                let ask = format!("unmark {}", t.name);
                if self.fl_confirm.as_deref() != Some(ask.as_str()) {
                    self.fl_confirm = Some(ask);
                    self.flash = Some(format!("Press m again to take this test's {kind} rule out of {path}; any other key keeps it"));
                    return;
                }
                self.fl_confirm = None;
                match expectations::remove_rule(&path, &rule) {
                    Ok((true, e)) => {
                        self.expectations = e;
                        self.flash = Some(format!("Rule taken out of {path}: a failure counts as a failure again"));
                    }
                    Ok((false, _)) => self.flash = Some(format!("That rule was written by hand in {path}; change it there")),
                    Err(e) => self.flash = Some(format!("Could not change {path}: {e:#}")),
                }
            }
            Some(_) => self.flash = Some(format!("A skip rule in {path} already covers this test")),
            None if !super::run::is_failure(&verdict) && verdict != "flaky" => {
                self.flash = Some(format!("Only a failing test can be marked; this one is {verdict}"));
            }
            None => {
                // A test that failed and then passed gets a flaky rule: a known-fail rule would
                // turn its first-try passes into xpass and keep it on the "needs a look" list.
                let (expect, kind) = if verdict == "flaky" { (Expect::Flaky, "flaky") } else { (Expect::KnownFail, "known-fail") };
                let ask = format!("mark {}", t.name);
                if self.fl_confirm.as_deref() != Some(ask.as_str()) {
                    self.fl_confirm = Some(ask);
                    self.flash = Some(format!("Press m again to add a {kind} rule for this test to {path}; any other key cancels"));
                    return;
                }
                self.fl_confirm = None;
                let day = peermatrix::results::report::iso(peermatrix::results::store::now()).chars().take(10).collect::<String>();
                let why = format!("marked in peermatrix on {day}: {verdict}{}", phase.map(|p| format!(" in {p}")).unwrap_or_default());
                match expectations::append_rule(&path, &expectations::rule_for(&t, expect, &why)) {
                    Ok(e) => {
                        self.expectations = e;
                        self.flash = Some(format!("Added to {path}: runs from this TUI, and `peermatrix run --expectations {path}`, report this test as {kind} (m again takes it out)"));
                    }
                    Err(e) => self.flash = Some(format!("Could not add the rule: {e:#}")),
                }
            }
        }
    }

    pub(super) fn key_failures(&mut self, code: KeyCode) {
        if code != KeyCode::Char('m') {
            self.fl_confirm = None;
        }
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.fl_move(1),
            KeyCode::Up | KeyCode::Char('k') => self.fl_move(-1),
            KeyCode::Tab | KeyCode::Char('a') => {
                if let Some(r) = self.fl_selected() {
                    let n = r.attempts.len().max(1);
                    let cur = self.fl_attempt.unwrap_or(n - 1).min(n - 1);
                    self.fl_attempt = Some((cur + 1) % n);
                    self.fl_scroll = 0;
                }
            }
            KeyCode::PageDown | KeyCode::Char('J') | KeyCode::Char(' ') => self.fl_scroll = self.fl_scroll.saturating_add(10).min(self.fl_scroll_max.get()),
            KeyCode::PageUp | KeyCode::Char('K') => self.fl_scroll = self.fl_scroll.min(self.fl_scroll_max.get()).saturating_sub(10),
            KeyCode::Home | KeyCode::Char('g') => self.fl_scroll = 0,
            KeyCode::End | KeyCode::Char('G') => self.fl_scroll = self.fl_scroll_max.get(),
            KeyCode::Char('v') => {
                self.fl_filter = (self.fl_filter + 1) % FILTERS.len() as u8;
                self.flash = Some(format!("Showing: {}", FILTERS[self.fl_filter as usize]));
            }
            KeyCode::Char('r') => {
                if let Some(t) = self.fl_selected().map(|r| r.planned.test.clone()) {
                    self.start_run(vec![t]);
                }
            }
            KeyCode::Char('R') => {
                let failed: Vec<TestCase> = self.fl_list().into_iter().filter(|r| super::run::is_failure(&r.verdict)).map(|r| r.planned.test.clone()).collect();
                if failed.is_empty() {
                    self.flash = Some("Nothing here failed".into());
                } else {
                    self.start_run(failed);
                }
            }
            KeyCode::Char('c') => {
                if let Some(t) = self.fl_selected().map(|r| r.planned.test.clone()) {
                    let cmd = self.repro(&t);
                    self.clipboard = Some(cmd);
                    self.flash = Some("Repro command copied (where the terminal allows it); it is also under Test".into());
                }
            }
            KeyCode::Char('m') => self.fl_mark(),
            _ => {}
        }
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &App) {
    let list = app.fl_list();
    let (src, all) = app.fl_source();
    if all.is_empty() {
        let p = Paragraph::new(vec![
            Line::from("Nothing has run yet, here or in the last run's folder."),
            Line::from(Span::styled(format!("This screen reads this session's run, or {}/results.json before one.", app.opts.out), super::dim())),
        ])
        .block(Block::default().borders(Borders::ALL).title(" Failures "));
        f.render_widget(p, area);
        return;
    }
    let list_h = (list.len().clamp(1, 6) + 2) as u16;
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(list_h), Constraint::Length(10), Constraint::Min(6), Constraint::Length(1)])
        .split(area);

    // the list
    let failing = all.iter().filter(|r| super::run::is_failure(&r.verdict)).count();
    let title = format!(" {} of {} tests in {src} · showing: {} (v) · {failing} failed ", list.len(), all.len(), FILTERS[app.fl_filter as usize]);
    if list.is_empty() {
        let p = Paragraph::new(Line::from(vec![Span::styled(" Nothing here needs a look.", Style::default().fg(Color::Green)), Span::styled(" v shows the other tests", super::dim())]));
        f.render_widget(p.block(Block::default().borders(Borders::ALL).title(title)), rows[0]);
        return;
    }
    let sel = app.fl_index(&list);
    let items: Vec<ListItem> = list
        .iter()
        .map(|r| {
            let ph = r.failed_phase.as_ref().map(|p| format!("  in {p}")).unwrap_or_default();
            let tries = if r.attempts.len() > 1 { format!("  {} attempts", r.attempts.len()) } else { String::new() };
            ListItem::new(Line::from(vec![Span::styled(format!("{:<11}", r.verdict), verdict_style(&r.verdict)), Span::raw(format!(" {:<60}", r.planned.test.name)), Span::styled(format!("{ph}{tries}"), super::dim())]))
        })
        .collect();
    let mut st = ListState::default();
    st.select(Some(sel));
    f.render_stateful_widget(List::new(items).block(Block::default().borders(Borders::ALL).title(title)).highlight_style(Style::default().add_modifier(Modifier::REVERSED)), rows[0], &mut st);

    let r = list[sel];
    let t = &r.planned.test;
    let cur = app.fl_attempt_of(r);
    let mid = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Percentage(50), Constraint::Percentage(50)]).split(rows[1]);

    // the test
    let key = |k: &str| Span::styled(format!("{k:<10}"), super::dim());
    let mut tl = vec![
        Line::from(vec![
            key("Pair"),
            Span::styled(format!("{} dials {}", t.dialer, t.listener), Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(format!(" over {}{}{}", t.transport, t.secure.as_ref().map(|s| format!(" · {s}")).unwrap_or_default(), t.muxer.as_ref().map(|m| format!(" · {m}")).unwrap_or_default())),
        ]),
        Line::from(vec![
            key("Verdict"),
            Span::styled(r.verdict.clone(), verdict_style(&r.verdict)),
            Span::raw(r.failed_phase.as_ref().map(|p| format!(", failed in {p}")).unwrap_or_default()),
        ]),
        Line::from(vec![
            key("Images"),
            Span::raw(format!("dialer {} · listener {}", r.dialer_image.as_deref().map(short_id).unwrap_or("-".into()), r.listener_image.as_deref().map(short_id).unwrap_or("-".into()))),
            Span::styled(if r.planned.legacy == Some(true) { "  legacy, via redis proxy" } else { "" }, super::dim()),
        ]),
    ];
    let exp = match app.expectations.lookup(t) {
        Some(rule) => Line::from(vec![key("Expected"), Span::styled(format!("{} ({})", match rule.expect { Some(Expect::KnownFail) => "to fail", Some(Expect::Flaky) => "to be flaky", Some(Expect::Skip) => "skipped", None => "-" }, rule.reason.clone().unwrap_or_default()), Style::default().fg(Color::Yellow))]),
        None => Line::from(vec![key("Expected"), Span::styled("to pass (m marks it known-fail)", super::dim())]),
    };
    tl.push(exp);
    tl.push(Line::from(vec![key("Repro"), Span::styled(app.repro(t), Style::default().fg(Color::Cyan))]));
    f.render_widget(Paragraph::new(tl).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title(" Test ")), mid[0]);

    // the attempts
    let mut al = vec![Line::from(Span::styled("  #  outcome      phase           exit d/l  listen   total   hs+rtt", super::dim()))];
    for (i, a) in r.attempts.iter().enumerate() {
        let mark = if cur.map(|c| c.0) == Some(i) { "›" } else { " " };
        al.push(Line::from(vec![
            Span::raw(format!("{mark} {} ", i + 1)),
            Span::styled(format!("{:<12}", a.outcome), verdict_style(&a.outcome)),
            Span::raw(format!(" {:<15} {:>4}/{:<4} {:>7} {:>7} {:>8}", a.failed_phase.clone().unwrap_or("-".into()), exit(a.dialer_exit), exit(a.listener_exit), ms(a.listen_ms), ms(Some(a.total_ms)), ms(a.handshake_plus_one_rtt_ms))),
        ]));
    }
    if let Some((i, a)) = cur {
        if !a.test_key.is_empty() {
            al.push(Line::from(vec![Span::styled(format!("Attempt {} Redis key ", i + 1), super::dim()), Span::raw(format!("{}_listener_multiaddr", a.test_key))]));
        }
        if let Some(n) = a.evidence.as_ref().or(a.note.as_ref()) {
            al.push(Line::from(vec![Span::styled(format!("Attempt {} ", i + 1), super::dim()), Span::styled(n.clone(), Style::default().fg(Color::Yellow))]));
        }
    }
    let at = if r.attempts.len() > 1 { " Attempts (Tab: next) " } else { " Attempts " };
    f.render_widget(Paragraph::new(al).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::ALL).title(at)), mid[1]);

    // logs side by side
    let logs = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Percentage(50), Constraint::Percentage(50)]).split(rows[2]);
    let inner_h = rows[2].height.saturating_sub(2) as usize;
    let mut longest = 0u16;
    for (k, (who, path)) in [("Dialer", cur.map(|c| c.1.dialer_log.clone())), ("Listener", cur.map(|c| c.1.listener_log.clone()))].into_iter().enumerate() {
        let path = path.unwrap_or_default();
        let lines = read_log(&path, 2000);
        let max = lines.len().saturating_sub(inner_h).min(u16::MAX as usize) as u16;
        longest = longest.max(max);
        let scroll = app.fl_scroll.min(max);
        let title = format!(" {who} log{} · lines {}-{} of {} ", cur.map(|c| format!(", attempt {}", c.0 + 1)).unwrap_or_default(), scroll as usize + 1, (scroll as usize + inner_h).min(lines.len()), lines.len());
        let body: Vec<Line> = lines.iter().map(|l| if l.starts_with("--- ") { Line::from(Span::styled(l.clone(), super::dim())) } else { Line::from(l.clone()) }).collect();
        f.render_widget(Paragraph::new(body).scroll((scroll, 0)).block(Block::default().borders(Borders::ALL).title(title)), logs[k]);
    }
    app.fl_scroll_max.set(longest);
    let help = if app.running_job { " A run is going: r and R wait for it to end" } else { " r reruns this test · R reruns every failed one · c copies the repro command · m marks it expected to fail" };
    f.render_widget(Paragraph::new(Span::styled(help, super::dim())), rows[3]);
}
