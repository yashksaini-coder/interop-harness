//! Writing a run's files, keeping a copy of each run, reading them back and opening the report.
//!
//! Each run writes into its output folder (`--out`, default `runs/latest`):
//!
//! | File | For | Format |
//! |---|---|---|
//! | `report.html` | people: one page, opens in any browser, no network | HTML |
//! | `results.json` | scripts: every test and attempt (`peermatrix/results/v1`) | JSON |
//! | `measurements.json` | scripts: timings and machine load (`peermatrix/measurements/v1`) | JSON |
//! | `results.yaml` | unified-testing's own format, for its tools | YAML |
//! | `summary.md` | a CI job summary or a PR comment | Markdown |
//!
//! The output folder is reused by the next run, so the five files (not the logs) are also
//! copied to `<archive>/<run id>/`, where the run id is the start time in UTC
//! (`20261218-171500`). The oldest copies beyond `--keep-runs` are removed.
use crate::results::html;
use crate::results::measurements::{self, Measurements};
use crate::results::report::{self, RunReport};
use crate::run::runner::TestResult;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;

/// The files a run leaves in its folder and its archived copy.
pub const FILES: &[&str] = &["report.html", "results.json", "measurements.json", "results.yaml", "summary.md"];

/// Write every file of a run into `dir`.
pub fn write_run(dir: &str, rep: &RunReport, test_pass: &str, m: &Measurements) -> Result<()> {
    report::write_all(dir, rep, test_pass)?;
    std::fs::write(format!("{dir}/measurements.json"), serde_json::to_string_pretty(m)?)?;
    std::fs::write(format!("{dir}/report.html"), html::render(rep, m))?;
    Ok(())
}

/// results.json as it is on disk.
#[derive(Deserialize)]
pub struct LoadedRun {
    pub schema: String,
    pub lane: String,
    pub started_unix: f64,
    pub wall_s: f64,
    pub workers: usize,
    pub host_cpus: usize,
    #[serde(default)]
    pub counts: BTreeMap<String, usize>,
    #[serde(default)]
    pub failed_by_phase: BTreeMap<String, usize>,
    pub tests: Vec<TestResult>,
}

impl LoadedRun {
    pub fn report(&self) -> RunReport<'_> {
        RunReport {
            schema: &self.schema,
            lane: self.lane.clone(),
            started_unix: self.started_unix,
            wall_s: self.wall_s,
            workers: self.workers,
            host_cpus: self.host_cpus,
            counts: self.counts.clone(),
            failed_by_phase: self.failed_by_phase.clone(),
            tests: &self.tests,
        }
    }
}

pub fn load(dir: &str) -> Result<LoadedRun> {
    let path = format!("{dir}/results.json");
    let text = std::fs::read_to_string(&path).with_context(|| format!("no run in {dir} ({path} not found)"))?;
    serde_json::from_str(&text).with_context(|| format!("reading {path}"))
}

pub fn load_measurements(dir: &str) -> Option<Measurements> {
    serde_json::from_str(&std::fs::read_to_string(format!("{dir}/measurements.json")).ok()?).ok()
}

/// report.html of a run folder, written first if it is not there (a run from before reports).
/// An existing page is kept as it is: its log tails were read when the run finished, and the
/// log files may since belong to a newer run.
pub fn ensure(dir: &str) -> Result<String> {
    let path = format!("{dir}/report.html");
    if std::path::Path::new(&path).exists() {
        Ok(path)
    } else {
        rewrite(dir)
    }
}

/// Write report.html again from a run folder's results.json, keeping its measurements.json
/// (or making one without machine load and images, for runs from before it existed).
/// Returns the report's path.
pub fn rewrite(dir: &str) -> Result<String> {
    let run = load(dir)?;
    let rep = run.report();
    let m = match load_measurements(dir) {
        Some(m) => m,
        None => {
            let not_run = run.tests.iter().any(|t| t.verdict == "not-run");
            let m = measurements::build(&rep, not_run, None, vec![], 0);
            std::fs::write(format!("{dir}/measurements.json"), serde_json::to_string_pretty(&m)?)?;
            m
        }
    };
    let path = format!("{dir}/report.html");
    std::fs::write(&path, html::render(&rep, &m))?;
    Ok(path)
}

