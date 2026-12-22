//! Replay: for every past commit that changed transport images, compare what unified-testing's
//! PR workflow selects (substring match on changed ids, minus the substring "failing" alias,
//! all their images rebuilt) with what the peermatrix planner selects.
use crate::selection::expectations::{expand_alias, substring_hidden, Expectations};
use crate::images::fingerprint::{caps, digests, Tree};
use crate::selection::model::{enumerate, load_images};
use crate::selection::planner::{plan, Lane, PlanInput};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

pub fn changed_ids(base: &Tree, head: &Tree, test_dir: &str) -> Result<(BTreeSet<String>, crate::selection::model::ImagesFile)> {
    let path = format!("{test_dir}/images.yaml");
    let h = load_images(&head.read(&path)?)?;
    let b = base.read(&path).ok().and_then(|t| load_images(&t).ok());
    let dh = digests(head, test_dir, &h)?;
    let mut changed = BTreeSet::new();
    match b {
        None => changed.extend(h.implementations.iter().map(|i| i.id.clone())),
        Some(b) => {
            let db = digests(base, test_dir, &b)?;
            for i in &h.implementations {
                let old = b.implementations.iter().find(|o| o.id == i.id);
                let differs = match old {
                    None => true,
                    Some(o) => db.get(&o.id) != dh.get(&i.id) || caps(o) != caps(i),
                };
                if differs {
                    changed.insert(i.id.clone());
                }
            }
        }
    }
    Ok((changed, h))
}

pub fn replay(repo: &str, test_dir: &str, since: &str) -> Result<String> {
    // a wrong --test-dir is an error, not an empty table
    load_images(&Tree::GitRef { repo: repo.into(), rev: "HEAD".into() }.read(&format!("{test_dir}/images.yaml"))?)?;
    let out = Command::new("git")
        .args(["-C", repo, "log", "--first-parent", "--format=%H %ad %s", "--date=short", &format!("--since={since}"), "--", &format!("{test_dir}/images.yaml"), &format!("{test_dir}/images")])
        .output()?;
    let mut csv = String::from("commit,date,changed,all_tests,unified_daily,unified_pr_tests,unified_pr_images_rebuilt,peermatrix_pr_tests,peermatrix_pr_images_built,peermatrix_change_tests,subject\n");
    for line in String::from_utf8(out.stdout)?.lines() {
        let mut it = line.splitn(3, ' ');
        let (sha, date, subj) = (it.next().unwrap(), it.next().unwrap_or(""), it.next().unwrap_or(""));
        let head = Tree::GitRef { repo: repo.into(), rev: sha.into() };
        let base = Tree::GitRef { repo: repo.into(), rev: format!("{sha}^") };
        let (changed, images) = match changed_ids(&base, &head, test_dir) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("skipped {}: {e:#}", &sha[..8]);
                continue;
            }
        };
        if changed.is_empty() {
            continue;
        }
        let all = enumerate(&images);
        let failing = expand_alias(&images, "failing");
        let daily = all.iter().filter(|t| !substring_hidden(&failing, t)).count();
        let ids: Vec<String> = changed.iter().cloned().collect();
        let upr: Vec<_> = all.iter().filter(|t| ids.iter().any(|c| t.name.contains(c.as_str())) && !substring_hidden(&failing, t)).collect();
        let upr_imgs: BTreeSet<&str> = upr.iter().flat_map(|t| [t.dialer.as_str(), t.listener.as_str()]).collect();
        let exp = Expectations::from_failing_alias(&images);
        let empty = BTreeMap::new();
        let mk = |lane| plan(PlanInput { images: &images, lane, changed: changed.clone(), anchors: None, select: None, expectations: &exp, store: None, image_ids: &empty, only_available: false });
        let pr = mk(Lane::Pr);
        let ch = mk(Lane::Change);
        csv += &format!(
            "{},{},{},{},{},{},{},{},{},{},\"{}\"\n",
            &sha[..8], date, ids.join("|"), all.len(), daily, upr.len(), upr_imgs.len(), pr.tests.len(), pr.images_to_build.len(), ch.tests.len(), subj.replace('"', "'")
        );
    }
    Ok(csv)
}
