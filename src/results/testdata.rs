//! A small run for the report tests: one pass, one fail with a hostile name, one not run.
use crate::results::report::{counts, RunReport};
use crate::run::runner::{not_run, Attempt, TestResult};
use crate::selection::model::TestCase;
use crate::selection::planner::PlannedTest;
use std::collections::BTreeMap;

pub fn planned(name: &str, dialer: &str, listener: &str) -> PlannedTest {
    PlannedTest { test: TestCase { name: name.into(), dialer: dialer.into(), listener: listener.into(), transport: "tcp".into(), secure: Some("noise".into()), muxer: Some("yamux".into()) }, expect: None, legacy: None }
}

fn attempt(outcome: &str, ms: f64) -> Attempt {
    Attempt { test_key: "k".into(), outcome: outcome.into(), total_ms: ms, listen_ms: Some(ms / 4.0), handshake_plus_one_rtt_ms: Some(12.5), ping_rtt_ms: Some(0.4), ..Default::default() }
}

pub fn results() -> Vec<TestResult> {
    let ids = BTreeMap::new();
    let pass = TestResult { verdict: "pass".into(), attempts: vec![attempt("pass", 1500.0)], ..not_run(&planned("rust-v0.56 x go-v0.45 (tcp, noise, yamux)", "rust-v0.56", "go-v0.45"), &ids) };
    let fail = TestResult {
        verdict: "fail".into(),
        failed_phase: Some("dial".into()),
        attempts: vec![attempt("fail", 4000.0), attempt("fail", 3800.0)],
        ..not_run(&planned("<script>alert('x')</script> & co", "js-v3.x", "rust-v0.56"), &ids)
    };
    vec![pass, fail, not_run(&planned("go-v0.45 x js-v3.x (tcp, noise, yamux)", "go-v0.45", "js-v3.x"), &ids)]
}

pub fn report(rs: &[TestResult]) -> RunReport<'_> {
    let (counts, failed_by_phase) = counts(rs);
    RunReport { schema: "peermatrix/results/v1", lane: "full".into(), started_unix: 1_797_614_103.0, wall_s: 42.0, workers: 2, host_cpus: 4, counts, failed_by_phase, tests: rs }
}