/// The default archive: an `archive` folder next to the output folder (`runs/latest` ->
/// `runs/archive`).
pub fn default_archive(out: &str) -> String {
    let parent = std::path::Path::new(out.trim_end_matches('/')).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    if parent.is_empty() {
        "archive".into()
    } else {
        format!("{parent}/archive")
    }
}

fn is_run_id(name: &str) -> bool {
    let b = name.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r).is_some_and(|s| s.iter().all(u8::is_ascii_digit));
    b.len() >= 15 && digits(0..8) && b[8] == b'-' && digits(9..15) && (b.len() == 15 || (b[15] == b'-' && b.len() > 16 && digits(16..b.len())))
}

/// Copy a finished run's files from `out` to `<archive>/<run id>/`, then remove the oldest
/// copies beyond `keep` (0 keeps all). Only folders named like a run id that hold a
/// results.json are ever removed, and never the copy just made or `out` itself. Returns the
/// copy's folder and any old copy that could not be removed.
pub fn archive(out: &str, archive: &str, run_id: &str, keep: usize) -> Result<(String, Vec<String>)> {
    let archive = archive.trim_end_matches('/');
    let out = out.trim_end_matches('/');
    if !is_run_id(run_id) {
        bail!("not a run id: {run_id}");
    }
    std::fs::create_dir_all(archive)?;
    let mut dir = format!("{archive}/{run_id}");
    let mut n = 2;
    while std::path::Path::new(&dir).exists() {
        dir = format!("{archive}/{run_id}-{n}");
        n += 1;
    }
    std::fs::create_dir(&dir)?;
    for f in FILES {
        let src = format!("{out}/{f}");
        if std::path::Path::new(&src).exists() {
            std::fs::copy(&src, format!("{dir}/{f}")).with_context(|| format!("copying {src}"))?;
        }
    }
    let mut not_removed = vec![];
    if keep > 0 {
        let same = |a: &str, b: &str| match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => a == b,
        };
        // never the copy just made (the clock may have gone back) and never the output folder
        for r in list(archive).iter().skip(keep).filter(|r| !same(&r.dir, &dir) && !same(&r.dir, out)) {
            if let Err(e) = std::fs::remove_dir_all(&r.dir) {
                not_removed.push(format!("{}: {e}", r.dir));
            }
        }
    }
    Ok((dir, not_removed))
}

pub struct ArchivedRun {
    pub id: String,
    pub dir: String,
    pub tests: usize,
    pub passed: usize,
    pub look: usize,
    pub wall_s: f64,
}

/// The archived runs, newest first.
pub fn list(archive: &str) -> Vec<ArchivedRun> {
    let mut v: Vec<ArchivedRun> = std::fs::read_dir(archive)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let id = e.file_name().to_string_lossy().into_owned();
            let dir = format!("{}/{id}", archive.trim_end_matches('/'));
            if !is_run_id(&id) || !std::path::Path::new(&format!("{dir}/results.json")).exists() {
                return None;
            }
            let (counts, wall_s) = match load(&dir) {
                Ok(r) => (r.counts, r.wall_s),
                Err(_) => (BTreeMap::new(), 0.0),
            };
            let c = |v: &str| counts.get(v).copied().unwrap_or(0);
            Some(ArchivedRun {
                tests: counts.iter().filter(|(k, _)| k.as_str() != "not-run").map(|(_, n)| n).sum(),
                passed: c("pass"),
                look: c("fail") + c("timeout") + c("infra"),
                wall_s,
                id,
                dir,
            })
        })
        .collect();
    // "-2" copies of the same second sort after the first: compare (time, number)
    let key = |id: &str| (id[..15].to_string(), id.get(16..).and_then(|n| n.parse::<u32>().ok()).unwrap_or(1));
    v.sort_by_key(|r| std::cmp::Reverse(key(&r.id)));
    v
}

