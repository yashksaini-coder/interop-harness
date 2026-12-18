//! Planner: decides which tests a run needs. Lanes:
//!   pr     = changed impls x (changed + anchors)       -> small, fast feedback on a PR
//!   change = changed impls x every impl               -> after merge
//!   full   = everything                               -> weekly sweep / dashboard
//! Then drops tests by expectations (skip), by result cache (same two images already passed),
//! and (optionally) tests whose images are not available locally.
use crate::selection::expectations::{Expect, Expectations};
use crate::selection::model::{default_anchors, enumerate, ImagesFile, TestCase};
use crate::results::store::ResultStore;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Lane {
    Pr,
    Change,
    Full,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannedTest {
    #[serde(flatten)]
    pub test: TestCase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expect: Option<Expect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Plan {
    pub lane: Option<Lane>,
    pub changed: Vec<String>,
    pub anchors: Vec<String>,
    pub universe: usize,
    pub tests: Vec<PlannedTest>,
    /// reason -> count of tests left out
    pub dropped: BTreeMap<String, usize>,
    /// impls whose image must be built for this plan (changed ones); the rest are pulled by digest
    pub images_to_build: Vec<String>,
    pub images_needed: Vec<String>,
}

pub struct PlanInput<'a> {
    pub images: &'a ImagesFile,
    pub lane: Lane,
    pub changed: BTreeSet<String>,
    pub anchors: Option<Vec<String>>,
    pub select: Option<BTreeSet<String>>,
    pub expectations: &'a Expectations,
    pub store: Option<(&'a ResultStore, f64)>,
    pub image_ids: &'a BTreeMap<String, String>,
    pub only_available: bool,
}

pub fn plan(inp: PlanInput) -> Plan {
    let all = enumerate(inp.images);
    let anchors: BTreeSet<String> = inp.anchors.clone().unwrap_or_else(|| default_anchors(inp.images)).into_iter().collect();
    let legacy: BTreeSet<String> = inp.images.implementations.iter().filter(|i| i.legacy).map(|i| i.id.clone()).collect();
    let mut p = Plan { lane: Some(inp.lane), changed: inp.changed.iter().cloned().collect(), anchors: anchors.iter().cloned().collect(), universe: all.len(), ..Default::default() };
    let drop = |p: &mut Plan, why: &str| *p.dropped.entry(why.to_string()).or_insert(0) += 1;
    let peers: BTreeSet<String> = inp.changed.union(&anchors).cloned().collect();
    for t in all {
        if let Some(sel) = &inp.select {
            if !sel.contains(&t.dialer) || !sel.contains(&t.listener) {
                drop(&mut p, "not selected");
                continue;
            }
        }
        let keep = match inp.lane {
            Lane::Full => true,
            Lane::Change => inp.changed.contains(&t.dialer) || inp.changed.contains(&t.listener),
            Lane::Pr => (inp.changed.contains(&t.dialer) && peers.contains(&t.listener)) || (inp.changed.contains(&t.listener) && peers.contains(&t.dialer)),
        };
        if !keep {
            drop(&mut p, "lane: pair does not touch a changed impl");
            continue;
        }
        let rule = inp.expectations.lookup(&t);
        let expect = rule.and_then(|r| r.expect);
        if expect == Some(Expect::Skip) {
            drop(&mut p, "expectations: skip");
            continue;
        }
        if inp.only_available && (!inp.image_ids.contains_key(&t.dialer) || !inp.image_ids.contains_key(&t.listener)) {
            drop(&mut p, "image not available locally");
            continue;
        }
        if let Some((store, max_age_h)) = inp.store {
            if let (Some(d), Some(l)) = (inp.image_ids.get(&t.dialer), inp.image_ids.get(&t.listener)) {
                if store.recent_pass(&crate::results::store::key(d, l, &t), max_age_h) {
                    drop(&mut p, "result cache: same images already passed");
                    continue;
                }
            }
        }
        let is_legacy = legacy.contains(&t.dialer) || legacy.contains(&t.listener);
        p.tests.push(PlannedTest { test: t, expect, legacy: if is_legacy { Some(true) } else { None } });
    }
    let needed: BTreeSet<String> = p.tests.iter().flat_map(|t| [t.test.dialer.clone(), t.test.listener.clone()]).collect();
    p.images_to_build = needed.iter().filter(|i| inp.changed.contains(*i)).cloned().collect();
    p.images_needed = needed.into_iter().collect();
    p
}
