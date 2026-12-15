//! idesk: plan, run and judge libp2p interop tests on top of unified-testing's images.
mod build;
mod expectations;
mod fingerprint;
mod model;
mod planner;
mod replay;
mod report;
mod runner;
mod store;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use expectations::Expectations;
use fingerprint::Tree;
use planner::{Lane, Plan, PlanInput};
use std::collections::BTreeSet;

#[derive(Parser)]
#[command(name = "idesk", version, about = "Plan, run and judge libp2p interop tests (unified-testing images and contract)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Args, Clone)]
struct RepoArgs {
    /// Path to a unified-testing checkout
    #[arg(long, default_value = ".")]
    repo: String,
    /// Test directory inside the repo
    #[arg(long, default_value = "transport")]
    test_dir: String,
    /// Docker image name for an implementation
    #[arg(long, default_value = "transport-implementations-{id}")]
    image_template: String,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show the test universe: impls, anchors, test counts
    List {
        #[command(flatten)]
        r: RepoArgs,
    },
    /// Convert the `failing` alias in images.yaml into an exact expectations.yaml
    ImportExpectations {
        #[command(flatten)]
        r: RepoArgs,
        #[arg(long, default_value = "expectations.yaml")]
        out: String,
    },
    /// Decide which tests to run
    Plan {
        #[command(flatten)]
        r: RepoArgs,
        #[arg(long, value_enum, default_value = "pr")]
        lane: Lane,
        /// Base git ref to diff against (pr/change lanes)
        #[arg(long)]
        base: Option<String>,
        /// Head git ref; default = working tree
        #[arg(long)]
        head: Option<String>,
        /// Treat these impl ids as changed (comma-separated) instead of diffing
        #[arg(long, value_delimiter = ',')]
        changed: Vec<String>,
        /// Peers for the pr lane (default: latest non-legacy version per family)
        #[arg(long, value_delimiter = ',')]
        anchors: Vec<String>,
        /// Only consider these impl ids (exact, comma-separated)
        #[arg(long, value_delimiter = ',')]
        select: Vec<String>,
        #[arg(long)]
        expectations: Option<String>,
        /// Result store (JSON lines); tests whose two images already passed are skipped
        #[arg(long)]
        store: Option<String>,
        #[arg(long, default_value_t = 168.0)]
        max_age_hours: f64,
        /// Drop tests whose images are not present locally
        #[arg(long)]
        only_available: bool,
        #[arg(long, default_value = "plan.json")]
        out: String,
    },
    /// Run a plan
    Run {
        #[command(flatten)]
        r: RepoArgs,
        #[arg(long, default_value = "plan.json")]
        plan: String,
        #[arg(long, default_value_t = 0)]
        workers: usize,
        #[arg(long, default_value_t = 120)]
        timeout: u64,
        #[arg(long, default_value_t = 1)]
        retries: u32,
        #[arg(long, default_value = "runs/latest")]
        out: String,
        #[arg(long)]
        store: Option<String>,
        #[arg(long, default_value = "redis:7-alpine")]
        redis_image: String,
        /// unified-testing's redis-proxy image, used for legacy implementations
        #[arg(long, default_value = "libp2p-redis-proxy")]
        proxy_image: String,
    },
    /// Build or fetch the images a plan needs, keyed by content fingerprint
    Build {
        #[command(flatten)]
        r: RepoArgs,
        /// Take the image list from a plan (images_needed)
        #[arg(long)]
        plan: Option<String>,
        /// Or name implementation ids directly (comma-separated)
        #[arg(long, value_delimiter = ',')]
        ids: Vec<String>,
        /// Registry to pull from and push to, e.g. localhost:5000 or an ECR host
        #[arg(long)]
        registry: Option<String>,
        /// unified-testing cache dir (GitHub snapshots)
        #[arg(long, default_value = "/srv/cache")]
        cache_dir: String,
        #[arg(long, default_value = "runs/build")]
        out: String,
        /// Only print what would be built or reused
        #[arg(long)]
        dry_run: bool,
        /// Do not push newly built images to the registry
        #[arg(long)]
        no_push: bool,
    },
    /// Compare unified-testing's PR selection with idesk's over past commits
    Replay {
        #[command(flatten)]
        r: RepoArgs,
        #[arg(long, default_value = "2026-01-01")]
        since: String,
        #[arg(long, default_value = "replay.csv")]
        out: String,
    },
}

