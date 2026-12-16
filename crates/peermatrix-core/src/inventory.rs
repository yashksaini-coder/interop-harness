//! What images this machine has, and where the missing ones would come from. Read with one
//! `docker images` call, so the TUI can refresh it without stalling. Registry lookups are a
//! separate, slower step (one HTTP request per image) that callers run in the background.
use crate::runner::docker;
use crate::suite::Suite;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Local {
    /// The cache tag for the current fingerprint is here: ready to run.
    Current,
    /// An image under the test name is here, but not for the current fingerprint
    /// (images.yaml or the Dockerfile changed since it was built or pulled).
    Stale,
    Missing,
}

#[derive(Serialize, Clone, Debug)]
pub struct ImageState {
    pub id: String,
    pub fingerprint: String,
    pub local: Local,
    pub size_mb: Option<f64>,
    /// None until looked up (or when the registry would not say); Some(true) = can be pulled.
    pub in_registry: Option<bool>,
    pub legacy: bool,
    pub browser: bool,
}

/// Parse `docker images` sizes ("4.48GB", "158MB", "870kB") into MB.
pub fn parse_size_mb(s: &str) -> Option<f64> {
    let s = s.trim();
    let split = s.find(|c: char| c.is_ascii_alphabetic())?;
    let (n, unit) = s.split_at(split);
    let n: f64 = n.trim().parse().ok()?;
    Some(match unit.to_ascii_uppercase().as_str() {
        "B" => n / 1e6,
        "KB" => n / 1e3,
        "MB" => n,
        "GB" => n * 1e3,
        "TB" => n * 1e6,
        _ => return None,
    })
}

/// Name -> size in MB for every local image, from one `docker images` call.
/// Empty when Docker is not reachable.
pub fn local_images() -> BTreeMap<String, Option<f64>> {
    let mut m = BTreeMap::new();
    if let Ok((0, out, _)) = docker(&["images", "--format", "{{.Repository}}:{{.Tag}}\t{{.Size}}"]) {
        for l in out.lines() {
            if let Some((n, sz)) = l.split_once('\t') {
                m.insert(n.to_string(), parse_size_mb(sz));
                if let Some(base) = n.strip_suffix(":latest") {
                    m.insert(base.to_string(), parse_size_mb(sz));
                }
            }
        }
    }
    m
}

/// Every implementation's image state, given the local image list (see `local_images`).
pub fn scan_with(suite: &Suite, local: &BTreeMap<String, Option<f64>>) -> Vec<ImageState> {
    suite
        .images
        .implementations
        .iter()
        .map(|i| {
            let fp = suite.fps.get(&i.id).cloned().unwrap_or_default();
            let cache = format!("peermatrix-cache/{}:{fp}", i.id);
            let target = suite.repo.image_template.replace("{id}", &i.id);
            let (state, size) = if let Some(sz) = local.get(&cache) {
                (Local::Current, *sz)
            } else if let Some(sz) = local.get(&target) {
                (Local::Stale, *sz)
            } else {
                (Local::Missing, None)
            };
            ImageState { id: i.id.clone(), fingerprint: fp, local: state, size_mb: size, in_registry: None, legacy: i.legacy, browser: i.source_type() == "browser" }
        })
        .collect()
}

pub fn scan(suite: &Suite) -> Vec<ImageState> {
    scan_with(suite, &local_images())
}

/// Ids whose image is ready to run here.
pub fn ready(states: &[ImageState]) -> BTreeSet<String> {
    states.iter().filter(|s| s.local == Local::Current).map(|s| s.id.clone()).collect()
}

/// Whether `{registry}/peermatrix/{id}:{fp}` exists, by asking the registry for its manifest.
/// None when the registry needs a login or cannot be reached (the pull itself will tell).
pub fn registry_has(registry: &str, id: &str, fp: &str) -> Option<bool> {
    let (host, path) = registry.split_once('/').unwrap_or((registry, ""));
    let repo = if path.is_empty() { format!("peermatrix/{id}") } else { format!("{path}/peermatrix/{id}") };
    let accept = "Accept: application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.docker.distribution.manifest.v2+json, application/vnd.oci.image.manifest.v1+json";
    // Docker treats localhost registries as plain HTTP; everything else is HTTPS.
    let schemes: &[&str] = if host.starts_with("localhost") || host.starts_with("127.") { &["http", "https"] } else { &["https"] };
    for scheme in schemes {
        let url = format!("{scheme}://{host}/v2/{repo}/manifests/{fp}");
        let out = std::process::Command::new("curl").args(["-s", "-o", "/dev/null", "-w", "%{http_code}", "-I", "-m", "5", "-H", accept, &url]).output().ok()?;
        match String::from_utf8_lossy(&out.stdout).trim() {
            "200" => return Some(true),
            "404" => return Some(false),
            _ => continue,
        }
    }
    None
}

/// Remove the images of these implementations (test name and cache tag) and nothing else.
/// Returns the names removed. A later run pulls or builds them again.
pub fn remove(suite: &Suite, ids: &[String]) -> Vec<String> {
    let local = local_images();
    let mut gone = vec![];
    for id in ids {
        let target = suite.repo.image_template.replace("{id}", id);
        let cache_prefix = format!("peermatrix-cache/{id}:");
        let names: Vec<&String> = local.keys().filter(|n| *n == &target || **n == format!("{target}:latest") || n.starts_with(&cache_prefix)).collect();
        for n in names {
            if !n.contains(':') && local.contains_key(&format!("{n}:latest")) {
                continue; // removed under its :latest name
            }
            if let Ok((0, _, _)) = docker(&["rmi", n]) {
                gone.push(n.clone());
            }
        }
    }
    let _ = docker(&["image", "prune", "-f"]);
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_size_mb("4.48GB"), Some(4480.0));
        assert_eq!(parse_size_mb("158MB"), Some(158.0));
        assert_eq!(parse_size_mb("870kB"), Some(0.87));
        assert_eq!(parse_size_mb("?"), None);
    }
}