/// Open a file in the default browser (`open` on macOS, `xdg-open` elsewhere), without
/// waiting for it and without letting it write to the terminal.
pub fn open(path: &str) -> Result<()> {
    let full = std::fs::canonicalize(path).with_context(|| format!("{path} not found"))?;
    let (opener, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("open", &[])
    } else if cfg!(windows) {
        ("cmd", &["/C", "start", ""])
    } else {
        ("xdg-open", &[])
    };
    let mut child = std::process::Command::new(opener)
        .args(args)
        .arg(&full)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .with_context(|| format!("could not start {opener}; open {} by hand", full.display()))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_folder_sits_next_to_the_output() {
        assert_eq!(default_archive("runs/latest"), "runs/archive");
        assert_eq!(default_archive("runs/latest/"), "runs/archive");
        assert_eq!(default_archive("out"), "archive");
        assert_eq!(default_archive("/tmp/x/y"), "/tmp/x/archive");
    }

    fn temp(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("peermatrix-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.to_string_lossy().into_owned()
    }

    #[test]
    fn a_run_writes_reads_back_and_rewrites() {
        let root = temp("roundtrip");
        let out = format!("{root}/runs/latest");
        std::fs::create_dir_all(&out).unwrap();
        let rs = crate::results::testdata::results();
        let rep = crate::results::testdata::report(&rs);
        let m = measurements::build(&rep, true, None, vec![], 0);
        write_run(&out, &rep, "t", &m).unwrap();
        for f in FILES {
            assert!(std::path::Path::new(&format!("{out}/{f}")).exists(), "{f} missing");
        }
        let back = load(&out).unwrap();
        assert_eq!(back.tests.len(), 3);
        assert_eq!(back.report().counts, rep.counts);
        assert_eq!(load_measurements(&out).unwrap().run_id, m.run_id);
        // a run from before reports: only results.json
        std::fs::remove_file(format!("{out}/report.html")).unwrap();
        std::fs::remove_file(format!("{out}/measurements.json")).unwrap();
        let path = ensure(&out).unwrap();
        assert!(std::fs::read_to_string(path).unwrap().contains("Every test"));
        assert!(load_measurements(&out).is_some());
        assert!(ensure(&format!("{root}/nothing")).unwrap_err().to_string().contains("no run in"));
        // an existing page is left alone unless asked
        std::fs::write(format!("{out}/report.html"), "kept").unwrap();
        assert_eq!(std::fs::read_to_string(ensure(&out).unwrap()).unwrap(), "kept");
        assert_ne!(std::fs::read_to_string(rewrite(&out).unwrap()).unwrap(), "kept");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn archive_keeps_the_newest_and_leaves_other_folders_alone() {
        let root = temp("archive");
        let out = format!("{root}/latest");
        let arch = format!("{root}/archive");
        std::fs::create_dir_all(&out).unwrap();
        let rs = crate::results::testdata::results();
        let rep = crate::results::testdata::report(&rs);
        write_run(&out, &rep, "t", &measurements::build(&rep, false, None, vec![], 0)).unwrap();
        std::fs::create_dir_all(format!("{arch}/notes")).unwrap();
        std::fs::create_dir_all(format!("{arch}/20200101-000000")).unwrap(); // no results.json: not a run
        for id in ["20261218-100000", "20261218-110000", "20261218-120000"] {
            archive(&out, &arch, id, 2).unwrap();
        }
        let (same, _) = archive(&out, &format!("{arch}/"), "20261218-120000", 2).unwrap();
        assert!(same.ends_with("20261218-120000-2"), "{same}");
        let ids: Vec<String> = list(&arch).into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["20261218-120000-2", "20261218-120000"]);
        assert!(std::path::Path::new(&format!("{arch}/notes")).exists());
        assert!(std::path::Path::new(&format!("{arch}/20200101-000000")).exists());
        assert!(!std::path::Path::new(&format!("{same}/results.json")).metadata().unwrap().is_dir());
        let r = &list(&arch)[0];
        assert_eq!((r.tests, r.passed, r.look), (2, 1, 1));
        assert!(archive(&out, &arch, "../../etc", 2).is_err());
        // the clock went back: an older id is still kept, and the output folder is never removed
        let (old, _) = archive(&out, &arch, "20191231-000000", 1).unwrap();
        assert!(std::path::Path::new(&old).exists());
        // --out pointing at an old copy inside the archive: it is due for removal, but kept
        archive(&old, &arch, "20200102-000000", 1).unwrap();
        assert!(std::path::Path::new(&format!("{old}/results.json")).exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn run_ids() {
        assert!(is_run_id("20261218-171500"));
        assert!(is_run_id("20261218-171500-2"));
        assert!(!is_run_id("20261218-171500-"));
        assert!(!is_run_id("latest"));
        assert!(!is_run_id("2026121-1715000"));
        assert!(!is_run_id("20261218-171500x"));
    }
}
