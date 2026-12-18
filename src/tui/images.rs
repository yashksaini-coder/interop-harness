//! 3 Images: each implementation's image, its fingerprint, where it is (here, registry, needs
//! a build) and its size. Get, build and remove with progress, from the same core calls a run uses.
use super::{dim, dur, gb, App};
use peermatrix::run::events::Event as Ev;
use peermatrix::images::inventory::Local;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Gauge, Paragraph, Row, Table, TableState};
use ratatui::Frame;

impl App {
    /// Apply one event from an image job. Returns true when the job is over.
    pub(super) fn feed_images(&mut self, ev: Ev) -> bool {
        let Some(j) = self.img_job.as_mut() else { return true };
        match ev {
            Ev::ImageStarted { id, .. } => {
                if let Some(c) = j.current.take() {
                    j.outer.push(c);
                }
                j.current = Some((id, std::time::Instant::now()));
            }
            Ev::ImageReady { image } => {
                if j.ids.contains(&image.id) {
                    j.done += 1;
                }
                // A base image finishing hands progress back to the image that waits on it.
                if j.current.as_ref().map(|(id, _)| id == &image.id).unwrap_or(false) {
                    j.current = j.outer.pop();
                }
                j.results.insert(image.id.clone(), image);
            }
            Ev::Log { message, .. } => j.message = Some(message),
            Ev::ImagesDone { wall_s, counts } => {
                j.finished = Some(std::time::Duration::from_secs_f64(wall_s));
                j.current = None;
                j.message = Some(format!("Done in {}: {}", dur(wall_s), counts.iter().map(|(k, n)| format!("{n} {}", super::outcome_words(k))).collect::<Vec<_>>().join(", ")));
                return true;
            }
            Ev::Failed { message } => {
                j.finished = j.started.map(|s| s.elapsed());
                j.current = None;
                j.message = Some(format!("Stopped: {message}"));
                return true;
            }
            _ => {}
        }
        false
    }

    fn sel_or_cursor(&self) -> Vec<String> {
        if self.img_sel.is_empty() {
            self.inv.get(self.img_cursor).map(|s| vec![s.id.clone()]).unwrap_or_default()
        } else {
            self.inv.iter().filter(|s| self.img_sel.contains(&s.id)).map(|s| s.id.clone()).collect()
        }
    }

    pub(super) fn key_images(&mut self, code: KeyCode) {
        let n = self.inv.len();
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.img_cursor = (self.img_cursor + 1).min(n.saturating_sub(1)),
            KeyCode::Up | KeyCode::Char('k') => self.img_cursor = self.img_cursor.saturating_sub(1),
            KeyCode::PageDown => self.img_cursor = (self.img_cursor + 10).min(n.saturating_sub(1)),
            KeyCode::PageUp => self.img_cursor = self.img_cursor.saturating_sub(10),
            KeyCode::Home => self.img_cursor = 0,
            KeyCode::End => self.img_cursor = n.saturating_sub(1),
            KeyCode::Char(' ') => {
                if let Some(s) = self.inv.get(self.img_cursor) {
                    let id = s.id.clone();
                    if !self.img_sel.remove(&id) {
                        self.img_sel.insert(id);
                    }
                }
                self.img_cursor = (self.img_cursor + 1).min(n.saturating_sub(1));
            }
            KeyCode::Char('s') => {
                self.img_sel = self.needed().into_iter().collect();
                if self.img_sel.is_empty() {
                    self.flash = Some("The current pick needs no images: pick implementations on screen 2".into());
                }
            }
            KeyCode::Char('m') => self.img_sel = self.inv.iter().filter(|s| s.local != Local::Current).map(|s| s.id.clone()).collect(),
            KeyCode::Char('n') => self.img_sel.clear(),
            KeyCode::Char('p') => {
                let ids = self.sel_or_cursor();
                self.start_images(ids, false)
            }
            KeyCode::Char('b') => {
                let ids = self.sel_or_cursor();
                self.start_images(ids, true)
            }
            KeyCode::Char('x') => {
                let ids = self.sel_or_cursor();
                self.start_remove(ids)
            }
            KeyCode::Char('c') => {
                let ids = if self.img_sel.is_empty() { self.inv.iter().map(|s| s.id.clone()).collect() } else { self.sel_or_cursor() };
                self.start_registry_check(ids)
            }
            KeyCode::Char('r') => {
                self.rescan();
                self.flash = Some("Looking at local images again".into());
            }
            _ => {}
        }
    }
}

fn where_cell(app: &App, s: &peermatrix::images::inventory::ImageState) -> (String, Style) {
    if let Some(j) = &app.img_job {
        if j.current.as_ref().map(|(id, _)| id == &s.id).unwrap_or(false) && j.finished.is_none() {
            let secs = j.current.as_ref().map(|(_, t)| t.elapsed().as_secs_f64()).unwrap_or(0.0);
            return (format!("{} {}", j.label.to_lowercase(), dur(secs)), Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD));
        }
        if let Some(r) = j.results.get(&s.id) {
            if matches!(r.outcome.as_str(), "failed" | "missing") {
                return (r.outcome.clone(), Style::default().fg(Color::Red));
            }
        } else if j.finished.is_none() && j.ids.contains(&s.id) {
            return ("queued".into(), Style::default().fg(Color::Cyan));
        }
    }
    match s.local {
        Local::Current => ("here".into(), Style::default().fg(Color::Green)),
        Local::Stale => ("here, out of date".into(), Style::default().fg(Color::Yellow)),
        Local::Missing => ("not here".into(), dim()),
    }
}

