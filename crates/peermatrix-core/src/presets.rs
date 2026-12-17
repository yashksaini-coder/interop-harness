//! Named test selections. A preset is the pick from the TUI's Implementations screen
//! (exact implementation ids, transports, secure channels, muxers, known-failing on or off),
//! saved under a name so the TUI can load it and CI can run it with `peermatrix run --preset`.
//!
//! Exact ids and exact transport names, never substrings: `ws` must not pull in `wss`.
//! Two presets are built in and computed from images.yaml, so they follow new versions:
//! `latest` (newest version of each family, every transport) and `latest-tcp` (the same on tcp
//! only, a quick smoke check). Saved presets live in one YAML file (see `default_path`).
use crate::filter;
use crate::model::{self, ImagesFile, TestCase};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Preset {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Implementation ids; a test runs when both its dialer and listener are in here
    pub ids: Vec<String>,
    /// Empty = every transport
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transports: Vec<String>,
    /// Empty = every secure channel
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secure: Vec<String>,
    /// Empty = every muxer
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub muxers: Vec<String>,
    /// Run tests in the `failing` alias too (skipped by default, as in unified-testing's CI)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_failing: bool,
    /// Built in (not in the file); computed from images.yaml
    #[serde(skip)]
    pub builtin: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct File {
    #[serde(default)]
    presets: Vec<Preset>,
}

pub const BUILTIN: &[&str] = &["latest", "latest-tcp"];

/// Where saved presets live: $PEERMATRIX_PRESETS, else $XDG_CONFIG_HOME/peermatrix/presets.yaml,
/// else ~/.config/peermatrix/presets.yaml.
pub fn default_path() -> String {
    if let Ok(p) = std::env::var("PEERMATRIX_PRESETS") {
        if !p.is_empty() {
            return p;
        }
    }
    let base = std::env::var("XDG_CONFIG_HOME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| format!("{}/.config", std::env::var("HOME").unwrap_or_else(|_| ".".into())));
    format!("{base}/peermatrix/presets.yaml")
}

/// A name a preset can be saved under: letters, digits, `-`, `_`, `.`; not a built-in name.
pub fn check_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("a preset needs a name");
    }
    if name.len() > 40 {
        bail!("preset names are at most 40 characters");
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        bail!("use letters, digits, - _ or . in a preset name");
    }
    if BUILTIN.contains(&name) {
        bail!("{name} is a built-in preset; pick another name");
    }
    Ok(())
}

pub fn builtins(images: &ImagesFile) -> Vec<Preset> {
    let ids = model::default_anchors(images);
    vec![
        Preset { name: "latest".into(), description: Some("newest version of each family, every transport".into()), ids: ids.clone(), builtin: true, ..Default::default() },
        Preset { name: "latest-tcp".into(), description: Some("newest version of each family, tcp only (quick check)".into()), ids, transports: vec!["tcp".into()], builtin: true, ..Default::default() },
    ]
}

pub struct Presets {
    pub path: String,
    /// Built-ins first, then the file's presets in the order saved
    pub all: Vec<Preset>,
}

impl Presets {
    /// Read the file (missing = none saved yet) and put the built-ins in front.
    pub fn load(path: &str, images: &ImagesFile) -> Result<Presets> {
        let mut all = builtins(images);
        match std::fs::read_to_string(path) {
            Ok(s) if !s.trim().is_empty() => {
                let f: File = serde_yaml::from_str(&s).with_context(|| format!("reading presets from {path}"))?;
                all.extend(f.presets.into_iter().filter(|p| !BUILTIN.contains(&p.name.as_str())));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("reading presets from {path}")),
        }
        Ok(Presets { path: path.into(), all })
    }

    pub fn get(&self, name: &str) -> Option<&Preset> {
        self.all.iter().find(|p| p.name == name)
    }

    /// Add or replace a saved preset and write the file. Returns true when it replaced one.
    pub fn save(&mut self, p: Preset) -> Result<bool> {
        check_name(&p.name)?;
        let replaced = match self.all.iter_mut().find(|x| x.name == p.name) {
            Some(x) => {
                *x = p;
                true
            }
            None => {
                self.all.push(p);
                false
            }
        };
        self.write()?;
        Ok(replaced)
    }

    pub fn remove(&mut self, name: &str) -> Result<()> {
        if BUILTIN.contains(&name) {
            bail!("{name} is built-in and can't be removed");
        }
        let before = self.all.len();
        self.all.retain(|p| p.name != name);
        if self.all.len() == before {
            bail!("no preset named {name}");
        }
        self.write()
    }

    fn write(&self) -> Result<()> {
        if let Some(dir) = std::path::Path::new(&self.path).parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
            }
        }
        let f = File { presets: self.all.iter().filter(|p| !p.builtin).cloned().collect() };
        let body = format!("# peermatrix presets: saved from the TUI (s on the Implementations screen), run with `peermatrix run --preset NAME`\n{}", serde_yaml::to_string(&f)?);
        std::fs::write(&self.path, body).with_context(|| format!("writing {}", self.path))
    }
}

