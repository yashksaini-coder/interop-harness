//! The whole pipeline in one place, shared by `peermatrix run` and the TUI:
//! load images.yaml -> select tests (unified flags) -> get images (pull first) -> run -> report.
use crate::images::build::{self, BuildConfig, BuildReport, ImageMode};
use crate::selection::expectations::{Expect, Expectations};
use crate::images::fingerprint::Tree;
use crate::selection::model::{self, ImagesFile, Selection, TestCase};
use crate::selection::planner::{Plan, PlannedTest};
use crate::results::{export, measurements, report};
use crate::run::resources::{self, Budget};
use crate::run::events::{self, Event, Level, Sink};
use crate::run::runner::{self, RunConfig};
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::AtomicBool;

#[derive(clap::Args, Clone, Debug)]
pub struct RepoArgs {
    /// Path to the interop repo (a unified-testing checkout; only images.yaml, images/ and lib/redis-proxy are read)
    #[arg(long, default_value = ".")]
    pub repo: String,
    /// Test directory inside the repo (a transport suite; the other suites are refused)
    #[arg(long, default_value = "transport")]
    pub test_dir: String,
    /// Docker image name for an implementation
    #[arg(long, default_value = "transport-implementations-{id}")]
    pub image_template: String,
}

#[derive(clap::Args, Clone, Debug)]
pub struct RunOpts {
    /// Parallel tests; 0 = auto (CPUs, capped by memory)
    #[arg(long, default_value_t = 0)]
    pub workers: usize,
    /// Seconds before a test counts as timed out
    #[arg(long, default_value_t = 180)]
    pub timeout: u64,
    /// Reruns of a failed test (a pass on rerun is reported as flaky)
    #[arg(long, default_value_t = 1)]
    pub retries: u32,
    /// Output folder: report.html, results.json, measurements.json, results.yaml, summary.md, logs/
    #[arg(long, default_value = "runs/latest")]
    pub out: String,
    /// Where a copy of each run's report and results is kept, one folder per run
    /// (default: `archive` next to --out, so runs/archive)
    #[arg(long)]
    pub archive: Option<String>,
    /// How many runs to keep in the archive; the oldest go first (0 keeps all)
    #[arg(long, default_value_t = 30)]
    pub keep_runs: usize,
    /// Registry holding prebuilt images, e.g. `ghcr.io/<owner>` or localhost:5000
    #[arg(long, env = "PEERMATRIX_REGISTRY")]
    pub registry: Option<String>,
    /// auto = local, then registry, then build; pull = never build; build = never pull
    #[arg(long, value_enum, default_value = "auto")]
    pub images: ImageMode,
    /// Push images this run had to build (needs registry write access)
    #[arg(long)]
    pub push: bool,
    /// Where fetched sources are kept (default $PEERMATRIX_CACHE or ~/.cache/peermatrix)
    #[arg(long)]
    pub cache_dir: Option<String>,
    /// Prune images, build cache and sources when free disk drops below this many GB
    #[arg(long, default_value_t = 8.0)]
    pub min_free_gb: f64,
    /// Remove this run's images and the build cache afterwards (smallest disk footprint)
    #[arg(long)]
    pub prune_after: bool,
    /// expectations.yaml: skip / known-fail / flaky rules (optional; filters do the ignoring otherwise)
    #[arg(long)]
    pub expectations: Option<String>,
    /// Result store (JSON lines, one per test, every run kept). Default $PEERMATRIX_STORE or
    /// ~/.local/state/peermatrix/results.jsonl. The matrix screen reads it; `peermatrix plan --store`
    /// skips pairs that already passed
    #[arg(long)]
    pub store: Option<String>,
    /// Don't save this run's results to the store
    #[arg(long)]
    pub no_store: bool,
    /// Saved presets (YAML). Default $PEERMATRIX_PRESETS or ~/.config/peermatrix/presets.yaml
    #[arg(long)]
    pub presets: Option<String>,
    #[arg(long, default_value = "redis:7-alpine")]
    pub redis_image: String,
    #[arg(long, default_value = "libp2p-redis-proxy")]
    pub proxy_image: String,
    /// Seconds between machine-load reports (CPU, memory) while tests run
    #[arg(long, default_value_t = 2)]
    pub sample_every: u64,
}

pub struct Suite {
    pub repo: RepoArgs,
    pub images: ImagesFile,
    pub fps: BTreeMap<String, String>,
}

impl Suite {
    pub fn load(r: &RepoArgs) -> Result<Suite> {
        let tree = Tree::WorkTree { repo: r.repo.clone() };
        let path = format!("{}/images.yaml", r.test_dir);
        let images = model::load_images(&tree.read(&path).with_context(|| format!("no {path} under {}; pass --repo", r.repo))?)?;
        let fps = build::fingerprints(&tree, &r.test_dir, &images)?;
        Ok(Suite { repo: r.clone(), images, fps })
    }

