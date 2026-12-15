//! Reporter: results.json (machine) + summary.md (human, failures first, grouped by phase).
use crate::runner::TestResult;
use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
pub struct RunReport<'a> {
    pub schema: &'static str,
    pub lane: String,
    pub started_unix: f64,
    pub wall_s: f64,
    pub workers: usize,
    pub host_cpus: usize,
    pub counts: BTreeMap<String, usize>,
    pub failed_by_phase: BTreeMap<String, usize>,
    pub tests: &'a [TestResult],
}

pub fn counts(rs: &[TestResult]) -> (BTreeMap<String, usize>, BTreeMap<String, usize>) {
    let mut c = BTreeMap::new();
    let mut p = BTreeMap::new();
    for r in rs {
        *c.entry(r.verdict.clone()).or_insert(0) += 1;
        if matches!(r.verdict.as_str(), "fail" | "timeout" | "known-fail" | "flaky") {
            *p.entry(format!("{}: {}", r.verdict, r.failed_phase.clone().unwrap_or("-".into()))).or_insert(0) += 1;
        }
    }
    (c, p)
}

fn last_line(path: &str) -> String {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| s.lines().rev().find(|l| !l.trim().is_empty() && !l.starts_with("---")).map(|l| l.trim().chars().take(140).collect()))
        .unwrap_or_default()
}

pub fn markdown(rep: &RunReport) -> String {
    let rs = rep.tests;
    let mut s = String::new();
    let bad = ["fail", "timeout", "infra"].iter().map(|v| rep.counts.get(*v).copied().unwrap_or(0)).sum::<usize>();
    s += &format!("# Interop run: {} lane\n\n", rep.lane);
    s += &format!("{} tests in {:.0} s on {} workers. ", rs.len(), rep.wall_s, rep.workers);
    s += &if bad == 0 { "Nothing new is broken.\n\n".to_string() } else { format!("**{bad} need a look.**\n\n") };
    s += "| Verdict | Tests | Meaning |\n| --- | ---: | --- |\n";
    let meaning = [
        ("pass", "worked first time"),
        ("fail", "failed twice; see phase"),
        ("timeout", "dialer did not finish in time, twice"),
        ("flaky", "failed, then passed on the rerun"),
        ("known-fail", "listed in expectations.yaml and still failing"),
        ("xpass", "listed as failing but passed: remove it from expectations.yaml"),
        ("unsupported", "an image said it does not support this combination"),
        ("infra", "container could not start (image missing?)"),
        ("not-run", "not run"),
    ];
    for (v, m) in meaning {
        if let Some(n) = rep.counts.get(v) {
            s += &format!("| {v} | {n} | {m} |\n");
        }
    }
    let section = |s: &mut String, title: &str, verdicts: &[&str]| {
        let v: Vec<&TestResult> = rs.iter().filter(|r| verdicts.contains(&r.verdict.as_str())).collect();
        if v.is_empty() {
            return;
        }
        *s += &format!("\n## {title} ({})\n\n| Test | Phase | Last log line |\n| --- | --- | --- |\n", v.len());
        for r in v.iter().take(60) {
            let a = r.attempts.iter().find(|a| a.outcome != "pass").unwrap_or_else(|| r.attempts.last().unwrap());
            let line = if a.failed_phase.as_deref() == Some("listen") { last_line(&a.listener_log) } else { last_line(&a.dialer_log) };
            *s += &format!("| {} | {} | {} |\n", r.planned.test.name, r.failed_phase.clone().or(a.evidence.clone()).unwrap_or("-".into()), line.replace('|', "/"));
        }
        if v.len() > 60 {
            *s += &format!("\n…and {} more in results.json\n", v.len() - 60);
        }
    };
    section(&mut s, "Failing", &["fail", "timeout", "infra"]);
    section(&mut s, "Flaky (passed on rerun)", &["flaky"]);
    section(&mut s, "Fixed? (expected to fail, passed)", &["xpass"]);
    section(&mut s, "Unsupported combinations", &["unsupported"]);
    // where time goes, by family pair
    let mut by_pair: BTreeMap<String, (usize, f64)> = BTreeMap::new();
    for r in rs {
        if let Some(a) = r.attempts.first() {
            let fam = |id: &str| crate::model::family_version_variant(id).0;
            let e = by_pair.entry(format!("{} x {}", fam(&r.planned.test.dialer), fam(&r.planned.test.listener))).or_insert((0, 0.0));
            e.0 += 1;
            e.1 += r.attempts.iter().map(|a| a.total_ms).sum::<f64>() / 1000.0;
            let _ = a;
        }
    }
    let mut pairs: Vec<_> = by_pair.into_iter().collect();
    pairs.sort_by(|a, b| b.1 .1.partial_cmp(&a.1 .1).unwrap());
    s += "\n## Where the time goes (container-seconds by family pair)\n\n| Pair | Tests | Seconds | Avg s/test |\n| --- | ---: | ---: | ---: |\n";
    for (k, (n, secs)) in pairs.iter().take(12) {
        s += &format!("| {k} | {n} | {secs:.0} | {:.1} |\n", secs / *n as f64);
    }
    s
}

pub fn write(dir: &str, rep: &RunReport) -> Result<()> {
    std::fs::write(format!("{dir}/results.json"), serde_json::to_string_pretty(rep)?)?;
    std::fs::write(format!("{dir}/summary.md"), markdown(rep))?;
    Ok(())
}
