//! expectations.yaml: exact, structured known-failures / flakes / skips with a reason.
//! Replaces substring patterns in the "failing" alias, which hide more tests than intended.
use crate::selection::model::{ImagesFile, TestCase};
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

/// A known-fail rule for exactly this test (all five fields), as the TUI's "mark as expected
/// to fail" writes it.
pub fn known_fail_rule(t: &TestCase, reason: &str) -> Rule {
    rule_for(t, Expect::KnownFail, reason)
}

/// A rule for exactly this test with the given expectation: `Flaky` for a test that failed and
/// then passed (a known-fail rule would turn its first-try passes into `xpass`).
pub fn rule_for(t: &TestCase, expect: Expect, reason: &str) -> Rule {
    Rule {
        dialer: Some(t.dialer.clone()),
        listener: Some(t.listener.clone()),
        transport: Some(t.transport.clone()),
        secure: t.secure.clone(),
        muxer: t.muxer.clone(),
        expect: Some(expect),
        reason: Some(reason.to_string()),
        ..Default::default()
    }
}

/// The rule as a YAML list item, indented like the file's existing items.
fn block(rule: &Rule, indent: &str) -> Result<String> {
    let y = serde_yaml::to_string(&vec![rule.clone()])?;
    Ok(y.lines().map(|l| format!("{indent}{l}\n")).collect())
}

/// Indent of the list items under `rules:` in this file ("" or "  "), as written.
fn item_indent(text: &str) -> String {
    let mut after = false;
    for l in text.lines() {
        if l.trim_start().starts_with('#') || l.trim().is_empty() {
            continue;
        }
        if l.starts_with("rules:") {
            after = true;
            continue;
        }
        if after {
            if let Some(i) = l.find("- ") {
                if l[..i].trim().is_empty() {
                    return l[..i].to_string();
                }
            }
            break;
        }
    }
    String::new()
}

/// Add `rule` to the expectations file at `path`, keeping everything already there (comments
/// included): the rule is appended as text, then the file is read back to check it still parses
/// with one more rule. A missing file is created. On any problem the file is left as it was.
pub fn append_rule(path: &str, rule: &Rule) -> Result<Expectations> {
    let old = std::fs::read_to_string(path).ok();
    let before = match &old {
        Some(t) => serde_yaml::from_str::<Expectations>(t).map_err(|e| anyhow::anyhow!("{path} does not parse: {e}"))?.rules.len(),
        None => 0,
    };
    // `rules: []` cannot take an appended item
    let mut text = old.clone().unwrap_or_default().replace("rules: []\n", "");
    if old.is_none() || !text.lines().any(|l| l.starts_with("rules:")) {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("rules:\n");
    } else if !text.ends_with('\n') {
        text.push('\n');
    }
    let indent = item_indent(&text);
    text.push_str(&block(rule, &indent)?);
    let parsed: Expectations = serde_yaml::from_str(&text).map_err(|e| anyhow::anyhow!("adding the rule would break {path}: {e}"))?;
    if parsed.rules.len() != before + 1 {
        anyhow::bail!("{path} has rules after other keys; add the rule by hand");
    }
    crate::write_atomic(path, text.as_bytes())?;
    Ok(parsed)
}

/// Remove a rule that `append_rule` added (same text), leaving the rest of the file as it is.
/// Returns false when the file does not hold that exact text (a rule written by hand).
pub fn remove_rule(path: &str, rule: &Rule) -> Result<(bool, Expectations)> {
    let text = std::fs::read_to_string(path)?;
    let b = block(rule, &item_indent(&text))?;
    if !text.contains(&b) {
        return Ok((false, serde_yaml::from_str(&text)?));
    }
    let new = text.replacen(&b, "", 1);
    let parsed: Expectations = serde_yaml::from_str(&new).unwrap_or_default();
    crate::write_atomic(path, new.as_bytes())?;
    Ok((true, parsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tc() -> TestCase {
        TestCase { name: "go-v0.52 x go-v0.45 (webtransport)".into(), dialer: "go-v0.52".into(), listener: "go-v0.45".into(), transport: "webtransport".into(), secure: None, muxer: None }
    }

    #[test]
    fn append_keeps_comments_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("pm-exp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("expectations.yaml");
        let p = p.to_str().unwrap();
        // a new file
        let _ = std::fs::remove_file(p);
        let r = known_fail_rule(&tc(), "marked in peermatrix 2026-12-16: dial+handshake");
        let e = append_rule(p, &r).unwrap();
        assert_eq!(e.rules.len(), 1);
        assert_eq!(e.lookup(&tc()).and_then(|r| r.expect), Some(Expect::KnownFail));
        // an existing file with a comment and indented items, as people write them
        std::fs::write(p, "# kept by hand\nrules:\n  - impl: go-v0.45\n    expect: skip\n    reason: old\n").unwrap();
        let e = append_rule(p, &r).unwrap();
        assert_eq!(e.rules.len(), 2);
        let text = std::fs::read_to_string(p).unwrap();
        assert!(text.starts_with("# kept by hand\n"), "{text}");
        assert!(text.contains("\n  - dialer: go-v0.52\n"), "{text}");
        // and out again, leaving the hand-written part as it was
        let (gone, e) = remove_rule(p, &r).unwrap();
        assert!(gone);
        assert_eq!(e.rules.len(), 1);
        assert_eq!(std::fs::read_to_string(p).unwrap(), "# kept by hand\nrules:\n  - impl: go-v0.45\n    expect: skip\n    reason: old\n");
        // a rule written differently by hand is not touched
        let other = known_fail_rule(&tc(), "something else");
        assert!(!remove_rule(p, &other).unwrap().0);
        // `rules: []` (what serde writes for none)
        std::fs::write(p, "rules: []\n").unwrap();
        assert_eq!(append_rule(p, &r).unwrap().rules.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
