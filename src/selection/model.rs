//! images.yaml model (unified-testing transport schema) and test enumeration.
use anyhow::{bail, Context, Result};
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

/// Parse images.yaml. Everything that reads one goes through here, so this is also where a
/// file from another suite, or one with ids or paths that could reach outside the checkout,
/// is turned away.
pub fn load_images(text: &str) -> Result<ImagesFile> {
    check_suite(&serde_yaml::from_str(text).context("parsing images.yaml")?)?;
    let f: ImagesFile = serde_yaml::from_str(text).context("parsing images.yaml")?;
    for i in &f.implementations {
        check_name(&i.id, "implementation id").context("images.yaml")?;
        // these are printed as they are, so an escape sequence would reach the terminal
        let source = i.source.as_mapping().into_iter().flat_map(|m| m.values()).filter_map(|v| v.as_str());
        let caps = [&i.transports, &i.secure, &i.muxers, &i.dial_only].into_iter().flatten().map(|s| s.as_str());
        if let Some(v) = source.chain(caps).find(|v| v.contains(|c: char| c.is_control())) {
            bail!("images.yaml: {}: {v:?} has a control character", i.id);
        }
        for key in ["path", "buildContext", "dockerfile", "patchPath", "patchFile"] {
            if let Some(v) = i.src(key) {
                check_rel_path(&v, &format!("source.{key}")).with_context(|| format!("images.yaml: {}", i.id))?;
            }
        }
    }
    Ok(f)
}

/// unified-testing's other suites also have an images.yaml, but their tests are not
/// dialer x listener pairs: planning them that way would leave out routers, relays or baselines.
fn check_suite(y: &serde_yaml::Value) -> Result<()> {
    let mut found: Vec<&str> = ["routers", "relays", "baselines"].into_iter().filter(|k| y.get(k).is_some()).collect();
    if y.get("implementations").and_then(|v| v.as_sequence()).is_some_and(|s| s.iter().any(|i| i.get("imageName").is_some())) {
        found.push("imageName");
    }
    if !found.is_empty() {
        bail!("this images.yaml is not from the transport suite (it has {}); peermatrix only runs transport tests, use that suite's own run.sh", found.join(", "));
    }
    Ok(())
}

/// A name that becomes part of a path, an image name or a command line: letters, digits,
/// `-_.`, never `.` or `..`, and no leading `-` (it would read as a flag).
pub fn check_name(v: &str, what: &str) -> Result<()> {
    if v.is_empty() || v == "." || v == ".." || v.starts_with('-') || !v.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        bail!("{what} {v:?} is not allowed (letters, digits, - _ . only, not starting with -)");
    }
    Ok(())
}

