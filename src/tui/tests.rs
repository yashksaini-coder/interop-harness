//! Screen tests. Each screen is drawn from a fixed starting point (`Probe`) into a test
//! terminal, and the tests check what the drawn text contains.
use super::*;
use peermatrix::run::doctor::{Check, Status};
use ratatui::backend::TestBackend;
use ratatui::Terminal;

const YAML: &str = r#"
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
  - id: js-v3.x
    source: {type: github, repo: libp2p/js-libp2p, commit: aaa, dockerfile: Dockerfile}
    transports: [tcp, ws]
    secureChannels: [noise]
    muxers: [yamux]
  - id: chromium-js-v3.x
    source: {type: browser, baseImage: js-v3.x, browser: chromium, dockerfile: images/js/v3.x/BrowserDockerfile}
    transports: [webtransport]
    dialOnly: [webtransport]
"#;

fn suite() -> Suite {
    let images = model::load_images(YAML).unwrap();
    let fps = images.ids().into_iter().enumerate().map(|(n, i)| (i, format!("{n}").repeat(16))).collect();
    Suite { repo: peermatrix::run::suite::RepoArgs { repo: ".".into(), test_dir: "transport".into(), image_template: "t-{id}".into() }, images, fps }
}

fn opts(registry: Option<&str>) -> RunOpts {
    use clap::Parser;
    #[derive(Parser)]
    struct P {
        #[command(flatten)]
        o: RunOpts,
    }
    let mut o = P::parse_from(["x"]).o;
    o.registry = registry.map(String::from);
    o.out = "runs/latest".into();
    // never the user's own presets file
    o.presets = Some(temp_presets());
    o
}

