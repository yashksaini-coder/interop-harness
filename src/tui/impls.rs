//! 2 Implementations: families and their versions with badges, transport / secure channel /
//! muxer filters, and the live test count with a time estimate.
use super::{sh_quote, dim, dur, App, Screen};
use peermatrix::images::inventory::Local;
use peermatrix::selection::model::{self, ImagesFile};
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::Frame;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Panel {
    Impls,
    Transports,
    Secure,
    Muxers,
}

const PANELS: [Panel; 4] = [Panel::Impls, Panel::Transports, Panel::Secure, Panel::Muxers];

fn idx(p: Panel) -> usize {
    PANELS.iter().position(|x| *x == p).unwrap()
}

/// A line of the implementations list: a family header or one implementation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Family(String),
    Impl(String),
}

/// Measured during development: 189 tests in 248.5 s on 4 workers = 5.3 s per test per worker.
/// Used until this machine has a run of its own.
pub const DEFAULT_SECS_PER_TEST: f64 = 5.3;

/// Families in images.yaml order, each followed by its implementations.
pub fn rows(im: &ImagesFile) -> Vec<Row> {
    let mut fams: Vec<(String, Vec<String>)> = vec![];
    for i in &im.implementations {
        let fam = model::family_version_variant(&i.id).0;
        match fams.iter_mut().find(|(f, _)| *f == fam) {
            Some((_, v)) => v.push(i.id.clone()),
            None => fams.push((fam, vec![i.id.clone()])),
        }
    }
    fams.into_iter().flat_map(|(f, ids)| std::iter::once(Row::Family(f)).chain(ids.into_iter().map(Row::Impl))).collect()
}

impl App {
    fn family_ids(&self, fam: &str) -> Vec<String> {
        self.items[0].iter().filter(|id| model::family_version_variant(id).0 == fam).cloned().collect()
    }

    fn len(&self, k: usize) -> usize {
        if k == 0 {
            self.rows.len()
        } else {
            self.items[k].len()
        }
    }

    /// Tests for the current choice: exact ids (no substring surprises), then the failing alias.
    pub fn recount(&mut self) {
        let [i, t, s, m] = &self.on;
        self.tests = self
            .universe
            .iter()
            .filter(|x| i.contains(&x.dialer) && i.contains(&x.listener) && t.contains(&x.transport))
            .filter(|x| x.secure.as_ref().map(|v| s.contains(v)).unwrap_or(true) && x.muxer.as_ref().map(|v| m.contains(v)).unwrap_or(true))
            .filter(|x| !self.skip_failing || !peermatrix::selection::filter::matches(&x.name, &self.failing))
            .cloned()
            .collect();
    }

    pub fn needed(&self) -> Vec<String> {
        peermatrix::run::suite::needed(self.tests.iter())
    }

    /// Seconds per test per worker: from this machine's last run if there is one.
    pub fn secs_per_test(&self) -> (f64, bool) {
        match self.last.as_ref().and_then(|l| l.secs_per_test()) {
            Some(s) => (s, true),
            None => (DEFAULT_SECS_PER_TEST, false),
        }
    }

    /// Wall-clock estimate for running the current pick, images already in place.
    pub fn estimate_secs(&self) -> f64 {
        self.tests.len() as f64 * self.secs_per_test().0 / self.budget.workers.max(1) as f64
    }

    /// The same selection as a command line, for CI or a colleague.
    pub fn command_line(&self) -> String {
        let mut c = format!("peermatrix run --ids {}", self.on[0].iter().map(|i| sh_quote(i)).collect::<Vec<_>>().join(","));
        // Filters match by substring (`ws` also matches `wss`), so add an ignore for any
        // unpicked value a pick would drag in; the line then selects exactly what is on screen.
        let dims = [("transport", 1), ("secure", 2), ("muxer", 3)];
        for (dim, k) in dims {
            if self.on[k].len() < self.items[k].len() {
                let picked: Vec<String> = self.on[k].iter().cloned().collect();
                let (sel, ign) = peermatrix::selection::filter::exact(&self.items[k], &picked).unwrap_or((picked, vec![]));
                if !sel.is_empty() {
                    c += &format!(" --{dim}-select {}", sh_quote(&sel.join("|")));
                }
                if !ign.is_empty() {
                    c += &format!(" --{dim}-ignore {}", sh_quote(&ign.join("|")));
                }
            }
        }
        if self.skip_failing {
            c += " --test-ignore '~failing'";
        }
        c
    }

