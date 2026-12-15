//! Milestone 2: build only images whose content fingerprint has not been built before.
//!
//! Each implementation's image is addressed by its fingerprint (images.yaml entry + git blob
//! ids of its build inputs; a browser image also folds in its base image's fingerprint).
//! Lookup order: local cache tag -> registry -> build with unified-testing's own
//! build-single-image.sh (so the per-source build logic stays upstream's).

use crate::fingerprint::{self, hex, Tree};
use crate::model::{ImagesFile, Impl};
use crate::runner::docker;
use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::time::Instant;

pub struct BuildConfig {
    pub repo: String,
    pub test_dir: String,
    pub image_template: String,
    pub registry: Option<String>,
    pub cache_dir: String,
    pub out_dir: String,
    pub dry_run: bool,
    pub push: bool,
}

#[derive(Serialize, Clone)]
pub struct ImageResult {
    pub id: String,
    pub fingerprint: String,
    /// local-hit | registry-hit | built | failed | would-build | would-use-cache
    pub outcome: String,
    pub seconds: f64,
    pub size_mb: Option<f64>,
    pub note: Option<String>,
}

#[derive(Serialize)]
pub struct BuildReport {
    pub schema: &'static str,
    pub registry: Option<String>,
    pub wall_s: f64,
    pub counts: BTreeMap<String, usize>,
    pub images: Vec<ImageResult>,
}

/// Fingerprints with browser images depending on their base image.
pub fn fingerprints(tree: &Tree, test_dir: &str, images: &ImagesFile) -> Result<BTreeMap<String, String>> {
    let own = fingerprint::digests(tree, test_dir, images)?;
    let mut out = BTreeMap::new();
    for i in &images.implementations {
        let mut fp = own[&i.id].clone();
        if let Some(base) = base_of(i) {
            if let Some(b) = own.get(&base) {
                let mut h = Sha256::new();
                h.update(fp.as_bytes());
                h.update(b.as_bytes());
                fp = hex::encode(&h.finalize()[..])[..16].to_string();
            }
        }
        out.insert(i.id.clone(), fp);
    }
    Ok(out)
}

fn base_of(i: &Impl) -> Option<String> {
    if i.source_type() == "browser" { i.src("baseImage") } else { None }
}

/// Requested ids plus the base images they need, bases first.
pub fn closure(images: &ImagesFile, ids: &[String]) -> Result<Vec<String>> {
    let by_id: BTreeMap<&str, &Impl> = images.implementations.iter().map(|i| (i.id.as_str(), i)).collect();
    let mut seen = BTreeSet::new();
    let mut order = Vec::new();
    fn visit(id: &str, by_id: &BTreeMap<&str, &Impl>, seen: &mut BTreeSet<String>, order: &mut Vec<String>) -> Result<()> {
        if !seen.insert(id.to_string()) {
            return Ok(());
        }
        let i = by_id.get(id).ok_or_else(|| anyhow!("unknown implementation {id}"))?;
        if let Some(b) = base_of(i) {
            visit(&b, by_id, seen, order)?;
        }
        order.push(id.to_string());
        Ok(())
    }
    for id in ids {
        visit(id, &by_id, &mut seen, &mut order)?;
    }
    Ok(order)
}

fn exists(name: &str) -> bool {
    docker(&["image", "inspect", "--format", "{{.Id}}", name]).map(|(c, _, _)| c == 0).unwrap_or(false)
}

fn size_mb(name: &str) -> Option<f64> {
    let (c, out, _) = docker(&["image", "inspect", "--format", "{{.Size}}", name]).ok()?;
    if c != 0 {
        return None;
    }
    out.trim().parse::<f64>().ok().map(|b| (b / 1e6 * 10.0).round() / 10.0)
}

fn tag(src: &str, dst: &str) -> Result<()> {
    let (c, _, e) = docker(&["tag", src, dst])?;
    if c != 0 {
        return Err(anyhow!("docker tag {src} {dst}: {e}"));
    }
    Ok(())
}

fn yaml_str(v: &Option<String>) -> String {
    match v {
        Some(s) => serde_json::to_string(s).unwrap(),
        None => "\"\"".into(),
    }
}

