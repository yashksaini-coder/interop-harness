//! The TUI. One module per screen, one shared `App` state, one keymap (keymap.rs).
//!
//! Screens and their keys: 1 Home, 2 Implementations, 3 Images, 4 Matrix, 5 Live run,
//! 6 Failures, 7 History. Presets (a saved pick) open with p on Home and Implementations.
//! Every long job (a run, getting images, registry lookups, the machine check) runs on a
//! thread and reports back over one channel; the UI thread only applies messages and draws.
mod failures;
mod history;
mod home;
mod images;
mod impls;
pub mod keymap;
mod matrix;
mod palette;
mod presets;
mod run;

use peermatrix::images::build::{ImageMode, ImageResult};
use peermatrix::run::doctor::{self, LastRun, Report};
use peermatrix::run::events::Event as Ev;
use peermatrix::selection::expectations::Expectations;
use peermatrix::images::inventory::{self, ImageState};
use peermatrix::selection::model::{self, TestCase};
use peermatrix::selection::presets::{self as presets_core, Presets};
use peermatrix::run::resources::{self, Budget};
use peermatrix::run::runner::TestResult;
use peermatrix::results::store::{self, ResultStore};
use peermatrix::run::suite::{RunOpts, Suite};
use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use impls::{Panel, Row};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Home,
    Impls,
    Images,
    Matrix,
    Run,
    Failures,
    History,
}

/// What background threads send to the UI thread.
pub enum Msg {
    /// An event from a test run (`Suite::session`).
    Run(Ev),
    /// An event from getting images (`Suite::ensure_images`) started on the images screen.
    Images(Ev),
    /// Registry lookup for one image: Some(true) = can be pulled.
    Registry(String, Option<bool>),
    RegistryDone,
    Removed(Vec<String>),
    Doctor(Report),
    /// The local image list from a rescan, gathered off the UI thread.
    /// A local image scan's answer, with the number of the scan that asked
    Local(u64, BTreeMap<String, Option<f64>>),
}

/// What the app starts from: the machine check, the local images and the last run.
/// `App::new` gathers it for real; tests pass a fixed one so screens render the same every time.
pub struct Probe {
    pub report: Option<Report>,
    pub local: BTreeMap<String, Option<f64>>,
    pub last: Option<LastRun>,
    /// Look at Docker again after jobs (false in tests: the local image list stays as given).
    pub live: bool,
    /// Past results for the matrix (the store file; tests pass fixed rows)
    pub store: ResultStore,
    /// The last run's results (results.json in --out), for the failures screen before a run
    pub last_results: Vec<TestResult>,
}

/// (store length, newest line's finish time, store path) and the histories worked out from it
pub type HistCache = std::cell::RefCell<Option<((usize, u64, String), std::rc::Rc<Vec<std::rc::Rc<peermatrix::results::history::TestHistory>>>)>>;

/// The same key and `history::runs` worked out from it
pub type RunsCache = std::cell::RefCell<Option<((usize, u64, String), (usize, Option<f64>))>>;

/// Progress of the image job started on the images screen.
#[derive(Default)]
pub struct ImageJob {
    pub label: String,
    pub ids: Vec<String>,
    pub done: usize,
    pub current: Option<(String, Instant)>,
    /// Images whose build is waiting on a base image (a browser image builds its base first).
    pub outer: Vec<(String, Instant)>,
    pub started: Option<Instant>,
    pub finished: Option<Duration>,
    pub results: BTreeMap<String, ImageResult>,
    pub message: Option<String>,
}