    fn toggle(&mut self) {
        let k = idx(self.panel);
        if k == 0 {
            match self.rows.get(self.cursor[0]).cloned() {
                Some(Row::Family(f)) => {
                    let ids = self.family_ids(&f);
                    if ids.iter().all(|i| self.on[0].contains(i)) {
                        for i in ids {
                            self.on[0].remove(&i);
                        }
                    } else {
                        self.on[0].extend(ids);
                    }
                }
                Some(Row::Impl(v)) => {
                    let was_on = self.on[0].remove(&v);
                    if !was_on {
                        self.on[0].insert(v);
                    }
                }
                None => {}
            }
        } else if let Some(v) = self.items[k].get(self.cursor[k]).cloned() {
            if !self.on[k].remove(&v) {
                self.on[k].insert(v);
            }
        }
        self.recount();
    }

    pub(super) fn key_impls(&mut self, code: KeyCode) {
        let k = idx(self.panel);
        let n = self.len(k);
        match code {
            KeyCode::Tab | KeyCode::Right => self.panel = PANELS[(k + 1) % 4],
            KeyCode::BackTab | KeyCode::Left => self.panel = PANELS[(k + 3) % 4],
            KeyCode::Down | KeyCode::Char('j') => self.cursor[k] = (self.cursor[k] + 1).min(n.saturating_sub(1)),
            KeyCode::Up | KeyCode::Char('k') => self.cursor[k] = self.cursor[k].saturating_sub(1),
            KeyCode::PageDown => self.cursor[k] = (self.cursor[k] + 10).min(n.saturating_sub(1)),
            KeyCode::PageUp => self.cursor[k] = self.cursor[k].saturating_sub(10),
            KeyCode::Home => self.cursor[k] = 0,
            KeyCode::End => self.cursor[k] = n.saturating_sub(1),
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
                self.on[0] = self.ready();
                if self.on[0].is_empty() {
                    self.flash = Some("No images are ready here yet: i gets the ones a pick needs, or use screen 3".into());
                }
                self.recount()
            }
            KeyCode::Char('f') => {
                self.skip_failing = !self.skip_failing;
                self.recount()
            }
            KeyCode::Char('s') => self.start_save(),
            KeyCode::Char('p') => self.open_presets(),
            KeyCode::Char('i') => {
                let ready = self.ready();
                let missing: Vec<String> = self.needed().into_iter().filter(|i| !ready.contains(i)).collect();
                if missing.is_empty() {
                    self.flash = Some("Every image this pick needs is already here".into());
                } else {
                    self.img_sel = missing.iter().cloned().collect();
                    self.start_images(missing, false);
                    if self.img_busy {
                        self.go(Screen::Images);
                    }
                }
            }
            KeyCode::Enter | KeyCode::Char('r') => {
                let t = self.tests.clone();
                self.start_run(t)
            }
            _ => {}
        }
    }
}

fn badge(text: &str, color: Color) -> Span<'static> {
    Span::styled(format!(" {text}"), Style::default().fg(color))
}

fn impls_list(f: &mut Frame, area: Rect, app: &App) {
    let focused = app.panel == Panel::Impls;
    let im = &app.suite.images;
    let items: Vec<ListItem> = app
        .rows
        .iter()
        .map(|r| match r {
            Row::Family(fam) => {
                let ids = app.family_ids(fam);
                let on = ids.iter().filter(|i| app.on[0].contains(*i)).count();
                let mark = if on == 0 { "[ ]" } else if on == ids.len() { "[x]" } else { "[-]" };
                ListItem::new(Line::from(vec![Span::styled(format!("{mark} {fam}"), Style::default().add_modifier(Modifier::BOLD)), Span::styled(format!("  {on}/{} versions", ids.len()), dim())]))
            }
            Row::Impl(id) => {
                let mark = if app.on[0].contains(id) { "[x]" } else { "[ ]" };
                let mut spans = vec![Span::raw(format!("    {mark} {id:<26}"))];
                if let Some(i) = im.implementations.iter().find(|i| &i.id == id) {
                    if i.legacy {
                        spans.push(badge("legacy", Color::Magenta));
                    }
                    if i.source_type() == "browser" {
                        spans.push(badge("browser", Color::Blue));
                    }
                }
                spans.push(match app.state(id) {
                    Some(s) if s.local == Local::Current => badge("ready", Color::Green),
                    Some(s) if s.local == Local::Stale => badge("out of date", Color::Yellow),
                    Some(s) if s.in_registry == Some(true) => badge("in registry", Color::Cyan),
                    _ => badge("not here", Color::DarkGray),
                });
                ListItem::new(Line::from(spans))
            }
        })
        .collect();
    let border = if focused { Style::default().fg(Color::Cyan) } else { Style::default() };
    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).border_style(border).title(format!(" Implementations ({}/{}) ", app.on[0].len(), app.items[0].len())))
        .highlight_style(if focused { Style::default().add_modifier(Modifier::REVERSED) } else { Style::default() });
    let mut st = ListState::default();
    st.select(Some(app.cursor[0]));
    f.render_stateful_widget(list, area, &mut st);
}

