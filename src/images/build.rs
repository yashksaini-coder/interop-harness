//! Images: prebuilt first, build only on a miss.
//!
//! Each implementation's image is addressed by its fingerprint (images.yaml entry + git blob
//! ids of its build inputs; a browser image also folds in its base image's fingerprint).
//! Lookup order: local cache tag -> registry pull by fingerprint -> native build.
//! The native build does what unified-testing's build-single-image.sh does, with the same
//! Dockerfiles, build contexts, patches and build-args, but without bash, yq or archive zips:
//! a GitHub source is a shallow `git fetch` of the pinned commit.

use crate::images::fingerprint::{self, hex, Tree};
use crate::selection::model::{check_name, ImagesFile, Impl};
use crate::run::events::{Event, Sink};
use crate::run::runner::docker;
use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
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
    pub mode: ImageMode,
}

#[derive(Serialize, Clone, Debug)]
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

/// `rel` below `base` with symlinks resolved, or an error when that is outside `base`.
/// `load_images` already refuses `..` and absolute paths; this also covers symlinks, which a
/// checkout or a fetched source can contain.
fn inside(base: &Path, rel: impl AsRef<Path>, what: &str) -> Result<PathBuf> {
    let rel = rel.as_ref();
    let base = std::fs::canonicalize(base).with_context(|| base.display().to_string())?;
    let p = std::fs::canonicalize(base.join(rel)).with_context(|| format!("{what} {rel:?} under {}", base.display()))?;
    if !p.starts_with(&base) {
        return Err(anyhow!("{what} {rel:?} points outside {}", base.display()));
    }
    Ok(p)
}

/// Removes a temporary work copy when the build ends, also when it ends early with an error.
struct WorkDir(Option<PathBuf>);
impl Drop for WorkDir {
    fn drop(&mut self) {
        if let Some(w) = self.0.take() {
            let _ = std::fs::remove_dir_all(w);
        }
    }
}

/// Where `peermatrix` keeps fetched sources (one clean checkout per repo@commit).
pub fn default_cache_dir() -> String {
    if let Ok(d) = std::env::var("PEERMATRIX_CACHE") {
        return d;
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    format!("{home}/.cache/peermatrix")
}

fn sh(cmd: &mut Command, log: &std::fs::File, what: &str) -> Result<()> {
    let st = cmd.stdout(log.try_clone()?).stderr(log.try_clone()?).status().with_context(|| what.to_string())?;
    if !st.success() {
        return Err(anyhow!("{what} failed"));
    }
    Ok(())
}

/// Fetch exactly one commit of a GitHub repo (shallow), with submodules when asked.
/// Replaces unified-testing's archive-zip download + unzip (and its git-clone path for submodules).
fn fetch_github(cfg: &BuildConfig, repo: &str, commit: &str, submodules: bool, log: &std::fs::File) -> Result<PathBuf> {
    match repo.split_once('/') {
        Some((owner, name)) => {
            check_name(owner, "source.repo owner")?;
            check_name(name, "source.repo name")?;
        }
        None => return Err(anyhow!("source.repo {repo:?} should be owner/name")),
    }
    if !(7..=40).contains(&commit.len()) || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(anyhow!("source.commit {commit:?} should be a 7 to 40 character hex commit id"));
    }
    let dir = PathBuf::from(format!("{}/src/{}-{}", cfg.cache_dir, repo.replace('/', "_"), commit));
    // next to the checkout, not in it: a fetched repo could ship a symlink of that name
    let done = PathBuf::from(format!("{}.complete", dir.display()));
    if done.exists() && dir.exists() {
        return Ok(dir);
    }
    let _ = std::fs::remove_file(&done);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let url = format!("https://github.com/{repo}");
    let g = |args: &[&str]| {
        let mut c = Command::new("git");
        c.arg("-C").arg(&dir).args(args);
        c
    };
    sh(&mut g(&["init", "-q"]), log, "git init")?;
    sh(&mut g(&["fetch", "-q", "--depth", "1", &url, commit]), log, &format!("git fetch {repo}@{commit}"))?;
    sh(&mut g(&["-c", "advice.detachedHead=false", "checkout", "-q", "FETCH_HEAD"]), log, "git checkout")?;
    if submodules {
        sh(&mut g(&["submodule", "update", "--init", "--recursive", "--depth", "1"]), log, "git submodule update")?;
    }
    std::fs::write(&done, "")?;
    Ok(dir)
}