impl Preset {
    /// Ids in the preset that images.yaml no longer has.
    pub fn unknown_ids(&self, images: &ImagesFile) -> Vec<String> {
        let ids: BTreeSet<String> = images.ids().into_iter().collect();
        self.ids.iter().filter(|i| !ids.contains(*i)).cloned().collect()
    }

    /// Does this test belong to the preset? `failing` = the expanded `failing` alias.
    pub fn matches(&self, t: &TestCase, failing: &[String]) -> bool {
        let has = |v: &[String], x: &str| v.is_empty() || v.iter().any(|y| y == x);
        self.ids.contains(&t.dialer)
            && self.ids.contains(&t.listener)
            && has(&self.transports, &t.transport)
            && t.secure.as_deref().map(|s| has(&self.secure, s)).unwrap_or(true)
            && t.muxer.as_deref().map(|m| has(&self.muxers, m)).unwrap_or(true)
            && (self.include_failing || !filter::matches(&t.name, failing))
    }

    /// The preset's tests out of every test images.yaml allows.
    pub fn tests(&self, images: &ImagesFile) -> Vec<TestCase> {
        let ids = images.ids();
        let failing = filter::expand("~failing", &images.alias_map(), &ids).unwrap_or_default();
        model::enumerate(images).into_iter().filter(|t| self.matches(t, &failing)).collect()
    }

    /// One line: "3 implementations · tcp, quic-v1 · noise · every muxer"
    pub fn summary(&self) -> String {
        let dim = |v: &[String], every: &str| if v.is_empty() { every.to_string() } else { v.join(", ") };
        let mut s = format!(
            "{} implementation{} · {} · {} · {}",
            self.ids.len(),
            if self.ids.len() == 1 { "" } else { "s" },
            dim(&self.transports, "every transport"),
            dim(&self.secure, "every secure channel"),
            dim(&self.muxers, "every muxer")
        );
        if self.include_failing {
            s += " · known-failing included";
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const YAML: &str = r#"
test-aliases:
  - alias: failing
    value: "rust-v0.56 x go-v0.52 (quic-v1)"
implementations:
  - id: go-v0.51
    source: {type: local, path: a}
    transports: [tcp, quic-v1, ws, wss]
    secureChannels: [noise, tls]
    muxers: [yamux]
  - id: go-v0.52
    source: {type: local, path: a}
    transports: [tcp, quic-v1, ws, wss]
    secureChannels: [noise, tls]
    muxers: [yamux]
  - id: rust-v0.56
    source: {type: local, path: b}
    transports: [tcp, quic-v1, ws]
    secureChannels: [noise]
    muxers: [yamux, mplex]
"#;

    #[test]
    fn builtins_save_load_and_match() {
        let im = model::load_images(YAML).unwrap();
        let dir = std::env::temp_dir().join(format!("pm-presets-{}", std::process::id()));
        let path = dir.join("p.yaml").to_string_lossy().to_string();
        let _ = std::fs::remove_dir_all(&dir);

        let mut ps = Presets::load(&path, &im).unwrap();
        assert_eq!(ps.all.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["latest", "latest-tcp"]);
        assert_eq!(ps.get("latest").unwrap().ids, ["go-v0.52", "rust-v0.56"]);
        // tcp only: 2x2 pairs, go-go has noise+tls, go-rust/rust-go/rust-rust noise only;
        // rust has two muxers
        let tcp = ps.get("latest-tcp").unwrap().tests(&im);
        assert!(tcp.iter().all(|t| t.transport == "tcp"));
        assert!(tcp.iter().all(|t| !t.dialer.contains("0.51") && !t.listener.contains("0.51")));

        // ws must not pull in wss, and the failing alias is skipped unless included
        let p = Preset { name: "ws-quic".into(), ids: vec!["go-v0.52".into(), "rust-v0.56".into()], transports: vec!["ws".into(), "quic-v1".into()], ..Default::default() };
        let t = p.tests(&im);
        assert!(t.iter().any(|t| t.transport == "ws"));
        assert!(!t.iter().any(|t| t.transport == "wss"));
        assert!(!t.iter().any(|t| t.name == "rust-v0.56 x go-v0.52 (quic-v1)"));
        let with = Preset { include_failing: true, ..p.clone() }.tests(&im);
        assert_eq!(with.len(), t.len() + 1);

        assert!(!ps.save(p.clone()).unwrap());
        assert!(ps.save(Preset { muxers: vec!["yamux".into()], ..p.clone() }).unwrap());
        let again = Presets::load(&path, &im).unwrap();
        assert_eq!(again.all.len(), 3);
        assert_eq!(again.get("ws-quic").unwrap().muxers, ["yamux"]);
        assert!(std::fs::read_to_string(&path).unwrap().starts_with("# peermatrix presets"));

        assert!(check_name("latest").is_err());
        assert!(check_name("has space").is_err());
        assert!(check_name("").is_err());
        assert!(ps.remove("latest").is_err());
        ps.remove("ws-quic").unwrap();
        assert_eq!(Presets::load(&path, &im).unwrap().all.len(), 2);

        let gone = Preset { ids: vec!["go-v0.52".into(), "zig-v0.1".into()], ..Default::default() };
        assert_eq!(gone.unknown_ids(&im), ["zig-v0.1"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
