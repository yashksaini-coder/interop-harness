//! Runner: executes planned tests against existing unified-testing images using the same
//! env/Redis contract, but with plain `docker run` (no compose file per test), one shared
//! network + Redis, and a Redis MONITOR tap that timestamps each test's phases.
//! Legacy images (old lowercase env vars and the fixed `listenerAddr` key) get unified-testing's
//! own redis-proxy as a third container for that test, which rewrites the key for the shared Redis.
use crate::run::events::{sample_resources, Event, Progress, Sink, TestSummary};
use crate::selection::expectations::Expect;
use crate::selection::planner::{Plan, PlannedTest};
use crate::results::store::now;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const NET: &str = "peermatrix-net";
pub const REDIS: &str = "peermatrix-redis";

#[derive(Clone)]
pub struct RunConfig {
    pub workers: usize,
    pub timeout_s: u64,
    pub image_template: String,
    pub out_dir: String,
    pub retries: u32,
    pub redis_image: String,
    /// Implementations marked `legacy: true` in images.yaml
    pub legacy: BTreeSet<String>,
    /// unified-testing's redis-proxy image (lib/redis-proxy)
    pub proxy_image: String,
    /// How often to report machine load while tests run
    pub sample_every: Duration,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Attempt {
    pub test_key: String,
    pub outcome: String, // pass | fail | timeout | unsupported | infra
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_phase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
    pub dialer_exit: Option<i64>,
    pub listener_exit: Option<i64>,
    /// ms from start until the listener published its address in Redis
    pub listen_ms: Option<f64>,
    /// ms from start until the dialer exited
    pub total_ms: f64,
    /// app-reported
    pub handshake_plus_one_rtt_ms: Option<f64>,
    pub ping_rtt_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub dialer_log: String,
    pub listener_log: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestResult {
    #[serde(flatten)]
    pub planned: PlannedTest,
    /// pass | fail | flaky | known-fail | xpass | unsupported | timeout | infra | not-run
    pub verdict: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_phase: Option<String>,
    pub attempts: Vec<Attempt>,
    pub dialer_image: Option<String>,
    pub listener_image: Option<String>,
}

pub fn docker(args: &[&str]) -> Result<(i32, String, String)> {
    let o = Command::new("docker").args(args).output().context("running docker")?;
    Ok((o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string()))
}

pub fn image_ids(template: &str, ids: &[String]) -> BTreeMap<String, String> {
    let mut by_name = HashMap::new();
    if let Ok((_, out, _)) = docker(&["images", "--no-trunc", "--format", "{{.Repository}}:{{.Tag}} {{.ID}}"]) {
        for l in out.lines() {
            if let Some((n, id)) = l.split_once(' ') {
                by_name.insert(n.to_string(), id.to_string());
                if let Some(base) = n.strip_suffix(":latest") {
                    by_name.insert(base.to_string(), id.to_string());
                }
            }
        }
    }
    ids.iter().filter_map(|i| by_name.get(&template.replace("{id}", i)).map(|x| (i.clone(), x.clone()))).collect()
}

/// Redis MONITOR tap: test_key -> [(command, unix_ts)]
type Events = Arc<Mutex<HashMap<String, Vec<(String, f64)>>>>;

fn start_monitor(port: u16) -> Result<Events> {
    let ev: Events = Arc::new(Mutex::new(HashMap::new()));
    let mut s = TcpStream::connect(("127.0.0.1", port))?;
    s.write_all(b"MONITOR\r\n")?;
    let ev2 = ev.clone();
    std::thread::spawn(move || {
        let r = BufReader::new(s);
        for line in r.lines().map_while(|l| l.ok()) {
            // +1734254400.123456 [0 172.18.0.3:51234] "RPUSH" "ab12cd34_listener_multiaddr" "/ip4/..."
            let Some(rest) = line.strip_prefix('+') else { continue };
            let Some((ts, rest)) = rest.split_once(' ') else { continue };
            let Ok(ts) = ts.parse::<f64>() else { continue };
            let quoted: Vec<&str> = rest.split('"').skip(1).step_by(2).collect();
            if quoted.len() < 2 {
                continue;
            }
            let cmd = quoted[0].to_uppercase();
            for a in &quoted[1..] {
                if a.len() > 9 && a.as_bytes()[8] == b'_' && a[..8].chars().all(|c| c.is_ascii_hexdigit()) {
                    ev2.lock().unwrap().entry(a[..8].to_string()).or_default().push((format!("{cmd} {}", &a[9..]), ts));
                    break;
                }
            }
        }
    });
    Ok(ev)
}

pub fn setup(cfg: &RunConfig) -> Result<u16> {
    let _ = docker(&["network", "create", NET]);
    let _ = docker(&["rm", "-f", REDIS]);
    let (c, _, e) = docker(&["run", "-d", "--name", REDIS, "--network", NET, "-p", "127.0.0.1::6379", &cfg.redis_image, "redis-server", "--save", "", "--appendonly", "no"])?;
    if c != 0 {
        bail!("starting redis: {e}");
    }
    let (_, out, _) = docker(&["port", REDIS, "6379/tcp"])?;
    let port: u16 = out.lines().next().and_then(|l| l.rsplit(':').next()).and_then(|p| p.trim().parse().ok()).context("redis port")?;
    for _ in 0..50 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            let (c, out, _) = docker(&["exec", REDIS, "redis-cli", "ping"])?;
            if c == 0 && out.contains("PONG") {
                return Ok(port);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    bail!("redis did not come up")
}

pub fn teardown() {
    let _ = docker(&["rm", "-f", REDIS]);
    let _ = docker(&["network", "rm", NET]);
}

fn env_args(t: &PlannedTest, is_dialer: bool, key: &str, proxy: Option<&str>) -> Vec<String> {
    if let Some(p) = proxy {
        // Legacy contract: lowercase names, Redis reached through the per-test proxy.
        let mut e = vec![format!("is_dialer={is_dialer}"), "ip=0.0.0.0".to_string(), format!("redis_addr={p}:6379"), format!("transport={}", t.test.transport)];
        if let Some(s) = &t.test.secure {
            e.push(format!("security={s}"));
        }
        if let Some(m) = &t.test.muxer {
            e.push(format!("muxer={m}"));
        }
        return e.into_iter().flat_map(|x| ["-e".to_string(), x]).collect();
    }
    let mut e = vec![
        format!("IS_DIALER={is_dialer}"),
        format!("REDIS_ADDR={REDIS}:6379"),
        format!("TEST_KEY={key}"),
        format!("TRANSPORT={}", t.test.transport),
        "LISTENER_IP=0.0.0.0".to_string(),
        "DEBUG=false".to_string(),
    ];
    if let Some(s) = &t.test.secure {
        e.push(format!("SECURE_CHANNEL={s}"));
    }
    if let Some(m) = &t.test.muxer {
        e.push(format!("MUXER={m}"));
    }
    e.into_iter().flat_map(|x| ["-e".to_string(), x]).collect()
}

fn parse_latency(stdout: &str) -> (Option<f64>, Option<f64>) {
    let num = |key: &str| -> Option<f64> {
        for l in stdout.lines() {
            let l = l.trim().trim_matches(|c| c == '{' || c == '}' || c == ',');
            for part in l.split(',') {
                let part = part.trim().replace('"', "");
                if let Some((k, v)) = part.split_once(':') {
                    if k.trim() == key {
                        if let Ok(x) = v.trim().parse::<f64>() {
                            return Some(x);
                        }
                    }
                }
            }
        }
        None
    };
    (num("handshake_plus_one_rtt").or_else(|| num("handshakePlusOneRTTMillis")), num("ping_rtt").or_else(|| num("pingRTTMilllis")).or_else(|| num("pingRTTMillis")))
}

const UNSUPPORTED_HINTS: &[&str] = &["unsupported transport", "not supported", "unsupported secure", "unsupported muxer", "unknown transport", "invalid transport"];

fn slug(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' }).collect()
}

fn run_once(cfg: &RunConfig, t: &PlannedTest, attempt: u32, nonce: &str, events: &Events) -> Attempt {
    let mut h = Sha256::new();
    h.update(format!("{}#{attempt}#{nonce}", t.test.name));
    let key = crate::images::fingerprint::hex::encode(&h.finalize()[..])[..8].to_string();
    let (ln, dn, pn) = (format!("peermatrix-{key}-l"), format!("peermatrix-{key}-d"), format!("peermatrix-{key}-p"));
    let (dl, ll) = (cfg.legacy.contains(&t.test.dialer), cfg.legacy.contains(&t.test.listener));
    let logbase = format!("{}/logs/{}.a{attempt}", cfg.out_dir, slug(&t.test.name));
    let mut a = Attempt { test_key: key.clone(), dialer_log: format!("{logbase}.dialer.log"), listener_log: format!("{logbase}.listener.log"), ..Default::default() };
    let start = Instant::now();
    let start_unix = now();
    let run = |name: &str, dialer: bool, image: &str, legacy: bool| -> Result<(i32, String, String)> {
        let mut args: Vec<String> = vec!["run".into(), "-d".into(), "--init".into(), "--name".into(), name.into(), "--network".into(), NET.into()];
        args.extend(env_args(t, dialer, &key, if legacy { Some(pn.as_str()) } else { None }));
        args.push(image.into());
        let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        docker(&refs)
    };
    let li = cfg.image_template.replace("{id}", &t.test.listener);
    let di = cfg.image_template.replace("{id}", &t.test.dialer);
    let cleanup = || {
        let _ = docker(&["rm", "-f", "-v", &ln, &dn, &pn]);
    };
    if dl || ll {
        let env_key = format!("TEST_KEY={key}");
        let env_addr = format!("REDIS_ADDR={REDIS}:6379");
        match docker(&["run", "-d", "--name", &pn, "--network", NET, "-e", &env_key, "-e", &env_addr, &cfg.proxy_image]) {
            Ok((0, _, _)) => {
                // wait until the proxy says it is listening (it binds in milliseconds)
                for _ in 0..40 {
                    if docker(&["logs", &pn]).map(|(_, o, e)| (o + &e).contains("listening")).unwrap_or(false) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            Ok((_, _, e)) => {
                a.outcome = "infra".into();
                a.note = Some(format!("redis proxy start: {}", e.trim()));
                cleanup();
                return a;
            }
            Err(e) => {
                a.outcome = "infra".into();
                a.note = Some(e.to_string());
                return a;
            }
        }
    }
    match run(&ln, false, &li, ll) {
        Ok((0, _, _)) => {}
        Ok((_, _, e)) => {
            a.outcome = "infra".into();
            a.note = Some(format!("listener start: {}", e.trim()));
            cleanup();
            return a;
        }
        Err(e) => {
            a.outcome = "infra".into();
            a.note = Some(e.to_string());
            return a;
        }
    }
    if let Ok((c, _, e)) = run(&dn, true, &di, dl) {
        if c != 0 {
            a.outcome = "infra".into();
            a.note = Some(format!("dialer start: {}", e.trim()));
            cleanup();
            return a;
        }
    }
    // wait for the dialer, bounded
    let mut timed_out = false;
    let mut child = Command::new("docker").args(["wait", &dn]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().expect("docker wait");
    let deadline = Instant::now() + Duration::from_secs(cfg.timeout_s);
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        if Instant::now() > deadline {
            timed_out = true;
            let _ = child.kill();
            let _ = docker(&["kill", &dn]);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    a.total_ms = start.elapsed().as_secs_f64() * 1000.0;
    let inspect = |n: &str| -> (Option<i64>, bool) {
        match docker(&["inspect", "-f", "{{.State.ExitCode}} {{.State.Running}}", n]) {
            Ok((0, out, _)) => {
                let mut it = out.split_whitespace();
                (it.next().and_then(|x| x.parse().ok()), it.next() == Some("true"))
            }
            _ => (None, false),
        }
    };
    let (dexit, _) = inspect(&dn);
    let (lexit, lrunning) = inspect(&ln);
    a.dialer_exit = if timed_out { None } else { dexit };
    a.listener_exit = if lrunning { None } else { lexit };
    let (_, dout, derr) = docker(&["logs", &dn]).unwrap_or_default();
    let (_, lout, lerr) = docker(&["logs", &ln]).unwrap_or_default();
    cleanup();
    let _ = std::fs::write(&a.dialer_log, format!("--- stdout ---\n{dout}\n--- stderr ---\n{derr}"));
    let _ = std::fs::write(&a.listener_log, format!("--- stdout ---\n{lout}\n--- stderr ---\n{lerr}"));
    let (hs, ping) = parse_latency(&dout);
    a.handshake_plus_one_rtt_ms = hs;
    a.ping_rtt_ms = ping;
    let ev = events.lock().unwrap().get(&key).cloned().unwrap_or_default();
    let listen_ts = ev.iter().find(|(c, _)| c.ends_with("listener_multiaddr") && (c.starts_with("RPUSH") || c.starts_with("LPUSH") || c.starts_with("SET"))).map(|(_, ts)| *ts);
    a.listen_ms = listen_ts.map(|ts| ((ts - start_unix) * 1000.0).max(0.0));
    let listened = a.listen_ms.is_some();
    let lower = |s: &str| s.chars().rev().take(4000).collect::<String>().chars().rev().collect::<String>().to_lowercase();
    let hint = |s: &str| UNSUPPORTED_HINTS.iter().find(|h| lower(s).contains(*h)).map(|h| h.to_string());

    if timed_out {
        a.outcome = "timeout".into();
        a.failed_phase = Some(if !listened { "listen" } else if hs.is_none() { "dial+handshake" } else { "ping" }.into());
    } else if (a.dialer_exit == Some(0) || a.dialer_exit == Some(143)) && hs.is_some() {
        // 143 = SIGTERM after it already reported, which unified-testing also counts as a pass
        a.outcome = "pass".into();
        if ping.is_none() {
            a.note = Some("no ping_rtt in dialer output".into());
        }
    } else if a.dialer_exit == Some(0) {
        a.outcome = "fail".into();
        a.failed_phase = Some("report".into());
        a.note = Some("dialer exited 0 but printed no latency".into());
    } else if a.dialer_exit == Some(127) || a.listener_exit == Some(127) {
        a.outcome = "unsupported".into();
        a.evidence = Some("exit code 127".into());
    } else if !listened {
        a.failed_phase = Some("listen".into());
        if let Some(h) = hint(&lerr).or_else(|| hint(&lout)) {
            a.outcome = "unsupported".into();
            a.evidence = Some(format!("listener log says \"{h}\""));
        } else {
            a.outcome = "fail".into();
            a.note = Some(match a.listener_exit {
                Some(c) => format!("listener exited {c} before publishing its address"),
                None => "listener never published its address".into(),
            });
        }
    } else {
        a.failed_phase = Some(if hs.is_none() { "dial+handshake" } else { "ping" }.into());
        if let Some(h) = hint(&derr) {
            a.outcome = "unsupported".into();
            a.evidence = Some(format!("dialer log says \"{h}\""));
        } else {
            a.outcome = "fail".into();
        }
    }
    a
}

/// Runs every test in the plan on `cfg.workers` threads. Reports `TestStarted`, `TestFinished`
/// and, every `sample_every`, `Resources` to `sink`.
pub fn run_plan(cfg: &RunConfig, plan: &Plan, image_ids: &BTreeMap<String, String>, sink: Sink, cancel: &std::sync::atomic::AtomicBool) -> Result<Vec<TestResult>> {
    std::fs::create_dir_all(format!("{}/logs", cfg.out_dir))?;
    let port = setup(cfg)?;
    let events = start_monitor(port)?;
    let nonce = format!("{}", now());
    // Longest-first: browser/js/python pairs take seconds, native pairs ~1 s.
    let slow = |id: &str| ["js", "chromium", "firefox", "webkit", "python", "jvm", "dotnet"].iter().any(|p| id.contains(p));
    let mut order: Vec<usize> = (0..plan.tests.len()).collect();
    order.sort_by_key(|&i| {
        let t = &plan.tests[i];
        let known = t.expect == Some(Expect::KnownFail);
        (known, !(slow(&t.test.dialer) || slow(&t.test.listener)))
    });
    let queue = Arc::new(Mutex::new(order.into_iter()));
    let results: Arc<Mutex<Vec<(usize, TestResult)>>> = Arc::new(Mutex::new(Vec::new()));
    let done = Arc::new(Mutex::new(0usize));
    let total = plan.tests.len();
    let counters = Progress::default();
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        let sampler = s.spawn(|| sample_resources(sink, &counters, total, cfg.sample_every, &stop));
        let mut workers = vec![];
        for _ in 0..cfg.workers.max(1) {
            let (queue, results, events, done) = (queue.clone(), results.clone(), events.clone(), done.clone());
            let nonce = nonce.clone();
            let counters = &counters;
            workers.push(s.spawn(move || loop {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let Some(i) = queue.lock().unwrap().next() else { break };
                let t = &plan.tests[i];
                let running = counters.running.fetch_add(1, Ordering::Relaxed) + 1;
                sink(Event::TestStarted { index: i, name: t.test.name.clone(), running });
                let missing = [&t.test.dialer, &t.test.listener].into_iter().find(|id| !image_ids.contains_key(*id)).cloned();
                let r = if let Some(id) = missing {
                    let a = Attempt { outcome: "infra".into(), note: Some(format!("image for {id} is not available")), ..Default::default() };
                    judge(t, vec![a], image_ids)
                } else {
                    // A panic inside one attempt (say docker vanished) becomes an infra
                    // attempt, so the test still gets a result and the worker goes on.
                    let attempt = |n: u32| {
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_once(cfg, t, n, &nonce, &events))).unwrap_or_else(|p| {
                            let msg = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "unknown panic".into());
                            Attempt { outcome: "infra".into(), note: Some(format!("runner error: {msg}")), ..Default::default() }
                        })
                    };
                    let mut attempts = vec![attempt(0)];
                    let mut n = 0;
                    while matches!(attempts.last().unwrap().outcome.as_str(), "fail" | "timeout") && n < cfg.retries {
                        n += 1;
                        attempts.push(attempt(n));
                    }
                    judge(t, attempts, image_ids)
                };
                // Count and report under one lock, so `done` reaches the sink in order.
                let mut d = done.lock().unwrap();
                *d += 1;
                counters.running.fetch_sub(1, Ordering::Relaxed);
                counters.done.fetch_add(1, Ordering::Relaxed);
                sink(Event::TestFinished { index: i, done: *d, total, test: TestSummary::of(&r), result: Some(Box::new(r.clone())) });
                drop(d);
                results.lock().unwrap().push((i, r));
            }));
        }
        for w in workers {
            let _ = w.join();
        }
        stop.store(true, Ordering::Relaxed);
        let _ = sampler.join();
    });
    teardown();
    let mut v = Arc::try_unwrap(results).unwrap().into_inner().unwrap();
    // A stopped run leaves tests that never started: report them as not-run, so the
    // report counts the whole plan and nothing reads as missing.
    let started: std::collections::BTreeSet<usize> = v.iter().map(|(i, _)| *i).collect();
    for (i, t) in plan.tests.iter().enumerate() {
        if !started.contains(&i) {
            v.push((i, not_run(t, image_ids)));
        }
    }
    v.sort_by_key(|(i, _)| *i);
    Ok(v.into_iter().map(|(_, r)| r).collect())
}

/// The result of a test that a stopped run never started: no attempts, verdict `not-run`.
pub fn not_run(t: &PlannedTest, image_ids: &BTreeMap<String, String>) -> TestResult {
    TestResult {
        planned: t.clone(),
        verdict: "not-run".into(),
        failed_phase: None,
        attempts: vec![],
        dialer_image: image_ids.get(&t.test.dialer).cloned(),
        listener_image: image_ids.get(&t.test.listener).cloned(),
    }
}

/// Judge: turn attempts + expectations into one verdict.
pub fn judge(t: &PlannedTest, attempts: Vec<Attempt>, image_ids: &BTreeMap<String, String>) -> TestResult {
    let first = attempts.first().unwrap();
    let last = attempts.last().unwrap();
    let known_fail = t.expect == Some(Expect::KnownFail);
    let (verdict, phase) = match (first.outcome.as_str(), last.outcome.as_str()) {
        ("pass", _) if known_fail => ("xpass", None),
        ("pass", _) => ("pass", None),
        (_, "pass") => ("flaky", first.failed_phase.clone()),
        ("unsupported", _) => ("unsupported", first.failed_phase.clone()),
        ("infra", _) => ("infra", None),
        _ if known_fail => ("known-fail", last.failed_phase.clone()),
        (_, "timeout") => ("timeout", last.failed_phase.clone()),
        _ => ("fail", last.failed_phase.clone()),
    };
    TestResult {
        planned: t.clone(),
        verdict: verdict.into(),
        failed_phase: phase,
        attempts,
        dialer_image: image_ids.get(&t.test.dialer).cloned(),
        listener_image: image_ids.get(&t.test.listener).cloned(),
    }
}