/// Copy a directory to a fresh temp dir (patches never touch the fetched source or the user's
/// tree). It is under the cache folder, not the output folder: that one is inside the checkout
/// by default, where a symlink could turn the `remove_dir_all` on someone else's files.
fn temp_copy(src: &Path, cache_dir: &str, id: &str) -> Result<PathBuf> {
    let dst = PathBuf::from(format!("{cache_dir}/work/{}-{id}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dst);
    std::fs::create_dir_all(dst.parent().unwrap())?;
    let st = Command::new("cp").arg("-a").arg(src).arg(&dst).status()?;
    if !st.success() {
        return Err(anyhow!("copying {} failed", src.display()));
    }
    Ok(dst)
}

/// `patch -p1` inside `target`, patch file at `<test_dir>/<patchPath>/<patchFile>`, like apply_patch_if_specified.
fn apply_patch(cfg: &BuildConfig, i: &Impl, target: &Path, log: &std::fs::File) -> Result<()> {
    let (Some(pp), Some(pf)) = (i.src("patchPath"), i.src("patchFile")) else { return Ok(()) };
    if pp.is_empty() || pf.is_empty() {
        return Ok(());
    }
    if pf.contains('/') {
        return Err(anyhow!("patchFile must be a bare file name, got {pf}"));
    }
    // the patch must be in patchPath itself: only that folder is in the fingerprint
    let dir = inside(&Path::new(&cfg.repo).join(&cfg.test_dir), &pp, "source.patchPath")?;
    let full = inside(&dir, &pf, "source.patchFile")?;
    let f = std::fs::File::open(&full).with_context(|| format!("patch file {}", full.display()))?;
    let st = Command::new("patch").arg("-p1").current_dir(target).stdin(f).stdout(log.try_clone()?).stderr(log.try_clone()?).status()?;
    if !st.success() {
        return Err(anyhow!("applying {} failed", full.display()));
    }
    Ok(())
}

/// Native build with the same inputs and build-args as unified-testing's build-single-image.sh.
fn run_build(cfg: &BuildConfig, i: &Impl) -> Result<()> {
    check_name(&i.id, "implementation id")?;
    std::fs::create_dir_all(format!("{}/logs", cfg.out_dir))?;
    let log = std::fs::File::create(format!("{}/logs/{}.build.log", cfg.out_dir, i.id))?;
    let name = cfg.image_template.replace("{id}", &i.id);
    let host_os = std::env::var("HOST_OS").unwrap_or_else(|_| "linux".into());
    let test_dir = std::fs::canonicalize(format!("{}/{}", cfg.repo, cfg.test_dir))?;
    let has_patch = i.src("patchFile").map(|p| !p.is_empty()).unwrap_or(false);
    let mut work = WorkDir(None);
    let (dockerfile, context, extra): (PathBuf, PathBuf, Vec<String>) = match i.source_type().as_str() {
        "github" => {
            let repo = i.src("repo").ok_or_else(|| anyhow!("{}: source.repo missing", i.id))?;
            let commit = i.src("commit").ok_or_else(|| anyhow!("{}: source.commit missing", i.id))?;
            let subs = i.source.get("requiresSubmodules").and_then(|v| v.as_bool()).unwrap_or(false);
            let mut root = fetch_github(cfg, &repo, &commit, subs, &log)?;
            if has_patch {
                root = temp_copy(&root, &cfg.cache_dir, &i.id)?;
                work.0 = Some(root.clone());
            }
            let bc = i.src("buildContext").unwrap_or_else(|| ".".into());
            let ctx = inside(&root, &bc, "source.buildContext")?;
            apply_patch(cfg, i, &ctx, &log)?;
            let df = i.src("dockerfile").ok_or_else(|| anyhow!("{}: source.dockerfile missing", i.id))?;
            (inside(&root, &df, "source.dockerfile")?, ctx, vec![])
        }
        "local" => {
            let p = i.src("path").ok_or_else(|| anyhow!("{}: source.path missing", i.id))?;
            let df = i.src("dockerfile").unwrap_or_else(|| "Dockerfile".into());
            let mut ctx = inside(&test_dir, &p, "source.path")?;
            if has_patch {
                ctx = temp_copy(&ctx, &cfg.cache_dir, &i.id)?;
                work.0 = Some(ctx.clone());
                apply_patch(cfg, i, &ctx, &log)?;
            }
            // inside `path`, not just the checkout: only that folder is in the fingerprint
            (inside(&ctx, &df, "source.dockerfile")?, ctx, vec![])
        }
        "browser" => {
            let df = i.src("dockerfile").ok_or_else(|| anyhow!("{}: source.dockerfile missing", i.id))?;
            let base = cfg.image_template.replace("{id}", &i.src("baseImage").unwrap_or_default());
            let browser = i.src("browser").unwrap_or_default();
            let df = Path::new(&df);
            let mut ctx = inside(&test_dir, df.parent().unwrap_or(Path::new("")), "source.dockerfile folder")?;
            let dfp = if has_patch {
                ctx = temp_copy(&ctx, &cfg.cache_dir, &i.id)?;
                work.0 = Some(ctx.clone());
                apply_patch(cfg, i, &ctx, &log)?;
                inside(&ctx, df.file_name().unwrap_or_default(), "source.dockerfile")?
            } else {
                inside(&test_dir, df, "source.dockerfile")?
            };
            (dfp, ctx, vec![format!("BASE_IMAGE={base}"), format!("BROWSER={browser}")])
        }
        other => return Err(anyhow!("unknown source type {other} for {}", i.id)),
    };
    let mut c = Command::new("docker");
    c.arg("build").arg("-f").arg(&dockerfile);
    for a in extra.iter().chain(std::iter::once(&format!("HOST_OS={host_os}"))) {
        c.arg("--build-arg").arg(a);
    }
    c.arg("-t").arg(&name).arg(&context);
    let r = sh(&mut c, &log, &format!("docker build {}", i.id));
    drop(work);
    r.map_err(|e| anyhow!("{e}, see {}/logs/{}.build.log", cfg.out_dir, i.id))
}

/// How images are obtained. Auto = local cache tag, then registry pull by fingerprint, then build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageMode {
    Auto,
    /// Never build: a missing image is an error for the tests that need it
    Pull,
    /// Never pull: build what is not cached locally (unified-testing's behaviour)
    Build,
}

struct Ctx<'a> {
    cfg: &'a BuildConfig,
    by_id: BTreeMap<&'a str, &'a Impl>,
    fps: &'a BTreeMap<String, String>,
    done: BTreeMap<String, ImageResult>,
    order: Vec<String>,
    sink: Sink<'a>,
}

