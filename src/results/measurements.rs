//! measurements.json: how long a run took and what it cost the machine, as numbers a script
//! can compare between runs. Built from the run's results, the images it fetched and the
//! CPU and memory samples taken while tests ran (schema `peermatrix/measurements/v1`).
use crate::results::report::{iso, RunReport};
use crate::run::runner::TestResult;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SCHEMA: &str = "peermatrix/measurements/v1";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Measurements {
    pub schema: String,
    /// The run's id: its start time in UTC, as the archive folder is named
    pub run_id: String,
    pub started: String,
    pub finished: String,
    pub wall_s: f64,
    pub cancelled: bool,
    pub host: Host,
    pub tests: TestTimes,
    /// The ten slowest tests, slowest first (last attempt)
    pub slowest: Vec<Slow>,
    /// Container-seconds by implementation family pair, most first
    pub pairs: Vec<Pair>,
    /// Absent when the run's images were not fetched by this run (a report written again later)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Images>,
    /// Absent when no sample was taken (a short run, or a report written again later)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<Resources>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Host {
    pub os: String,
    pub arch: String,
    pub cpus: usize,
    pub workers: usize,
    pub peermatrix: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TestTimes {
    /// Tests that ran (not counting those a stopped run never started)
    pub ran: usize,
    pub not_run: usize,
    pub counts: BTreeMap<String, usize>,
    /// Attempts across all tests, retries included
    pub attempts: usize,
    /// Sum of every attempt's time: what the run cost in container time
    pub container_s: f64,
    pub tests_per_minute: f64,
    /// Each test's last attempt, start to dialer exit
    pub duration_ms: Option<Stats>,
    /// Until the listener published its address
    pub listen_ms: Option<Stats>,
    /// As the test images report it
    pub handshake_plus_one_rtt_ms: Option<Stats>,
    pub ping_rtt_ms: Option<Stats>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Stats {
    pub n: usize,
    pub min: f64,
    pub p50: f64,
    pub p90: f64,
    pub max: f64,
    pub mean: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Slow {
    pub name: String,
    pub verdict: String,
    pub ms: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Pair {
    pub pair: String,
    pub tests: usize,
    pub seconds: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Images {
    pub wall_s: f64,
    pub counts: BTreeMap<String, usize>,
    pub images: Vec<Image>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Image {
    pub id: String,
    /// local-hit | registry-hit | built | failed
    pub outcome: String,
    pub seconds: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_mb: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Resources {
    pub mem_total_mb: u64,
    pub cpu_pct_mean: f64,
    pub cpu_pct_max: f64,
    pub mem_used_mb_mean: f64,
    pub mem_used_mb_max: u64,
    /// Every sample, in order
    pub samples: Vec<Sample>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Sample {
    pub elapsed_s: f64,
    pub cpu_pct: f64,
    pub mem_used_mb: u64,
    pub running: usize,
    pub done: usize,
}

/// Nearest-rank percentiles over the values, `None` when there are none.
pub fn stats(mut v: Vec<f64>) -> Option<Stats> {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |p: f64| v[((p / 100.0 * v.len() as f64).ceil() as usize).clamp(1, v.len()) - 1];
    let round = |x: f64| (x * 10.0).round() / 10.0;
    Some(Stats { n: v.len(), min: round(v[0]), p50: round(pct(50.0)), p90: round(pct(90.0)), max: round(v[v.len() - 1]), mean: round(v.iter().sum::<f64>() / v.len() as f64) })
}

/// The run's id: `YYYYMMDD-HHMMSS` in UTC.
pub fn run_id(started_unix: f64) -> String {
    let s = iso(started_unix);
    format!("{}{}{}-{}{}{}", &s[0..4], &s[5..7], &s[8..10], &s[11..13], &s[14..16], &s[17..19])
}

fn uname(flag: &str) -> String {
    std::process::Command::new("uname").arg(flag).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// Container-seconds by family pair, most first.
pub fn pairs(rs: &[TestResult]) -> Vec<Pair> {
    let mut by: BTreeMap<String, (usize, f64)> = BTreeMap::new();
    for r in rs.iter().filter(|r| !r.attempts.is_empty()) {
        let fam = |id: &str| crate::selection::model::family_version_variant(id).0;
        let e = by.entry(format!("{} x {}", fam(&r.planned.test.dialer), fam(&r.planned.test.listener))).or_insert((0, 0.0));
        e.0 += 1;
        e.1 += r.attempts.iter().map(|a| a.total_ms).sum::<f64>() / 1000.0;
    }
    let mut v: Vec<Pair> = by.into_iter().map(|(pair, (tests, s))| Pair { pair, tests, seconds: (s * 10.0).round() / 10.0 }).collect();
    v.sort_by(|a, b| b.seconds.partial_cmp(&a.seconds).unwrap().then(a.pair.cmp(&b.pair)));
    v
}

pub fn build(rep: &RunReport, cancelled: bool, images: Option<Images>, samples: Vec<Sample>, mem_total_mb: u64) -> Measurements {
    let ran: Vec<&TestResult> = rep.tests.iter().filter(|t| t.verdict != "not-run" && !t.attempts.is_empty()).collect();
    let last = |t: &&TestResult| t.attempts.last().cloned().unwrap_or_default();
    let durations: Vec<f64> = ran.iter().map(|t| last(t).total_ms).collect();
    let container_s = ran.iter().flat_map(|t| t.attempts.iter()).map(|a| a.total_ms).sum::<f64>() / 1000.0;
    let mut slowest: Vec<Slow> = ran.iter().map(|t| Slow { name: t.planned.test.name.clone(), verdict: t.verdict.clone(), ms: (last(t).total_ms).round() }).collect();
    slowest.sort_by(|a, b| b.ms.partial_cmp(&a.ms).unwrap().then(a.name.cmp(&b.name)));
    slowest.truncate(10);
    let resources = (!samples.is_empty()).then(|| {
        let n = samples.len() as f64;
        Resources {
            mem_total_mb,
            cpu_pct_mean: (samples.iter().map(|s| s.cpu_pct).sum::<f64>() / n * 10.0).round() / 10.0,
            cpu_pct_max: samples.iter().map(|s| s.cpu_pct).fold(0.0, f64::max),
            mem_used_mb_mean: (samples.iter().map(|s| s.mem_used_mb as f64).sum::<f64>() / n).round(),
            mem_used_mb_max: samples.iter().map(|s| s.mem_used_mb).max().unwrap_or(0),
            samples,
        }
    });
    Measurements {
        schema: SCHEMA.into(),
        run_id: run_id(rep.started_unix),
        started: iso(rep.started_unix),
        finished: iso(rep.started_unix + rep.wall_s),
        wall_s: (rep.wall_s * 10.0).round() / 10.0,
        cancelled,
        host: Host { os: uname("-s"), arch: uname("-m"), cpus: rep.host_cpus, workers: rep.workers, peermatrix: env!("CARGO_PKG_VERSION").into() },
        tests: TestTimes {
            ran: ran.len(),
            not_run: rep.tests.len() - ran.len(),
            counts: rep.counts.clone(),
            attempts: ran.iter().map(|t| t.attempts.len()).sum(),
            container_s: (container_s * 10.0).round() / 10.0,
            tests_per_minute: if rep.wall_s > 0.0 { (ran.len() as f64 / rep.wall_s * 600.0).round() / 10.0 } else { 0.0 },
            duration_ms: stats(durations),
            listen_ms: stats(ran.iter().filter_map(|t| last(t).listen_ms).collect()),
            handshake_plus_one_rtt_ms: stats(ran.iter().filter_map(|t| t.attempts.iter().rev().find_map(|a| a.handshake_plus_one_rtt_ms)).collect()),
            ping_rtt_ms: stats(ran.iter().filter_map(|t| t.attempts.iter().rev().find_map(|a| a.ping_rtt_ms)).collect()),
        },
        slowest,
        pairs: pairs(rep.tests),
        images,
        resources,
    }
}

impl Images {
    pub fn from_build(b: &crate::images::build::BuildReport) -> Images {
        Images {
            wall_s: (b.wall_s * 10.0).round() / 10.0,
            counts: b.counts.clone(),
            images: b.images.iter().map(|i| Image { id: i.id.clone(), outcome: i.outcome.clone(), seconds: (i.seconds * 10.0).round() / 10.0, size_mb: i.size_mb }).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_are_nearest_rank() {
        let s = stats((1..=10).map(|x| x as f64).collect()).unwrap();
        assert_eq!((s.n, s.min, s.p50, s.p90, s.max, s.mean), (10, 1.0, 5.0, 9.0, 10.0, 5.5));
        let one = stats(vec![42.0]).unwrap();
        assert_eq!((one.p50, one.p90), (42.0, 42.0));
        assert!(stats(vec![]).is_none());
        assert!(stats(vec![f64::NAN]).is_none());
    }

    #[test]
    fn counts_and_timings_skip_tests_that_never_ran() {
        let rs = crate::results::testdata::results();
        let rep = crate::results::testdata::report(&rs);
        let samples = vec![Sample { elapsed_s: 1.0, cpu_pct: 50.0, mem_used_mb: 900, running: 2, done: 0 }, Sample { elapsed_s: 2.0, cpu_pct: 70.0, mem_used_mb: 1100, running: 1, done: 1 }];
        let m = build(&rep, true, None, samples, 8000);
        assert_eq!(m.tests.ran, 2);
        assert_eq!(m.tests.not_run, 1);
        assert_eq!(m.tests.attempts, 3);
        assert_eq!(m.slowest[0].ms, 3800.0, "the last attempt counts");
        let r = m.resources.as_ref().unwrap();
        assert_eq!((r.cpu_pct_mean, r.cpu_pct_max, r.mem_used_mb_max), (60.0, 70.0, 1100));
        assert_eq!(m.run_id, "20261218-171503");
        // it reads back as it was written
        let back: Measurements = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
        assert_eq!(back.tests.ran, 2);
    }

    #[test]
    fn run_ids_sort_by_time() {
        assert_eq!(run_id(0.0), "19700101-000000");
        assert_eq!(run_id(1_797_614_103.0), "20261218-171503");
        assert!(run_id(100.0) < run_id(1000.0));
    }
}
