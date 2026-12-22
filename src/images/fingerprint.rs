//! Content fingerprints for implementations. An implementation "changed" only when its
//! images.yaml entry or one of the files its image is built from changed. This replaces
//! "images.yaml changed => rebuild everything".
use crate::selection::model::{ImagesFile, Impl};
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
                let rel = |f: &str| f.trim_start_matches(&format!("{repo}/")).to_string();
                let (mut files, mut links) = (Vec::new(), Vec::new());
                if std::fs::canonicalize(repo).is_ok_and(|root| std::fs::canonicalize(&base).is_ok_and(|b| b.starts_with(root))) {
                    walk(std::path::Path::new(&base), &mut files, &mut links);
                }
                files.sort();
                let mut out = Vec::new();
                for l in &links {
                    out.push((rel(l), link_blob(l)?));
                }
                if files.is_empty() {
                    out.sort();
                    return Ok(out);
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
                let hashed = child.wait_with_output()?;
                let ids = String::from_utf8(hashed.stdout)?;
                out.extend(files.iter().map(|f| rel(f)).zip(ids.lines().map(String::from)));
                if !links.is_empty() {
                    out.sort();
                }
                Ok(out)
            }
        }
    }
}

/// The git blob id of a symlink: the hash of where it points, as git stores it.
fn link_blob(link: &str) -> Result<String> {
    use std::os::unix::ffi::OsStrExt;
    let target = std::fs::read_link(link)?;
    let mut child = Command::new("git").args(["hash-object", "--stdin"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    child.stdin.take().unwrap().write_all(target.as_os_str().as_bytes())?;
    Ok(String::from_utf8(child.wait_with_output()?.stdout)?.trim().to_string())
}

/// Every file and symlink below `p`. Symlinks are listed, not followed, like git and docker's
/// build context do; following them could lead out of the checkout.
fn walk(p: &std::path::Path, files: &mut Vec<String>, links: &mut Vec<String>) {
    if p.is_file() {
        files.push(p.to_string_lossy().to_string());
    } else if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let name = e.file_name();
            if name == "node_modules" || name == ".git" || name == "target" {
                continue;
            }
            if e.path().is_symlink() {
                links.push(e.path().to_string_lossy().to_string());
            } else {
                walk(&e.path(), files, links);
            }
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

#[cfg(test)]
mod tests {
    use super::Tree;

    #[test]
    fn symlinks_do_not_lead_the_walk_out_of_the_checkout() {
        use std::os::unix::fs::symlink;
        let d = std::env::temp_dir().join(format!("peermatrix-walk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("repo/app")).unwrap();
        std::fs::create_dir_all(d.join("outside")).unwrap();
        for f in ["repo/app/f", "repo/shared", "outside/secret"] {
            std::fs::write(d.join(f), f).unwrap();
        }
        symlink("../shared", d.join("repo/app/shared")).unwrap();
        symlink("../../outside/secret", d.join("repo/app/secret")).unwrap();
        symlink("../../outside", d.join("repo/app/dir")).unwrap();
        symlink(".", d.join("repo/app/loop")).unwrap();
        symlink("../outside", d.join("repo/link")).unwrap();
        let t = Tree::WorkTree { repo: d.join("repo").to_string_lossy().into() };
        let work = t.blobs("app").unwrap();
        assert_eq!(work.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>(), ["app/dir", "app/f", "app/loop", "app/secret", "app/shared"]);
        assert!(t.blobs("link").unwrap().is_empty());

        // the same ids git has for the same tree
        let repo = d.join("repo").to_string_lossy().to_string();
        for a in [&["init", "-q"][..], &["add", "-A"], &["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-qm", "x"]] {
            assert!(std::process::Command::new("git").args(["-C", &repo]).args(a).status().unwrap().success());
        }
        assert_eq!(work, Tree::GitRef { repo, rev: "HEAD".into() }.blobs("app").unwrap());

        // pointing a link somewhere else is a change
        std::fs::remove_file(d.join("repo/app/dir")).unwrap();
        symlink("../../elsewhere", d.join("repo/app/dir")).unwrap();
        assert_ne!(work, t.blobs("app").unwrap());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