fn pull(r: &str) -> bool {
    docker(&["pull", "-q", r]).map(|(c, _, _)| c == 0).unwrap_or(false)
}

/// Get one image under its unified-testing name. Bases of browser images are only fetched
/// when the browser image itself has to be built.
fn ensure_one(cx: &mut Ctx, id: &str) -> Result<()> {
    if cx.done.contains_key(id) {
        return Ok(());
    }
    let cfg = cx.cfg;
    let i = *cx.by_id.get(id).ok_or_else(|| anyhow!("unknown implementation {id}"))?;
    let fp = cx.fps[id].clone();
    if !cfg.dry_run {
        (cx.sink)(Event::ImageStarted { id: id.to_string(), fingerprint: fp.clone() });
    }
    let target = cfg.image_template.replace("{id}", id);
    let local = format!("peermatrix-cache/{id}:{fp}");
    let remote = cfg.registry.as_ref().map(|r| format!("{r}/peermatrix/{id}:{fp}"));
    let t = Instant::now();
    let mut note = None;
    let outcome = if exists(&local) {
        if !cfg.dry_run {
            tag(&local, &target)?;
        }
        if cfg.dry_run { "would-use-cache" } else { "local-hit" }
    } else if cfg.dry_run {
        match (cfg.mode, remote.is_some()) {
            (ImageMode::Pull, true) => "would-pull",
            (ImageMode::Pull, false) => "missing",
            (ImageMode::Auto, true) => "would-pull-or-build",
            _ => "would-build",
        }
    } else if cfg.mode != ImageMode::Build && remote.as_ref().map(|r| pull(r)).unwrap_or(false) {
        let r = remote.as_ref().unwrap();
        tag(r, &local)?;
        tag(r, &target)?;
        // keep one name per image: the registry tag is only needed again for a push
        let _ = docker(&["rmi", r]);
        "registry-hit"
    } else if cfg.mode == ImageMode::Pull {
        note = Some(match &remote {
            Some(r) => format!("not in registry: {r}"),
            None => "no registry configured (--registry or PEERMATRIX_REGISTRY)".into(),
        });
        "missing"
    } else {
        let mut base_failed = None;
        if let Some(b) = base_of(i) {
            ensure_one(cx, &b)?;
            if matches!(cx.done[&b].outcome.as_str(), "failed" | "missing") {
                base_failed = Some(b);
            }
        }
        if let Some(b) = base_failed {
            note = Some(format!("base image {b} unavailable"));
            "failed"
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
                        let _ = docker(&["rmi", r]);
                    }
                    "built"
                }
                Err(e) => {
                    note = Some(format!("{e:#}"));
                    "failed"
                }
            }
        }
    };
    let secs = t.elapsed().as_secs_f64();
    let r = ImageResult { id: id.to_string(), fingerprint: fp, outcome: outcome.into(), seconds: secs, size_mb: if cfg.dry_run { None } else { size_mb(&target) }, note };
    (cx.sink)(Event::ImageReady { image: r.clone() });
    cx.order.push(id.to_string());
    cx.done.insert(id.to_string(), r);
    Ok(())
}

