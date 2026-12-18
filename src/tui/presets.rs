//! Presets in the TUI: `p` opens the list (Home and Implementations), `s` saves the current
//! pick under a name (Implementations). The list and the file are the library's
//! `presets`; this module is the popup, the name prompt and turning a preset into a pick.
use super::{centered, dim, App, Screen};
use peermatrix::selection::presets::{Preset, Presets};
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph};
use ratatui::Frame;
use std::collections::BTreeSet;

/// The open presets list.
#[derive(Default)]
pub struct Picker {
    pub cursor: usize,
    /// A removal waiting for the second x
    pub confirm: Option<String>,
}

pub fn load(path: &str, app_images: &peermatrix::selection::model::ImagesFile) -> (Presets, Option<String>) {
    match Presets::load(path, app_images) {
        Ok(p) => (p, None),
        Err(e) => {
            let why = format!("{e:#}");
            let msg = format!("Presets file not read ({why}); only the built-ins are listed, and saving is off until the file is fixed");
            (Presets::builtins_only(path, app_images, why), Some(msg))
        }
    }
}

impl App {
    /// The current pick as a preset (empty dimensions = everything).
    pub fn pick_as_preset(&self, name: &str) -> Preset {
        let dim = |k: usize| if self.on[k].len() == self.items[k].len() { vec![] } else { self.on[k].iter().cloned().collect() };
        Preset { name: name.into(), description: None, ids: self.on[0].iter().cloned().collect(), transports: dim(1), secure: dim(2), muxers: dim(3), include_failing: !self.skip_failing, builtin: false }
    }

    /// The preset that gives exactly the current pick, if any (built-ins first).
    pub fn current_preset(&self) -> Option<&str> {
        let ids: BTreeSet<String> = self.items[0].iter().cloned().collect();
        let all = |v: &[String], k: usize| -> BTreeSet<String> { if v.is_empty() { self.items[k].iter().cloned().collect() } else { v.iter().filter(|x| self.items[k].contains(x)).cloned().collect() } };
        self.presets.all.iter().find(|p| {
            let pi: BTreeSet<String> = p.ids.iter().filter(|i| ids.contains(*i)).cloned().collect();
            !pi.is_empty() && pi == self.on[0] && all(&p.transports, 1) == self.on[1] && all(&p.secure, 2) == self.on[2] && all(&p.muxers, 3) == self.on[3] && p.include_failing != self.skip_failing
        }).map(|p| p.name.as_str())
    }

    pub fn open_presets(&mut self) {
        let cursor = self.current_preset().and_then(|n| self.presets.all.iter().position(|p| p.name == n)).unwrap_or(0);
        self.picker = Some(Picker { cursor, confirm: None });
    }

    /// Make the preset the current pick and show it on screen 2.
    pub fn apply_preset(&mut self, name: &str) {
        let Some(p) = self.presets.get(name).cloned() else { return };
        let dim = |v: &[String], items: &[String]| -> BTreeSet<String> { if v.is_empty() { items.iter().cloned().collect() } else { v.iter().filter(|x| items.contains(x)).cloned().collect() } };
        self.on[0] = p.ids.iter().filter(|i| self.items[0].contains(i)).cloned().collect();
        self.on[1] = dim(&p.transports, &self.items[1]);
        self.on[2] = dim(&p.secure, &self.items[2]);
        self.on[3] = dim(&p.muxers, &self.items[3]);
        self.skip_failing = !p.include_failing;
        self.recount();
        let gone = p.unknown_ids(&self.suite.images);
        let mut msg = format!("Loaded preset {}: {} tests", p.name, self.tests.len());
        if !gone.is_empty() {
            msg += &format!(" ({} not in images.yaml any more: {})", if gone.len() == 1 { "1 id is" } else { "some ids are" }, gone.join(", "));
        }
        self.flash = Some(msg);
        self.go(Screen::Impls);
    }

    pub fn start_save(&mut self) {
        if self.on[0].is_empty() || self.tests.is_empty() {
            self.flash = Some("Nothing to save: this pick has no tests".into());
        } else {
            self.prompt = Some(String::new());
        }
    }