pub struct App {
    pub suite: Arc<Suite>,
    pub opts: RunOpts,
    pub budget: Budget,
    pub screen: Screen,
    pub back: Vec<Screen>,
    pub help: bool,
    /// One-line message in the footer (why a key did nothing, what just happened).
    pub flash: Option<String>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    // home
    pub doctor: Option<Report>,
    pub last: Option<LastRun>,
    // images
    pub inv: Vec<ImageState>,
    /// Set in tests: the local image list a rescan sees, instead of asking Docker.
    pub fixed_local: Option<BTreeMap<String, Option<f64>>>,
    pub img_cursor: usize,
    pub img_sel: BTreeSet<String>,
    pub img_job: Option<ImageJob>,
    pub img_busy: bool,
    pub checking: usize,
    // implementations
    pub panel: Panel,
    pub rows: Vec<Row>,
    pub cursor: [usize; 4],
    pub items: [Vec<String>; 4],
    pub on: [BTreeSet<String>; 4],
    pub skip_failing: bool,
    failing: Vec<String>,
    /// Every test the suite has (images.yaml), before any pick
    pub universe: Vec<TestCase>,
    pub tests: Vec<TestCase>,
    // matrix
    pub store: ResultStore,
    /// Index into the transports (items[1]) the grid shows
    pub mx_t: usize,
    pub mx_r: usize,
    pub mx_c: usize,
    /// Marked cells, (dialer, listener)
    pub mx_marked: BTreeSet<(String, String)>,
    /// Show every implementation, not only the pick
    pub mx_all: bool,
    // run
    pub running_job: bool,
    /// Opens a file in the browser (`o`); tests swap it for one that only records the path
    pub open_file: fn(&str) -> anyhow::Result<()>,
    /// The run's thread, joined on quit so started tests clean up their containers and save
    pub run_thread: Option<std::thread::JoinHandle<()>>,
    cancel: Arc<AtomicBool>,
    pub phase: String,
    /// Images started but not yet ready on the run screen, innermost last.
    pub img_open: Vec<String>,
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
    /// When each running test started (index into run_tests), for the workers panel
    pub started_at: BTreeMap<usize, Instant>,
    /// When the first test started, for the time-left estimate
    pub first_start: Option<Instant>,
    // failures
    pub last_results: Vec<TestResult>,
    /// Selected test, by name (the list re-sorts as results arrive)
    pub fl_name: Option<String>,
    /// Which attempt the logs show; None = the last
    pub fl_attempt: Option<usize>,
    pub fl_scroll: u16,
    /// The furthest the logs can scroll, as last drawn; keys clamp to it
    pub fl_scroll_max: std::cell::Cell<u16>,
    /// The History screen's summaries and the store they were worked out from
    pub hist_cache: HistCache,
    /// The store's run count and first run, cached like the histories
    pub runs_cache: RunsCache,
    /// Number of the newest local image scan asked for, and of the newest one applied: an
    /// older answer that arrives late is dropped
    pub scan_asked: u64,
    pub scan_applied: u64,
    /// Index into failures::FILTERS
    pub fl_filter: u8,
    /// A mark or unmark waiting for the second m
    pub fl_confirm: Option<String>,
    /// expectations.yaml as runs from the TUI use it, and where m writes
    pub expectations: Expectations,
    pub exp_path: String,
    /// Text for the terminal's clipboard, sent after the next frame (OSC 52)
    pub clipboard: Option<String>,
    // history
    /// Selected test, by name
    pub hi_name: Option<String>,
    /// Index into history::FILTERS
    pub hi_filter: u8,
    // presets
    pub presets: Presets,
    /// The open presets list (p)
    pub picker: Option<presets::Picker>,
    /// The name being typed for a new preset (s on screen 2)
    pub prompt: Option<String>,
    /// The open `:` command palette
    pub palette: Option<palette::Palette>,
}