/// Same YAML that unified-testing's build_images_from_section writes for build-single-image.sh.
fn build_yaml(cfg: &BuildConfig, i: &Impl) -> Result<String> {
    let name = cfg.image_template.replace("{id}", &i.id);
    let t = i.source_type();
    let mut y = format!("imageName: {name}\nsourceType: {t}\ncacheDir: {}\nforceRebuild: true\n", cfg.cache_dir);
    match t.as_str() {
        "github" => {
            y += &format!(
                "\ngithub:\n  repo: {}\n  commit: {}\n  dockerfile: {}\n  buildContext: {}\n  patchPath: {}\n  patchFile: {}\n\nrequiresSubmodules: {}\n",
                yaml_str(&i.src("repo")),
                yaml_str(&i.src("commit")),
                yaml_str(&i.src("dockerfile")),
                yaml_str(&Some(i.src("buildContext").unwrap_or_else(|| ".".into()))),
                yaml_str(&i.src("patchPath")),
                yaml_str(&i.src("patchFile")),
                i.source.get("requiresSubmodules").and_then(|v| v.as_bool()).unwrap_or(false)
            );
        }
        "local" => {
            y += &format!(
                "\nlocal:\n  path: {}\n  dockerfile: {}\n  patchPath: {}\n  patchFile: {}\n",
                yaml_str(&i.src("path")),
                yaml_str(&Some(i.src("dockerfile").unwrap_or_else(|| "Dockerfile".into()))),
                yaml_str(&i.src("patchPath")),
                yaml_str(&i.src("patchFile"))
            );
        }
        "browser" => {
            let df = i.src("dockerfile").unwrap_or_default();
            let ctx = std::path::Path::new(&df).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| ".".into());
            let base = cfg.image_template.replace("{id}", &i.src("baseImage").unwrap_or_default());
            y += &format!(
                "\nbrowser:\n  baseImage: {}\n  browser: {}\n  dockerfile: {}\n  buildContext: {}\n  patchPath: {}\n  patchFile: {}\n",
                yaml_str(&Some(base)),
                yaml_str(&i.src("browser")),
                yaml_str(&Some(df)),
                yaml_str(&Some(ctx)),
                yaml_str(&i.src("patchPath")),
                yaml_str(&i.src("patchFile"))
            );
        }
        other => return Err(anyhow!("unknown source type {other} for {}", i.id)),
    }
    Ok(y)
}

fn run_build(cfg: &BuildConfig, i: &Impl) -> Result<()> {
    let ydir = format!("{}/build-yamls", cfg.out_dir);
    std::fs::create_dir_all(&ydir)?;
    std::fs::create_dir_all(format!("{}/logs", cfg.out_dir))?;
    let yfile = std::fs::canonicalize(&ydir)?.join(format!("{}.yaml", i.id));
    std::fs::write(&yfile, build_yaml(cfg, i)?)?;
    let log = std::fs::File::create(format!("{}/logs/{}.build.log", cfg.out_dir, i.id))?;
    let script = std::fs::canonicalize(format!("{}/lib/build-single-image.sh", cfg.repo)).context("unified-testing lib/build-single-image.sh")?;
    let st = Command::new("bash")
        .arg(script)
        .arg(&yfile)
        .current_dir(format!("{}/{}", cfg.repo, cfg.test_dir))
        .env("HOST_OS", std::env::var("HOST_OS").unwrap_or_else(|_| "linux".into()))
        .stdout(log.try_clone()?)
        .stderr(log)
        .status()?;
    if !st.success() {
        return Err(anyhow!("build failed, see {}/logs/{}.build.log", cfg.out_dir, i.id));
    }
    Ok(())
}

