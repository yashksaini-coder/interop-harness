//! images.yaml model (unified-testing transport schema) and test enumeration.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Alias {
    pub alias: String,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ImagesFile {
    #[serde(default, rename = "test-aliases")]
    pub aliases: Vec<Alias>,
    pub implementations: Vec<Impl>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Impl {
    pub id: String,
    pub source: serde_yaml::Value,
    #[serde(default)]
    pub transports: Vec<String>,
    #[serde(default, rename = "secureChannels")]
    pub secure: Vec<String>,
    #[serde(default)]
    pub muxers: Vec<String>,
    #[serde(default, rename = "dialOnly")]
    pub dial_only: Vec<String>,
    #[serde(default)]
    pub legacy: bool,
}

impl Impl {
    pub fn src(&self, key: &str) -> Option<String> {
        self.source.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
    }
    pub fn source_type(&self) -> String {
        self.src("type").unwrap_or_default()
    }
}

pub fn load_images(text: &str) -> Result<ImagesFile> {
    serde_yaml::from_str(text).context("parsing images.yaml")
}

pub const STANDALONE: &[&str] = &["quic", "quic-v1", "webtransport", "webrtc", "webrtc-direct", "https"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TestCase {
    pub name: String,
    pub dialer: String,
    pub listener: String,
    pub transport: String,
    pub secure: Option<String>,
    pub muxer: Option<String>,
}

fn common(a: &[String], b: &[String]) -> Vec<String> {
    a.iter().filter(|x| b.contains(x)).cloned().collect()
}

/// Enumerate every test exactly the way unified-testing's transport/lib/generate-tests.sh does,
/// with identical test names, so expectations and dashboards line up with upstream.
pub fn enumerate(images: &ImagesFile) -> Vec<TestCase> {
    let mut out = Vec::new();
    for d in &images.implementations {
        for l in &images.implementations {
            for t in common(&d.transports, &l.transports) {
                if l.dial_only.contains(&t) {
                    continue;
                }
                if STANDALONE.contains(&t.as_str()) {
                    out.push(TestCase {
                        name: format!("{} x {} ({})", d.id, l.id, t),
                        dialer: d.id.clone(),
                        listener: l.id.clone(),
                        transport: t.clone(),
                        secure: None,
                        muxer: None,
                    });
                } else {
                    for s in common(&d.secure, &l.secure) {
                        for m in common(&d.muxers, &l.muxers) {
                            out.push(TestCase {
                                name: format!("{} x {} ({}, {}, {})", d.id, l.id, t, s, m),
                                dialer: d.id.clone(),
                                listener: l.id.clone(),
                                transport: t.clone(),
                                secure: Some(s.clone()),
                                muxer: Some(m.clone()),
                            });
                        }
                    }
                }
            }
        }
    }
    out
}

/// Family = id up to the version ("go-v0.52" -> "go", "chromium-js-v3.x" -> "chromium-js").
/// Variant = anything after the version ("js-v3.x-webrtc-direct-v2" -> Some("webrtc-direct-v2")).
pub fn family_version_variant(id: &str) -> (String, Option<String>, Option<String>) {
    let bytes = id.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i] == b'-' && bytes[i + 1] == b'v' && bytes[i + 2].is_ascii_digit() {
            let family = id[..i].to_string();
            let rest = &id[i + 2..];
            let (ver, variant) = match rest.find('-') {
                Some(j) => (rest[..j].to_string(), Some(rest[j + 1..].to_string())),
                None => (rest.to_string(), None),
            };
            return (family, Some(ver), variant);
        }
    }
    (id.to_string(), None, None)
}

pub fn version_key(v: &str) -> Vec<u64> {
    v.split('.')
        .map(|p| if p == "x" { u64::MAX } else { p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0) })
        .collect()
}

/// Latest non-legacy base version per family (no variant suffix, no "-pre").
pub fn default_anchors(images: &ImagesFile) -> Vec<String> {
    let mut best: BTreeMap<String, (Vec<u64>, String)> = BTreeMap::new();
    for i in &images.implementations {
        if i.legacy {
            continue;
        }
        let (fam, ver, variant) = family_version_variant(&i.id);
        if variant.is_some() {
            continue;
        }
        let key = ver.as_deref().map(version_key).unwrap_or_default();
        match best.get(&fam) {
            Some((k, _)) if *k >= key => {}
            _ => {
                best.insert(fam, (key, i.id.clone()));
            }
        }
    }
    best.into_values().map(|(_, id)| id).collect()
}
