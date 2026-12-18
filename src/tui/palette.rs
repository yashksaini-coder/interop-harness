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
    /// Typed or moved since opening. Until then Enter does nothing, so `:` Enter can't start
    /// a run by accident (this screen's first action is often a run).
    pub touched: bool,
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
        return b.keys.split(" / ").zip(labels).filter_map(|(k, l)| key_of(k).map(|k| (label(s, &k, l), k))).collect();
    }
    key_of(b.keys).map(|k| vec![(label(s, &k, b.what), k)]).unwrap_or_default()
}

/// Some keys act on the row or cell under that screen's cursor, which the palette doesn't show,
/// or read oddly without the screen in view. Their palette labels say what they act on.
const LABELS: &[(Screen, char, &str)] = &[
    (Screen::Impls, ' ', "select or unselect the highlighted row"),
    (Screen::Impls, 'a', "select all in the focused list"),
    (Screen::Impls, 'n', "select none in the focused list"),
    (Screen::Impls, 'h', "pick only implementations whose images are here"),
    (Screen::Impls, 'l', "pick the latest of each family"),
    (Screen::Images, ' ', "select or unselect the highlighted image"),
    (Screen::Images, 'p', "get the selected images"),
    (Screen::Images, 'b', "build the selected images from source"),
    (Screen::Images, 'x', "remove the selected images from this machine"),
    (Screen::Matrix, ' ', "mark the highlighted cell"),
    (Screen::Matrix, '\n', "run the marked cells, or the highlighted one"),
    (Screen::Matrix, 'r', "run the highlighted cell's row"),
    (Screen::Matrix, 'c', "run the highlighted cell's column"),
    (Screen::Matrix, 'a', "show all implementations or only the pick"),
    (Screen::Run, '\n', "details and logs of the highlighted test"),
    (Screen::Run, 'F', "follow the newest test"),
    (Screen::Failures, 'r', "rerun the selected test"),
    (Screen::Failures, 'c', "copy the selected test's repro command"),
    (Screen::Failures, 'm', "mark the selected test expected to fail (twice)"),
    (Screen::Failures, 'v', "show next: needs a look / did not pass / all"),
    (Screen::History, 'r', "rerun the highlighted test"),
    (Screen::History, 'v', "show next: needs a look / flaky / changed / every test"),
];

fn label(s: Screen, k: &KeyCode, what: &str) -> String {
    let c = match k {
        KeyCode::Char(c) => *c,
        KeyCode::Enter => '\n',
        _ => '\0',
    };
    LABELS.iter().find(|x| x.0 == s && x.1 == c).map_or(what, |x| x.2).to_string()
}

/// Images keys that act on the selection, or on the highlighted image when nothing is
/// selected. From the palette, where the highlighted image isn't in view, they need a selection.
const NEEDS_SELECTION: &[char] = &['p', 'b', 'x'];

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
        for (i, (name, s, _)) in keymap::SCREENS.iter().enumerate() {
            for b in keymap::for_screen(*s) {
                for (what, k) in actions(*s, b) {
                    // another screen's key only works there, so say which screen first
                    let h = if *s == self.screen { hint(&k) } else { format!("{} {}", i + 1, hint(&k)) };
                    let c = Cmd { label: format!("{name}: {what}"), hint: h, action: Action::Key(*s, k) };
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
        // on the live run q stops the run; Quit from here stops it and quits
        let q = if self.screen == Screen::Run { "Ctrl-C" } else { "q" };
        v.push(Cmd { label: "Quit".into(), hint: q.into(), action: Action::Quit });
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
            KeyCode::Down => {
                p.cursor = (p.cursor + 1).min(n.saturating_sub(1));
                p.touched = true;
            }
            KeyCode::Up => {
                p.cursor = p.cursor.saturating_sub(1);
                p.touched = true;
            }
            KeyCode::PageDown => {
                p.cursor = (p.cursor + 10).min(n.saturating_sub(1));
                p.touched = true;
            }
            KeyCode::PageUp => {
                p.cursor = p.cursor.saturating_sub(10);
                p.touched = true;
            }
            KeyCode::Backspace => {
                p.text.pop();
                p.cursor = 0;
            }
            KeyCode::Char(c) => {
                p.text.push(c);
                p.cursor = 0;
                p.touched = true;
            }
            KeyCode::Enter if !p.touched => {}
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
                let away = s != self.screen;
                if away {
                    if let Some(d) = digit(s) {
                        self.key(d, none);
                    }
                    if self.screen != s {
                        // the screen can't be shown yet (Live run before any run); the go key said why
                        return true;
                    }
                }
                if away && s == Screen::Images && self.img_sel.is_empty() && matches!(k, KeyCode::Char(c) if NEEDS_SELECTION.contains(&c)) {
                    self.flash = Some("Select images here first (Space), then do it again".into());
                    return true;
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
    // 2 border rows, the input, a blank, a blank and the keys line around the list
    let rows = (f.area().height.saturating_sub(4) as usize).saturating_sub(4).clamp(1, 12);
    let top = p.cursor.saturating_sub(rows - 1);
    let mut lines = vec![Line::from(vec![Span::styled(": ", Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD)), Span::raw(p.text.clone()), Span::styled("█", Style::default().fg(Color::Cyan))])];
    lines.push(Line::from(""));
    let width = 76usize;
    if ms.is_empty() {
        lines.push(Line::from(Span::styled(" Nothing matches. Backspace to widen, Esc to close.", dim())));
    }
    for (i, c) in ms.iter().enumerate().skip(top).take(rows) {
        let room = width.saturating_sub(10);
        let label: String = c.label.chars().take(room).collect();
        let pad = room.saturating_sub(label.chars().count());
        let st = if i == p.cursor { Style::default().add_modifier(Modifier::REVERSED) } else { Style::default() };
        lines.push(Line::from(vec![Span::styled(format!(" {label}{} ", " ".repeat(pad)), st), Span::styled(format!("{:>7}", c.hint), dim())]));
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
