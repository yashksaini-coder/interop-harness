//! Result store: one JSON line per finished test, never rewritten, so it holds every run.
//! Keyed by the two image IDs and the transport/secure/muxer, so a result stays valid until
//! either image changes. Each line also carries the run it came from, the test's parts, the
//! image fingerprints and the attempts, which the matrix (and later the history) screen read.
//! Lines written before milestone 4 have only key, name, verdict and time; they still load.
//! Locally a file; on AWS the same lines go to S3 (one object per run) and get merged.
use crate::model::TestCase;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredResult {
    pub key: String,
    pub name: String,
    pub verdict: String,
    pub finished_unix: f64,
    /// Start time of the run (unix seconds), the same for every line of one run
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test: Option<TestCase>,
    /// Content fingerprints of the dialer and listener images (images.yaml + image sources)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialer_fp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listener_fp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_phase: Option<String>,
    /// Each attempt's outcome and time, first to last (a flaky pass has two)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attempts: Vec<StoredAttempt>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StoredAttempt {
    pub outcome: String,
    pub total_ms: f64,
}

impl StoredResult {
    /// One line from a finished test. `fps` are the current image fingerprints by id.
    pub fn from_result(r: &crate::runner::TestResult, run: f64, fps: &std::collections::BTreeMap<String, String>) -> Option<StoredResult> {
        let t = &r.planned.test;
        Some(StoredResult {
            key: key(r.dialer_image.as_ref()?, r.listener_image.as_ref()?, t),
            name: t.name.clone(),
            verdict: r.verdict.clone(),
            finished_unix: now(),
            run: Some(run),
            test: Some(t.clone()),
            dialer_fp: fps.get(&t.dialer).cloned(),
            listener_fp: fps.get(&t.listener).cloned(),
            failed_phase: r.failed_phase.clone(),
            attempts: r.attempts.iter().map(|a| StoredAttempt { outcome: a.outcome.clone(), total_ms: a.total_ms }).collect(),
        })
    }

    /// True when this result was taken on the images that `fps` describe now.
    /// Old lines without fingerprints don't count as current: which images they ran on is
    /// unknown (History treats them the same way).
    pub fn current(&self, fps: &std::collections::BTreeMap<String, String>) -> bool {
        let same = |id: Option<&String>, fp: &Option<String>| match (id.and_then(|i| fps.get(i)), fp) {
            (Some(now), Some(then)) => now == then,
            (Some(_), None) => false,
            (None, _) => true,
        };
        let t = self.test.as_ref();
        same(t.map(|t| &t.dialer), &self.dialer_fp) && same(t.map(|t| &t.listener), &self.listener_fp)
    }
}

#[derive(Default)]
pub struct ResultStore {
    pub path: String,
    latest: HashMap<String, StoredResult>,
    /// Every line, oldest first
    pub all: Vec<StoredResult>,
}

/// Where results go when no `--store` is given: $PEERMATRIX_STORE, else
/// $XDG_STATE_HOME/peermatrix/results.jsonl, else ~/.local/state/peermatrix/results.jsonl.
pub fn default_path() -> String {
    if let Ok(p) = std::env::var("PEERMATRIX_STORE") {
        if !p.is_empty() {
            return p;
        }
    }
    let base = std::env::var("XDG_STATE_HOME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| format!("{}/.local/state", std::env::var("HOME").unwrap_or_else(|_| ".".into())));
    format!("{base}/peermatrix/results.jsonl")
}

pub fn key(dialer_image: &str, listener_image: &str, t: &TestCase) -> String {
    let mut h = Sha256::new();
    h.update(format!("{dialer_image}|{listener_image}|{}|{:?}|{:?}", t.transport, t.secure, t.muxer));
    crate::fingerprint::hex::encode(&h.finalize()[..])[..20].to_string()
}

pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64()
}

impl ResultStore {
    pub fn open(path: &str) -> Result<Self> {
        let mut s = ResultStore { path: path.to_string(), ..Default::default() };
        if let Ok(text) = std::fs::read_to_string(path) {
            for line in text.lines() {
                if let Ok(r) = serde_json::from_str::<StoredResult>(line) {
                    s.latest.insert(r.key.clone(), r.clone());
                    s.all.push(r);
                }
            }
        }
        Ok(s)
    }

    /// A store held in memory (tests, or a front end that builds one).
    pub fn from_rows(path: &str, rows: Vec<StoredResult>) -> Self {
        let latest = rows.iter().map(|r| (r.key.clone(), r.clone())).collect();
        ResultStore { path: path.to_string(), latest, all: rows }
    }