/// The tests in a run's results.json (empty when there is none).
pub fn load_results(dir: &str) -> Vec<TestResult> {
    std::fs::read_to_string(format!("{dir}/results.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("tests").cloned())
        .and_then(|t| serde_json::from_value(t).ok())
        .unwrap_or_default()
}

impl App {
    /// The real start: look at local images and the last run now (fast), check the machine
    /// in the background (Docker and registry calls can take seconds).
    pub fn new(suite: Suite, opts: RunOpts) -> App {
        let sp = opts.store.clone().unwrap_or_else(store::default_path);
        let results = ResultStore::open(&sp).unwrap_or_else(|_| ResultStore::from_rows(&sp, vec![]));
        let probe = Probe { report: None, local: inventory::local_images(), last: doctor::last_run(&opts.out), live: true, store: results, last_results: load_results(&opts.out) };
        let app = App::with(suite, opts, probe);
        let (suite, registry, tx) = (app.suite.clone(), app.opts.registry.clone(), app.tx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Doctor(doctor::run(Some(&suite), None, registry.as_deref())));
        });
        app
    }

    pub fn with(suite: Suite, opts: RunOpts, probe: Probe) -> App {
        let im = &suite.images;
        let ids = im.ids();
        let failing = peermatrix::selection::filter::expand("~failing", &im.alias_map(), &ids).unwrap_or_default();
        // start from the latest version of each family that is not legacy, plus all transports
        let anchors: BTreeSet<String> = model::default_anchors(im).into_iter().collect();
        let items = [ids.clone(), im.all_transports(), im.all_secure(), im.all_muxers()];
        let on = [anchors, items[1].iter().cloned().collect(), items[2].iter().cloned().collect(), items[3].iter().cloned().collect()];
        let budget = match (&probe.report, opts.workers) {
            (Some(r), 0) => r.budget.clone(),
            _ => resources::budget(opts.workers),
        };
        let inv = inventory::scan_with(&suite, &probe.local);
        let rows = impls::rows(im);
        let universe = model::enumerate(im);
        // the matrix opens on tcp, the transport nearly every implementation has
        let mx_t = items[1].iter().position(|t| t == "tcp").unwrap_or(0);
        let (tx, rx) = channel();
        let exp_path = opts.expectations.clone().unwrap_or_else(|| "expectations.yaml".into());
        let expectations = Expectations::load(&exp_path).unwrap_or_default();
        let preset_path = opts.presets.clone().unwrap_or_else(presets_core::default_path);
        let (presets, preset_err) = presets::load(&preset_path, &suite.images);
        let mut a = App {
            suite: Arc::new(suite),
            opts,
            budget,
            screen: Screen::Home,
            back: vec![],
            help: false,
            flash: preset_err,
            tx,
            rx,
            doctor: probe.report,
            last: probe.last,
            inv,
            fixed_local: (!probe.live).then(|| probe.local.clone()),
            img_cursor: 0,
            img_sel: BTreeSet::new(),
            img_job: None,
            img_busy: false,
            checking: 0,
            panel: Panel::Impls,
            rows,
            cursor: [0; 4],
            items,
            on,
            skip_failing: true,
            failing,
            universe,
            tests: vec![],
            store: probe.store,
            mx_t,
            mx_r: 0,
            mx_c: 0,
            mx_marked: BTreeSet::new(),
            mx_all: false,
            running_job: false,
            open_file: peermatrix::results::export::open,
            run_thread: None,
            cancel: Arc::new(AtomicBool::new(false)),
            phase: String::new(),
            img_open: Vec::new(),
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
            started_at: BTreeMap::new(),
            first_start: None,
            last_results: probe.last_results,
            fl_name: None,
            fl_attempt: None,
            fl_scroll: 0,
            fl_scroll_max: std::cell::Cell::new(0),
            hist_cache: Default::default(),
            runs_cache: Default::default(),
            scan_asked: 0,
            scan_applied: 0,
            fl_filter: 0,
            fl_confirm: None,
            expectations,
            exp_path,
            clipboard: None,
            hi_name: None,
            hi_filter: 0,
            presets,
            picker: None,
            palette: None,
            prompt: None,
        };
        a.recount();
        a
    }

    /// Ids whose image is ready to run on this machine.
    pub fn ready(&self) -> BTreeSet<String> {
        inventory::ready(&self.inv)
    }

    pub fn state(&self, id: &str) -> Option<&ImageState> {
        self.inv.iter().find(|s| s.id == id)
    }

    /// Look at local images again (after a pull, build, removal or run). Asking Docker can
    /// take seconds on a busy daemon, so it runs on a thread and the answer arrives as
    /// `Msg::Local`; with a fixed image list (tests) it applies at once.
    pub fn rescan(&mut self) {
        match self.fixed_local.clone() {
            Some(l) => self.set_local(&l),
            None => {
                self.scan_asked += 1;
                let n = self.scan_asked;
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(Msg::Local(n, inventory::local_images()));
                });
            }
        }
    }

    fn set_local(&mut self, local: &BTreeMap<String, Option<f64>>) {
        let reg: BTreeMap<String, Option<bool>> = self.inv.iter().map(|s| (s.id.clone(), s.in_registry)).collect();
        self.inv = inventory::scan_with(&self.suite, local);
        for s in &mut self.inv {
            s.in_registry = reg.get(&s.id).copied().flatten();
        }
        self.recount();
    }

    pub fn busy(&self) -> Option<&'static str> {
        if self.running_job {
            Some("a test run is going")
        } else if self.img_busy {
            Some("images are being fetched")
        } else {
            None
        }
    }

    pub fn go(&mut self, s: Screen) {
        if s != self.screen {
            self.back.push(self.screen);
            self.screen = s;
        }
    }

    /// Apply everything the background threads sent since the last frame.
    pub fn pump(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            self.apply(m);
        }
    }

    pub fn apply(&mut self, m: Msg) {
        match m {
            Msg::Run(e) => {
                if self.feed(e) {
                    self.running_job = false;
                    self.rescan();
                    if self.fixed_local.is_none() {
                        self.last = doctor::last_run(&self.opts.out);
                        if let Ok(st) = ResultStore::open(&self.store.path) {
                            self.store = st;
                        }
                    }
                }
            }
            Msg::Images(e) => {
                if self.feed_images(e) {
                    self.img_busy = false;
                    self.rescan();
                    self.recount();
                }
            }
            Msg::Registry(id, has) => {
                if let Some(s) = self.inv.iter_mut().find(|s| s.id == id) {
                    s.in_registry = has;
                }
            }
            Msg::RegistryDone => self.checking = 0,
            Msg::Removed(names) => {
                self.img_busy = false;
                if let Some(j) = &mut self.img_job {
                    j.finished = j.started.map(|s| s.elapsed());
                    j.message = Some(format!("Removed {} image tags", names.len()));
                }
                self.rescan();
                self.recount();
            }
            Msg::Local(n, l) => {
                // a slow scan started before a newer one must not undo the newer answer
                if n > self.scan_applied {
                    self.scan_applied = n;
                    self.set_local(&l);
                }
            }
            Msg::Doctor(r) => {
                if self.opts.workers == 0 {
                    self.budget = r.budget.clone();
                }
                self.doctor = Some(r);
            }
        }
    }

    /// Start a test run of `tests` on the live run screen. The same pipeline and events as
    /// `peermatrix run`; the TUI only draws them.
    pub fn start_run(&mut self, tests: Vec<TestCase>) {
        if tests.is_empty() {
            self.flash = Some("No tests selected".into());
            return;
        }
        if let Some(why) = self.busy() {
            self.flash = Some(format!("Wait: {why}"));
            return;
        }
        self.cancel = Arc::new(AtomicBool::new(false));
        self.images.clear();
        self.img_open.clear();
        self.results.clear();
        self.running.clear();
        self.run_tests = tests.clone();
        self.run_cursor = 0;
        self.follow = true;
        self.started = Some(Instant::now());
        self.finished = None;
        self.done_msg = None;
        self.load = None;
        self.started_at.clear();
        self.first_start = None;
        self.phase = "Getting images".into();
        self.running_job = true;
        self.go(Screen::Run);
        let (suite, mut opts, budget, cancel) = (self.suite.clone(), self.opts.clone(), self.budget.clone(), self.cancel.clone());
        let exp = self.expectations.clone();
        opts.store = Some(self.store.path.clone());
        let tx = Mutex::new(self.tx.clone());
        self.run_thread = Some(std::thread::spawn(move || {
            let sel = model::Selection { selected: tests, ignored: vec![], impls: vec![], transports: vec![], secure: vec![], muxers: vec![] };
            let plan = suite.plan(&sel, Some(&exp));
            suite.session(&opts, &plan, &budget, &|e: Ev| {
                let _ = tx.lock().unwrap().send(Msg::Run(e));
            }, &cancel);
        }));
    }

    /// Get (or with `build`, build from source) these images in the background.
    pub fn start_images(&mut self, ids: Vec<String>, build: bool) {
        if ids.is_empty() {
            self.flash = Some("Nothing selected: Space selects an image, m all missing ones".into());
            return;
        }
        if let Some(why) = self.busy() {
            self.flash = Some(format!("Wait: {why}"));
            return;
        }
        self.img_busy = true;
        self.img_job = Some(ImageJob { label: if build { "Building".into() } else { "Getting".into() }, ids: ids.clone(), started: Some(Instant::now()), ..Default::default() });
        let mut opts = self.opts.clone();
        if build {
            opts.images = ImageMode::Build;
        }
        let suite = self.suite.clone();
        let tx = Mutex::new(self.tx.clone());
        std::thread::spawn(move || {
            let send = |e: Ev| {
                let _ = tx.lock().unwrap().send(Msg::Images(e));
            };
            if let Err(e) = suite.get_images(&opts, &ids, false, &send) {
                send(Ev::Failed { message: format!("{e:#}") });
            }
        });
    }

    pub fn start_remove(&mut self, ids: Vec<String>) {
        if ids.is_empty() {
            self.flash = Some("Nothing selected".into());
            return;
        }
        if let Some(why) = self.busy() {
            self.flash = Some(format!("Wait: {why}"));
            return;
        }
        self.img_busy = true;
        self.img_job = Some(ImageJob { label: "Removing".into(), ids: ids.clone(), started: Some(Instant::now()), ..Default::default() });
        let (suite, tx) = (self.suite.clone(), self.tx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Removed(inventory::remove(&suite, &ids)));
        });
    }

    /// Look these images up in the registry, in the background.
    pub fn start_registry_check(&mut self, ids: Vec<String>) {
        let Some(reg) = self.opts.registry.clone() else {
            self.flash = Some("No registry set (--registry or PEERMATRIX_REGISTRY)".into());
            return;
        };
        if self.checking > 0 {
            self.flash = Some("A registry lookup is already going; wait for it to finish".into());
            return;
        }
        let want: Vec<(String, String)> = self.inv.iter().filter(|s| ids.contains(&s.id)).map(|s| (s.id.clone(), s.fingerprint.clone())).collect();
        self.checking = want.len();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            for (id, fp) in want {
                let has = inventory::registry_has(&reg, &id, &fp);
                let _ = tx.send(Msg::Registry(id, has));
            }
            let _ = tx.send(Msg::RegistryDone);
        });
    }

    /// Returns false to quit.
    pub fn key(&mut self, code: KeyCode, mods: KeyModifiers) -> bool {
        if code == KeyCode::Char('c') && mods.contains(KeyModifiers::CONTROL) {
            self.cancel.store(true, Ordering::Relaxed);
            return false;
        }
        self.flash = None;
        // A pending "press m again" only holds for the very next key on the Failures screen.
        // The palette's `m` counts too: opening it, typing and Enter don't clear the pending mark.
        if !(self.screen == Screen::Failures && (code == KeyCode::Char('m') || code == KeyCode::Char(':') || self.palette.is_some())) {
            self.fl_confirm = None;
        }
        if self.help {
            self.help = false;
            // any key closes the help; `:` also opens the palette
            if code == KeyCode::Char(':') {
                self.open_palette();
            }
            return true;
        }
        // Typing a preset name or choosing from the presets list takes every key.
        if self.prompt.is_some() {
            self.key_prompt(code);
            return true;
        }
        if self.picker.is_some() {
            self.key_picker(code);
            return true;
        }
        if self.palette.is_some() {
            return self.key_palette(code);
        }
        // Global keys first. The run screen keeps q and Esc for stopping the run.
        match code {
            KeyCode::Char('?') => {
                self.help = true;
                return true;
            }
            KeyCode::Char(':') => {
                self.open_palette();
                return true;
            }
            KeyCode::Char(c @ '1'..='7') => {
                match keymap::SCREENS[c as usize - '1' as usize].1 {
                    Screen::Run if self.run_tests.is_empty() => self.flash = Some("No run yet: pick tests on screen 2 and press Enter".into()),
                    s => self.go(s),
                }
                return true;
            }
            KeyCode::Esc if self.screen != Screen::Run => {
                if let Some(s) = self.back.pop() {
                    self.screen = s;
                } else if self.screen != Screen::Home {
                    self.screen = Screen::Home;
                }
                return true;
            }
            KeyCode::Char('q') if self.screen != Screen::Run => return false,
            _ => {}
        }
        match self.screen {
            Screen::Home => self.key_home(code),
            Screen::Impls => self.key_impls(code),
            Screen::Images => self.key_images(code),
            Screen::Matrix => self.key_matrix(code),
            Screen::Run => self.key_run(code),
            Screen::Failures => self.key_failures(code),
            Screen::History => self.key_history(code),
        }
        true
    }
}

