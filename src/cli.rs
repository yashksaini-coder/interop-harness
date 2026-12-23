//! The command line: clap definitions and what each command does. No command opens the TUI.
use crate::tui;
use peermatrix::images::{build, fingerprint};
use peermatrix::results::{export, history, store};
use peermatrix::run::{doctor, events, resources, runner, suite};
use peermatrix::selection::{expectations, model, planner, presets, replay};
use events::Event;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use expectations::Expectations;
use fingerprint::Tree;
use planner::{Lane, Plan, PlanInput};
use model::Filters;
use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;
use suite::{RepoArgs, RunOpts, Suite};

#[derive(Parser)]
#[command(name = "peermatrix", version, about = "A terminal UI for libp2p unified-testing: pick implementations, get their images, run, read the verdicts. Run with no command for the TUI.")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Interactive TUI: choose implementations and transports, run, watch, read logs
    Tui {
        #[command(flatten)]
        r: RepoArgs,
        #[command(flatten)]
        o: RunOpts,
    },
    /// Run tests chosen with unified-testing's flags (or a plan from `peermatrix plan`)
    Run {
        #[command(flatten)]
        r: RepoArgs,
        #[command(flatten)]
        f: Filters,
        #[command(flatten)]
        o: RunOpts,
        /// Exact implementation ids (comma-separated); applied on top of the filters
        #[arg(long, value_delimiter = ',')]
        ids: Vec<String>,
        /// Run this plan.json instead of the filters
        #[arg(long)]
        plan: Option<String>,
        /// Run a preset saved from the TUI (or a built-in: latest, latest-tcp); filters still apply
        #[arg(long, conflicts_with = "plan")]
        preset: Option<String>,
        /// Print the selected tests and exit
        #[arg(long)]
        list_tests: bool,
        /// Print the implementations the selection needs and how each image would be obtained
        #[arg(long)]
        list_images: bool,
        /// With --list-tests, also print the tests the filters left out
        #[arg(long)]
        show_ignored: bool,
        /// Accepted for unified-testing compatibility (peermatrix never prompts)
        #[arg(short = 'y', long)]
        yes: bool,
        /// Machine-readable output for CI: one JSON event per line on stdout (peermatrix/events/v1);
        /// with --list-tests, one JSON document with the selected tests
        #[arg(long)]
        json: bool,
    },
    /// Get images (local, registry, or build) without running tests
    #[command(alias = "build")]
    Images {
        #[command(flatten)]
        r: RepoArgs,
        #[command(flatten)]
        f: Filters,
        #[command(flatten)]
        o: RunOpts,
        /// Exact implementation ids (comma-separated) instead of filters
        #[arg(long, value_delimiter = ',')]
        ids: Vec<String>,
        /// Take the image list from a plan (images_needed)
        #[arg(long)]
        plan: Option<String>,
        /// Only print what would be pulled or built
        #[arg(long)]
        dry_run: bool,
        /// One JSON event per line on stdout (image_ready, images_done)
        #[arg(long)]
        json: bool,
    },
    /// Free disk: drop implementation images, stale fingerprints, build cache and fetched sources
    Prune {
        #[command(flatten)]
        r: RepoArgs,
        /// Keep images of these implementation ids (comma-separated)
        #[arg(long, value_delimiter = ',')]
        keep: Vec<String>,
        #[arg(long)]
        cache_dir: Option<String>,
    },
    /// Check this machine: docker, git, patch, CPU/RAM budget, disk, registry
    Doctor {
        #[command(flatten)]
        r: RepoArgs,
        #[arg(long, env = "PEERMATRIX_REGISTRY")]
        registry: Option<String>,
        /// The report as one JSON document (peermatrix/doctor/v1)
        #[arg(long)]
        json: bool,
    },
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
    /// List presets: the built-ins and those saved from the TUI (s on the Implementations screen)
    Presets {
        #[command(flatten)]
        r: RepoArgs,
        /// Presets file. Default $PEERMATRIX_PRESETS or ~/.config/peermatrix/presets.yaml
        #[arg(long)]
        presets: Option<String>,
        /// One JSON document (peermatrix/presets/v1)
        #[arg(long)]
        json: bool,
    },
    /// Flaky, broken and fixed tests across every run in the result store
    History {
        /// Result store to read (default: $PEERMATRIX_STORE or ~/.local/state/peermatrix/results.jsonl)
        #[arg(long)]
        store: Option<String>,
        /// Only flaky tests (mixed results on the same images)
        #[arg(long, conflicts_with = "all")]
        flaky: bool,
        /// Every test, also the ones passing or expected to fail
        #[arg(long)]
        all: bool,
        /// One JSON document (peermatrix/history/v1)
        #[arg(long)]
        json: bool,
    },
    /// A run's report: write report.html again, open it, or list the runs kept in the archive
    Report {
        /// Run folder: --out of the run, or a folder in the archive
        #[arg(default_value = "runs/latest")]
        dir: String,
        /// Open report.html in the browser
        #[arg(long)]
        open: bool,
        /// List the runs kept in the archive, newest first
        #[arg(long)]
        list: bool,
        /// Archive to list (default: `archive` next to the run folder, so runs/archive)
        #[arg(long)]
        archive: Option<String>,
        /// Write report.html again from results.json even if it exists (log tails are read
        /// from the log files now on disk, which a newer run may have replaced)
        #[arg(long)]
        rebuild: bool,
    },
    /// Compare unified-testing's PR selection with peermatrix's over past commits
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

