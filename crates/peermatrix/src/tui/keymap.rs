//! One keymap for every screen. The footer, the `?` help and the key handlers all read from
//! here, so what the screen says a key does is what it does.
use super::Screen;

pub struct Binding {
    pub keys: &'static str,
    pub what: &'static str,
}

const fn b(keys: &'static str, what: &'static str) -> Binding {
    Binding { keys, what }
}

/// Keys that work on every screen, except while typing a preset name or choosing from the
/// presets list: those take every key until Enter or Esc.
pub const GLOBAL: &[Binding] = &[b("1-7", "go to a screen"), b(":", "command palette: type to find any action"), b("?", "all keys"), b("Esc", "back"), b("q", "quit"), b("Ctrl-C", "quit now")];

pub const HOME: &[Binding] = &[b("Enter", "pick implementations"), b("p", "load a preset"), b("R", "rerun the last run's tests"), b("d", "check this machine again")];

// Most used first: the footer shows as many as fit, `?` shows all.
pub const IMPLS: &[Binding] = &[
    b("Space", "toggle (on a family: all of it)"),
    b("Enter", "run"),
    b("i", "get the images this needs"),
    b("s", "save this pick as a preset"),
    b("p", "load a preset"),
    b("Tab", "next list"),
    b("h", "only images ready here"),
    b("l", "latest of each family"),
    b("a / n", "all / none"),
    b("f", "known-failing tests on/off"),
    b("↑↓ PgUp PgDn", "move"),
];

pub const IMAGES: &[Binding] = &[
    b("Space", "select"),
    b("p", "get selected"),
    b("s", "select what the pick needs"),
    b("m / n", "select all missing / none"),
    b("b", "build selected from source"),
    b("x", "remove selected from this machine"),
    b("c", "look up in the registry"),
    b("r", "rescan"),
    b("↑↓ PgUp PgDn", "move"),
];

pub const MATRIX: &[Binding] = &[
    b("Enter", "run the marked cells, or this one"),
    b("Space", "mark a cell"),
    b("t / T", "next / previous transport"),
    b("r / c", "run this row / column"),
    b("a", "all implementations / the pick"),
    b("f", "known-failing tests on/off"),
    b("n", "clear marks"),
    b("←↑↓→ hjkl", "move"),
];

pub const RUN: &[Binding] = &[
    b("↑↓", "move"),
    b("x", "next failure"),
    b("Enter", "details and logs"),
    b("f", "rerun the failed tests"),
    b("F", "follow"),
    b("q", "stop the run / back"),
];

pub const FAILURES: &[Binding] = &[
    b("↑↓", "next / previous test"),
    b("r", "rerun this test"),
    b("c", "copy a repro command"),
    b("m", "mark expected to fail (press twice)"),
    b("R", "rerun every failed test"),
    b("Tab", "next attempt"),
    b("PgUp PgDn J K", "scroll the logs"),
    b("g / G", "logs top / end"),
    b("v", "needs a look / did not pass / all"),
];

pub const HISTORY: &[Binding] = &[
    b("↑↓ PgUp PgDn", "pick a test"),
    b("r", "rerun it"),
    b("R", "rerun all shown"),
    b("v", "filter"),
];

/// What each half of a "x / y" binding does, for the `:` palette, which lists one action per
/// key. A test checks that every such binding is here.
pub const SPLITS: &[(Screen, &str, [&str; 2])] = &[
    (Screen::Impls, "a / n", ["select all", "select none"]),
    (Screen::Images, "m / n", ["select all missing", "select none"]),
    (Screen::Matrix, "t / T", ["next transport", "previous transport"]),
    (Screen::Matrix, "r / c", ["run this row", "run this column"]),
    (Screen::Failures, "g / G", ["logs top", "logs end"]),
];

pub fn split(s: Screen, keys: &str) -> Option<[&'static str; 2]> {
    SPLITS.iter().find(|x| x.0 == s && x.1 == keys).map(|x| x.2)
}

/// Keys while the `:` palette is open.
pub const PALETTE: &[Binding] = &[b("letters", "filter"), b("↑↓ PgUp PgDn", "move"), b("Enter", "do it"), b("Esc", "close")];

/// Keys while the presets list (p) is open.
pub const PICKER: &[Binding] = &[b("↑↓", "move"), b("Enter", "load the preset into screen 2"), b("x", "remove it (press twice)"), b("Esc / p", "close")];

pub fn for_screen(s: Screen) -> &'static [Binding] {
    match s {
        Screen::Home => HOME,
        Screen::Impls => IMPLS,
        Screen::Images => IMAGES,
        Screen::Matrix => MATRIX,
        Screen::Run => RUN,
        Screen::Failures => FAILURES,
        Screen::History => HISTORY,
    }
}

/// The screens by number: name, screen, what it is for (shown in `?` and docs/tui.md).
pub const SCREENS: &[(&str, Screen, &str)] = &[
    ("Home", Screen::Home, "is this machine ready, the last run, start here"),
    ("Implementations", Screen::Impls, "pick what to test, see the count, save or load a preset"),
    ("Images", Screen::Images, "which images are here, get or build them"),
    ("Matrix", Screen::Matrix, "dialer × listener grid from stored results"),
    ("Live run", Screen::Run, "the run as it goes, per test and per worker"),
    ("Failures", Screen::Failures, "why each test failed, logs, rerun, copy a repro"),
    ("History", Screen::History, "results across runs, flaky and newly broken tests"),
];

/// "key what · key what", every binding.
#[cfg(test)]
pub fn line(bs: &[Binding]) -> String {
    bs.iter().map(|b| format!("{} {}", b.keys, b.what)).collect::<Vec<_>>().join(" · ")
}

/// As many of the screen's keys as fit in `width` columns, always ending with the way to see
/// the rest and to quit.
pub fn footer(bs: &[Binding], width: usize) -> String {
    let tail = "  ·  ? all keys · q quit";
    let mut out = String::from(" ");
    for (i, b) in bs.iter().enumerate() {
        let part = format!("{}{} {}", if i == 0 { "" } else { " · " }, b.keys, b.what);
        if out.chars().count() + part.chars().count() + tail.chars().count() + 4 > width {
            out.push_str(" · ...");
            break;
        }
        out.push_str(&part);
    }
    out + tail
}

/// The keys section of docs/tui.md: every screen's keys and the global ones, from this file.
/// A test checks docs/tui.md against it, so the doc can't drift from the TUI.
#[cfg(test)]
pub fn markdown() -> String {
    let keys = |bs: &[Binding]| bs.iter().map(|b| format!("`{}` {}", b.keys.replace(" / ", "` / `"), b.what)).collect::<Vec<_>>().join(" · ");
    let mut out = String::from("| Screen | Keys |\n|---|---|\n");
    out += &format!("| Everywhere | {} |\n", keys(GLOBAL));
    for (i, (name, s, _)) in SCREENS.iter().enumerate() {
        out += &format!("| `{}` {name} | {} |\n", i + 1, keys(for_screen(*s)));
    }
    out += &format!("| Presets list (`p`) | {} |\n", keys(PICKER));
    out += &format!("| Command palette (`:`) | {} |\n", keys(PALETTE));
    out
}