pub fn build(cfg: &BuildConfig, images: &ImagesFile, fps: &BTreeMap<String, String>, ids: &[String]) -> Result<BuildReport> {
    std::fs::create_dir_all(&cfg.out_dir)?;
    let by_id: BTreeMap<&str, &Impl> = images.implementations.iter().map(|i| (i.id.as_str(), i)).collect();
    let order = closure(images, ids)?;
    let t0 = Instant::now();
    let mut results = Vec::new();
    for id in &order {
        let i = by_id[id.as_str()];
        let fp = fps[id].clone();
        let target = cfg.image_template.replace("{id}", id);
        let local = format!("idesk-cache/{id}:{fp}");
        let remote = cfg.registry.as_ref().map(|r| format!("{r}/idesk/{id}:{fp}"));
        let t = Instant::now();
        let mut note = None;
        let outcome = if exists(&local) {
            if !cfg.dry_run {
                tag(&local, &target)?;
            }
            if cfg.dry_run { "would-use-cache" } else { "local-hit" }
        } else if cfg.dry_run {
            "would-build"
        } else if remote.as_ref().map(|r| docker(&["pull", "-q", r]).map(|(c, _, _)| c == 0).unwrap_or(false)).unwrap_or(false) {
            let r = remote.as_ref().unwrap();
            tag(r, &local)?;
            tag(r, &target)?;
            "registry-hit"
        } else {
            match run_build(cfg, i) {
                Ok(()) => {
                    tag(&target, &local)?;
                    if let (Some(r), true) = (&remote, cfg.push) {
                        tag(&target, r)?;
                        let (c, _, e) = docker(&["push", "-q", r])?;
                        if c != 0 {
                            note = Some(format!("push failed: {}", e.lines().last().unwrap_or("")));
                        }
                    }
                    "built"
                }
                Err(e) => {
                    note = Some(e.to_string());
                    "failed"
                }
            }
        };
        let secs = t.elapsed().as_secs_f64();
        println!("{:<16} {:<32} {:>7.1} s  {}{}", outcome, id, secs, fp, note.as_ref().map(|n| format!("  ({n})")).unwrap_or_default());
        results.push(ImageResult { id: id.clone(), fingerprint: fp, outcome: outcome.into(), seconds: secs, size_mb: if cfg.dry_run { None } else { size_mb(&target) }, note });
    }
    if order.iter().any(|id| by_id[id.as_str()].legacy) {
        results.push(ensure_proxy(cfg)?);
    }
    let mut counts = BTreeMap::new();
    for r in &results {
        *counts.entry(r.outcome.clone()).or_insert(0) += 1;
    }
    let rep = BuildReport { schema: "idesk/build/v1", registry: cfg.registry.clone(), wall_s: t0.elapsed().as_secs_f64(), counts, images: results };
    std::fs::write(format!("{}/build-report.json", cfg.out_dir), serde_json::to_string_pretty(&rep)?)?;
    Ok(rep)
}

pub const PROXY_IMAGE: &str = "libp2p-redis-proxy";

/// Legacy implementations need unified-testing's redis-proxy (lib/redis-proxy). It is cached
/// and pushed by fingerprint like any implementation image.
fn ensure_proxy(cfg: &BuildConfig) -> Result<ImageResult> {
    let tree = Tree::WorkTree { repo: cfg.repo.clone() };
    let mut h = Sha256::new();
    for (path, blob) in tree.blobs("lib/redis-proxy")? {
        h.update(path.as_bytes());
        h.update(blob.as_bytes());
    }
    let fp = hex::encode(&h.finalize()[..])[..16].to_string();
    let local = format!("idesk-cache/redis-proxy:{fp}");
    let remote = cfg.registry.as_ref().map(|r| format!("{r}/idesk/redis-proxy:{fp}"));
    let t = Instant::now();
    let mut note = None;
    let outcome = if exists(&local) {
        if !cfg.dry_run {
            tag(&local, PROXY_IMAGE)?;
        }
        if cfg.dry_run { "would-use-cache" } else { "local-hit" }
    } else if cfg.dry_run {
        "would-build"
    } else if remote.as_ref().map(|r| docker(&["pull", "-q", r]).map(|(c, _, _)| c == 0).unwrap_or(false)).unwrap_or(false) {
        let r = remote.as_ref().unwrap();
        tag(r, &local)?;
        tag(r, PROXY_IMAGE)?;
        "registry-hit"
    } else {
        std::fs::create_dir_all(format!("{}/logs", cfg.out_dir))?;
        let log = std::fs::File::create(format!("{}/logs/redis-proxy.build.log", cfg.out_dir))?;
        let st = Command::new("docker").args(["build", "-t", PROXY_IMAGE, &format!("{}/lib/redis-proxy", cfg.repo)]).stdout(log.try_clone()?).stderr(log).status()?;
        if st.success() {
            tag(PROXY_IMAGE, &local)?;
            if let (Some(r), true) = (&remote, cfg.push) {
                tag(PROXY_IMAGE, r)?;
                let (c, _, e) = docker(&["push", "-q", r])?;
                if c != 0 {
                    note = Some(format!("push failed: {}", e.lines().last().unwrap_or("")));
                }
            }
            "built"
        } else {
            note = Some(format!("build failed, see {}/logs/redis-proxy.build.log", cfg.out_dir));
            "failed"
        }
    };
    let secs = t.elapsed().as_secs_f64();
    println!("{:<16} {:<32} {:>7.1} s  {}{}", outcome, "redis-proxy", secs, fp, note.as_ref().map(|n| format!("  ({n})")).unwrap_or_default());
    Ok(ImageResult { id: "redis-proxy".into(), fingerprint: fp, outcome: outcome.into(), seconds: secs, size_mb: if cfg.dry_run { None } else { size_mb(PROXY_IMAGE) }, note })
}