fn filter_list(f: &mut Frame, area: Rect, app: &App, p: Panel, title: &str) {
    let k = idx(p);
    let focused = app.panel == p;
    let items: Vec<ListItem> = app.items[k].iter().map(|v| ListItem::new(format!("{} {v}", if app.on[k].contains(v) { "[x]" } else { "[ ]" }))).collect();
    let border = if focused { Style::default().fg(Color::Cyan) } else { Style::default() };
    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).border_style(border).title(format!(" {title} ({}/{}) ", app.on[k].len(), app.items[k].len())))
        .highlight_style(if focused { Style::default().add_modifier(Modifier::REVERSED) } else { Style::default() });
    let mut st = ListState::default();
    st.select(Some(app.cursor[k]));
    f.render_stateful_widget(list, area, &mut st);
}

pub fn draw(f: &mut Frame, area: Rect, app: &App) {
    let rows = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(4), Constraint::Min(8), Constraint::Length(3)]).split(area);
    let needed = app.needed();
    let ready: BTreeSet<String> = app.ready();
    let missing = needed.iter().filter(|i| !ready.contains(*i)).count();
    let (spt, measured) = app.secs_per_test();
    let est = if app.tests.is_empty() { String::from("nothing to run") } else { format!("about {} on {} workers", dur(app.estimate_secs()), app.budget.workers) };
    let head = vec![
        Line::from(vec![
            Span::styled(format!(" {} tests ", app.tests.len()), Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)),
            Span::raw(format!("  {est}")),
            Span::styled(format!("  ({spt:.1} s per test per worker, {})", if measured { "from your last run" } else { "default estimate" }), dim()),
            match app.current_preset() {
                Some(n) => Span::styled(format!("   preset {n}"), Style::default().fg(Color::Cyan)),
                None => Span::styled("   s saves as a preset".to_string(), dim()),
            },
        ]),
        Line::from(vec![
            Span::raw(format!(" {} images needed, ", needed.len())),
            if missing == 0 { Span::styled("all ready here".to_string(), Style::default().fg(Color::Green)) } else { Span::styled(format!("{missing} to get first (i)"), Style::default().fg(Color::Yellow)) },
            Span::styled(if app.skip_failing { "   known-failing skipped (f)" } else { "   known-failing included (f)" }, Style::default().fg(Color::Yellow)),
        ]),
    ];
    f.render_widget(Paragraph::new(head).block(Block::default().borders(Borders::TOP)), rows[0]);
    let cols = Layout::default().direction(Direction::Horizontal).constraints([Constraint::Percentage(58), Constraint::Percentage(42)]).split(rows[1]);
    impls_list(f, cols[0], app);
    let right = Layout::default().direction(Direction::Vertical).constraints([Constraint::Percentage(40), Constraint::Percentage(30), Constraint::Percentage(30)]).split(cols[1]);
    filter_list(f, right[0], app, Panel::Transports, "Transports");
    filter_list(f, right[1], app, Panel::Secure, "Secure channels");
    filter_list(f, right[2], app, Panel::Muxers, "Muxers");
    f.render_widget(Paragraph::new(Line::from(Span::styled(match app.current_preset() {
        Some(n) => format!("Same run from a shell: peermatrix run --preset {n}"),
        None => format!("Same run from a shell: {}", app.command_line()),
    }, dim()))).wrap(Wrap { trim: false }).block(Block::default().borders(Borders::TOP)), rows[2]);
}