fn image_line(r: &build::ImageResult) {
    println!("{:<20} {:<34} {:>7.1} s  {}{}", r.outcome, r.id, r.seconds, r.fingerprint, r.note.as_ref().map(|n| format!("  ({n})")).unwrap_or_default());
}

/// `--json`: one event per line on stdout, flushed so a CI log or `jq` sees it at once.
fn print_json(e: Event) {
    use std::io::Write;
    let line = serde_json::to_string(&e).expect("events serialize");
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// Text output, from the same events: progress on stderr, images and the summary on stdout.
fn print_text(e: Event) {
    match e {
        Event::SessionStarted { tests, images, workers, mem_mb, budget_reason, .. } => eprintln!("{tests} tests, {images} images; {workers} workers ({budget_reason}), {mem_mb} MB memory"),
        Event::Log { level, message } => eprintln!("{}: {message}", format!("{level:?}").to_lowercase()),
        Event::ImageReady { image } => image_line(&image),
        Event::ImagesDone { wall_s, counts } => eprintln!("images ready in {wall_s:.1} s: {counts:?}"),
        Event::ImageStarted { .. } | Event::TestStarted { .. } | Event::Resources { .. } => {}
        Event::TestFinished { done, total, test, .. } => eprintln!("[{done}/{total}] {:<11} {}{}", test.verdict, test.name, test.failed_phase.as_ref().map(|p| format!("  (phase: {p})")).unwrap_or_default()),
        Event::RunFinished { wall_s, counts, out_dir, cancelled, .. } => {
            let n: usize = counts.values().sum();
            println!("{n} tests in {wall_s:.1} s: {counts:?}{}", if cancelled { " (cancelled)" } else { "" });
            println!("report: {out_dir}/report.html");
            println!("data:   {out_dir}/results.json  {out_dir}/measurements.json");
        }
        Event::Failed { message } => eprintln!("error: {message}"),
    }
}

pub fn main() -> Result<()> {
    let cmd = Cli::parse().cmd.unwrap_or_else(|| {
        let cli = Cli::parse_from(["peermatrix", "tui"]);
        cli.cmd.unwrap()
    });
    // `run` and `images` exit 1 when tests or images fail. An error before or around the
    // session exits 2 instead, and with --json it is also sent as a `failed` event, so a
    // CI script never mistakes a bad flag or plan file for failing tests.
    let (run_like, json) = match &cmd {
        Cmd::Run { json, .. } | Cmd::Images { json, .. } => (true, *json),
        _ => (false, false),
    };
    match dispatch(cmd) {
        Err(e) if run_like => {
            if json {
                print_json(Event::Failed { message: format!("{e:#}") });
            } else {
                eprintln!("error: {e:#}");
            }
            std::process::exit(2);
        }
        other => other,
    }
}

fn dispatch(cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::Tui { r, o } => {
            let s = Suite::load(&r)?;
            tui::run(s, o)?;
        }
        Cmd::Run { r, f, o, ids, plan, preset, list_tests, list_images, show_ignored, yes: _, json } => {
            let s = Suite::load(&r)?;
            let exp = suite::load_expectations(&o)?;
            let (p, sel) = match &plan {
                Some(pf) => (serde_json::from_str::<Plan>(&std::fs::read_to_string(pf)?)?, None),
                None => {
                    let mut sel = model::select(&s.images, &f)?;
                    if !ids.is_empty() {
                        let (keep, drop): (Vec<_>, Vec<_>) = sel.selected.into_iter().partition(|t| ids.contains(&t.dialer) && ids.contains(&t.listener));
                        sel.selected = keep;
                        sel.ignored.extend(drop);
                    }
                    if let Some(name) = &preset {
                        let path = o.presets.clone().unwrap_or_else(presets::default_path);
                        let ps = presets::Presets::load(&path, &s.images)?;
                        let Some(pr) = ps.get(name) else {
                            let names: Vec<&str> = ps.all.iter().map(|p| p.name.as_str()).collect();
                            anyhow::bail!("no preset named {name} in {path} (have: {})", names.join(", "));
                        };
                        let gone = pr.unknown_ids(&s.images);
                        if !gone.is_empty() {
                            eprintln!("preset {name}: {} not in images.yaml any more, skipped", gone.join(", "));
                        }
                        let all_ids = s.images.ids();
                        let failing = peermatrix::selection::filter::expand("~failing", &s.images.alias_map(), &all_ids).unwrap_or_default();
                        let (keep, drop): (Vec<_>, Vec<_>) = sel.selected.into_iter().partition(|t| pr.matches(t, &failing));
                        sel.selected = keep;
                        sel.ignored.extend(drop);
                    }
                    (s.plan(&sel, exp.as_ref()), Some(sel))
                }
            };
            if list_tests {
                if json {
                    let tests: Vec<&model::TestCase> = p.tests.iter().map(|t| &t.test).collect();
                    let ignored: Vec<&str> = if show_ignored { sel.as_ref().map(|x| x.ignored.iter().map(|t| t.name.as_str()).collect()).unwrap_or_default() } else { vec![] };
                    let doc = serde_json::json!({
                        "schema": "peermatrix/tests/v1",
                        "selected": p.tests.len(),
                        "ignored": sel.as_ref().map(|x| x.ignored.len()).unwrap_or(0),
                        "images_needed": p.images_needed,
                        "tests": tests,
                        "ignored_tests": ignored,
                    });
                    println!("{}", serde_json::to_string_pretty(&doc)?);
                    return Ok(());
                }
                for t in &p.tests {
                    println!("{}", t.test.name);
                }
                if show_ignored {
                    if let Some(sel) = &sel {
                        for t in &sel.ignored {
                            println!("IGNORED {}", t.name);
                        }
                    }
                }
                eprintln!("{} selected, {} ignored", p.tests.len(), sel.as_ref().map(|x| x.ignored.len()).unwrap_or(0));
                return Ok(());
            }
            let sink: events::Sink = if json { &print_json } else { &print_text };
            if list_images {
                let cfg = s.build_config(&o, true);
                build::build(&cfg, &s.images, &s.fps, &p.images_needed, sink)?;
                return Ok(());
            }
            let budget = resources::budget(o.workers);
            let cancel = AtomicBool::new(false);
            let code = s.session(&o, &p, &budget, sink, &cancel);
            std::process::exit(code);
        }
        Cmd::Images { r, f, o, ids, plan, dry_run, json } => {
            let s = Suite::load(&r)?;
            let mut want = ids;
            if let Some(pf) = plan {
                want.extend(serde_json::from_str::<Plan>(&std::fs::read_to_string(pf)?)?.images_needed);
            }
            if want.is_empty() {
                let sel = model::select(&s.images, &f)?;
                want = suite::needed(sel.selected.iter());
            }
            let sink: events::Sink = if json {
                &print_json
            } else {
                &|e: Event| match e {
                    // the summary line below says the same
                    Event::ImagesDone { .. } => {}
                    e => print_text(e),
                }
            };
            let rep = if dry_run {
                let rep = build::build(&s.build_config(&o, true), &s.images, &s.fps, &want, sink)?;
                sink(Event::ImagesDone { wall_s: rep.wall_s, counts: rep.counts.clone() });
                rep
            } else {
                s.ensure_images(&o, &want, sink)?
            };
            if !json {
                println!("{} images in {:.1} s: {:?}", rep.images.len(), rep.wall_s, rep.counts);
            }
            if rep.counts.contains_key("failed") || rep.counts.contains_key("missing") {
                std::process::exit(1);
            }
        }
        Cmd::Prune { r, keep, cache_dir } => {
            let s = Suite::load(&r)?;
            let rep = resources::prune(&r.image_template, &keep, &s.fps, Some(&cache_dir.unwrap_or_else(build::default_cache_dir)))?;
            println!("removed {} images; build cache: {}; free {:.1} -> {:.1} GB", rep.removed_images.len(), rep.build_cache, rep.free_gb_before.unwrap_or(0.0), rep.free_gb_after.unwrap_or(0.0));
        }
        Cmd::Doctor { r, registry, json } => {
            let rep = doctor::run_repo(&r, registry.as_deref());
            if json {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                for c in &rep.checks {
                    let mark = match c.status {
                        doctor::Status::Ok => "ok  ",
                        doctor::Status::Warn => "warn",
                        doctor::Status::Fail => "FAIL",
                        doctor::Status::Note => "note",
                    };
                    println!("{mark} {:<14} {}", c.name, c.detail);
                }
            }
            if !rep.ok() {
                std::process::exit(1);
            }
        }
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
            let header = "# Generated by `peermatrix import-expectations` from test-aliases.failing.\n# Exact matches only: a rule names the dialer/listener/transport it covers.\n# expect: skip (not run) | known-fail (run, expected to fail) | flaky (fail-then-pass is fine)\n";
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
        Cmd::Presets { r, presets: file, json } => {
            let s = Suite::load(&r)?;
            let path = file.unwrap_or_else(presets::default_path);
            let ps = presets::Presets::load(&path, &s.images)?;
            if json {
                let list: Vec<serde_json::Value> = ps
                    .all
                    .iter()
                    .map(|p| {
                        let mut v = serde_json::to_value(p).expect("preset serializes");
                        v["builtin"] = p.builtin.into();
                        v["tests"] = p.tests(&s.images).len().into();
                        v["unknown_ids"] = p.unknown_ids(&s.images).into();
                        v
                    })
                    .collect();
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({"schema": "peermatrix/presets/v1", "file": path, "presets": list}))?);
                return Ok(());
            }
            println!("presets file: {path}");
            for p in &ps.all {
                let n = p.tests(&s.images).len();
                let tag = if p.builtin { " (built in)" } else { "" };
                println!("{:<18} {:>5} tests  {}{tag}", p.name, n, p.description.clone().unwrap_or_else(|| p.summary()));
                let gone = p.unknown_ids(&s.images);
                if !gone.is_empty() {
                    println!("{:<18}        not in images.yaml any more: {}", "", gone.join(", "));
                }
            }
            println!("run one: peermatrix run --preset NAME");
        }
        Cmd::History { store, flaky, all, json } => {
            let path = store.unwrap_or_else(store::default_path);
            let st = store::ResultStore::open(&path)?;
            let (runs, first) = history::runs(&st);
            let hs: Vec<history::TestHistory> = history::all(&st)
                .into_iter()
                .filter(|h| if flaky { h.status == history::Status::Flaky } else { all || matches!(h.status, history::Status::Flaky | history::Status::Broke | history::Status::Failing) })
                .collect();
            if json {
                let tests: Vec<serde_json::Value> = hs
                    .iter()
                    .map(|h| {
                        let mut v = serde_json::to_value(h).expect("history serializes");
                        v["verdicts"] = h.runs.iter().map(|r| r.verdict.clone()).collect::<Vec<_>>().into();
                        v
                    })
                    .collect();
                let doc = serde_json::json!({"schema": "peermatrix/history/v1", "store": path, "runs": runs, "first_run_unix": first, "tests": tests});
                println!("{}", serde_json::to_string_pretty(&doc)?);
                return Ok(());
            }
            println!("{runs} runs in {path}");
            for h in &hs {
                let rate = h.rate().unwrap_or_default();
                let trail: String = h.runs.iter().take(12).rev().map(|r| match history::kind(&r.verdict) {
                    history::Kind::Good => '+',
                    history::Kind::Retried => '~',
                    history::Kind::Bad => 'x',
                    history::Kind::Neutral => '-',
                }).collect();
                let why = match (&h.flip, h.status) {
                    (Some(f), history::Status::Broke | history::Status::Fixed) => format!("  {}, {}", f.words(), history::cause(f, h.test.as_ref())),
                    (_, history::Status::Flaky) => format!("  {}", h.flaky_why()),
                    _ => String::new(),
                };
                println!("{:<8} {:>5} {:>12} {:>7}  {}{why}", h.status.word(), rate, trail, h.run_words(), h.name);
            }
            if hs.is_empty() {
                println!("nothing {}", if flaky { "flaky" } else { "needs a look (--all shows every test)" });
            }
        }
        Cmd::Report { dir, open, list, archive, rebuild } => {
            let dir = dir.trim_end_matches('/').to_string();
            if list {
                let archive = archive.unwrap_or_else(|| export::default_archive(&dir));
                let runs = export::list(&archive);
                if runs.is_empty() {
                    println!("no runs kept in {archive}");
                }
                for r in &runs {
                    println!("{}  {:>5} tests  {:>5} passed  {:>4} need a look  {:>7.0} s  {}/report.html", r.id, r.tests, r.passed, r.look, r.wall_s, r.dir);
                }
                return Ok(());
            }
            let path = if rebuild { export::rewrite(&dir)? } else { export::ensure(&dir)? };
            println!("{path}");
            if open {
                export::open(&path)?;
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