/// A presets file path no other test uses (the file is not created until a save).
fn temp_presets() -> String {
    use std::sync::atomic::AtomicUsize;
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let p = std::env::temp_dir().join(format!("peermatrix-test-{}-{n}/presets.yaml", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p.to_string_lossy().into_owned()
}

fn report() -> Report {
    let budget = Budget { cpus: 2, mem_mb: 7900, workers: 2, reason: "2 CPUs".into() };
    let c = |n: &str, s, d: &str| Check { name: n.into(), status: s, detail: d.into() };
    Report {
        schema: "peermatrix/doctor/v1",
        budget,
        docker: Some("29.1.0".into()),
        disk_free_gb: Some(41.5),
        registry: Some("localhost:5000".into()),
        registry_reachable: Some(true),
        implementations: 5,
        matrix_tests: 20,
        checks: vec![
            c("docker", Status::Ok, "server 29.1.0"),
            c("git", Status::Ok, "git version 2.43.0"),
            c("patch", Status::Warn, "not found (needed only to build from source)"),
            c("budget", Status::Ok, "2 CPUs, 7900 MB memory -> 2 workers (2 CPUs)"),
            c("disk", Status::Ok, "41.5 GB free on /var/lib/docker"),
            c("registry", Status::Ok, "localhost:5000 (HTTP 200)"),
        ],
    }
}

/// go-v0.52 is ready, rust-v0.56 is out of date, the rest are missing.
fn probe(last: bool) -> Probe {
    let mut local = BTreeMap::new();
    local.insert(format!("peermatrix-cache/go-v0.52:{}", "1".repeat(16)), Some(62.5));
    local.insert("t-go-v0.52".into(), Some(62.5));
    local.insert("t-rust-v0.56".into(), Some(158.0));
    let last = last.then(|| LastRun {
        dir: "runs/latest".into(),
        started_unix: 1_797_436_800.0, // 2026-12-16 16:00:00 UTC
        wall_s: 248.5,
        workers: 4,
        counts: [("pass".to_string(), 187), ("fail".to_string(), 2)].into_iter().collect(),
        tests: vec!["go-v0.52 x go-v0.52 (tcp, noise, yamux)".into()],
    });
    Probe { report: Some(report()), local, last, live: false, store: store(), last_results: vec![] }
}

/// Past results: go and rust pass among themselves on tcp, go dialing rust failed last time
/// (after a pass before), rust dialing go was flaky on an older rust image.
fn store() -> ResultStore {
    let fp = |id: usize| Some(format!("{id}").repeat(16));
    let all = model::enumerate(&suite().images);
    let row = |name: &str, verdict: &str, at: f64, dfp: Option<String>, lfp: Option<String>, phase: Option<&str>| store::StoredResult {
        key: name.into(),
        name: name.into(),
        verdict: verdict.into(),
        finished_unix: at,
        run: Some(at - 60.0),
        test: all.iter().find(|t| t.name == name).cloned(),
        dialer_fp: dfp,
        listener_fp: lfp,
        failed_phase: phase.map(String::from),
        attempts: vec![store::StoredAttempt { outcome: verdict.replace("flaky", "pass"), total_ms: 1500.0 }],
    };
    let t0 = 1_797_436_800.0; // 2026-12-16 16:00:00 UTC
    ResultStore::from_rows(
        "test-store.jsonl",
        vec![
            row("go-v0.52 x rust-v0.56 (tcp, noise, yamux)", "pass", t0 - 86400.0, fp(1), fp(2), None),
            row("go-v0.52 x go-v0.52 (tcp, noise, yamux)", "pass", t0, fp(1), fp(1), None),
            row("go-v0.52 x go-v0.52 (tcp, tls, yamux)", "pass", t0, fp(1), fp(1), None),
            row("go-v0.52 x rust-v0.56 (tcp, noise, yamux)", "fail", t0, fp(1), fp(2), Some("handshake")),
            row("rust-v0.56 x go-v0.52 (tcp, noise, yamux)", "flaky", t0, Some("9".repeat(16)), fp(1), None),
            row("rust-v0.56 x rust-v0.56 (tcp, noise, yamux)", "pass", t0, fp(2), fp(2), None),
            row("js-v3.x x js-v3.x (tcp, noise, yamux)", "pass", t0, fp(3), fp(3), None),
        ],
    )
}

fn app(last: bool) -> App {
    App::with(suite(), opts(Some("localhost:5000")), probe(last))
}

fn render(app: &App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| draw(f, app)).unwrap();
    let buf = term.backend().buffer();
    (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>().trim_end().to_string()).collect::<Vec<_>>().join("\n") + "\n"
}


fn key(app: &mut App, c: KeyCode) -> bool {
    app.key(c, KeyModifiers::NONE)
}

#[test]
fn home_screen() {
    let a = app(true);
    assert_eq!(a.screen, Screen::Home);
    let t = render(&a, 120, 30);
    assert!(t.contains("1 of 5 ready here"), "{t}");
    assert!(t.contains("pass 187"), "{t}");
}

#[test]
fn home_screen_first_start() {
    let mut a = App::with(suite(), opts(None), Probe { report: None, local: BTreeMap::new(), last: None, live: false, store: store(), last_results: vec![] });
    a.budget = report().budget; // the real start reads this machine; keep the test fixed
    let t = render(&a, 120, 30);
    assert!(t.contains("Checking Docker"), "{t}");
    assert!(t.contains("No run yet"), "{t}");
    // R with no earlier run says so instead of doing nothing
    key(&mut a, KeyCode::Char('R'));
    assert!(a.flash.as_deref().unwrap().contains("No earlier run"));
    // the background check lands
    a.apply(Msg::Doctor(report()));
    assert!(render(&a, 120, 30).contains("Docker  29.1.0"));
}

#[test]
fn implementations_screen() {
    let mut a = app(true);
    key(&mut a, KeyCode::Char('2'));
    assert_eq!(a.screen, Screen::Impls);
    // rows: families in images.yaml order, each followed by its versions
    assert_eq!(a.rows[0], Row::Family("go".into()));
    assert_eq!(a.rows[3], Row::Family("rust".into()));
    // anchors = latest non-legacy per family: go-v0.52, js-v3.x, rust-v0.56 (browser has a variant-free id but family chromium-js)
    assert!(a.on[0].contains("go-v0.52") && a.on[0].contains("rust-v0.56") && a.on[0].contains("js-v3.x"));
    let t = render(&a, 120, 32);
    for b in ["legacy", "browser", "ready", "out of date", "not here"] {
        assert!(t.contains(b), "badge {b} missing:\n{t}");
    }
    // 2 workers, last run measured 248.5 s * 4 / 189 = 5.26 s per test per worker
    assert!(t.contains("from your last run"), "{t}");

    // Space on a family header toggles the whole family
    let before = a.tests.len();
    key(&mut a, KeyCode::Char(' ')); // cursor 0 = "go" (partly on) -> all of go on
    assert!(a.on[0].contains("go-v0.45"));
    key(&mut a, KeyCode::Char(' ')); // all on -> all off
    assert!(!a.on[0].iter().any(|i| i.starts_with("go-")));
    assert!(a.tests.len() < before);
    // h = only images ready here
    key(&mut a, KeyCode::Char('h'));
    assert_eq!(a.on[0].iter().cloned().collect::<Vec<_>>(), vec!["go-v0.52".to_string()]);
    // filters: transports panel, drop quic-v1
    key(&mut a, KeyCode::Tab);
    key(&mut a, KeyCode::Char(' '));
    assert!(a.tests.iter().all(|t| t.transport == "tcp"));
    assert!(a.command_line().contains("--transport-select"));
    // f includes the known-failing tests again
    key(&mut a, KeyCode::Char('a')); // all transports back
    key(&mut a, KeyCode::BackTab);
    key(&mut a, KeyCode::Char('a')); // all implementations
    let all = a.tests.len();
    key(&mut a, KeyCode::Char('f'));
    assert_eq!(a.tests.len(), all + 1);
}

#[test]
fn time_estimate_falls_back_to_the_default_figure() {
    let a = App::with(suite(), opts(None), Probe { report: Some(report()), local: BTreeMap::new(), last: None, live: false, store: store(), last_results: vec![] });
    let (s, measured) = a.secs_per_test();
    assert!(!measured);
    assert_eq!(s, impls::DEFAULT_SECS_PER_TEST);
    assert!((a.estimate_secs() - a.tests.len() as f64 * 5.3 / 2.0).abs() < 1e-9);
}

#[test]
fn images_screen() {
    let mut a = app(true);
    key(&mut a, KeyCode::Char('3'));
    assert_eq!(a.screen, Screen::Images);
    a.apply(Msg::Registry("js-v3.x".into(), Some(true)));
    a.apply(Msg::Registry("go-v0.45".into(), Some(false)));
    let t = render(&a, 120, 20);
    assert!(t.contains("here, out of date"), "{t}");
    assert!(t.contains("build (not in registry)"), "{t}");
    // s = what the current pick needs; m = everything not ready
    key(&mut a, KeyCode::Char('s'));
    assert_eq!(a.img_sel, a.needed().into_iter().collect());
    key(&mut a, KeyCode::Char('m'));
    assert_eq!(a.img_sel.len(), 4);
    key(&mut a, KeyCode::Char('n'));
    assert!(a.img_sel.is_empty());
}

#[test]
fn images_screen_shows_a_pull_as_it_happens() {
    use peermatrix::images::build::ImageResult;
    let mut a = app(true);
    key(&mut a, KeyCode::Char('3'));
    // what start_images sets up, without starting Docker work
    a.img_busy = true;
    a.img_job = Some(ImageJob { label: "Getting".into(), ids: vec!["js-v3.x".into(), "rust-v0.56".into()], ..Default::default() });
    a.apply(Msg::Images(Ev::ImageStarted { id: "js-v3.x".into(), fingerprint: "3".repeat(16) }));
    let t = render(&a, 120, 20);
    assert!(t.contains("getting"), "{t}");
    assert!(t.contains("queued"), "{t}");
    let r = |id: &str, o: &str, s: f64| ImageResult { id: id.into(), fingerprint: "f".into(), outcome: o.into(), seconds: s, size_mb: Some(4480.0), note: None };
    a.apply(Msg::Images(Ev::ImageReady { image: r("js-v3.x", "registry-hit", 21.0) }));
    a.apply(Msg::Images(Ev::ImageStarted { id: "rust-v0.56".into(), fingerprint: "2".repeat(16) }));
    a.apply(Msg::Images(Ev::ImageReady { image: r("rust-v0.56", "registry-hit", 3.0) }));
    assert_eq!(a.img_job.as_ref().unwrap().done, 2);
    // after the pull, Docker would list both images under their cache tags
    let l = a.fixed_local.as_mut().unwrap();
    l.insert(format!("peermatrix-cache/js-v3.x:{}", "3".repeat(16)), Some(4480.0));
    l.insert(format!("peermatrix-cache/rust-v0.56:{}", "2".repeat(16)), Some(158.0));
    a.apply(Msg::Images(Ev::ImagesDone { wall_s: 24.0, counts: [("registry-hit".to_string(), 2)].into_iter().collect() }));
    assert!(!a.img_busy);
    let t = render(&a, 120, 20);
    assert!(t.contains("Done in 24 s: 2 pulled"), "{t}");
    assert!(t.contains("pulled in 21 s"), "{t}");
    assert!(a.ready().contains("js-v3.x") && a.ready().contains("rust-v0.56"));
}

#[test]
fn a_browser_build_shows_progress_after_its_base() {
    use peermatrix::images::build::ImageResult;
    let mut a = app(true);
    let r = |id: &str| ImageResult { id: id.into(), fingerprint: "f".into(), outcome: "built".into(), seconds: 9.0, size_mb: None, note: None };
    // the Images screen: chromium builds js-v3.x first, then itself
    a.img_busy = true;
    a.img_job = Some(ImageJob { label: "Building".into(), ids: vec!["chromium-js-v3.x".into()], ..Default::default() });
    a.apply(Msg::Images(Ev::ImageStarted { id: "chromium-js-v3.x".into(), fingerprint: "c".repeat(16) }));
    a.apply(Msg::Images(Ev::ImageStarted { id: "js-v3.x".into(), fingerprint: "3".repeat(16) }));
    a.apply(Msg::Images(Ev::ImageReady { image: r("js-v3.x") }));
    let cur = a.img_job.as_ref().unwrap().current.as_ref().map(|(id, _)| id.clone());
    assert_eq!(cur.as_deref(), Some("chromium-js-v3.x"), "progress goes back to the browser image");
    a.apply(Msg::Images(Ev::ImageReady { image: r("chromium-js-v3.x") }));
    assert!(a.img_job.as_ref().unwrap().current.is_none());

    // the run screen's phase line says the same
    a.feed(Ev::ImageStarted { id: "chromium-js-v3.x".into(), fingerprint: "c".repeat(16) });
    a.feed(Ev::ImageStarted { id: "js-v3.x".into(), fingerprint: "3".repeat(16) });
    a.feed(Ev::ImageReady { image: r("js-v3.x") });
    assert_eq!(a.phase, "Getting images: js-v3.x built, now chromium-js-v3.x...");
    a.feed(Ev::ImageReady { image: r("chromium-js-v3.x") });
    assert_eq!(a.phase, "Getting images: chromium-js-v3.x built");
}

#[test]
fn a_late_image_scan_does_not_undo_a_newer_one() {
    let mut a = app(true);
    let mut here = a.fixed_local.clone().unwrap();
    here.insert(format!("peermatrix-cache/js-v3.x:{}", "3".repeat(16)), Some(4480.0));
    let before = a.fixed_local.clone().unwrap();
    // scan 2 (after a pull) answers first, then scan 1 (started during the pull) arrives
    a.scan_asked = 2;
    a.apply(Msg::Local(2, here));
    let js = |a: &App| a.state("js-v3.x").map(|s| s.local);
    let after_pull = js(&a);
    assert_eq!(after_pull, Some(peermatrix::images::inventory::Local::Current), "the pull made js-v3.x current");
    a.apply(Msg::Local(1, before));
    assert_eq!(js(&a), after_pull, "the older answer is dropped");
}

#[test]
fn one_heavy_job_at_a_time() {
    let mut a = app(true);
    a.running_job = true;
    a.start_images(vec!["js-v3.x".into()], false);
    assert!(a.img_job.is_none());
    assert!(a.flash.as_deref().unwrap().contains("test run is going"));
}

#[test]
fn keys_and_screens() {
    let mut a = app(true);
    // every screen is built now
    key(&mut a, KeyCode::Char('7'));
    assert_eq!(a.screen, Screen::History);
    key(&mut a, KeyCode::Esc);
    assert_eq!(a.screen, Screen::Home);
    // no run yet: 5 says how to start one
    key(&mut a, KeyCode::Char('5'));
    assert!(a.flash.as_deref().unwrap().contains("No run yet"));
    // Esc goes back along the way you came
    key(&mut a, KeyCode::Char('2'));
    key(&mut a, KeyCode::Char('3'));
    key(&mut a, KeyCode::Esc);
    assert_eq!(a.screen, Screen::Impls);
    key(&mut a, KeyCode::Esc);
    assert_eq!(a.screen, Screen::Home);
    // ? shows every key for this screen, the global ones and what each screen is for; any key closes it
    key(&mut a, KeyCode::Char('?'));
    let t = render(&a, 120, 30);
    for b in keymap::HOME.iter().chain(keymap::GLOBAL) {
        assert!(t.contains(b.what), "help lacks {}:\n{t}", b.what);
    }
    for (name, _, what) in keymap::SCREENS {
        assert!(t.contains(name) && t.contains(what), "help lacks screen {name}:\n{t}");
    }
    key(&mut a, KeyCode::Char('x'));
    assert!(!a.help);
    // the footer is the keymap
    let t = render(&a, 200, 30);
    assert!(t.contains(&keymap::line(keymap::HOME)), "{t}");
    // a narrow terminal still shows how to see the rest and how to quit
    let f = keymap::footer(keymap::IMAGES, 80);
    assert!(f.chars().count() <= 80 && f.ends_with("? all keys · q quit"), "{f}");
    assert!(!key(&mut a, KeyCode::Char('q')));
}

#[test]
fn run_screen_is_driven_by_core_events() {
    use peermatrix::images::build::ImageResult;
    use peermatrix::run::events::TestSummary;
    use peermatrix::selection::planner::PlannedTest;
    use peermatrix::run::runner::{judge, Attempt};
    let mut a = app(false);
    a.run_tests = a.tests.clone();
    a.screen = Screen::Run;
    a.running_job = true;
    a.started = Some(Instant::now());
    let n = a.run_tests.len();
    let img = ImageResult { id: "go-v0.52".into(), fingerprint: "f".into(), outcome: "local-hit".into(), seconds: 0.1, size_mb: None, note: None };
    a.apply(Msg::Run(Ev::SessionStarted { schema: "s", tests: n, images: 2, workers: 2, cpus: 2, mem_mb: 8192, budget_reason: "cpus".into(), out_dir: "o".into() }));
    a.apply(Msg::Run(Ev::ImageReady { image: img }));
    a.apply(Msg::Run(Ev::ImagesDone { wall_s: 1.0, counts: BTreeMap::new() }));
    a.apply(Msg::Run(Ev::TestStarted { index: 0, name: a.run_tests[0].name.clone(), running: 1 }));
    assert_eq!(a.running.len(), 1);
    let pt = PlannedTest { test: a.run_tests[0].clone(), expect: None, legacy: None };
    let r = judge(&pt, vec![Attempt { outcome: "pass".into(), total_ms: 900.0, ..Default::default() }], &BTreeMap::new());
    a.apply(Msg::Run(Ev::TestFinished { index: 0, done: 1, total: n, test: TestSummary::of(&r), result: Some(Box::new(r)) }));
    a.apply(Msg::Run(Ev::Resources { elapsed_s: 2.0, cpu_pct: 37.5, mem_used_mb: 3072, mem_total_mb: 8192, running: 0, done: 1, total: n }));
    assert!(a.running.is_empty());
    assert_eq!(a.results[&0].verdict, "pass");
    a.apply(Msg::Run(Ev::TestStarted { index: 1, name: a.run_tests[1].name.clone(), running: 1 }));
    let t = render(&a, 140, 34);
    assert!(t.contains(&format!("1/{n} tests")), "{t}");
    assert!(t.contains("CPU 38%"), "{t}");
    assert!(t.contains("3.0 of 8.0 GB"), "{t}");
    assert!(t.contains("1 already here"), "{t}");
    assert!(t.contains("left"), "time left: {t}");
    assert!(t.contains(&format!("{} queued", n - 2)), "{t}");
    assert!(t.contains("idle"), "worker 2 is idle: {t}");
    // a failure, then the run ends: f reruns only what failed
    let pt = PlannedTest { test: a.run_tests[1].clone(), expect: None, legacy: None };
    let r = judge(&pt, vec![Attempt { outcome: "fail".into(), total_ms: 900.0, ..Default::default() }], &BTreeMap::new());
    assert!(super::run::is_failure(&r.verdict), "{}", r.verdict);
    a.apply(Msg::Run(Ev::TestFinished { index: 1, done: 2, total: n, test: TestSummary::of(&r), result: Some(Box::new(r)) }));
    key(&mut a, KeyCode::Char('f'));
    assert!(a.flash.as_deref().unwrap().contains("Wait for the run to end"));
    let mut c = BTreeMap::new();
    c.insert("pass".to_string(), 1);
    a.apply(Msg::Run(Ev::RunFinished { wall_s: 3.0, counts: c, failed_by_phase: BTreeMap::new(), out_dir: "o".into(), cancelled: false, exit_code: 0 }));
    assert!(a.phase.starts_with("Finished"));
    assert!(!a.running_job);
    assert!(render(&a, 140, 34).contains("f reruns the 1 failed"));
    a.img_busy = true; // keep the rerun from starting real containers; it gets as far as start_run
    key(&mut a, KeyCode::Char('f'));
    assert!(a.flash.as_deref().unwrap().contains("images are being fetched"), "{:?}", a.flash);
}

#[test]
fn matrix_screen() {
    let mut a = app(false);
    key(&mut a, KeyCode::Char('4'));
    assert_eq!(a.screen, Screen::Matrix);
    assert_eq!(a.mx_transport().map(String::as_str), Some("tcp"));
    let ids = a.mx_ids();
    assert_eq!(ids, ["go-v0.52", "rust-v0.56", "js-v3.x", "chromium-js-v3.x"], "the pick, in images.yaml order");
    let latest = a.store.latest_by_name();
    // go dials rust: newest run failed, though an older one passed
    assert_eq!(a.cell(&latest, "go-v0.52", "rust-v0.56"), (matrix::Cell::Fail, false));
    // rust dials go: flaky, on a rust image that has changed since
    assert_eq!(a.cell(&latest, "rust-v0.56", "go-v0.52"), (matrix::Cell::Flaky, true));
    // rust x rust has a yamux pass and no mplex result yet: passed so far, not a full ✓
    assert_eq!(a.cell(&latest, "rust-v0.56", "rust-v0.56"), (matrix::Cell::Partial, false));
    // js and go share tcp but have never run together
    assert_eq!(a.cell(&latest, "js-v3.x", "go-v0.52"), (matrix::Cell::NotRun, false));
    let t = render(&a, 140, 30);
    assert!(t.contains("4 x 4 implementations"), "{t}");
    assert!(t.contains("go-v0.52 dials go-v0.52"), "cursor starts top left: {t}");
    assert!(t.contains("on older images"), "{t}");

    // move to go dials rust: the cell pane shows the failed phase and the history
    key(&mut a, KeyCode::Right);
    let t = render(&a, 140, 30);
    assert!(t.contains("go-v0.52 dials rust-v0.56"), "{t}");
    assert!(t.contains("failed in handshake"), "{t}");
    assert!(t.contains("✗✓"), "newest first: {t}");

    // quic-v1 next: go and rust share it, js has none
    key(&mut a, KeyCode::Char('T'));
    assert_eq!(a.mx_transport().map(String::as_str), Some("quic-v1"));
    assert_eq!(a.cell(&a.store.latest_by_name(), "js-v3.x", "js-v3.x"), (matrix::Cell::None, false));
    key(&mut a, KeyCode::Char('t'));

    // all implementations: the legacy go-v0.45 joins and the cursor stays on the same pair
    key(&mut a, KeyCode::Char('a'));
    assert_eq!(a.mx_ids().len(), 5);
    assert_eq!((a.mx_ids()[a.mx_r].as_str(), a.mx_ids()[a.mx_c].as_str()), ("go-v0.52", "rust-v0.56"));
    // rust dials go-v0.45 over quic is known failing: skipped unless f
    let (tests, skipped) = {
        a.mx_t = a.items[1].iter().position(|t| t == "quic-v1").unwrap();
        a.cell_tests("rust-v0.56", "go-v0.45")
    };
    assert_eq!((tests.len(), skipped), (0, 1));
    assert_eq!(a.cell(&a.store.latest_by_name(), "rust-v0.56", "go-v0.45").0, matrix::Cell::Skipped);
    key(&mut a, KeyCode::Char('f'));
    assert_eq!(a.cell_tests("rust-v0.56", "go-v0.45").0.len(), 1);
    key(&mut a, KeyCode::Char('f'));
    key(&mut a, KeyCode::Char('a'));

    // marks, and what Enter would run
    a.mx_t = a.items[1].iter().position(|t| t == "tcp").unwrap();
    key(&mut a, KeyCode::Char(' '));
    key(&mut a, KeyCode::Down);
    key(&mut a, KeyCode::Char(' '));
    assert_eq!(a.mx_marked.len(), 2);
    assert!(render(&a, 140, 30).contains("Enter runs the 2 marked cells"));
    key(&mut a, KeyCode::Char('n'));
    assert!(a.mx_marked.is_empty());
    // a run already going: Enter says so and starts nothing
    a.running_job = true;
    key(&mut a, KeyCode::Char('r'));
    assert!(a.flash.as_deref().unwrap().contains("Wait"), "{:?}", a.flash);
    assert_eq!(a.screen, Screen::Matrix);
    // the row of rust over tcp: rust x go (noise, yamux) + rust x rust (2 muxers) + rust x js
    let row: usize = a.mx_ids().iter().map(|l| a.cell_tests("rust-v0.56", l).0.len()).sum();
    assert_eq!(row, 4);
}

/// A run with one hard failure (listen phase, retried), one flaky test, one expected failure
/// and one pass, with real log files.
fn failed_run(dir: &std::path::Path) -> Vec<TestResult> {
    use peermatrix::selection::planner::PlannedTest;
    use peermatrix::run::runner::{judge, Attempt};
    use peermatrix::selection::expectations::Expect;
    std::fs::create_dir_all(dir).unwrap();
    let all = model::enumerate(&suite().images);
    let t = |n: &str| all.iter().find(|t| t.name == n).unwrap().clone();
    let log = |name: &str, body: &str| {
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        p.to_str().unwrap().to_string()
    };
    let ids: BTreeMap<String, String> = [("go-v0.52", "sha256:1111aaaa2222bbbb3333"), ("rust-v0.56", "sha256:4444cccc5555dddd6666"), ("js-v3.x", "sha256:7777eeee8888ffff9999")].into_iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let fail = |n: u32| Attempt {
        test_key: format!("ab12cd3{n}"),
        outcome: "fail".into(),
        failed_phase: Some("listen".into()),
        dialer_exit: Some(1),
        listener_exit: Some(2),
        listen_ms: None,
        total_ms: 4200.0 + n as f64 * 100.0,
        note: Some("listener exited 2 before publishing its address".into()),
        dialer_log: log(&format!("js-v3.x_x_rust-v0.56.a{n}.dialer.log"), &format!("--- stdout ---\n\n--- stderr ---\nattempt {n}: timed out waiting for listener address\n")),
        listener_log: log(&format!("js-v3.x_x_rust-v0.56.a{n}.listener.log"), &format!("--- stdout ---\n\n--- stderr ---\nattempt {n}: Error: failed to bind 0.0.0.0:0\ncaused by: address family not supported\n")),
        ..Default::default()
    };
    let pass = |key: &str| Attempt { test_key: key.into(), outcome: "pass".into(), dialer_exit: Some(0), listener_exit: None, listen_ms: Some(310.0), total_ms: 1250.0, handshake_plus_one_rtt_ms: Some(12.4), ping_rtt_ms: Some(0.3), ..Default::default() };
    let p = |n: &str, e: Option<Expect>| PlannedTest { test: t(n), expect: e, legacy: None };
    let flaky_first = Attempt { test_key: "ee55ff66".into(), outcome: "fail".into(), failed_phase: Some("dial+handshake".into()), dialer_exit: Some(1), listener_exit: None, listen_ms: Some(280.0), total_ms: 2100.0, ..Default::default() };
    vec![
        judge(&p("js-v3.x x rust-v0.56 (tcp, noise, yamux)", None), vec![fail(0), fail(1)], &ids),
        judge(&p("rust-v0.56 x go-v0.52 (tcp, noise, yamux)", None), vec![flaky_first, pass("ee55ff67")], &ids),
        judge(&p("go-v0.52 x rust-v0.56 (quic-v1)", Some(Expect::KnownFail)), vec![Attempt { outcome: "fail".into(), failed_phase: Some("dial+handshake".into()), total_ms: 3000.0, ..Default::default() }], &ids),
        judge(&p("go-v0.52 x go-v0.52 (tcp, noise, yamux)", None), vec![pass("99887766")], &ids),
    ]
}

#[test]
fn failures_screen() {
    let dir = std::env::temp_dir().join(format!("pm-failures-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let exp = dir.join("expectations.yaml");
    let mut o = opts(None);
    o.expectations = Some(exp.to_str().unwrap().to_string());
    // nothing has run: the screen says where it would read from
    let mut a = App::with(suite(), o.clone(), probe(false));
    key(&mut a, KeyCode::Char('6'));
    assert_eq!(a.screen, Screen::Failures);
    assert!(render(&a, 140, 34).contains("Nothing has run yet"));

    // the last run in --out, before any run in this session
    let mut p = probe(false);
    p.last_results = failed_run(&dir);
    let mut a = App::with(suite(), o, p);
    key(&mut a, KeyCode::Char('6'));
    let names: Vec<&str> = a.fl_list().iter().map(|r| r.verdict.as_str()).collect();
    assert_eq!(names, ["fail", "flaky"], "needs a look: worst first, no pass or expected failure");
    let t = render(&a, 140, 34);
    assert!(t.contains("2 of 4 tests in the last run"), "{t}");
    assert!(t.contains("js-v3.x dials rust-v0.56 over tcp · noise · yamux"), "{t}");
    assert!(t.contains("--retries 0 --out runs/repro"), "the whole repro command fits: {t}");
    assert!(t.contains("fail, failed in listen"), "{t}");
    assert!(t.contains("dialer 7777eeee8888 · listener 4444cccc5555"), "image ids: {t}");
    assert!(t.contains("ab12cd31_listener_multiaddr"), "the last attempt's Redis key: {t}");
    assert!(t.contains("listener exited 2 before publishing"), "{t}");
    assert!(t.contains("attempt 1: timed out waiting"), "dialer log of the last attempt: {t}");
    assert!(t.contains("attempt 1: Error: failed to bind"), "listener log beside it: {t}");

    // Tab: the first attempt's logs
    key(&mut a, KeyCode::Tab);
    let t = render(&a, 140, 34);
    assert!(t.contains("attempt 0: Error: failed to bind"), "{t}");
    assert!(t.contains("ab12cd30_listener_multiaddr"), "{t}");

    // the repro command runs exactly this test again
    let r = a.fl_selected().unwrap().planned.test.clone();
    assert_eq!(a.repro(&r), "peermatrix run --repo . --image-template t-{id} --ids js-v3.x,rust-v0.56 --test-select 'js-v3.x x rust-v0.56 (tcp, noise, yamux)' --retries 0 --out runs/repro");
    key(&mut a, KeyCode::Char('c'));
    assert_eq!(a.clipboard.as_deref(), Some(a.repro(&r).as_str()));

    // m twice adds a known-fail rule for exactly this test; the screen shows it
    key(&mut a, KeyCode::Char('m'));
    assert!(a.flash.as_deref().unwrap().contains("Press m again"), "{:?}", a.flash);
    assert!(!exp.exists(), "nothing written on the first m");
    key(&mut a, KeyCode::Char('m'));
    assert!(a.flash.as_deref().unwrap().starts_with("Added to"), "{:?}", a.flash);
    let written = std::fs::read_to_string(&exp).unwrap();
    assert!(written.contains("dialer: js-v3.x") && written.contains("expect: known-fail"), "{written}");
    assert!(render(&a, 140, 34).contains("Expected  to fail (marked in peermatrix on"));
    // a run started from here would plan it as known-fail
    let plan = a.suite.plan(&model::Selection { selected: vec![r.clone()], ignored: vec![], impls: vec![], transports: vec![], secure: vec![], muxers: vec![] }, Some(&a.expectations));
    assert_eq!(plan.tests[0].expect, Some(peermatrix::selection::expectations::Expect::KnownFail));
    // another key between the two presses cancels; m twice takes the rule out again
    key(&mut a, KeyCode::Char('m'));
    key(&mut a, KeyCode::Char('j'));
    key(&mut a, KeyCode::Char('k'));
    key(&mut a, KeyCode::Char('m'));
    assert!(a.flash.as_deref().unwrap().contains("Press m again"), "{:?}", a.flash);
    key(&mut a, KeyCode::Char('m'));
    assert!(a.expectations.lookup(&r).is_none());
    assert_eq!(std::fs::read_to_string(&exp).unwrap(), "rules:\n");

    // v: every test; a pass cannot be marked
    key(&mut a, KeyCode::Char('v'));
    key(&mut a, KeyCode::Char('v'));
    assert_eq!(a.fl_list().len(), 4);
    key(&mut a, KeyCode::Char('G'));
    for _ in 0..3 {
        key(&mut a, KeyCode::Down);
    }
    assert_eq!(a.fl_selected().unwrap().verdict, "pass");
    key(&mut a, KeyCode::Char('m'));
    assert!(a.flash.as_deref().unwrap().contains("Only a failing test"), "{:?}", a.flash);
    // r reruns this one test (blocked here by a pretend image job, so no containers start)
    a.img_busy = true;
    key(&mut a, KeyCode::Char('r'));
    assert!(a.flash.as_deref().unwrap().contains("images are being fetched"), "{:?}", a.flash);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn run_screen_enter_opens_the_test_on_the_failures_screen() {
    let dir = std::env::temp_dir().join(format!("pm-failures-run-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut a = app(false);
    let rs = failed_run(&dir);
    a.run_tests = rs.iter().map(|r| r.planned.test.clone()).collect();
    for (i, r) in rs.into_iter().enumerate() {
        a.results.insert(i, r);
    }
    a.screen = Screen::Run;
    // the pass (last row): the list widens to every test to show it
    a.run_cursor = 3;
    key(&mut a, KeyCode::Enter);
    assert_eq!(a.screen, Screen::Failures);
    assert_eq!(a.fl_selected().unwrap().verdict, "pass");
    assert_eq!(a.fl_filter, 2);
    let t = render(&a, 140, 34);
    assert!(t.contains("in this run"), "{t}");
    assert!(t.contains("hs+rtt") && t.contains("12 ms"), "{t}");
    // Esc goes back to the run
    key(&mut a, KeyCode::Esc);
    assert_eq!(a.screen, Screen::Run);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn base64_matches_the_standard_alphabet() {
    use super::failures::base64;
    assert_eq!(base64(b""), "");
    assert_eq!(base64(b"ab"), "YWI=");
    assert_eq!(base64(b"hello"), "aGVsbG8=");
    assert_eq!(base64(b"peermatrix run --ids a,b"), "cGVlcm1hdHJpeCBydW4gLS1pZHMgYSxi");
}

/// Five tests over several runs: one flaky on the same images, one that broke when the rust
/// image changed, one fixed by a new go image, one always passing, one always failing.
fn history_store() -> ResultStore {
    let all = model::enumerate(&suite().images);
    let t0 = 1_797_436_800.0; // 2026-12-16 16:00:00 UTC
    let row = |name: &str, verdict: &str, run: usize, d: &str, l: &str| {
        let at = t0 + run as f64 * 600.0;
        let tries: Vec<&str> = if verdict == "flaky" { vec!["fail", "pass"] } else if verdict == "pass" { vec!["pass"] } else { vec![verdict, verdict] };
        store::StoredResult {
            key: name.into(),
            name: name.into(),
            verdict: verdict.into(),
            finished_unix: at,
            run: Some(at - 60.0),
            test: all.iter().find(|t| t.name == name).cloned(),
            dialer_fp: Some(d.repeat(16)),
            listener_fp: Some(l.repeat(16)),
            failed_phase: (verdict == "fail").then(|| "dial+handshake".to_string()),
            attempts: tries.into_iter().map(|o| store::StoredAttempt { outcome: o.into(), total_ms: 1200.0 }).collect(),
        }
    };
    let (flaky, broke, fixed, ok, bad) = (
        "go-v0.52 x rust-v0.56 (tcp, noise, yamux)",
        "rust-v0.56 x go-v0.52 (tcp, noise, yamux)",
        "go-v0.52 x go-v0.52 (tcp, tls, yamux)",
        "rust-v0.56 x rust-v0.56 (tcp, noise, yamux)",
        "js-v3.x x js-v3.x (tcp, noise, yamux)",
    );
    let mut rows = vec![];
    for (i, v) in ["pass", "fail", "pass", "flaky"].iter().enumerate() {
        rows.push(row(flaky, v, i, "1", "2"));
    }
    for (i, (v, d)) in [("pass", "2"), ("pass", "2"), ("fail", "9"), ("fail", "9")].iter().enumerate() {
        rows.push(row(broke, v, i, d, "1"));
    }
    for (i, (v, d)) in [("fail", "8"), ("fail", "8"), ("pass", "1"), ("pass", "1")].iter().enumerate() {
        rows.push(row(fixed, v, i, d, d));
    }
    for i in 0..4 {
        rows.push(row(ok, "pass", i, "2", "2"));
        rows.push(row(bad, "timeout", i, "3", "3"));
    }
    ResultStore::from_rows("test-store.jsonl", rows)
}

#[test]
fn history_screen() {
    // nothing saved yet
    let mut p = probe(false);
    p.store = ResultStore::from_rows("nowhere.jsonl", vec![]);
    let mut a = App::with(suite(), opts(None), p);
    key(&mut a, KeyCode::Char('7'));
    assert!(render(&a, 140, 34).contains("No results saved yet"));

    let mut p = probe(false);
    p.store = history_store();
    let mut a = App::with(suite(), opts(None), p);
    key(&mut a, KeyCode::Char('7'));
    let words = |a: &App| a.hi_list().0.iter().map(|h| h.status.word()).collect::<Vec<_>>();
    assert_eq!(words(&a), ["flaky", "broke", "failing"], "needs a look, most urgent first");
    let t = render(&a, 140, 34);
    assert!(t.contains("3 of 5 tests · 4 runs since 12-16 15:59"), "{t}");
    assert!(t.contains("flaky 2/4"), "{t}");
    assert!(t.contains("failed and passed on the same images: 2 of 4 runs on these images did not pass cleanly"), "{t}");
    assert!(t.contains("✓✗✓~"), "trail, oldest to newest: {t}");
    assert!(t.contains("since 12-16 16:20, the rust-v0.56 image changed (dialer)"), "{t}");
    assert!(t.contains("fail, pass"), "the flaky run's attempts: {t}");

    // the broken test, run by run: the row where the image changed is marked
    key(&mut a, KeyCode::Down);
    let t = render(&a, 140, 34);
    assert!(t.contains("← image changed"), "{t}");
    assert!(t.contains("99999999  11111111"), "{t}");

    // filters
    key(&mut a, KeyCode::Char('v'));
    assert_eq!(words(&a), ["flaky"]);
    key(&mut a, KeyCode::Char('v'));
    assert_eq!(words(&a), ["broke", "fixed"]);
    key(&mut a, KeyCode::Down);
    assert!(render(&a, 140, 34).contains("passing since 12-16 16:20, when the go-v0.52 image changed"));
    key(&mut a, KeyCode::Char('v'));
    assert_eq!(words(&a), ["flaky", "broke", "failing", "fixed", "passing"]);

    // reruns go through the same queue as every other run
    a.img_busy = true;
    key(&mut a, KeyCode::Char('R'));
    assert!(a.flash.as_deref().unwrap().contains("Wait: images are being fetched"));
    key(&mut a, KeyCode::Char('r'));
    assert!(a.flash.as_deref().unwrap().contains("Wait"));
    assert_eq!(a.screen, Screen::History);
}

#[test]
fn presets_save_load_and_remove() {
    let mut a = app(true);
    // the built-ins are there from the start; the default pick is `latest`
    assert_eq!(a.presets.all.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["latest", "latest-tcp"]);
    key(&mut a, KeyCode::Char('2'));
    assert_eq!(a.current_preset(), Some("latest"));
    let t = render(&a, 120, 32);
    assert!(t.contains("preset latest") && t.contains("peermatrix run --preset latest"), "{t}");

    // narrow the pick to tcp on go and rust, then save it under a name
    a.on[0] = ["go-v0.52", "rust-v0.56"].iter().map(|s| s.to_string()).collect();
    a.on[1] = ["tcp".to_string()].into_iter().collect();
    a.recount();
    let n = a.tests.len();
    assert_eq!(a.current_preset(), None);
    key(&mut a, KeyCode::Char('s'));
    for c in "go rust!".chars() {
        key(&mut a, KeyCode::Char(c)); // the space and ! are not allowed in a name and are dropped
    }
    key(&mut a, KeyCode::Backspace);
    for c in "t-tcp".chars() {
        key(&mut a, KeyCode::Char(c));
    }
    // while typing, the global keys type instead: q does not quit, 1 does not switch screens
    assert!(key(&mut a, KeyCode::Char('q')));
    key(&mut a, KeyCode::Backspace);
    assert_eq!(a.prompt.as_deref(), Some("gorust-tcp"));
    let t = render(&a, 120, 32);
    assert!(t.contains("Save this pick as: gorust-tcp█"), "{t}");
    key(&mut a, KeyCode::Enter);
    assert!(a.prompt.is_none());
    let f = a.flash.clone().unwrap();
    assert!(f.starts_with(&format!("Saved preset gorust-tcp ({n} tests)")) && f.contains("peermatrix run --preset gorust-tcp"), "{f}");
    assert_eq!(a.current_preset(), Some("gorust-tcp"));
    // the file is what `peermatrix run --preset` reads
    let file = std::fs::read_to_string(&a.presets.path).unwrap();
    assert!(file.contains("name: gorust-tcp") && file.contains("- tcp"), "{file}");
    let back = Presets::load(&a.presets.path, &a.suite.images).unwrap();
    assert_eq!(back.get("gorust-tcp").unwrap().tests(&a.suite.images).len(), n);

    // a built-in name can't be taken; the prompt stays open to fix it
    key(&mut a, KeyCode::Char('s'));
    for c in "latest".chars() {
        key(&mut a, KeyCode::Char(c));
    }
    key(&mut a, KeyCode::Enter);
    assert!(a.prompt.is_some() && a.flash.as_deref().unwrap().contains("built-in"), "{:?}", a.flash);
    key(&mut a, KeyCode::Esc);
    assert!(a.prompt.is_none());
    assert_eq!(a.screen, Screen::Impls, "Esc closes the prompt, not the screen");

    // load `latest` from Home: p, then Enter
    key(&mut a, KeyCode::Char('1'));
    key(&mut a, KeyCode::Char('p'));
    let t = render(&a, 120, 32);
    assert!(t.contains("gorust-tcp") && t.contains("built in") && t.contains("● gorust-tcp"), "{t}");
    assert_eq!(a.picker.as_ref().unwrap().cursor, 2, "opens on the preset of the current pick");
    key(&mut a, KeyCode::Up);
    key(&mut a, KeyCode::Up);
    key(&mut a, KeyCode::Enter);
    assert_eq!(a.screen, Screen::Impls);
    assert_eq!(a.current_preset(), Some("latest"));
    assert!(a.flash.as_deref().unwrap().starts_with("Loaded preset latest"));

    // x removes a saved preset on the second press; built-ins stay
    key(&mut a, KeyCode::Char('p'));
    key(&mut a, KeyCode::Char('x'));
    assert!(a.flash.as_deref().unwrap().contains("built-in"));
    key(&mut a, KeyCode::End); // not a picker key: nothing happens
    key(&mut a, KeyCode::Down);
    key(&mut a, KeyCode::Down);
    key(&mut a, KeyCode::Char('x'));
    assert!(a.flash.as_deref().unwrap().contains("Press x again"));
    assert_eq!(a.presets.all.len(), 3);
    key(&mut a, KeyCode::Char('x'));
    assert_eq!(a.presets.all.len(), 2);
    assert!(!std::fs::read_to_string(&a.presets.path).unwrap().contains("gorust-tcp"));
    key(&mut a, KeyCode::Esc);
    assert!(a.picker.is_none());
    assert_eq!(a.screen, Screen::Impls);
}

#[test]
fn a_preset_with_gone_ids_says_so() {
    let path = temp_presets();
    std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
    std::fs::write(&path, "presets:\n- name: old\n  ids: [go-v0.52, go-v0.40]\n  transports: [tcp]\n").unwrap();
    let mut o = opts(None);
    o.presets = Some(path);
    let mut a = App::with(suite(), o, probe(false));
    a.apply_preset("old");
    let f = a.flash.clone().unwrap();
    assert!(f.contains("go-v0.40") && f.contains("not in images.yaml"), "{f}");
    assert_eq!(a.on[0].iter().collect::<Vec<_>>(), ["go-v0.52"]);
    assert_eq!(a.on[1].iter().collect::<Vec<_>>(), ["tcp"]);
    // a file that can't be read still leaves the built-ins, and says why
    let path = temp_presets();
    std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
    std::fs::write(&path, "presets: [this is not a preset").unwrap();
    let mut o = opts(None);
    o.presets = Some(path);
    let a = App::with(suite(), o, probe(false));
    assert_eq!(a.presets.all.len(), 2);
    assert!(a.flash.as_deref().unwrap().contains("Presets file not read"), "{:?}", a.flash);
}


fn type_in(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, KeyCode::Char(c));
    }
}

/// `:` finds an action of another screen by words in any order, goes there and does it.
#[test]
fn palette_finds_and_does_an_action() {
    let mut a = app(true);
    key(&mut a, KeyCode::Char(':'));
    assert!(a.palette.is_some());
    // while it is open, keys type: q does not quit, 3 does not switch screens
    assert!(key(&mut a, KeyCode::Char('q')));
    key(&mut a, KeyCode::Backspace);
    type_in(&mut a, "rescan IMAGES");
    let ms = a.palette_matches();
    assert_eq!(ms.len(), 1, "{:?}", ms.iter().map(|c| &c.label).collect::<Vec<_>>());
    assert_eq!(ms[0].label, "Images: rescan");
    // another screen's key is shown with that screen's number: r on Home does nothing
    assert_eq!(ms[0].hint, "3 r");
    let t = render(&a, 120, 24);
    assert!(t.contains(": rescan IMAGES█") && t.contains("Images: rescan"), "{t}");
    assert!(key(&mut a, KeyCode::Enter));
    assert!(a.palette.is_none());
    assert_eq!(a.screen, Screen::Images);
    assert_eq!(a.flash.as_deref(), Some("Looking at local images again"));
    // Esc from there goes back to where the palette was opened
    key(&mut a, KeyCode::Esc);
    assert_eq!(a.screen, Screen::Home);
}

#[test]
fn palette_keys_presets_and_quit() {
    let mut a = app(true);
    key(&mut a, KeyCode::Char('2'));
    // the current screen's actions come first, so an empty palette opens on them
    key(&mut a, KeyCode::Char(':'));
    assert!(a.palette_matches()[0].label.starts_with("Implementations: "));
    // a split binding gives one action per key
    type_in(&mut a, "select none");
    let ms = a.palette_matches();
    assert_eq!(ms[0].label, "Implementations: select none in the focused list");
    assert_eq!(ms[0].hint, "n");
    key(&mut a, KeyCode::Enter);
    assert!(a.on[0].is_empty());
    // presets load by name
    key(&mut a, KeyCode::Char(':'));
    type_in(&mut a, "preset tcp");
    key(&mut a, KeyCode::Enter);
    assert_eq!(a.current_preset(), Some("latest-tcp"));
    // nothing matching: Enter says so and keeps the app open
    key(&mut a, KeyCode::Char(':'));
    type_in(&mut a, "zzz");
    assert!(a.palette_matches().is_empty());
    assert!(render(&a, 120, 24).contains("Nothing matches"));
    assert!(key(&mut a, KeyCode::Enter));
    assert_eq!(a.flash.as_deref(), Some("Nothing matches that"));
    // Esc closes without doing anything
    key(&mut a, KeyCode::Char(':'));
    type_in(&mut a, "quit");
    key(&mut a, KeyCode::Esc);
    assert!(a.palette.is_none());
    assert_eq!(a.screen, Screen::Impls);
    // Quit from the palette quits
    key(&mut a, KeyCode::Char(':'));
    type_in(&mut a, "quit");
    assert!(!key(&mut a, KeyCode::Enter));
}

#[test]
fn palette_is_careful_with_what_it_cannot_show() {
    let mut a = app(true);
    // `:` Enter with nothing typed or moved does nothing (Matrix's first action is a run)
    key(&mut a, KeyCode::Char('4'));
    key(&mut a, KeyCode::Char(':'));
    assert!(key(&mut a, KeyCode::Enter));
    assert!(a.palette.is_some() && a.run_tests.is_empty());
    key(&mut a, KeyCode::Esc);
    // removing images from another screen needs a selection, not the unseen highlighted image
    key(&mut a, KeyCode::Char(':'));
    type_in(&mut a, "remove selected");
    assert_eq!(a.palette_matches()[0].label, "Images: remove the selected images from this machine");
    key(&mut a, KeyCode::Enter);
    assert_eq!(a.screen, Screen::Images);
    assert!(a.flash.as_deref().unwrap().starts_with("Select images here first"), "{:?}", a.flash);
    assert!(a.img_job.is_none());
    // `:` while the help is open closes it and opens the palette
    key(&mut a, KeyCode::Char('?'));
    key(&mut a, KeyCode::Char(':'));
    assert!(!a.help && a.palette.is_some());
    key(&mut a, KeyCode::Esc);
    // on a short terminal the list is cut to fit, and the highlighted row stays in view
    key(&mut a, KeyCode::Char(':'));
    for _ in 0..11 {
        key(&mut a, KeyCode::Down);
    }
    let pick = a.palette_matches()[11].label.clone();
    let t = render(&a, 100, 15);
    assert!(t.contains(&pick[..pick.len().min(60)]) && t.contains("Esc close"), "{t}");
}

#[test]
fn palette_cannot_open_the_live_run_before_a_run() {
    let mut a = app(true);
    key(&mut a, KeyCode::Char(':'));
    type_in(&mut a, "live run follow");
    key(&mut a, KeyCode::Enter);
    assert_eq!(a.screen, Screen::Home);
    assert!(a.flash.as_deref().unwrap().starts_with("No run yet"), "{:?}", a.flash);
}

/// Every "x / y" binding has its two actions named, and every other single key is offered.
#[test]
fn palette_covers_every_key() {
    for (_, s, _) in keymap::SCREENS {
        for b in keymap::for_screen(*s) {
            if b.keys.contains(" / ") {
                assert!(keymap::split(*s, b.keys).is_some(), "{:?} {} has no entry in keymap::SPLITS", s, b.keys);
                assert_eq!(palette::actions(*s, b).len(), 2, "{:?} {}", s, b.keys);
            }
        }
    }
    for (s, keys, _) in keymap::SPLITS {
        assert!(keymap::for_screen(*s).iter().any(|b| b.keys == *keys), "SPLITS has {s:?} {keys}, which the keymap no longer has");
    }
}

#[test]
fn o_opens_the_last_report() {
    let dir = std::env::temp_dir().join(format!("peermatrix-tui-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut a = app(false);
    a.opts.out = dir.to_string_lossy().into_owned();
    a.open_file = |_| Ok(());
    // nothing there yet
    key(&mut a, KeyCode::Char('o'));
    assert!(a.flash.as_deref().unwrap().starts_with("No report yet"), "{:?}", a.flash);
    // a run from before reports: the page is written from results.json, then opened
    std::fs::write(dir.join("results.json"), r#"{"schema":"peermatrix/results/v1","lane":"full","started_unix":0,"wall_s":1,"workers":1,"host_cpus":1,"tests":[]}"#).unwrap();
    key(&mut a, KeyCode::Char('o'));
    assert!(a.flash.as_deref().unwrap().starts_with("Asked the browser to open"), "{:?}", a.flash);
    assert!(dir.join("report.html").exists());
    // the browser could not start
    a.open_file = |_| anyhow::bail!("could not start xdg-open");
    key(&mut a, KeyCode::Char('o'));
    assert_eq!(a.flash.as_deref(), Some("could not start xdg-open"));
    // during a run there is no report yet
    a.running_job = true;
    key(&mut a, KeyCode::Char('o'));
    assert!(a.flash.as_deref().unwrap().contains("when the run finishes"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// The commands the TUI offers to copy, read back by a real shell: every value is one word,
/// whatever images.yaml or a results file put in it.
#[test]
fn copied_commands_are_safe_to_paste() {
    let words = |cmd: &str| -> Vec<String> {
        let script = cmd.replacen("peermatrix run", "printf '%s\\n'", 1);
        let o = std::process::Command::new("sh").args(["-c", &script]).output().unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{cmd}");
        String::from_utf8(o.stdout).unwrap().lines().map(String::from).collect()
    };
    let after = |w: &[String], flag: &str| w[w.iter().position(|x| x == flag).unwrap() + 1].clone();
    let evil = "x; echo $(id) `id` 'q' {a,b} *";

    let mut a = App::with(suite(), opts(None), probe(false));
    let t = TestCase { name: format!("{evil} x go"), dialer: evil.into(), listener: "go-v0.52".into(), transport: "tcp".into(), secure: None, muxer: None };
    let w = words(&a.repro(&t));
    assert_eq!(after(&w, "--ids"), format!("{evil},go-v0.52"));
    assert_eq!(after(&w, "--test-select"), t.name);

    a.items[1] = vec!["tcp".into(), evil.into(), "ws".into()];
    a.on[1] = [evil.to_string(), "ws".to_string()].into();
    let w = words(&a.command_line());
    assert!(after(&w, "--transport-select").contains(evil), "{w:?}");

    // a pasted Ctrl-C, Ctrl-U, newline or end-of-paste marker would act before the shell sees quotes
    assert_eq!(sh_quote("a\x03b\x15c\nd\x1b[201~\u{9b}"), "'a?b?c?d?[201~?'");
}
