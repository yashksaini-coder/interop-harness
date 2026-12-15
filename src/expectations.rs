//! expectations.yaml: exact, structured known-failures / flakes / skips with a reason.
//! Replaces substring patterns in the "failing" alias, which hide more tests than intended.
use crate::model::{ImagesFile, TestCase};
use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Expect {
    /// Expected to fail. Still run (cheaply, last), so a fix shows up as "xpass".
    KnownFail,
    /// Known to fail intermittently. A fail-then-pass is reported as flaky, not as a failure.
    Flaky,
    /// Not run at all (e.g. the image does not build).
    Skip,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Rule {
    /// Matches when the impl is the dialer or the listener.
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "impl")]
    pub impl_: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listener: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secure: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub muxer: Option<String>,
    pub expect: Option<Expect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Expectations {
    #[serde(default)]
    pub rules: Vec<Rule>,
}

fn eq(rule: &Option<String>, v: &str) -> bool {
    rule.as_deref().map(|r| r == v).unwrap_or(true)
}
fn eq_opt(rule: &Option<String>, v: &Option<String>) -> bool {
    match rule {
        None => true,
        Some(r) => v.as_deref() == Some(r.as_str()),
    }
}

impl Rule {
    pub fn matches(&self, t: &TestCase) -> bool {
        if let Some(i) = &self.impl_ {
            if &t.dialer != i && &t.listener != i {
                return false;
            }
        }
        eq(&self.dialer, &t.dialer) && eq(&self.listener, &t.listener) && eq(&self.transport, &t.transport) && eq_opt(&self.secure, &t.secure) && eq_opt(&self.muxer, &t.muxer)
    }
}

impl Expectations {
    pub fn load(path: &str) -> Result<Self> {
        Ok(serde_yaml::from_str(&std::fs::read_to_string(path)?)?)
    }
    /// First matching rule wins; Skip beats others when several match.
    pub fn lookup(&self, t: &TestCase) -> Option<&Rule> {
        let hits: Vec<&Rule> = self.rules.iter().filter(|r| r.matches(t)).collect();
        hits.iter().find(|r| r.expect == Some(Expect::Skip)).copied().or_else(|| hits.first().copied())
    }

    /// Convert unified-testing's `failing` alias (substring patterns) into exact rules.
    /// Bare impl ids become `impl:` rules with expect: skip (these images don't build or run at all);
    /// "A x B (t)" entries become known-fail rules.
    pub fn from_failing_alias(images: &ImagesFile) -> Self {
        let mut rules = Vec::new();
        for pat in expand_alias(images, "failing") {
            if let Some((d, rest)) = pat.split_once(" x ") {
                let (l, t) = match rest.split_once(" (") {
                    Some((l, t)) => (l.to_string(), Some(t.trim_end_matches(')').split(',').next().unwrap().trim().to_string())),
                    None => (rest.to_string(), None),
                };
                rules.push(Rule {
                    dialer: Some(d.to_string()),
                    listener: Some(l),
                    transport: t,
                    expect: Some(Expect::KnownFail),
                    reason: Some("imported from test-aliases.failing".into()),
                    ..Default::default()
                });
            } else {
                rules.push(Rule {
                    impl_: Some(pat.clone()),
                    expect: Some(Expect::Skip),
                    reason: Some("imported from test-aliases.failing".into()),
                    ..Default::default()
                });
            }
        }
        Expectations { rules }
    }
}

/// Expand "~alias" references recursively into plain patterns.
pub fn expand_alias(images: &ImagesFile, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(a) = images.aliases.iter().find(|a| a.alias == name) {
        for p in a.value.split('|') {
            let p = p.trim();
            if let Some(n) = p.strip_prefix('~') {
                out.extend(expand_alias(images, n));
            } else if !p.is_empty() {
                out.push(p.to_string());
            }
        }
    }
    out
}

/// unified-testing semantics: a test is hidden when its name contains any pattern as a substring.
pub fn substring_hidden(patterns: &[String], t: &TestCase) -> bool {
    patterns.iter().any(|p| t.name.contains(p.as_str()))
}