    /// Keys while the name prompt is open. Everything goes to the prompt.
    pub(super) fn key_prompt(&mut self, code: KeyCode) {
        let Some(name) = self.prompt.as_mut() else { return };
        match code {
            KeyCode::Esc => self.prompt = None,
            KeyCode::Backspace => {
                name.pop();
            }
            KeyCode::Char(c) if (c.is_ascii_alphanumeric() || "-_.".contains(c)) && name.len() < 40 => name.push(c),
            KeyCode::Enter => {
                let name = name.clone();
                let p = self.pick_as_preset(&name);
                let n = self.tests.len();
                match self.presets.save(p) {
                    Ok(replaced) => {
                        self.prompt = None;
                        self.flash = Some(format!("{} preset {name} ({n} tests) in {}. CI: peermatrix run --preset {name}", if replaced { "Replaced" } else { "Saved" }, self.presets.path));
                    }
                    // keep the prompt open so the name can be fixed
                    Err(e) => self.flash = Some(format!("{e:#}")),
                }
            }
            _ => {}
        }
    }

    /// Keys while the presets list is open.
    pub(super) fn key_picker(&mut self, code: KeyCode) {
        let n = self.presets.all.len();
        let Some(pk) = self.picker.as_mut() else { return };
        let confirm = pk.confirm.take();
        match code {
            KeyCode::Esc | KeyCode::Char('p') | KeyCode::Char('q') => self.picker = None,
            KeyCode::Down | KeyCode::Char('j') => pk.cursor = (pk.cursor + 1).min(n.saturating_sub(1)),
            KeyCode::Up | KeyCode::Char('k') => pk.cursor = pk.cursor.saturating_sub(1),
            KeyCode::Enter => {
                let name = self.presets.all.get(pk.cursor).map(|p| p.name.clone());
                self.picker = None;
                if let Some(name) = name {
                    self.apply_preset(&name);
                }
            }
            KeyCode::Char('x') => {
                let Some(p) = self.presets.all.get(pk.cursor) else { return };
                let name = p.name.clone();
                if p.builtin {
                    self.flash = Some(format!("{name} is built-in and can't be removed"));
                } else if confirm.as_deref() == Some(name.as_str()) {
                    match self.presets.remove(&name) {
                        Ok(()) => {
                            self.flash = Some(format!("Removed preset {name}"));
                            if let Some(pk) = self.picker.as_mut() {
                                pk.cursor = pk.cursor.min(self.presets.all.len().saturating_sub(1));
                            }
                        }
                        Err(e) => self.flash = Some(format!("{e:#}")),
                    }
                } else {
                    pk.confirm = Some(name.clone());
                    self.flash = Some(format!("Press x again to remove preset {name}"));
                }
            }
            _ => {}
        }
    }
}

pub fn draw_picker(f: &mut Frame, app: &App) {
    let Some(pk) = &app.picker else { return };
    let current = app.current_preset();
    let items: Vec<ListItem> = app
        .presets
        .all
        .iter()
        .map(|p| {
            let n = p.tests(&app.suite.images).len();
            let mark = if current == Some(p.name.as_str()) { "●" } else { " " };
            let mut spans = vec![
                Span::styled(format!(" {mark} "), Style::default().fg(Color::Green)),
                Span::styled(format!("{:<18}", p.name), Style::default().add_modifier(Modifier::BOLD)),
                Span::raw(format!("{n:>5} tests  ")),
                Span::raw(p.description.clone().unwrap_or_else(|| p.summary())),
            ];
            if p.builtin {
                spans.push(Span::styled("  built in", dim()));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();
    let h = (items.len() as u16 + 6).min(f.area().height.saturating_sub(2));
    let area = centered(f.area(), f.area().width.saturating_sub(4).min(120), h);
    f.render_widget(Clear, area);
    let inner = Rect { x: area.x, y: area.y, width: area.width, height: area.height.saturating_sub(3) };
    let list = List::new(items).block(Block::default().borders(Borders::LEFT | Borders::RIGHT | Borders::TOP).title(" Presets ")).highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    let mut st = ListState::default();
    st.select(Some(pk.cursor));
    f.render_stateful_widget(list, inner, &mut st);
    let foot = Rect { x: area.x, y: area.y + area.height.saturating_sub(3), width: area.width, height: 3 };
    let keys = super::keymap::PICKER.iter().map(|b| format!("{} {}", b.keys, b.what)).collect::<Vec<_>>().join(" · ");
    let text = vec![Line::from(Span::styled(format!(" {keys}"), dim())), Line::from(Span::styled(format!(" ● is the current pick · saved in {}", app.presets.path), dim()))];
    f.render_widget(Paragraph::new(text).block(Block::default().borders(Borders::LEFT | Borders::RIGHT | Borders::BOTTOM)), foot);
}