    pub fn legacy(&self) -> BTreeSet<String> {
        self.images.implementations.iter().filter(|i| i.legacy).map(|i| i.id.clone()).collect()
    }

    pub fn plan(&self, sel: &Selection, exp: Option<&Expectations>) -> Plan {
        let legacy = self.legacy();
        let mut p = Plan { universe: sel.selected.len() + sel.ignored.len(), ..Default::default() };
        if !sel.ignored.is_empty() {
            p.dropped.insert("filtered out".into(), sel.ignored.len());
        }
        for t in &sel.selected {
            let expect = exp.and_then(|e| e.lookup(t)).and_then(|r| r.expect);
            if expect == Some(Expect::Skip) {
                *p.dropped.entry("expectations: skip".into()).or_insert(0) += 1;
                continue;
            }
            let is_legacy = legacy.contains(&t.dialer) || legacy.contains(&t.listener);
            p.tests.push(PlannedTest { test: t.clone(), expect, legacy: is_legacy.then_some(true) });
        }
        p.images_needed = needed(p.tests.iter().map(|t| &t.test));
        p
    }

    pub fn build_config(&self, o: &RunOpts, dry_run: bool) -> BuildConfig {
        BuildConfig {
            repo: self.repo.repo.clone(),
            test_dir: self.repo.test_dir.clone(),
            image_template: self.repo.image_template.clone(),
            registry: o.registry.clone(),
            cache_dir: o.cache_dir.clone().unwrap_or_else(build::default_cache_dir),
            out_dir: format!("{}/build", o.out),
            dry_run,
            push: o.push,
            mode: o.images,
        }
    }

    /// Free space first if the disk is tight, then get every image the plan needs.
    /// Reports `ImageStarted` and `ImageReady` per image, then `ImagesDone`.
    pub fn ensure_images(&self, o: &RunOpts, ids: &[String], sink: Sink) -> Result<BuildReport> {
        self.get_images(o, ids, true, sink)
    }

    /// Like `ensure_images`, but `may_prune: false` never removes other images to free disk:
    /// for fetching a few images by hand (the TUI's Images screen), where `ids` is not the
    /// whole set the user wants to keep. Low disk is then only a warning.
    pub fn get_images(&self, o: &RunOpts, ids: &[String], may_prune: bool, sink: Sink) -> Result<BuildReport> {
        let cfg = self.build_config(o, false);
        let root = resources::docker_root();
        let low = resources::free_gb(&root).filter(|g| *g < o.min_free_gb);
        if let (Some(g), false) = (low, may_prune) {
            sink(Event::log(Level::Warn, format!("disk below {} GB ({g:.1} GB free); not pruning other images from here", o.min_free_gb)));
        } else if low.is_some() {
            let r = resources::prune(&self.repo.image_template, ids, &self.fps, Some(&cfg.cache_dir))?;
            sink(Event::log(Level::Warn, format!("disk below {} GB: pruned {} images, now {:.1} GB free", o.min_free_gb, r.removed_images.len(), r.free_gb_after.unwrap_or(0.0))));
        }
        let rep = build::build(&cfg, &self.images, &self.fps, ids, sink)?;
        sink(Event::ImagesDone { wall_s: rep.wall_s, counts: rep.counts.clone() });
        Ok(rep)
    }