fn source_cell(app: &App, s: &peermatrix::images::inventory::ImageState) -> (String, Style) {
    if let Some(r) = app.img_job.as_ref().and_then(|j| j.results.get(&s.id)) {
        let how = super::outcome_words(&r.outcome);
        return (format!("{how} in {}", dur(r.seconds)), dim());
    }
    match (s.local, s.in_registry, app.opts.registry.is_some()) {
        (Local::Current, _, _) => (String::new(), dim()),
        (_, Some(true), _) => ("pull".into(), Style::default().fg(Color::Cyan)),
        (_, Some(false), _) => ("build (not in registry)".into(), Style::default().fg(Color::Yellow)),
        (_, None, true) => ("pull or build".into(), dim()),
        (_, None, false) => ("build".into(), Style::default().fg(Color::Yellow)),
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &App) {
    let busy = app.img_job.as_ref().map(|j| j.finished.is_none()).unwrap_or(false);
    let rows = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(2), Constraint::Length(if app.img_job.is_some() { 3 } else { 0 }), Constraint::Min(6)]).split(area);
    let here: Vec<_> = app.inv.iter().filter(|s| s.local != Local::Missing).collect();
    let size: f64 = here.iter().filter_map(|s| s.size_mb).fold(0.0, |a, b| a + b);
    let ready = app.inv.iter().filter(|s| s.local == Local::Current).count();
    let disk = app.doctor.as_ref().and_then(|d| d.disk_free_gb).map(|g| format!(", {g:.1} GB free")).unwrap_or_default();
    let reg = match &app.opts.registry {
        Some(r) => format!("registry {r}"),
        None => "no registry: missing images are built".into(),
    };
    let head = Line::from(vec![
        Span::styled(format!(" {ready}/{} ready ", app.inv.len()), Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)),
        Span::raw(format!("  {} on disk{disk}  ·  {reg}  ·  {} selected", gb(size), app.img_sel.len())),
        Span::styled(if app.checking > 0 { format!("  ·  looking up {} in the registry...", app.checking) } else { String::new() }, dim()),
    ]);
    f.render_widget(Paragraph::new(head).block(Block::default().borders(Borders::TOP)), rows[0]);

    if let Some(j) = &app.img_job {
        let total = j.ids.len().max(1);
        let secs = j.finished.map(|d| d.as_secs_f64()).or(j.started.map(|s| s.elapsed().as_secs_f64())).unwrap_or(0.0);
        let label = match (&j.current, &j.message, busy) {
            (Some((id, t)), _, true) => format!("{} {id} ({})  ·  {}/{} done  ·  {}", j.label, dur(t.elapsed().as_secs_f64()), j.done, j.ids.len(), dur(secs)),
            (_, Some(m), false) => m.clone(),
            _ => format!("{} {}/{}  ·  {}", j.label, j.done, j.ids.len(), dur(secs)),
        };
        let ratio = if busy { (j.done as f64 / total as f64).min(1.0) } else { 1.0 };
        let color = if j.message.as_deref().map(|m| m.starts_with("Stopped")).unwrap_or(false) { Color::Red } else { Color::Cyan };
        f.render_widget(Gauge::default().block(Block::default().borders(Borders::ALL)).gauge_style(Style::default().fg(color)).ratio(ratio).label(label), rows[1]);
    }

    let table_rows: Vec<Row> = app
        .inv
        .iter()
        .map(|s| {
            let mark = if app.img_sel.contains(&s.id) { "[x]" } else { "[ ]" };
            let (w, ws) = where_cell(app, s);
            let (src, ss) = source_cell(app, s);
            let mut kind = vec![];
            if s.legacy {
                kind.push("legacy");
            }
            if s.browser {
                kind.push("browser");
            }
            Row::new(vec![
                ratatui::text::Text::raw(format!("{mark} {}", s.id)),
                ratatui::text::Text::styled(kind.join(" "), Style::default().fg(Color::Magenta)),
                ratatui::text::Text::styled(s.fingerprint.chars().take(12).collect::<String>(), dim()),
                ratatui::text::Text::styled(w, ws),
                ratatui::text::Text::styled(src, ss),
                ratatui::text::Text::raw(s.size_mb.filter(|_| s.local != Local::Missing).map(gb).unwrap_or_default()),
            ])
        })
        .collect();
    let widths = [Constraint::Length(32), Constraint::Length(15), Constraint::Length(13), Constraint::Length(20), Constraint::Length(24), Constraint::Length(9)];
    let header = Row::new(vec!["Implementation", "Kind", "Fingerprint", "Here", "To get it", "Size"]).style(Style::default().add_modifier(Modifier::BOLD));
    let table = Table::new(table_rows, widths).header(header).block(Block::default().borders(Borders::ALL).title(" Images ")).row_highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    let mut st = TableState::default();
    st.select(Some(app.img_cursor));
    f.render_stateful_widget(table, rows[2], &mut st);
}
