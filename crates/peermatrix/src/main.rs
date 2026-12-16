//! peermatrix: a standalone remake of libp2p unified-testing's transport runner.
//! Same images.yaml, Dockerfiles and test contract; one Rust binary instead of Bash + yq +
//! compose; prebuilt images by default; a TUI; and a resource budget sized for a medium VM.
mod tui;

use peermatrix_core::{build, events, expectations, fingerprint, model, planner, replay, resources, runner, store, suite};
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
#[command(name = "peermatrix", version, about = "libp2p interop tests: pick implementations, pull prebuilt images, run, read the verdicts. Run with no command for the TUI.")]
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
        Event::TestStarted { .. } | Event::Resources { .. } => {}
        Event::TestFinished { done, total, test, .. } => eprintln!("[{done}/{total}] {:<11} {}{}", test.verdict, test.name, test.failed_phase.as_ref().map(|p| format!("  (phase: {p})")).unwrap_or_default()),
        Event::RunFinished { wall_s, counts, out_dir, cancelled, .. } => {
            let n: usize = counts.values().sum();
            println!("{n} tests in {wall_s:.1} s: {counts:?}{}", if cancelled { " (cancelled)" } else { "" });
            println!("results: {out_dir}/results.yaml  summary: {out_dir}/summary.md");
        }
        Event::Failed { message } => eprintln!("error: {message}"),
    }
}

fn main() -> Result<()> {
    let cmd = Cli::parse().cmd.unwrap_or_else(|| {
        let cli = Cli::parse_from(["peermatrix", "tui"]);
        cli.cmd.unwrap()
    });
    match cmd {
        Cmd::Tui { r, o } => {
            let s = Suite::load(&r)?;
            tui::run(s, o)?;
        }
        Cmd::Run { r, f, o, ids, plan, list_tests, list_images, show_ignored, yes: _, json } => {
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
                build::build(&cfg, &s.images, &s.fps, &p.images_needed, &|r: &build::ImageResult| sink(Event::ImageReady { image: r.clone() }))?;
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
            let sink: events::Sink = if json { &print_json } else { &|e: Event| if let Event::ImageReady { image } = e { image_line(&image) } };
            let rep = if dry_run {
                let rep = build::build(&s.build_config(&o, true), &s.images, &s.fps, &want, &|r: &build::ImageResult| sink(Event::ImageReady { image: r.clone() }))?;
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
        Cmd::Doctor { r, registry } => doctor(&r, registry.as_deref()),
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
        Cmd::Replay { r, since, out } => {
            let csv = replay::replay(&r.repo, &r.test_dir, &since)?;
            std::fs::write(&out, &csv)?;
            println!("wrote {} rows to {out}", csv.lines().count() - 1);
        }
    }
    Ok(())
}

fn doctor(r: &RepoArgs, registry: Option<&str>) {
    let check = |name: &str, ok: bool, detail: String| println!("{} {:<14} {}", if ok { "ok  " } else { "FAIL" }, name, detail);
    let ver = |cmd: &str, arg: &str| std::process::Command::new(cmd).arg(arg).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string());
    let d = runner::docker(&["version", "--format", "{{.Server.Version}}"]).ok().filter(|(c, _, _)| *c == 0).map(|(_, o, _)| o.trim().to_string());
    check("docker", d.is_some(), d.map(|v| format!("server {v}")).unwrap_or_else(|| "daemon not reachable".into()));
    for (c, a) in [("git", "--version"), ("patch", "--version")] {
        let v = ver(c, a);
        check(c, v.is_some(), v.unwrap_or_else(|| "not found (needed only to build from source)".into()));
    }
    let b = resources::budget(0);
    check("budget", true, format!("{} CPUs, {} MB memory -> {} workers ({})", b.cpus, b.mem_mb, b.workers, b.reason));
    let root = resources::docker_root();
    let free = resources::free_gb(&root);
    check("disk", free.map(|g| g >= 10.0).unwrap_or(false), format!("{:.1} GB free on {root} (10+ GB recommended when pulling, 50+ GB to build everything)", free.unwrap_or(0.0)));
    match Suite::load(r) {
        Ok(s) => {
            let n = model::enumerate(&s.images).len();
            check("images.yaml", true, format!("{} implementations, {} tests in the full matrix", s.images.implementations.len(), n));
        }
        Err(e) => check("images.yaml", false, format!("{e:#}")),
    }
    match registry {
        None => println!("{} {:<14} {}", "note", "registry", "none set: every image will be built locally (set --registry or PEERMATRIX_REGISTRY)"),
        Some(reg) => {
            let host = reg.split('/').next().unwrap_or(reg);
            let ok = std::process::Command::new("curl").args(["-s", "-o", "/dev/null", "-w", "%{http_code}", &format!("https://{host}/v2/")]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).to_string());
            let reachable = ok.as_deref().map(|c| c == "200" || c == "401").unwrap_or(false)
                || std::process::Command::new("curl").args(["-sf", "-o", "/dev/null", &format!("http://{host}/v2/")]).status().map(|s| s.success()).unwrap_or(false);
            check("registry", reachable, format!("{reg} (HTTP {})", ok.unwrap_or_default()));
        }
    }
}