    /// The newest result for each test name (whatever images it ran on).
    pub fn latest_by_name(&self) -> HashMap<String, &StoredResult> {
        let mut m: HashMap<String, &StoredResult> = HashMap::new();
        for r in &self.all {
            match m.get(&r.name) {
                Some(old) if old.finished_unix > r.finished_unix => {}
                _ => {
                    m.insert(r.name.clone(), r);
                }
            }
        }
        m
    }

    /// Every result for one test name, newest first.
    pub fn history(&self, name: &str) -> Vec<&StoredResult> {
        let mut v: Vec<&StoredResult> = self.all.iter().filter(|r| r.name == name).collect();
        v.sort_by(|a, b| b.finished_unix.total_cmp(&a.finished_unix));
        v
    }
    pub fn recent_pass(&self, key: &str, max_age_h: f64) -> bool {
        self.latest.get(key).map(|r| (r.verdict == "pass" || r.verdict == "flaky") && now() - r.finished_unix < max_age_h * 3600.0).unwrap_or(false)
    }
    pub fn append(&self, rs: &[StoredResult]) -> Result<()> {
        if let Some(dir) = std::path::Path::new(&self.path).parent() {
            std::fs::create_dir_all(dir)?;
        }
        // One write for the whole run, so two runs finishing together don't interleave
        // half rows. If the file ends mid-line (an earlier write cut short), start on a new
        // line so the first row of this run isn't glued onto the fragment and lost.
        let mut buf = String::new();
        let ends_open = (|| -> std::io::Result<bool> {
            use std::io::{Read, Seek, SeekFrom};
            let mut f = std::fs::File::open(&self.path)?;
            if f.metadata()?.len() == 0 {
                return Ok(false);
            }
            f.seek(SeekFrom::End(-1))?;
            let mut last = [0u8; 1];
            f.read_exact(&mut last)?;
            Ok(last[0] != b'\n')
        })()
        .unwrap_or(false);
        if ends_open {
            buf.push('\n');
        }
        for r in rs {
            buf += &serde_json::to_string(r)?;
            buf.push('\n');
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.path)?;
        f.write_all(buf.as_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, verdict: &str, t: f64, dfp: &str) -> StoredResult {
        let tc = TestCase { name: name.into(), dialer: "a-v1".into(), listener: "b-v1".into(), transport: "tcp".into(), secure: None, muxer: None };
        StoredResult { key: name.into(), name: name.into(), verdict: verdict.into(), finished_unix: t, run: Some(t), test: Some(tc), dialer_fp: Some(dfp.into()), listener_fp: Some("L".into()), failed_phase: None, attempts: vec![] }
    }

    #[test]
    fn keeps_every_run_and_reads_old_lines() {
        let dir = std::env::temp_dir().join(format!("pm-store-{}", std::process::id()));
        let path = dir.join("r.jsonl").to_string_lossy().to_string();
        let _ = std::fs::remove_file(&path);
        let st = ResultStore::open(&path).unwrap();
        st.append(&[line("x", "fail", 1.0, "D1"), line("x", "pass", 2.0, "D2")]).unwrap();
        // a line written before milestone 4
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"{\"key\":\"k\",\"name\":\"y\",\"verdict\":\"pass\",\"finished_unix\":3.0}\n").unwrap();
        let st = ResultStore::open(&path).unwrap();
        assert_eq!(st.all.len(), 3);
        assert_eq!(st.latest_by_name()["x"].verdict, "pass");
        assert_eq!(st.history("x").iter().map(|r| r.verdict.as_str()).collect::<Vec<_>>(), ["pass", "fail"]);
        let fps: std::collections::BTreeMap<String, String> = [("a-v1".to_string(), "D2".to_string()), ("b-v1".to_string(), "L".to_string())].into_iter().collect();
        assert!(st.history("x")[0].current(&fps));
        assert!(!st.history("x")[1].current(&fps));
        assert!(st.history("y")[0].current(&fps));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn append_after_a_cut_short_line_keeps_the_new_rows() {
        let dir = std::env::temp_dir().join(format!("pm-store-cut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("r.jsonl").to_string_lossy().to_string();
        std::fs::write(&path, b"{\"key\":\"k\",\"name\":\"y\",\"verd").unwrap();
        let st = ResultStore::open(&path).unwrap();
        st.append(&[line("x", "pass", 1.0, "D1")]).unwrap();
        let st = ResultStore::open(&path).unwrap();
        assert_eq!(st.latest_by_name()["x"].verdict, "pass");
        let _ = std::fs::remove_dir_all(dir);
    }
}
