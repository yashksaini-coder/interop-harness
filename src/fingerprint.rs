//! Content fingerprints for implementations. An implementation "changed" only when its
//! images.yaml entry or one of the files its image is built from changed. This replaces
//! "images.yaml changed => rebuild everything".
use crate::model::{ImagesFile, Impl};
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};

/// Where repository files come from: a git ref, or the working tree of a checkout.
#[derive(Clone, Debug)]
pub enum Tree {
    GitRef { repo: String, rev: String },
    WorkTree { repo: String },
}

impl Tree {
    pub fn repo(&self) -> &str {
        match self {
            Tree::GitRef { repo, .. } | Tree::WorkTree { repo } => repo,
        }
    }
    pub fn read(&self, path: &str) -> Result<String> {
        match self {
            Tree::GitRef { repo, rev } => {
                let o = Command::new("git").args(["-C", repo, "show", &format!("{rev}:{path}")]).output()?;
                if !o.status.success() {
                    bail!("git show {rev}:{path} failed");
                }
                Ok(String::from_utf8(o.stdout)?)
            }
            Tree::WorkTree { repo } => std::fs::read_to_string(format!("{repo}/{path}")).with_context(|| format!("reading {repo}/{path}")),
        }
    }
    /// (path, git blob id) for every file under `path`, sorted.
    pub fn blobs(&self, path: &str) -> Result<Vec<(String, String)>> {
        match self {
            Tree::GitRef { repo, rev } => {
                let o = Command::new("git").args(["-C", repo, "ls-tree", "-r", rev, "--", path]).output()?;
                let s = String::from_utf8(o.stdout)?;
                let mut v: Vec<(String, String)> = s
                    .lines()
                    .filter_map(|l| {
                        let (meta, p) = l.split_once('\t')?;
                        Some((p.to_string(), meta.split_whitespace().nth(2)?.to_string()))
                    })
                    .collect();
                v.sort();
                Ok(v)
            }
            Tree::WorkTree { repo } => {
                let base = format!("{repo}/{path}");
                let mut files = Vec::new();
                walk(std::path::Path::new(&base), &mut files);
                files.sort();
                if files.is_empty() {
                    return Ok(vec![]);
                }
                let mut child = Command::new("git")
                    .args(["hash-object", "--stdin-paths"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()?;
                {
                    let mut stdin = child.stdin.take().unwrap();
                    for f in &files {
                        writeln!(stdin, "{f}")?;
                    }
                }
                let out = child.wait_with_output()?;
                let ids: Vec<String> = String::from_utf8(out.stdout)?.lines().map(|s| s.to_string()).collect();
                Ok(files
                    .into_iter()
                    .map(|f| f.trim_start_matches(&format!("{repo}/")).to_string())
                    .zip(ids)
                    .collect())
            }
        }
    }
}

fn walk(p: &std::path::Path, out: &mut Vec<String>) {
    if p.is_file() {
        out.push(p.to_string_lossy().to_string());
    } else if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let name = e.file_name();
            if name == "node_modules" || name == ".git" || name == "target" {
                continue;
            }
            walk(&e.path(), out);
        }
    }
}

/// Files (relative to the repo root) whose content goes into an implementation's image.
pub fn inputs(test_dir: &str, i: &Impl) -> Vec<String> {
    let mut v = Vec::new();
    let t = i.source_type();
    if t == "local" {
        if let Some(p) = i.src("path") {
            v.push(format!("{test_dir}/{p}"));
        }
    }
    if t == "browser" {
        if let Some(p) = i.src("buildContext") {
            v.push(format!("{test_dir}/{p}"));
        }
        if let Some(p) = i.src("dockerfile") {
            v.push(format!("{test_dir}/{p}"));
        }
    }
    if let Some(p) = i.src("patchPath") {
        v.push(format!("{test_dir}/{p}"));
    }
    v
}

pub fn digest(tree: &Tree, test_dir: &str, i: &Impl) -> Result<String> {
    let mut h = Sha256::new();
    // The entry minus the capability lists: those change the test matrix, not the image.
    h.update(serde_json::to_string(&i.source)?.as_bytes());
    for p in inputs(test_dir, i) {
        for (path, blob) in tree.blobs(&p)? {
            h.update(path.as_bytes());
            h.update(blob.as_bytes());
        }
    }
    Ok(hex::encode(&h.finalize()[..])[..16].to_string())
}

pub fn digests(tree: &Tree, test_dir: &str, images: &ImagesFile) -> Result<BTreeMap<String, String>> {
    let mut m = BTreeMap::new();
    for i in &images.implementations {
        m.insert(i.id.clone(), digest(tree, test_dir, i)?);
    }
    Ok(m)
}

/// Capability signature: changes here change which tests exist for an impl, so they count as a change too.
pub fn caps(i: &Impl) -> String {
    format!("{:?}|{:?}|{:?}|{:?}|{}", i.transports, i.secure, i.muxers, i.dial_only, i.legacy)
}

pub mod hex {
    pub fn encode(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }
}