fn load_head(r: &RepoArgs, head: &Option<String>) -> Result<(Tree, model::ImagesFile)> {
    let tree = match head {
        Some(h) => Tree::GitRef { repo: r.repo.clone(), rev: h.clone() },
        None => Tree::WorkTree { repo: r.repo.clone() },
    };
    let images = model::load_images(&tree.read(&format!("{}/images.yaml", r.test_dir))?)?;
    Ok((tree, images))
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::List { r } => {
            let (_, images) = load_head(&r, &None)?;
            let all = model::enumerate(&images);
            let ids: Vec<String> = images.implementations.iter().map(|i| i.id.clone()).collect();
            let avail = runner::image_ids(&r.image_template, &ids);
            println!("{} implementations, {} tests in the full matrix", ids.len(), all.len());
            println!("anchors (latest per family): {}", model::default_anchors(&images).join(", "));
            println!("images present locally: {}/{}", avail.len(), ids.len());
            for i in &images.implementations {
                let n = all.iter().filter(|t| t.dialer == i.id || t.listener == i.id).count();
                println!("  {:<40} {:>5} tests{}{}", i.id, n, if i.legacy { "  legacy" } else { "" }, if avail.contains_key(&i.id) { "  [image]" } else { "" });
            }
        }
        Cmd::ImportExpectations { r, out } => {
            let (_, images) = load_head(&r, &None)?;
            let e = Expectations::from_failing_alias(&images);
            let header = "# Generated by `idesk import-expectations` from test-aliases.failing.\n# Exact matches only: a rule names the dialer/listener/transport it covers.\n# expect: skip (not run) | known-fail (run, expected to fail) | flaky (fail-then-pass is fine)\n";
            std::fs::write(&out, format!("{header}{}", serde_yaml::to_string(&e)?))?;
            println!("wrote {} rules to {out}", e.rules.len());
        }
        Cmd::Plan { r, lane, base, head, changed, anchors, select, expectations, store, max_age_hours, only_available, out } => {
            let (htree, images) = load_head(&r, &head)?;
            let changed: BTreeSet<String> = if !changed.is_empty() {
                changed.into_iter().collect()
            } else if let Some(b) = &base {
                replay::changed_ids(&Tree::GitRef { repo: r.repo.clone(), rev: b.clone() }, &htree, &r.test_dir)?.0
            } else {
                BTreeSet::new()
            };
            let exp = match &expectations {
                Some(p) => Expectations::load(p).with_context(|| format!("loading {p}"))?,
                None => Expectations::from_failing_alias(&images),
            };
            let ids: Vec<String> = images.implementations.iter().map(|i| i.id.clone()).collect();
            let image_ids = runner::image_ids(&r.image_template, &ids);
            let st = match &store {
                Some(p) => Some(store::ResultStore::open(p)?),
                None => None,
            };
            let p = planner::plan(PlanInput {
                images: &images,
                lane,
                changed,
                anchors: if anchors.is_empty() { None } else { Some(anchors) },
                select: if select.is_empty() { None } else { Some(select.into_iter().collect()) },
                expectations: &exp,
                store: st.as_ref().map(|s| (s, max_age_hours)),
                image_ids: &image_ids,
                only_available,
            });
            std::fs::write(&out, serde_json::to_string_pretty(&p)?)?;
            println!("lane {:?}: {} of {} tests planned", lane, p.tests.len(), p.universe);
            println!("changed: {}", if p.changed.is_empty() { "(none)".into() } else { p.changed.join(", ") });
            if lane == Lane::Pr {
                println!("peers: changed + anchors ({})", p.anchors.join(", "));
            }
            for (why, n) in &p.dropped {
                println!("  dropped {n:>5}  {why}");
            }
            println!("images needed: {}, to build: {} ({})", p.images_needed.len(), p.images_to_build.len(), p.images_to_build.join(", "));
            println!("wrote {out}");
        }
        Cmd::Run { r, plan, workers, timeout, retries, out, store, redis_image, proxy_image } => {
            let p: Plan = serde_json::from_str(&std::fs::read_to_string(&plan)?)?;
            let (_, images) = load_head(&r, &None)?;
            let legacy = images.implementations.iter().filter(|i| i.legacy).map(|i| i.id.clone()).collect();
            let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
            let cfg = runner::RunConfig { workers: if workers == 0 { cpus } else { workers }, timeout_s: timeout, image_template: r.image_template.clone(), out_dir: out.clone(), retries, redis_image, legacy, proxy_image };
            let ids: Vec<String> = p.images_needed.clone();
            let image_ids = runner::image_ids(&r.image_template, &ids);
            let started = store::now();
            let t0 = std::time::Instant::now();
            let results = runner::run_plan(&cfg, &p, &image_ids)?;
            let wall = t0.elapsed().as_secs_f64();
            let (counts, by_phase) = report::counts(&results);
            let rep = report::RunReport { schema: "idesk/results/v1", lane: format!("{:?}", p.lane.unwrap_or(Lane::Full)).to_lowercase(), started_unix: started, wall_s: wall, workers: cfg.workers, host_cpus: cpus, counts: counts.clone(), failed_by_phase: by_phase, tests: &results };
            report::write(&out, &rep)?;
            if let Some(sp) = store {
                let st = store::ResultStore::open(&sp)?;
                let rows: Vec<store::StoredResult> = results
                    .iter()
                    .filter_map(|t| Some(store::StoredResult { key: store::key(t.dialer_image.as_ref()?, t.listener_image.as_ref()?, &t.planned.test), name: t.planned.test.name.clone(), verdict: t.verdict.clone(), finished_unix: store::now() }))
                    .collect();
                st.append(&rows)?;
            }
            println!("{} tests in {:.1} s: {:?}", results.len(), wall, counts);
            println!("report: {out}/summary.md");
            let bad = ["fail", "timeout", "infra"].iter().map(|v| counts.get(*v).copied().unwrap_or(0)).sum::<usize>();
            std::process::exit(if bad > 0 { 1 } else { 0 });
        }
        Cmd::Build { r, plan, ids, registry, cache_dir, out, dry_run, no_push } => {
            let (tree, images) = load_head(&r, &None)?;
            let fps = build::fingerprints(&tree, &r.test_dir, &images)?;
            let mut want: Vec<String> = ids;
            if let Some(p) = plan {
                let p: Plan = serde_json::from_str(&std::fs::read_to_string(&p)?)?;
                want.extend(p.images_needed);
            }
            if want.is_empty() {
                anyhow::bail!("give --plan or --ids");
            }
            let cfg = build::BuildConfig { repo: r.repo.clone(), test_dir: r.test_dir.clone(), image_template: r.image_template.clone(), registry, cache_dir, out_dir: out.clone(), dry_run, push: !no_push };
            let rep = build::build(&cfg, &images, &fps, &want)?;
            println!("{} images in {:.1} s: {:?}", rep.images.len(), rep.wall_s, rep.counts);
            println!("report: {out}/build-report.json");
            if rep.counts.contains_key("failed") {
                std::process::exit(1);
            }
        }
        Cmd::Replay { r, since, out } => {
            let csv = replay::replay(&r.repo, &r.test_dir, &since)?;
            std::fs::write(&out, &csv)?;
            println!("wrote {} rows to {out}", csv.lines().count() - 1);
        }
    }
    Ok(())
}
