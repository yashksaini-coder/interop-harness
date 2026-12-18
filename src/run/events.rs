//! The core event stream. One run of the pipeline (get images, run tests, write reports) reports
//! everything it does as `Event`s. The CLI prints them as text or, with `--json`, as one JSON
//! object per line; the TUI draws them. Neither front end talks to the runner any other way.
use crate::images::build::ImageResult;
use crate::run::runner::TestResult;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const SCHEMA: &str = "peermatrix/events/v1";

/// Where events go. Called from worker threads, so it must be `Sync`.
pub type Sink<'a> = &'a (dyn Fn(Event) + Sync);

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Warn,
    Error,
}

/// One finished test, without the log paths and per-attempt detail (those are in results.json).
#[derive(Serialize, Clone, Debug)]
pub struct TestSummary {
    pub name: String,
    pub dialer: String,
    pub listener: String,
    pub transport: String,
    pub secure: Option<String>,
    pub muxer: Option<String>,
    pub verdict: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_phase: Option<String>,
    pub attempts: usize,
    /// Wall time of the last attempt
    pub total_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handshake_plus_one_rtt_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl TestSummary {
    pub fn of(r: &TestResult) -> TestSummary {
        let last = r.attempts.last();
        let t = &r.planned.test;
        TestSummary {
            name: t.name.clone(),
            dialer: t.dialer.clone(),
            listener: t.listener.clone(),
            transport: t.transport.clone(),
            secure: t.secure.clone(),
            muxer: t.muxer.clone(),
            verdict: r.verdict.clone(),
            failed_phase: r.failed_phase.clone(),
            attempts: r.attempts.len(),
            total_ms: last.map(|a| a.total_ms).unwrap_or(0.0),
            handshake_plus_one_rtt_ms: last.and_then(|a| a.handshake_plus_one_rtt_ms),
            note: last.and_then(|a| a.note.clone().or(a.evidence.clone())),
        }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// First event of every session.
    SessionStarted { schema: &'static str, tests: usize, images: usize, workers: usize, cpus: usize, mem_mb: u64, budget_reason: String, out_dir: String },
    /// Anything worth a line that is not one of the other events (disk pruning, warnings).
    Log { level: Level, message: String },
    /// Work on one image begins (looking it up locally, pulling or building).
    ImageStarted { id: String, fingerprint: String },
    /// One image is ready (or failed): local hit, pulled, built.
    ImageReady { image: ImageResult },
    ImagesDone { wall_s: f64, counts: BTreeMap<String, usize> },
    TestStarted { index: usize, name: String, running: usize },
    TestFinished {
        index: usize,
        done: usize,
        total: usize,
        test: TestSummary,
        /// The full result for in-process front ends (the TUI's log view); not serialized.
        #[serde(skip)]
        result: Option<Box<TestResult>>,
    },
    /// Machine load while tests run, every couple of seconds.
    Resources { elapsed_s: f64, cpu_pct: f64, mem_used_mb: u64, mem_total_mb: u64, running: usize, done: usize, total: usize },
    /// Last event of a session that ran (or was cancelled).
    RunFinished { wall_s: f64, counts: BTreeMap<String, usize>, failed_by_phase: BTreeMap<String, usize>, out_dir: String, cancelled: bool, exit_code: i32 },
    /// Last event of a session that could not finish.
    Failed { message: String },
}

impl Event {
    pub fn log(level: Level, message: impl Into<String>) -> Event {
        Event::Log { level, message: message.into() }
    }
}

/// CI exit code from verdict counts: 1 when anything failed, timed out or broke.
pub fn exit_code(counts: &BTreeMap<String, usize>) -> i32 {
    let bad: usize = ["fail", "timeout", "infra"].iter().map(|v| counts.get(*v).copied().unwrap_or(0)).sum();
    if bad > 0 {
        1
    } else {
        0
    }
}

/// Host CPU and memory as Linux reports them (the whole machine or VM).
pub struct HostLoad {
    prev: Option<(u64, u64)>,
}

impl HostLoad {
    pub fn new() -> HostLoad {
        HostLoad { prev: cpu_times() }
    }

    /// CPU busy % since the last call, used MB, total MB.
    pub fn sample(&mut self) -> (f64, u64, u64) {
        let now = cpu_times();
        let pct = match (self.prev, now) {
            (Some((b0, t0)), Some((b1, t1))) if t1 > t0 => 100.0 * (b1 - b0) as f64 / (t1 - t0) as f64,
            _ => 0.0,
        };
        self.prev = now;
        let (total, avail) = meminfo();
        (pct, total.saturating_sub(avail), total)
    }
}

impl Default for HostLoad {
    fn default() -> Self {
        Self::new()
    }
}

/// (busy jiffies, total jiffies) from /proc/stat.
fn cpu_times() -> Option<(u64, u64)> {
    let s = std::fs::read_to_string("/proc/stat").ok()?;
    let v: Vec<u64> = s.lines().next()?.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    let total: u64 = v.iter().sum();
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    Some((total - idle, total))
}

/// (MemTotal MB, MemAvailable MB)
fn meminfo() -> (u64, u64) {
    let s = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) / 1024;
    (get("MemTotal:"), get("MemAvailable:"))
}

/// Counters the runner keeps so the sampler can report progress next to the load.
#[derive(Default)]
pub struct Progress {
    pub running: AtomicUsize,
    pub done: AtomicUsize,
}

/// Emits `Resources` every `every` until `stop` is set. Run it on a scoped thread.
pub fn sample_resources(sink: Sink, progress: &Progress, total: usize, every: Duration, stop: &AtomicBool) {
    let t0 = std::time::Instant::now();
    let mut load = HostLoad::new();
    let step = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(step);
        waited += step;
        if waited < every {
            continue;
        }
        waited = Duration::ZERO;
        let (cpu_pct, mem_used_mb, mem_total_mb) = load.sample();
        sink(Event::Resources {
            elapsed_s: t0.elapsed().as_secs_f64(),
            cpu_pct: (cpu_pct * 10.0).round() / 10.0,
            mem_used_mb,
            mem_total_mb,
            running: progress.running.load(Ordering::Relaxed),
            done: progress.done.load(Ordering::Relaxed),
            total,
        });
    }
}

/// A sink that collects events, for tests and for callers that want them afterwards.
#[derive(Default, Clone)]
pub struct Collector(pub Arc<std::sync::Mutex<Vec<Event>>>);

impl Collector {
    pub fn push(&self, e: Event) {
        self.0.lock().unwrap().push(e);
    }
    pub fn take(&self) -> Vec<Event> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_serialize_with_a_tag_and_skip_the_full_result() {
        let e = Event::log(Level::Warn, "disk low");
        let v: serde_json::Value = serde_json::to_value(&e).unwrap();
        assert_eq!(v["event"], "log");
        assert_eq!(v["level"], "warn");
        let s = TestSummary { name: "a x b (tcp, noise, yamux)".into(), dialer: "a".into(), listener: "b".into(), transport: "tcp".into(), secure: Some("noise".into()), muxer: Some("yamux".into()), verdict: "pass".into(), failed_phase: None, attempts: 1, total_ms: 812.0, handshake_plus_one_rtt_ms: Some(3.1), note: None };
        let e = Event::TestFinished { index: 0, done: 1, total: 1, test: s, result: None };
        let line = serde_json::to_string(&e).unwrap();
        assert!(line.starts_with("{\"event\":\"test_finished\""), "{line}");
        assert!(!line.contains("result"), "{line}");
        assert!(!line.contains('\n'));
    }

    #[test]
    fn exit_code_counts_fail_timeout_infra_only() {
        let mut c = BTreeMap::new();
        c.insert("pass".to_string(), 3);
        c.insert("known-fail".to_string(), 1);
        c.insert("flaky".to_string(), 1);
        assert_eq!(exit_code(&c), 0);
        c.insert("timeout".to_string(), 1);
        assert_eq!(exit_code(&c), 1);
    }

    #[test]
    fn host_load_reads_proc() {
        let mut h = HostLoad::new();
        std::thread::sleep(Duration::from_millis(50));
        let (cpu, used, total) = h.sample();
        assert!((0.0..=100.0).contains(&cpu));
        assert!(total > 0 && used <= total);
    }
}