/// A path that stays below the folder it is joined to, as far as its text can tell.
/// Symlinks are checked where the path is used (`images::build::inside`).
fn check_rel_path(v: &str, what: &str) -> Result<()> {
    use std::path::Component::{CurDir, Normal};
    if !std::path::Path::new(v).components().all(|c| matches!(c, Normal(_) | CurDir)) {
        bail!("{what} {v:?} is not allowed (a relative path without ..)");
    }
    Ok(())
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

/// unified-testing's selection flags, same names and syntax (see filter.rs).
#[derive(Debug, Clone, Default, Serialize, Deserialize, clap::Args)]
pub struct Filters {
    /// Implementations to include (alias: --image-select)
    #[arg(long, alias = "image-select", default_value = "")]
    pub impl_select: String,
    /// Implementations to leave out (alias: --image-ignore)
    #[arg(long, alias = "image-ignore", default_value = "")]
    pub impl_ignore: String,
    #[arg(long, default_value = "")]
    pub transport_select: String,
    #[arg(long, default_value = "")]
    pub transport_ignore: String,
    #[arg(long, default_value = "")]
    pub secure_select: String,
    #[arg(long, default_value = "")]
    pub secure_ignore: String,
    #[arg(long, default_value = "")]
    pub muxer_select: String,
    #[arg(long, default_value = "")]
    pub muxer_ignore: String,
    /// Test-name patterns to include, e.g. "go-v0.52 x rust"
    #[arg(long, default_value = "")]
    pub test_select: String,
    /// Test-name patterns to leave out, e.g. "~failing"
    #[arg(long, default_value = "")]
    pub test_ignore: String,
}

#[allow(dead_code)]
pub struct Selection {
    pub selected: Vec<TestCase>,
    pub ignored: Vec<TestCase>,
    pub impls: Vec<String>,
    pub transports: Vec<String>,
    pub secure: Vec<String>,
    pub muxers: Vec<String>,
}

fn uniq(it: impl Iterator<Item = String>) -> Vec<String> {
    let s: std::collections::BTreeSet<String> = it.collect();
    s.into_iter().collect()
}

impl ImagesFile {
    pub fn alias_map(&self) -> crate::selection::filter::Aliases {
        self.aliases.iter().map(|a| (a.alias.clone(), a.value.clone())).collect()
    }
    pub fn ids(&self) -> Vec<String> {
        self.implementations.iter().map(|i| i.id.clone()).collect()
    }
    pub fn all_transports(&self) -> Vec<String> {
        uniq(self.implementations.iter().flat_map(|i| i.transports.clone()))
    }
    pub fn all_secure(&self) -> Vec<String> {
        uniq(self.implementations.iter().flat_map(|i| i.secure.clone()))
    }
    pub fn all_muxers(&self) -> Vec<String> {
        uniq(self.implementations.iter().flat_map(|i| i.muxers.clone()))
    }
}

/// Same three stages as transport/lib/generate-tests.sh: dimension select/ignore, then
/// test-name select/ignore. A test runs when dialer, listener, transport, secure channel and
/// muxer all survive, and its name survives the test filters.
pub fn select(images: &ImagesFile, f: &Filters) -> Result<Selection> {
    use crate::selection::filter::{expand, matches, select_ignore};
    let al = images.alias_map();
    let ids = images.ids();
    let (ts, ss, ms) = (images.all_transports(), images.all_secure(), images.all_muxers());
    let dim = |sel: &str, ign: &str, all: &[String]| -> Result<Vec<String>> { Ok(select_ignore(all, &expand(sel, &al, all)?, &expand(ign, &al, all)?)) };
    let impls = dim(&f.impl_select, &f.impl_ignore, &ids)?;
    let transports = dim(&f.transport_select, &f.transport_ignore, &ts)?;
    let secure = dim(&f.secure_select, &f.secure_ignore, &ss)?;
    let muxers = dim(&f.muxer_select, &f.muxer_ignore, &ms)?;
    let tsel = expand(&f.test_select, &al, &ids)?;
    let tign = expand(&f.test_ignore, &al, &ids)?;
    let (mut selected, mut ignored) = (Vec::new(), Vec::new());
    for t in enumerate(images) {
        let dims = impls.contains(&t.dialer)
            && impls.contains(&t.listener)
            && transports.contains(&t.transport)
            && t.secure.as_ref().map(|s| secure.contains(s)).unwrap_or(true)
            && t.muxer.as_ref().map(|m| muxers.contains(m)).unwrap_or(true);
        let name_ok = (tsel.is_empty() || matches(&t.name, &tsel)) && (tign.is_empty() || !matches(&t.name, &tign));
        if dims && name_ok {
            selected.push(t);
        } else {
            ignored.push(t);
        }
    }
    Ok(Selection { selected, ignored, impls, transports, secure, muxers })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(id: &str, source: &str) -> Result<ImagesFile> {
        load_images(&format!("implementations:\n  - id: {id:?}\n    source: {source}\n"))
    }

    #[test]
    fn paths_that_leave_the_checkout_are_refused() {
        for ok in ["images/go", "./images/py", "test-plans/PingDockerfile", ".", "a..b/c"] {
            assert!(one("go-v0.1", &format!("{{type: local, path: {ok:?}}}")).is_ok(), "{ok}");
        }
        for key in ["path", "buildContext", "dockerfile", "patchPath", "patchFile"] {
            for bad in ["..", "../x", "a/../../x", "a/..", "/etc"] {
                let e = format!("{:#}", one("go-v0.1", &format!("{{type: github, {key}: {bad:?}}}")).unwrap_err());
                assert!(e.contains("go-v0.1") && e.contains(&format!("source.{key}")) && e.contains(bad), "{e}");
            }
        }
    }

    #[test]
    fn names_are_plain() {
        for ok in ["go-v0.45", "js_v3.x", "rust-libp2p", "a1b2c3d"] {
            assert!(one(ok, "{type: local}").is_ok(), "{ok}");
        }
        for bad in ["", ".", "..", "../x", "a/b", "a b", "a\\b", "x;rm", "$(x)", "a,b", "--push"] {
            assert!(one(bad, "{type: local}").is_err(), "{bad}");
        }
    }

    #[test]
    fn control_characters_are_refused() {
        for body in [r#"{type: local, browser: "a\e[0m"}"#, "{type: local}\n    transports: [\"tcp\\e]52;c;eA==\\a\"]", "{type: local}\n    muxers: [\"a\\nb\"]"] {
            let e = format!("{:#}", one("go", body).unwrap_err());
            assert!(e.contains("control character") && !e.contains(|c: char| c.is_control()), "{e:?}");
        }
    }

    #[test]
    fn other_suites_are_refused_by_name() {
        for (extra, marker) in [("routers: []\nrelays: []\n", "routers, relays"), ("baselines: []\n", "baselines")] {
            let e = load_images(&format!("{extra}implementations: []\n")).unwrap_err().to_string();
            assert!(e.contains("not from the transport suite") && e.contains(marker), "{e}");
        }
        // relay, kad-dht, rendezvous: entries without a source
        let e = load_images("implementations:\n  - id: go\n    imageName: relay-go\n    buildContext: ./images/go\n").unwrap_err().to_string();
        assert!(e.contains("not from the transport suite") && e.contains("imageName"), "{e}");
        // a mistake in a transport file still says where it is
        let e = format!("{:#}", load_images("implementations:\n  - id: go\n").unwrap_err());
        assert!(e.contains("missing field `source`") && e.contains("line 2"), "{e}");
    }
}
