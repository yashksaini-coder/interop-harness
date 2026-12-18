//! `:` command palette: type a few letters to find any action of any screen, a screen or a
//! preset, and Enter to do it. The actions come from the keymap, and doing one presses its key
//! on its screen, so the palette can't do anything the keys don't.
use super::keymap::{self, Binding};
use super::{centered, dim, App, Screen};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use ratatui::Frame;

/// The open palette: what has been typed and which match is highlighted.
#[derive(Default)]
pub struct Palette {
    pub text: String,
    pub cursor: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Press a key on a screen (going there first)
    Key(Screen, KeyCode),
    Go(Screen),
    Preset(String),
    Help,
    Back,
    Quit,
}

#[derive(Clone, Debug)]
pub struct Cmd {
    pub label: String,
    /// The key that does the same, shown on the right
    pub hint: String,
    pub action: Action,
}

fn key_of(token: &str) -> Option<KeyCode> {
    match token {
        "Space" => Some(KeyCode::Char(' ')),
        "Enter" => Some(KeyCode::Enter),
        "Tab" => Some(KeyCode::Tab),
        "Esc" => Some(KeyCode::Esc),
        t if t.chars().count() == 1 => t.chars().next().map(KeyCode::Char),
        _ => None,
    }
}

/// The actions of one binding: one per key. Bindings for moving around (arrows, several keys
/// at once) have none, since typing in the palette is slower than pressing them.
pub fn actions(s: Screen, b: &Binding) -> Vec<(String, KeyCode)> {
    if b.keys.contains(" / ") {
        let Some(labels) = keymap::split(s, b.keys) else { return vec![] };
        return b.keys.split(" / ").zip(labels).filter_map(|(k, l)| Some((l.to_string(), key_of(k)?))).collect();
    }
    key_of(b.keys).map(|k| vec![(b.what.to_string(), k)]).unwrap_or_default()
}

