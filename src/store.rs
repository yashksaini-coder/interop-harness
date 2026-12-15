//! Result store: one JSON line per finished test. Keyed by the two image IDs and the
//! transport/secure/muxer, so a result stays valid until either image changes.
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
}

#[derive(Default)]
pub struct ResultStore {
    pub path: String,
    latest: HashMap<String, StoredResult>,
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
        let mut s = ResultStore { path: path.to_string(), latest: HashMap::new() };
        if let Ok(text) = std::fs::read_to_string(path) {
            for line in text.lines() {
                if let Ok(r) = serde_json::from_str::<StoredResult>(line) {
                    s.latest.insert(r.key.clone(), r);
                }
            }
        }
        Ok(s)
    }
    pub fn recent_pass(&self, key: &str, max_age_h: f64) -> bool {
        self.latest.get(key).map(|r| (r.verdict == "pass" || r.verdict == "flaky") && now() - r.finished_unix < max_age_h * 3600.0).unwrap_or(false)
    }
    pub fn append(&self, rs: &[StoredResult]) -> Result<()> {
        if let Some(dir) = std::path::Path::new(&self.path).parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.path)?;
        for r in rs {
            writeln!(f, "{}", serde_json::to_string(r)?)?;
        }
        Ok(())
    }
}
