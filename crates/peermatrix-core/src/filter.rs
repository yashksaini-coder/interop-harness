//! Filter engine with unified-testing's exact syntax and semantics (lib/lib-filter-engine.sh):
//!   a|b        either pattern
//!   ~alias     the alias's value from `test-aliases` (recursive; cycles are an error)
//!   !pat       every known name that does NOT contain `pat`
//!   !~alias    every known name that matches none of the alias's patterns
//! Matching is substring (`*pat*`). An empty filter selects everything; a filter that expands
//! to nothing (for example an unknown alias) also selects everything, as upstream does.
use anyhow::{bail, Result};
use std::collections::{BTreeMap, BTreeSet};

pub type Aliases = BTreeMap<String, String>;

fn expand_into(spec: &str, aliases: &Aliases, all: &[String], chain: &mut Vec<String>, out: &mut BTreeSet<String>) -> Result<()> {
    for part in spec.split('|') {
        let part = part.strip_prefix('\\').unwrap_or(part);
        if part.is_empty() {
            continue;
        }
        if let Some(name) = part.strip_prefix("!~") {
            let mut inner = BTreeSet::new();
            resolve(name, aliases, all, chain, &mut inner)?;
            for n in all {
                if !inner.iter().any(|p| n.contains(p.as_str())) {
                    out.insert(n.clone());
                }
            }
        } else if let Some(name) = part.strip_prefix('~') {
            resolve(name, aliases, all, chain, out)?;
        } else if let Some(pat) = part.strip_prefix('!') {
            for n in all {
                if !n.contains(pat) {
                    out.insert(n.clone());
                }
            }
        } else {
            out.insert(part.to_string());
        }
    }
    Ok(())
}

fn resolve(name: &str, aliases: &Aliases, all: &[String], chain: &mut Vec<String>, out: &mut BTreeSet<String>) -> Result<()> {
    if chain.iter().any(|c| c == name) {
        bail!("circular alias reference: {} -> {name}", chain.join(" -> "));
    }
    let Some(value) = aliases.get(name) else { return Ok(()) };
    chain.push(name.to_string());
    let r = expand_into(value, aliases, all, chain, out);
    chain.pop();
    r
}

/// Expand a filter string into plain substring patterns (sorted, unique).
pub fn expand(spec: &str, aliases: &Aliases, all: &[String]) -> Result<Vec<String>> {
    let mut out = BTreeSet::new();
    expand_into(spec, aliases, all, &mut Vec::new(), &mut out)?;
    Ok(out.into_iter().collect())
}

pub fn matches(name: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| name.contains(p.as_str()))
}

/// Select stage then ignore stage, like select_from_list + ignore_from_list.
pub fn select_ignore(names: &[String], select: &[String], ignore: &[String]) -> Vec<String> {
    names.iter().filter(|n| select.is_empty() || matches(n, select)).filter(|n| ignore.is_empty() || !matches(n, ignore)).cloned().collect()
}

/// Select and ignore patterns that pick exactly `picked` out of `all` under substring
/// matching. Picking `ws` alone also matches `wss`, so the unpicked values a pick would drag
/// in go into the ignore list. `None` when no such pair exists (a value of `all` that is a
/// substring of another with the opposite pick on both sides).
pub fn exact(all: &[String], picked: &[String]) -> Option<(Vec<String>, Vec<String>)> {
    if picked.is_empty() {
        // an empty select means "everything", so nothing picked is an ignore of every value
        return Some((vec![], all.to_vec()));
    }
    let select: Vec<String> = picked.to_vec();
    let ignore: Vec<String> = all.iter().filter(|v| !picked.contains(v) && matches(v, &select)).cloned().collect();
    let mut got = select_ignore(all, &select, &ignore);
    got.sort();
    let mut want: Vec<String> = all.iter().filter(|v| picked.contains(v)).cloned().collect();
    want.sort();
    (got == want).then_some((select, ignore))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn al() -> Aliases {
        [("go", "go-v0.5"), ("fast", "~go|rust"), ("loop", "~loop2"), ("loop2", "~loop")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }
    fn names() -> Vec<String> {
        ["go-v0.50", "go-v0.45", "rust-v0.56", "js-v3.x"].iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn alias_and_negation() {
        assert_eq!(expand("~fast", &al(), &names()).unwrap(), vec!["go-v0.5", "rust"]);
        assert_eq!(expand("!go", &al(), &names()).unwrap(), vec!["js-v3.x", "rust-v0.56"]);
        assert_eq!(expand("!~go", &al(), &names()).unwrap(), vec!["go-v0.45", "js-v3.x", "rust-v0.56"]);
        assert!(expand("~loop", &al(), &names()).is_err());
        assert!(expand("~nope", &al(), &names()).unwrap().is_empty());
    }
    #[test]
    fn exact_picks_add_ignores_for_substrings() {
        let all3: Vec<String> = ["tcp", "ws", "wss"].iter().map(|s| s.to_string()).collect();
        assert_eq!(exact(&all3, &[]), Some((vec![], all3.clone())), "nothing picked: ignore everything");
        let all: Vec<String> = ["tcp", "ws", "wss", "quic-v1", "webrtc", "webrtc-direct"].iter().map(|s| s.to_string()).collect();
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        assert_eq!(exact(&all, &v(&["ws"])), Some((v(&["ws"]), v(&["wss"]))));
        assert_eq!(exact(&all, &v(&["wss", "tcp"])), Some((v(&["wss", "tcp"]), v(&[]))));
        assert_eq!(exact(&all, &v(&["webrtc", "ws"])), Some((v(&["webrtc", "ws"]), v(&["wss", "webrtc-direct"]))));
        // "a" picked, "ab" not, "abc" picked: ignoring "ab" would drop "abc" too
        assert_eq!(exact(&v(&["a", "ab", "abc"]), &v(&["a", "abc"])), None);
    }
    #[test]
    fn select_then_ignore() {
        let s = expand("go|rust", &al(), &names()).unwrap();
        let i = expand("v0.45", &al(), &names()).unwrap();
        assert_eq!(select_ignore(&names(), &s, &i), vec!["go-v0.50", "rust-v0.56"]);
    }
}