pub fn verdict_style(v: &str) -> Style {
    match v {
        "pass" => Style::default().fg(Color::Green),
        "flaky" | "xpass" => Style::default().fg(Color::Yellow),
        "known-fail" | "unsupported" => Style::default().fg(Color::DarkGray),
        _ => Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
    }
}

/// `s` as one word of a shell command: as it is when no character is special, else quoted.
/// (No `,` in the safe set: with `{}` it would make a brace expansion.) Control characters
/// become `?`: quotes don't stop a pasted Ctrl-C or Ctrl-U from acting on the terminal.
pub fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./{}:".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace(|c: char| c.is_control(), "?").replace('\'', "'\\''"))
    }
}

pub fn dim() -> Style {
    Style::default().fg(Color::DarkGray)
}

/// "3m 05s" / "42 s"
pub fn dur(secs: f64) -> String {
    let s = secs.round() as u64;
    if s >= 60 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{s} s")
    }
}

pub fn gb(mb: f64) -> String {
    if mb >= 1000.0 {
        format!("{:.1} GB", mb / 1000.0)
    } else {
        format!("{mb:.0} MB")
    }
}

fn tabs(app: &App) -> Line<'static> {
    let mut spans = vec![Span::styled(" peermatrix ", Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)), Span::raw(" ")];
    for (i, (name, target, _)) in keymap::SCREENS.iter().enumerate() {
        let current = *target == app.screen;
        let st = if current {
            Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else if *target == Screen::Run && app.run_tests.is_empty() {
            dim()
        } else {
            Style::default()
        };
        spans.push(Span::styled(format!("{} {}", i + 1, name), st));
        spans.push(Span::raw("  "));
    }
    Line::from(spans)
}