    /// The whole pipeline for one plan, as the CLI and the TUI both run it:
    /// `SessionStarted`, images, tests, reports, then `RunFinished` (or `Failed`).
    /// Returns the CI exit code.
    pub fn session(&self, o: &RunOpts, plan: &Plan, budget: &Budget, sink: Sink, cancel: &AtomicBool) -> i32 {
        sink(Event::SessionStarted {
            schema: events::SCHEMA,
            tests: plan.tests.len(),
            images: plan.images_needed.len(),
            workers: budget.workers,
            cpus: budget.cpus,
            mem_mb: budget.mem_mb,
            budget_reason: budget.reason.clone(),
            out_dir: o.out.clone(),
        });
        let r = self.ensure_images(o, &plan.images_needed, sink).and_then(|rep| {
            if rep.counts.contains_key("failed") {
                sink(Event::log(Level::Warn, "some images failed; their tests will be reported as infra"));
            }
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                // stopped while images were coming: no test ran, so keep the last report
                anyhow::bail!("stopped before any test ran");
            }
            self.execute(o, plan, budget, Some(&rep), sink, cancel)
        });
        match r {
            Ok(code) => code,
            Err(e) => {
                sink(Event::Failed { message: format!("{e:#}") });
                2
            }
        }
    }

    pub fn run_config(&self, o: &RunOpts, b: &Budget) -> RunConfig {
        RunConfig {
            workers: b.workers,
            timeout_s: o.timeout,
            image_template: self.repo.image_template.clone(),
            out_dir: o.out.clone(),
            retries: o.retries,
            redis_image: o.redis_image.clone(),
            legacy: self.legacy(),
            proxy_image: o.proxy_image.clone(),
            sample_every: std::time::Duration::from_secs(o.sample_every.max(1)),
        }
    }

    /// Run a plan whose images are in place, write every report and send `RunFinished`.
    /// Returns the CI exit code.
    pub fn execute(&self, o: &RunOpts, plan: &Plan, budget: &Budget, images: Option<&BuildReport>, sink: Sink, cancel: &AtomicBool) -> Result<i32> {
        std::fs::create_dir_all(&o.out)?;
        let cfg = self.run_config(o, budget);
        let image_ids = runner::image_ids(&self.repo.image_template, &plan.images_needed);
        let started = crate::results::store::now();
        let t0 = std::time::Instant::now();
        // keep the machine-load samples for measurements.json as they pass by
        let samples = std::sync::Mutex::new(Vec::new());
        let mem_total = std::sync::atomic::AtomicU64::new(0);
        let keep = |e: Event| {
            if let Event::Resources { elapsed_s, cpu_pct, mem_used_mb, mem_total_mb, running, done, .. } = &e {
                samples.lock().unwrap().push(measurements::Sample { elapsed_s: *elapsed_s, cpu_pct: *cpu_pct, mem_used_mb: *mem_used_mb, running: *running, done: *done });
                mem_total.store(*mem_total_mb, std::sync::atomic::Ordering::Relaxed);
            }
            sink(e)
        };
        let results = runner::run_plan(&cfg, plan, &image_ids, &keep, cancel)?;
        let wall = t0.elapsed().as_secs_f64();
        let (counts, by_phase) = report::counts(&results);
        let rep = report::RunReport {
            schema: "peermatrix/results/v1",
            lane: "select".into(),
            started_unix: started,
            wall_s: wall,
            workers: cfg.workers,
            host_cpus: budget.cpus,
            counts: counts.clone(),
            failed_by_phase: by_phase.clone(),
            tests: &results,
        };
        let pass_name = format!("{}-{}", self.repo.test_dir, started as u64);
        let cancelled = cancel.load(std::sync::atomic::Ordering::Relaxed);
        let m = measurements::build(&rep, cancelled, images.map(measurements::Images::from_build), samples.into_inner().unwrap(), mem_total.into_inner());
        export::write_run(&o.out, &rep, &pass_name, &m)?;
        let archive = o.archive.clone().unwrap_or_else(|| export::default_archive(&o.out));
        match export::archive(&o.out, &archive, &m.run_id, o.keep_runs) {
            Ok((dir, not_removed)) => {
                sink(Event::log(Level::Info, format!("report kept in {dir}")));
                for e in not_removed {
                    sink(Event::log(Level::Warn, format!("could not remove an old run copy: {e}")));
                }
            }
            Err(e) => sink(Event::log(Level::Warn, format!("could not keep a copy in {archive}: {e:#}"))),
        }
        if !o.no_store {
            let sp = o.store.clone().unwrap_or_else(crate::results::store::default_path);
            let st = crate::results::store::ResultStore::open(&sp)?;
            let rows: Vec<crate::results::store::StoredResult> = results.iter().filter(|t| t.verdict != "not-run").filter_map(|t| crate::results::store::StoredResult::from_result(t, started, &self.fps)).collect();
            if let Err(e) = st.append(&rows) {
                sink(Event::log(Level::Warn, format!("could not save results to {sp}: {e:#}")));
            }
        }
        if o.prune_after {
            let _ = resources::prune(&self.repo.image_template, &[], &self.fps, None);
        }
        let exit_code = if cancelled { 130 } else { events::exit_code(&counts) };
        sink(Event::RunFinished { wall_s: wall, counts, failed_by_phase: by_phase, out_dir: o.out.clone(), cancelled, exit_code });
        Ok(exit_code)
    }
}

pub fn needed<'a>(tests: impl Iterator<Item = &'a TestCase>) -> Vec<String> {
    let s: BTreeSet<String> = tests.flat_map(|t| [t.dialer.clone(), t.listener.clone()]).collect();
    s.into_iter().collect()
}

pub fn load_expectations(o: &RunOpts) -> Result<Option<Expectations>> {
    o.expectations.as_ref().map(|p| Expectations::load(p).with_context(|| format!("loading {p}"))).transpose()
}