fn hint(k: &KeyCode) -> String {
    match k {
        KeyCode::Char(' ') => "Space".into(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Enter => "Enter".into(),
        KeyCode::Tab => "Tab".into(),
        KeyCode::Esc => "Esc".into(),
        _ => String::new(),
    }
}

impl App {
    /// Everything the palette offers, this screen's actions first.
    pub fn palette_cmds(&self) -> Vec<Cmd> {
        let mut here = vec![];
        let mut other = vec![];
        for (name, s, _) in keymap::SCREENS {
            for b in keymap::for_screen(*s) {
                for (what, k) in actions(*s, b) {
                    let c = Cmd { label: format!("{name}: {what}"), hint: hint(&k), action: Action::Key(*s, k) };
                    if *s == self.screen {
                        here.push(c);
                    } else {
                        other.push(c);
                    }
                }
            }
        }
        let mut v = here;
        for (i, (name, s, what)) in keymap::SCREENS.iter().enumerate() {
            if *s != self.screen {
                v.push(Cmd { label: format!("Go to {name} ({what})"), hint: (i + 1).to_string(), action: Action::Go(*s) });
            }
        }
        for p in &self.presets.all {
            v.push(Cmd { label: format!("Load preset {}", p.name), hint: String::new(), action: Action::Preset(p.name.clone()) });
        }
        v.extend(other);
        v.push(Cmd { label: "Show all keys".into(), hint: "?".into(), action: Action::Help });
        v.push(Cmd { label: "Back to the previous screen".into(), hint: "Esc".into(), action: Action::Back });
        v.push(Cmd { label: "Quit".into(), hint: "q".into(), action: Action::Quit });
        v
    }

    /// The commands whose label has every typed word in it (any case, any order).
    pub fn palette_matches(&self) -> Vec<Cmd> {
        let text = self.palette.as_ref().map(|p| p.text.to_lowercase()).unwrap_or_default();
        let words: Vec<&str> = text.split_whitespace().collect();
        self.palette_cmds().into_iter().filter(|c| {
            let l = c.label.to_lowercase();
            words.iter().all(|w| l.contains(w))
        }).collect()
    }

    pub fn open_palette(&mut self) {
        self.palette = Some(Palette::default());
    }

    /// A key while the palette is open. False means quit.
    pub(super) fn key_palette(&mut self, code: KeyCode) -> bool {
        let n = self.palette_matches().len();
        let Some(p) = self.palette.as_mut() else { return true };
        match code {
            KeyCode::Esc => self.palette = None,
            KeyCode::Down => p.cursor = (p.cursor + 1).min(n.saturating_sub(1)),
            KeyCode::Up => p.cursor = p.cursor.saturating_sub(1),
            KeyCode::PageDown => p.cursor = (p.cursor + 10).min(n.saturating_sub(1)),
            KeyCode::PageUp => p.cursor = p.cursor.saturating_sub(10),
            KeyCode::Backspace => {
                p.text.pop();
                p.cursor = 0;
            }
            KeyCode::Char(c) => {
                p.text.push(c);
                p.cursor = 0;
            }
            KeyCode::Enter => {
                let at = p.cursor;
                let cmd = self.palette_matches().into_iter().nth(at);
                self.palette = None;
                return match cmd {
                    Some(c) => self.do_cmd(c.action),
                    None => {
                        self.flash = Some("Nothing matches that".into());
                        true
                    }
                };
            }
            _ => {}
        }
        true
    }

    fn do_cmd(&mut self, a: Action) -> bool {
        let none = KeyModifiers::NONE;
        let digit = |s: Screen| keymap::SCREENS.iter().position(|x| x.1 == s).map(|i| KeyCode::Char((b'1' + i as u8) as char));
        match a {
            Action::Go(s) => digit(s).map(|k| self.key(k, none)).unwrap_or(true),
            Action::Key(s, k) => {
                if s != self.screen {
                    if let Some(d) = digit(s) {
                        self.key(d, none);
                    }
                    if self.screen != s {
                        // the screen can't be shown yet (Live run before any run); the go key said why
                        return true;
                    }
                }
                self.key(k, none)
            }
            Action::Preset(name) => {
                self.apply_preset(&name);
                true
            }
            Action::Help => self.key(KeyCode::Char('?'), none),
            Action::Back => {
                if self.screen == Screen::Run {
                    // Esc on the live run stops it; "back" from the palette only leaves the screen
                    let s = self.back.pop().unwrap_or(Screen::Home);
                    self.screen = s;
                    true
                } else {
                    self.key(KeyCode::Esc, none)
                }
            }
            Action::Quit => false,
        }
    }
}

pub fn draw(f: &mut Frame, app: &App) {
    let Some(p) = &app.palette else { return };
    let ms = app.palette_matches();
    let rows = 12usize;
    let top = p.cursor.saturating_sub(rows - 1);
    let mut lines = vec![Line::from(vec![Span::styled(": ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)), Span::raw(p.text.clone()), Span::styled("█", Style::default().fg(Color::Cyan))])];
    lines.push(Line::from(""));
    let width = 76usize;
    if ms.is_empty() {
        lines.push(Line::from(Span::styled(" Nothing matches. Backspace to widen, Esc to close.", dim())));
    }
    for (i, c) in ms.iter().enumerate().skip(top).take(rows) {
        let room = width.saturating_sub(c.hint.chars().count() + 6);
        let label: String = c.label.chars().take(room).collect();
        let pad = room.saturating_sub(label.chars().count());
        let st = if i == p.cursor { Style::default().add_modifier(Modifier::REVERSED) } else { Style::default() };
        lines.push(Line::from(vec![Span::styled(format!(" {label}{} ", " ".repeat(pad)), st), Span::styled(format!(" {:>3}", c.hint), dim())]));
    }
    lines.push(Line::from(""));
    let more = if ms.len() > rows { format!("{} of {} · ", (p.cursor + 1).min(ms.len()), ms.len()) } else { String::new() };
    let keys = keymap::PALETTE.iter().map(|b| format!("{} {}", b.keys, b.what)).collect::<Vec<_>>().join(" · ");
    lines.push(Line::from(Span::styled(format!(" {more}{keys}"), dim())));
    let mut area = centered(f.area(), width as u16 + 2, lines.len() as u16 + 2);
    area.y = area.y.min(f.area().y + 2);
    f.render_widget(Clear, area);
    f.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title(" Command palette ")), area);
}