pub fn draw(f: &mut Frame, app: &App) {
    let rows = Layout::default().direction(Direction::Vertical).constraints([Constraint::Length(1), Constraint::Min(5), Constraint::Length(2)]).split(f.area());
    f.render_widget(Paragraph::new(tabs(app)), rows[0]);
    match app.screen {
        Screen::Home => home::draw(f, rows[1], app),
        Screen::Impls => impls::draw(f, rows[1], app),
        Screen::Images => images::draw(f, rows[1], app),
        Screen::Matrix => matrix::draw(f, rows[1], app),
        Screen::Run => run::draw_run(f, rows[1], app),
        Screen::Failures => failures::draw(f, rows[1], app),
        Screen::History => history::draw(f, rows[1], app),
    }
    let foot = match (&app.prompt, &app.flash) {
        (Some(name), flash) => {
            let mut spans = vec![Span::styled(" Save this pick as: ", Style::default().add_modifier(Modifier::BOLD)), Span::raw(name.clone()), Span::styled("█", Style::default().fg(Color::Cyan)), Span::styled("  Enter saves · Esc cancels · letters, digits, - _ .", dim())];
            if let Some(m) = flash {
                spans.push(Span::styled(format!("  {m}"), Style::default().fg(Color::Yellow)));
            }
            Line::from(spans)
        }
        (None, Some(m)) => Line::from(Span::styled(format!(" {m}"), Style::default().fg(Color::Yellow))),
        (None, None) => Line::from(Span::styled(keymap::footer(keymap::for_screen(app.screen), (rows[2].width as usize * 2).saturating_sub(24)), dim())),
    };
    f.render_widget(Paragraph::new(foot).wrap(Wrap { trim: true }), rows[2]);
    presets::draw_picker(f, app);
    palette::draw(f, app);
    if app.help {
        draw_help(f, app);
    }
}

