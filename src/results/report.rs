//! results.json (every test and attempt), summary.md (failures first, grouped by phase) and
//! unified-testing's results.yaml. report.html and measurements.json are in `html` and
//! `measurements`; `export` writes them all.
use crate::run::runner::TestResult;
use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize)]
pub struct RunReport<'a> {
    pub schema: &'a str,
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

/// Container output as plain text: without colours, cursor moves, titles or any other terminal
/// escape, which a TUI, a web page and Markdown would all show as litter (`[31m`).
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\x1b' {
            if !c.is_control() || c == '\n' || c == '\t' {
                out.push(c);
            }
            continue;
        }
        match it.next() {
            // CSI: parameters, then one final character
            Some('[') => while it.next_if(|c| (' '..='?').contains(c)).is_some() {},
            // OSC and friends: up to BEL or ESC \\, but never past the end of the line
            Some(']' | 'P' | 'X' | '^' | '_') => {
                while it.next_if(|c| !matches!(c, '\x07' | '\x1b' | '\n')).is_some() {}
                if it.next_if_eq(&'\x1b').is_some() {
                    it.next_if_eq(&'\\');
                }
                continue;
            }
            // two-character intermediates such as `ESC ( B`
            Some(' '..='/') => {}
            Some('\n') => {
                out.push('\n');
                continue;
            }
            _ => continue,
        }
        it.next_if(|c| ('0'..='~').contains(c));
    }
    out
}

fn last_line(path: &str) -> String {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| plain(&s).lines().rev().find(|l| !l.trim().is_empty() && !l.starts_with("---")).map(|l| l.trim().chars().take(140).collect()))
        .unwrap_or_default()
}

pub fn markdown(rep: &RunReport) -> String {
    let rs = rep.tests;
    let mut s = String::new();
    let bad = ["fail", "timeout", "infra"].iter().map(|v| rep.counts.get(*v).copied().unwrap_or(0)).sum::<usize>();
    let not_run = rs.iter().filter(|t| t.verdict == "not-run").count();
    s += &format!("# Interop run: {} lane\n\n", rep.lane);
    if not_run > 0 {
        s += &format!("Stopped early: {} of {} tests ran in {:.0} s on {} workers, {not_run} never started. ", rs.len() - not_run, rs.len(), rep.wall_s, rep.workers);
    } else {
        s += &format!("{} tests in {:.0} s on {} workers. ", rs.len(), rep.wall_s, rep.workers);
    }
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
            let fam = |id: &str| crate::selection::model::family_version_variant(id).0;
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

pub fn iso(unix: f64) -> String {
    // civil-from-days (Howard Hinnant), UTC, no extra crates
    let secs = unix as i64;
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn uname(flag: &str) -> String {
    std::process::Command::new("uname").arg(flag).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// unified-testing's results.yaml, same layout, so its dashboard script and anyone reading
/// the file keep working. Status is pass|fail as upstream: peermatrix's richer verdict is in
/// results.json; flaky and xpass count as pass, everything else as fail. Tests that never
/// started (a run stopped early) are left out: upstream has no such status, and calling them
/// failures would be wrong.
pub fn results_yaml(rep: &RunReport, test_pass: &str) -> String {
    let pass = |v: &str| matches!(v, "pass" | "flaky" | "xpass");
    let ran: Vec<&crate::run::runner::TestResult> = rep.tests.iter().filter(|t| t.verdict != "not-run").collect();
    let passed = ran.iter().filter(|t| pass(&t.verdict)).count();
    let mut s = format!(
        "metadata:\n  testPass: {test_pass}\n  startedAt: {}\n  completedAt: {}\n  duration: {}s\n  platform: {}\n  os: {}\n  workerCount: {}\n\nsummary:\n  total: {}\n  passed: {}\n  failed: {}\n\ntests:\n",
        iso(rep.started_unix),
        iso(rep.started_unix + rep.wall_s),
        rep.wall_s.round() as u64,
        uname("-m"),
        uname("-s"),
        rep.workers,
        ran.len(),
        passed,
        ran.len() - passed
    );
    for t in ran {
        let c = &t.planned.test;
        let last = t.attempts.last();
        let dur = last.map(|a| (a.total_ms / 1000.0).round() as u64).unwrap_or(0);
        s += &format!(
            "  - name: {}\n    dialer: {}\n    listener: {}\n    transport: {}\n    secureChannel: {}\n    muxer: {}\n    status: {}\n    duration: {dur}s\n",
            c.name,
            c.dialer,
            c.listener,
            c.transport,
            c.secure.as_deref().unwrap_or("null"),
            c.muxer.as_deref().unwrap_or("null"),
            if pass(&t.verdict) { "pass" } else { "fail" }
        );
        if let Some(a) = t.attempts.iter().rev().find(|a| a.handshake_plus_one_rtt_ms.is_some()) {
            s += &format!("    latency:\n      handshake_plus_one_rtt: {}\n", a.handshake_plus_one_rtt_ms.unwrap());
            if let Some(p) = a.ping_rtt_ms {
                s += &format!("      ping_rtt: {p}\n");
            }
            s += "      unit: ms\n";
        }
    }
    s
}

pub fn write_all(dir: &str, rep: &RunReport, test_pass: &str) -> Result<()> {
    write(dir, rep)?;
    std::fs::write(format!("{dir}/results.yaml"), results_yaml(rep, test_pass))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::model::TestCase;
    use crate::selection::planner::PlannedTest;
    use crate::run::runner::{not_run, TestResult};

    #[test]
    fn plain_removes_terminal_escapes_only() {
        for (raw, want) in [
            ("\x1b[31m  1 failing\x1b[0m", "  1 failing"),
            ("\x1b[0m\x1b[92m \x1b[0m\x1b[32m 0 passing\x1b[0m\x1b[90m (329ms)\x1b[0m", "  0 passing (329ms)"),
            ("\x1b[38;5;80mx\x1b[2K\x1b[?25l\x1b[1;1Hy", "xy"),
            ("\x1b]0;title\x07a\x1b]8;;http://x\x1b\\b", "ab"),
            ("\x1b(Ba\x1b7b\x1b", "ab"),
            ("50%\r100%\r\nnext\x07", "50%100%\nnext"),
            // an escape cut short does not eat the next line
            ("\x1b]0;no end\nkept\x1b[\nkept", "\nkept\nkept"),
            ("[31m stays, so do\ttabs, ✓ and é", "[31m stays, so do\ttabs, ✓ and é"),
        ] {
            assert_eq!(plain(raw), want, "{raw:?}");
        }
    }

    #[test]
    fn a_stopped_run_reports_only_what_ran() {
        let p = |n: &str| PlannedTest { test: TestCase { name: n.into(), dialer: "a".into(), listener: "b".into(), transport: "tcp".into(), secure: None, muxer: None }, expect: None, legacy: None };
        let ids = BTreeMap::new();
        let ran = TestResult { verdict: "pass".into(), ..not_run(&p("one"), &ids) };
        let rs = vec![ran, not_run(&p("two"), &ids), not_run(&p("three"), &ids)];
        let (counts, failed_by_phase) = counts(&rs);
        let rep = RunReport { schema: "x", lane: "full".into(), started_unix: 0.0, wall_s: 5.0, workers: 1, host_cpus: 1, counts, failed_by_phase, tests: &rs };
        let y = results_yaml(&rep, "t");
        assert!(y.contains("total: 1\n  passed: 1\n  failed: 0"), "{y}");
        assert!(!y.contains("name: two"), "{y}");
        let md = markdown(&rep);
        assert!(md.contains("Stopped early: 1 of 3 tests ran"), "{md}");
    }
}
