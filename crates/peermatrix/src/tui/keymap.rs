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

/// Keys that work on every screen (except while typing nothing: there is no text entry yet).
pub const GLOBAL: &[Binding] = &[b("1-7", "go to a screen"), b("?", "all keys"), b("Esc", "back"), b("q", "quit"), b("Ctrl-C", "quit now")];

pub const HOME: &[Binding] = &[b("Enter", "pick implementations"), b("R", "rerun the last run's tests"), b("d", "check this machine again")];

// Most used first: the footer shows as many as fit, `?` shows all.
pub const IMPLS: &[Binding] = &[
    b("Space", "toggle (on a family: all of it)"),
    b("Enter", "run"),
    b("i", "get the images this needs"),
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

/// The screens in the plan, by number. `None` = not built yet (which milestone brings it).
pub const SCREENS: &[(&str, Option<Screen>, &str)] = &[
    ("Home", Some(Screen::Home), ""),
    ("Implementations", Some(Screen::Impls), ""),
    ("Images", Some(Screen::Images), ""),
    ("Matrix", Some(Screen::Matrix), ""),
    ("Live run", Some(Screen::Run), ""),
    ("Failures", Some(Screen::Failures), ""),
    ("History", Some(Screen::History), ""),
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