fn draw_help(f: &mut Frame, app: &App) {
    let mut lines = vec![];
    let section = |lines: &mut Vec<Line>, title: &str, bs: &[keymap::Binding]| {
        lines.push(Line::from(Span::styled(title.to_string(), Style::default().add_modifier(Modifier::BOLD))));
        for b in bs {
            lines.push(Line::from(vec![Span::styled(format!("  {:<14}", b.keys), Style::default().fg(Color::Cyan)), Span::raw(b.what)]));
        }
    };
    let name = keymap::SCREENS.iter().find(|s| s.1 == app.screen).map_or("", |s| s.0);
    section(&mut lines, &format!("{name} (this screen)"), keymap::for_screen(app.screen));
    lines.push(Line::from(""));
    section(&mut lines, "Everywhere", keymap::GLOBAL);
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Screens", Style::default().add_modifier(Modifier::BOLD))));
    for (i, (name, s, what)) in keymap::SCREENS.iter().enumerate() {
        let st = if *s == app.screen { Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD) } else { Style::default().fg(Color::Cyan) };
        lines.push(Line::from(vec![Span::styled(format!("  {} {:<16}", i + 1, name), st), Span::raw(*what)]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled("Any key closes this.", dim())));
    let area = centered(f.area(), 80, lines.len() as u16 + 2);
    f.render_widget(Clear, area);
    f.render_widget(Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title(format!(" Keys: {name} "))), area);
}

