//! History: what the result store says about each test across runs. Which tests are flaky
//! (mixed results on the same images), which broke or got fixed, and whether an image change
//! is what flipped the result. The TUI's History screen and `peermatrix history` both read it.
use crate::selection::model::TestCase;
use crate::results::store::{ResultStore, StoredResult};
use serde::Serialize;
use std::collections::BTreeMap;

/// How a verdict counts for history.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// pass or xpass on the first try
    Good,
    /// passed only on a retry
    Retried,
    /// fail, timeout, infra
    Bad,
    /// known-fail, unsupported, or anything else: says nothing about stability
    Neutral,
}

pub fn kind(verdict: &str) -> Kind {
    match verdict {
        "pass" | "xpass" => Kind::Good,
        "flaky" => Kind::Retried,
        "fail" | "timeout" => Kind::Bad,
        // infra = the harness failed (a container didn't start), not the test: shown, but
        // it never makes a test flaky, broke or failing

        _ => Kind::Neutral,
    }
}

/// Where a test stands, most urgent first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// Mixed results, or a pass only on retry, on the same images
    Flaky,
    /// Failing now, passed before on other images
    Broke,
    /// Failing every time it ran
    Failing,
    /// Passing now, failed before on other images
    Fixed,
    Passing,
    /// Only known-fail or unsupported results
    Expected,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Flaky => "flaky",
            Status::Broke => "broke",
            Status::Failing => "failing",
            Status::Fixed => "fixed",
            Status::Passing => "passing",
            Status::Expected => "expected",
        }
    }
}

/// The newest change between passing and failing, and what changed with it.
#[derive(Clone, Debug, Serialize)]
pub struct Flip {
    /// "pass -> fail" in verdict words
    pub from: String,
    pub to: String,
    /// When the newer of the two results was saved (unix seconds)
    pub at: f64,
    /// The dialer's image changed between the two results: (before, after) fingerprints
    pub dialer: Option<(String, String)>,
    pub listener: Option<(String, String)>,
    /// One of the two results was saved without image fingerprints, so whether an image
    /// changed is unknown
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub images_unknown: bool,
}

impl Flip {
    pub fn same_images(&self) -> bool {
        !self.images_unknown && self.dialer.is_none() && self.listener.is_none()
    }
    /// "passed -> timed out"
    pub fn words(&self) -> String {
        format!("{} -> {}", verdict_word(&self.from), verdict_word(&self.to))
    }
}