/// Get every image in `ids`, sending `ImageStarted` and `ImageReady` for each (and for any
/// base image a browser image needs). The caller sends `ImagesDone` with the report.
pub fn build(cfg: &BuildConfig, images: &ImagesFile, fps: &BTreeMap<String, String>, ids: &[String], sink: Sink) -> Result<BuildReport> {
    std::fs::create_dir_all(&cfg.out_dir)?;
    let t0 = Instant::now();
    let mut cx = Ctx { cfg, by_id: images.implementations.iter().map(|i| (i.id.as_str(), i)).collect(), fps, done: BTreeMap::new(), order: vec![], sink };
    for id in ids {
        ensure_one(&mut cx, id)?;
    }
    let Ctx { done, order, by_id, .. } = cx;
    let mut results: Vec<ImageResult> = order.iter().map(|id| done[id].clone()).collect();
    if ids.iter().any(|id| by_id.get(id.as_str()).map(|i| i.legacy).unwrap_or(false)) {
        let r = ensure_proxy(cfg)?;
        sink(Event::ImageReady { image: r.clone() });
        results.push(r);
    }
    let mut counts = BTreeMap::new();
    for r in &results {
        *counts.entry(r.outcome.clone()).or_insert(0) += 1;
    }
    let rep = BuildReport { schema: "peermatrix/build/v1", registry: cfg.registry.clone(), wall_s: t0.elapsed().as_secs_f64(), counts, images: results };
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
    let local = format!("peermatrix-cache/redis-proxy:{fp}");
    let remote = cfg.registry.as_ref().map(|r| format!("{r}/peermatrix/redis-proxy:{fp}"));
    let t = Instant::now();
    let mut note = None;
    let outcome = if exists(&local) {
        if !cfg.dry_run {
            tag(&local, PROXY_IMAGE)?;
        }
        if cfg.dry_run { "would-use-cache" } else { "local-hit" }
    } else if cfg.dry_run {
        "would-build"
    } else if cfg.mode != ImageMode::Build && remote.as_ref().map(|r| pull(r)).unwrap_or(false) {
        let r = remote.as_ref().unwrap();
        tag(r, &local)?;
        tag(r, PROXY_IMAGE)?;
        let _ = docker(&["rmi", r]);
        "registry-hit"
    } else {
        std::fs::create_dir_all(format!("{}/logs", cfg.out_dir))?;
        let log = std::fs::File::create(format!("{}/logs/redis-proxy.build.log", cfg.out_dir))?;
        let built = inside(Path::new(&cfg.repo), "lib/redis-proxy", "redis-proxy folder")
            .and_then(|ctx| sh(Command::new("docker").args(["build", "-t", PROXY_IMAGE]).arg(&ctx), &log, "docker build redis-proxy"));
        if let Err(e) = built {
            note = Some(format!("{e:#}, see {}/logs/redis-proxy.build.log", cfg.out_dir));
            "failed"
        } else {
            tag(PROXY_IMAGE, &local)?;
            if let (Some(r), true) = (&remote, cfg.push) {
                tag(PROXY_IMAGE, r)?;
                let (c, _, e) = docker(&["push", "-q", r])?;
                if c != 0 {
                    note = Some(format!("push failed: {}", e.lines().last().unwrap_or("")));
                }
            }
            "built"
        }
    };
    let secs = t.elapsed().as_secs_f64();
    Ok(ImageResult { id: "redis-proxy".into(), fingerprint: fp, outcome: outcome.into(), seconds: secs, size_mb: if cfg.dry_run { None } else { size_mb(PROXY_IMAGE) }, note })
}

#[cfg(test)]
mod tests {
    use super::inside;

    #[test]
    fn symlinks_cannot_lead_outside() {
        let d = std::env::temp_dir().join(format!("peermatrix-inside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("base/images/go")).unwrap();
        // `base2` shares a prefix with `base` but is not inside it
        std::fs::create_dir_all(d.join("base2")).unwrap();
        let base = d.join("base");
        for (to, link) in [("images/go", "in"), ("../base2", "out"), ("/", "root")] {
            std::os::unix::fs::symlink(to, base.join(link)).unwrap();
        }
        for ok in ["images/go", "./images/go", ".", "in"] {
            assert!(inside(&base, ok, "path").is_ok(), "{ok}");
        }
        for bad in ["out", "root", "root/etc", "../base2", "/"] {
            let e = inside(&base, bad, "path").unwrap_err().to_string();
            assert!(e.contains("points outside"), "{bad}: {e}");
        }
        assert!(inside(&base, "nope", "path").is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