pub fn centered(r: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(r.width);
    let h = h.min(r.height);
    Rect { x: r.x + (r.width - w) / 2, y: r.y + (r.height - h) / 2, width: w, height: h }
}

pub fn run(suite: Suite, opts: RunOpts) -> Result<()> {
    let mut app = App::new(suite, opts);
    let mut term = ratatui::try_init()?;
    let res = (|| -> Result<()> {
        loop {
            app.pump();
            term.draw(|f| draw(f, &app))?;
            if let Some(text) = app.clipboard.take() {
                // OSC 52: most terminals put this on the clipboard (tmux needs set-clipboard on)
                use std::io::Write;
                let mut out = std::io::stdout();
                let _ = write!(out, "\x1b]52;c;{}\x07", failures::base64(text.as_bytes()));
                let _ = out.flush();
            }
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
    // A run in flight stops taking new tests; wait for the ones started to finish, remove
    // their containers and save their results before the process exits.
    app.cancel.store(true, Ordering::Relaxed);
    if let Some(h) = app.run_thread.take() {
        if !h.is_finished() {
            eprintln!("peermatrix: stopping the run; waiting for the tests already started to finish and clean up (Ctrl-C to stop at once)");
        }
        let _ = h.join();
    }
    res
}

#[cfg(test)]
mod tests;

/// Plain words for an image outcome from the core ("registry-hit" -> "pulled").
pub fn outcome_words(o: &str) -> &str {
    match o {
        "registry-hit" => "pulled",
        "local-hit" => "already here",
        "dry-run" => "planned",
        o => o,
    }
}