/// A verdict as a past-tense phrase: "passed", "passed on a retry", "timed out".
pub fn verdict_word(v: &str) -> &str {
    match v {
        "pass" => "passed",
        "xpass" => "passed though expected to fail",
        "flaky" => "passed on a retry",
        "fail" => "failed",
        "timeout" => "timed out",
        other => other,
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct TestHistory {
    pub name: String,
    pub test: Option<TestCase>,
    pub status: Status,
    /// Results, newest first
    #[serde(skip)]
    pub runs: Vec<StoredResult>,
    pub run_count: usize,
    /// On the newest images: results that needed a retry or did not pass, out of those that
    /// count (known-fail and unsupported don't). None when that is nothing to report.
    pub flake_rate: Option<(usize, usize)>,
    pub flip: Option<Flip>,
}

impl TestHistory {
    pub fn latest(&self) -> &StoredResult {
        &self.runs[0]
    }
    /// "3/7": runs that failed or needed a retry, out of those that count. Not a percentage:
    /// "100%" after a single run says more than is known.
    pub fn rate(&self) -> Option<String> {
        self.flake_rate.map(|(b, n)| format!("{b}/{n}"))
    }
    /// What makes a flaky test flaky.
    pub fn flaky_why(&self) -> &'static str {
        let newest = self.latest();
        let failed = self.runs.iter().any(|r| kind(&r.verdict) == Kind::Bad && same_fp(&r.dialer_fp, &newest.dialer_fp) && same_fp(&r.listener_fp, &newest.listener_fp));
        if failed { "failed and passed on the same images" } else { "passed only on a retry" }
    }
    /// "1 run", "7 runs"
    pub fn run_words(&self) -> String {
        format!("{} run{}", self.run_count, if self.run_count == 1 { "" } else { "s" })
    }
}

/// Same image, as far as the store can tell. Lines saved before fingerprints were kept
/// (milestone 4) say nothing about their images, so they pool only with each other, never
/// with results on images that are known.
fn same_fp(a: &Option<String>, b: &Option<String>) -> bool {
    a == b
}

fn change(older: &Option<String>, newer: &Option<String>) -> Option<(String, String)> {
    match (older, newer) {
        (Some(o), Some(n)) if o != n => Some((o.clone(), n.clone())),
        _ => None,
    }
}

/// One test's history from its results (any order).
pub fn summarize(mut runs: Vec<StoredResult>) -> Option<TestHistory> {
    runs.sort_by(|a, b| b.finished_unix.total_cmp(&a.finished_unix));
    let newest = runs.first()?.clone();
    // results on the same images as the newest one
    let here: Vec<&StoredResult> = runs.iter().filter(|r| same_fp(&r.dialer_fp, &newest.dialer_fp) && same_fp(&r.listener_fp, &newest.listener_fp)).collect();
    let counted: Vec<Kind> = here.iter().map(|r| kind(&r.verdict)).filter(|k| *k != Kind::Neutral).collect();
    let good = counted.iter().filter(|k| **k == Kind::Good).count();
    let bad = counted.len() - good;
    let mixed = counted.contains(&Kind::Retried) || (good > 0 && counted.contains(&Kind::Bad));

    // the newest flip between passing (good or retried) and failing, skipping neutral results
    let mut flip = None;
    let signal: Vec<&StoredResult> = runs.iter().filter(|r| kind(&r.verdict) != Kind::Neutral).collect();
    for w in signal.windows(2) {
        let (newer, older) = (w[0], w[1]);
        if (kind(&newer.verdict) == Kind::Bad) != (kind(&older.verdict) == Kind::Bad) {
            flip = Some(Flip {
                from: older.verdict.clone(),
                to: newer.verdict.clone(),
                at: newer.finished_unix,
                dialer: change(&older.dialer_fp, &newer.dialer_fp),
                listener: change(&older.listener_fp, &newer.listener_fp),
                images_unknown: [&older.dialer_fp, &older.listener_fp, &newer.dialer_fp, &newer.listener_fp].iter().any(|f| f.is_none()),
            });
            break;
        }
    }

    let now_bad = signal.first().map(|r| kind(&r.verdict) == Kind::Bad);
    let status = if mixed {
        Status::Flaky
    } else {
        match (now_bad, &flip) {
            (None, _) => Status::Expected,
            (Some(true), Some(_)) => Status::Broke,
            (Some(true), None) => Status::Failing,
            (Some(false), Some(_)) => Status::Fixed,
            (Some(false), None) => Status::Passing,
        }
    };
    Some(TestHistory {
        name: newest.name.clone(),
        test: runs.iter().find_map(|r| r.test.clone()),
        status,
        run_count: runs.len(),
        flake_rate: mixed.then_some((bad, counted.len())),
        flip,
        runs,
    })
}

/// Every test in the store, most urgent first: status, then flake rate, then name.
pub fn all(store: &ResultStore) -> Vec<TestHistory> {
    let mut by: BTreeMap<&str, Vec<StoredResult>> = BTreeMap::new();
    for r in &store.all {
        by.entry(r.name.as_str()).or_default().push(r.clone());
    }
    let mut v: Vec<TestHistory> = by.into_values().filter_map(summarize).collect();
    v.sort_by(|a, b| {
        a.status
            .cmp(&b.status)
            .then(b.flake_rate.map(|(x, n)| x as f64 / n as f64).unwrap_or(0.0).total_cmp(&a.flake_rate.map(|(x, n)| x as f64 / n as f64).unwrap_or(0.0)))
            .then(a.name.cmp(&b.name))
    });
    v
}

/// Results saved without a run id (before milestone 4) that finish within this many seconds of
/// the one before count as the same run. Tests of one run finish minutes apart at most.
const LEGACY_RUN_GAP_S: f64 = 600.0;

/// How many distinct runs the store holds, and when the first one started. Lines saved before
/// the run id was kept have only their own finish time; those are grouped into runs by time,
/// not counted one run each.
pub fn runs(store: &ResultStore) -> (usize, Option<f64>) {
    let mut starts: Vec<f64> = store.all.iter().filter_map(|r| r.run).collect();
    starts.sort_by(f64::total_cmp);
    starts.dedup();
    let mut legacy: Vec<f64> = store.all.iter().filter(|r| r.run.is_none()).map(|r| r.finished_unix).collect();
    legacy.sort_by(f64::total_cmp);
    let mut legacy_runs = 0;
    let mut prev: Option<f64> = None;
    for t in &legacy {
        if prev.map(|p| t - p > LEGACY_RUN_GAP_S).unwrap_or(true) {
            legacy_runs += 1;
        }
        prev = Some(*t);
    }
    let first = starts.first().copied().into_iter().chain(legacy.first().copied()).min_by(f64::total_cmp);
    (starts.len() + legacy_runs, first)
}

/// "faulty-go image changed", "both images changed", "same images"
pub fn cause(f: &Flip, t: Option<&TestCase>) -> String {
    if f.images_unknown {
        return "images unknown (a result from before fingerprints were kept)".into();
    }
    let d = t.map(|t| t.dialer.as_str()).unwrap_or("dialer");
    let l = t.map(|t| t.listener.as_str()).unwrap_or("listener");
    match (&f.dialer, &f.listener) {
        (None, None) => "on the same images".into(),
        (Some(_), None) => format!("when the {d} image changed (dialer)"),
        (None, Some(_)) if d == l => format!("when the {l} image changed"),
        (None, Some(_)) => format!("when the {l} image changed (listener)"),
        (Some(_), Some(_)) if d == l => format!("when the {d} image changed"),
        (Some(_), Some(_)) => format!("when the {d} and {l} images changed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(name: &str, verdict: &str, t: f64, dfp: &str, lfp: &str) -> StoredResult {
        let tc = TestCase { name: name.into(), dialer: "a".into(), listener: "b".into(), transport: "tcp".into(), secure: None, muxer: None };
        StoredResult { key: name.into(), name: name.into(), verdict: verdict.into(), finished_unix: t, run: Some(t), test: Some(tc), dialer_fp: Some(dfp.into()), listener_fp: Some(lfp.into()), failed_phase: None, attempts: vec![] }
    }

    #[test]
    fn statuses_rates_and_flips() {
        // mixed on the same images: flaky, 2 of 4 bad
        let h = summarize(vec![r("x", "pass", 1.0, "A", "B"), r("x", "fail", 2.0, "A", "B"), r("x", "flaky", 3.0, "A", "B"), r("x", "pass", 4.0, "A", "B")]).unwrap();
        assert_eq!(h.status, Status::Flaky);
        assert_eq!(h.flake_rate, Some((2, 4)));
        assert_eq!((h.rate().as_deref(), h.flaky_why()), (Some("2/4"), "failed and passed on the same images"));
        assert!(h.flip.as_ref().unwrap().same_images());

        // broke when the listener image changed; older results on the old image don't count
        let h = summarize(vec![r("y", "pass", 1.0, "A", "B"), r("y", "pass", 2.0, "A", "B"), r("y", "fail", 3.0, "A", "B2"), r("y", "timeout", 4.0, "A", "B2")]).unwrap();
        assert_eq!(h.status, Status::Broke);
        assert_eq!(h.flake_rate, None);
        let f = h.flip.as_ref().unwrap();
        assert_eq!((f.from.as_str(), f.to.as_str(), f.at), ("pass", "fail", 3.0));
        assert_eq!(f.listener, Some(("B".into(), "B2".into())));
        assert_eq!(cause(f, h.test.as_ref()), "when the b image changed (listener)");

        // fixed; neutral results in between don't hide the flip
        let h = summarize(vec![r("z", "fail", 1.0, "A", "B"), r("z", "known-fail", 2.0, "A", "B"), r("z", "pass", 3.0, "A2", "B")]).unwrap();
        assert_eq!(h.status, Status::Fixed);
        assert_eq!(cause(h.flip.as_ref().unwrap(), h.test.as_ref()), "when the a image changed (dialer)");

        assert_eq!(summarize(vec![r("w", "fail", 1.0, "A", "B"), r("w", "timeout", 2.0, "A", "B")]).unwrap().status, Status::Failing);
        assert_eq!(summarize(vec![r("v", "pass", 1.0, "A", "B")]).unwrap().status, Status::Passing);
        assert_eq!(summarize(vec![r("u", "unsupported", 1.0, "A", "B")]).unwrap().status, Status::Expected);

        let st = ResultStore::from_rows("x", vec![r("p", "pass", 1.0, "A", "B"), r("q", "fail", 1.0, "A", "B"), r("q", "pass", 2.0, "A", "B"), r("s", "fail", 2.0, "A", "B")]);
        let names: Vec<_> = all(&st).iter().map(|h| (h.name.clone(), h.status)).collect();
        assert_eq!(names, [("q".into(), Status::Flaky), ("s".into(), Status::Failing), ("p".into(), Status::Passing)]);
        assert_eq!(runs(&st), (2, Some(1.0)));
    }

    fn legacy(name: &str, verdict: &str, t: f64) -> StoredResult {
        StoredResult { run: None, dialer_fp: None, listener_fp: None, test: None, ..r(name, verdict, t, "", "") }
    }

    #[test]
    fn results_without_fingerprints() {
        // an old failure without fingerprints doesn't make a test flaky on today's images
        let h = summarize(vec![legacy("x", "fail", 1.0), r("x", "pass", 5000.0, "A", "B"), r("x", "pass", 6000.0, "A", "B")]).unwrap();
        assert_eq!(h.status, Status::Fixed);
        assert_eq!(h.flake_rate, None);
        let f = h.flip.as_ref().unwrap();
        assert!(!f.same_images());
        assert_eq!(f.words(), "failed -> passed");
        assert_eq!(cause(f, h.test.as_ref()), "images unknown (a result from before fingerprints were kept)");
        // only old lines: they pool with each other
        assert_eq!(summarize(vec![legacy("y", "fail", 1.0), legacy("y", "pass", 2.0)]).unwrap().status, Status::Flaky);

        // runs: one new run, plus old lines in two bursts an hour apart = 3, not 5
        let st = ResultStore::from_rows("x", vec![legacy("a", "pass", 100.0), legacy("b", "pass", 130.0), legacy("c", "pass", 160.0), legacy("a", "pass", 3700.0), legacy("b", "pass", 3720.0), r("a", "pass", 9000.0, "A", "B")]);
        assert_eq!(runs(&st), (3, Some(100.0)));
    }
}
