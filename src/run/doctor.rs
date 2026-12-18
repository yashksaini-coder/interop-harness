//! `peermatrix doctor` as data: the CLI prints it, the TUI's home screen draws it.
use crate::run::resources::{self, Budget};
use crate::run::runner;
use crate::run::suite::{RepoArgs, Suite};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Warn,
    Fail,
    /// Not a problem, but worth knowing (no registry set, for example).
    Note,
}

#[derive(Serialize, Clone, Debug)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct Report {
    pub schema: &'static str,
    pub budget: Budget,
    pub docker: Option<String>,
    pub disk_free_gb: Option<f64>,
    pub registry: Option<String>,
    pub registry_reachable: Option<bool>,
    pub implementations: usize,
    pub matrix_tests: usize,
    pub checks: Vec<Check>,
}

impl Report {
    pub fn ok(&self) -> bool {
        !self.checks.iter().any(|c| c.status == Status::Fail)
    }
}

fn version(cmd: &str, arg: &str) -> Option<String> {
    std::process::Command::new(cmd).arg(arg).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").to_string())
}

/// Whether the registry answers its /v2/ endpoint (401 counts: it is there, it wants a login).
pub fn registry_reachable(reg: &str) -> (bool, String) {
    let host = reg.split('/').next().unwrap_or(reg);
    let code = |scheme: &str| {
        std::process::Command::new("curl").args(["-s", "-m", "5", "-o", "/dev/null", "-w", "%{http_code}", &format!("{scheme}://{host}/v2/")]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
    };
    let mut c = code("https");
    if !(c == "200" || c == "401") && (host.starts_with("localhost") || host.starts_with("127.")) {
        c = code("http");
    }
    (c == "200" || c == "401", c)
}

/// Check this machine. `suite` is None when images.yaml could not be loaded (`load_err` says why).
pub fn run(suite: Option<&Suite>, load_err: Option<String>, registry: Option<&str>) -> Report {
    let mut checks = vec![];
    let mut add = |name: &str, status: Status, detail: String| checks.push(Check { name: name.into(), status, detail });
    let docker = runner::docker(&["version", "--format", "{{.Server.Version}}"]).ok().filter(|(c, _, _)| *c == 0).map(|(_, o, _)| o.trim().to_string());
    match &docker {
        Some(v) => add("docker", Status::Ok, format!("server {v}")),
        None => add("docker", Status::Fail, "daemon not reachable".into()),
    }
    for (c, a) in [("git", "--version"), ("patch", "--version")] {
        match version(c, a) {
            Some(v) => add(c, Status::Ok, v),
            None => add(c, Status::Warn, "not found (needed only to build from source)".into()),
        }
    }
    let budget = resources::budget(0);
    add("budget", Status::Ok, format!("{} CPUs, {} MB memory -> {} workers ({})", budget.cpus, budget.mem_mb, budget.workers, budget.reason));
    let root = if docker.is_some() { resources::docker_root() } else { "/".into() };
    let free = resources::free_gb(&root);
    let st = match free {
        Some(g) if g >= 10.0 => Status::Ok,
        _ => Status::Warn,
    };
    let what = match free {
        Some(g) => format!("{g:.1} GB free on {root}"),
        None => format!("could not measure free space on {root}"),
    };
    add("disk", st, format!("{what} (10+ GB recommended when pulling, 50+ GB to build everything)"));
    let (impls, tests) = match suite {
        Some(s) => {
            let n = crate::selection::model::enumerate(&s.images).len();
            add("images.yaml", Status::Ok, format!("{} implementations, {} tests in the full matrix", s.images.implementations.len(), n));
            (s.images.implementations.len(), n)
        }
        None => {
            add("images.yaml", Status::Fail, load_err.unwrap_or_else(|| "not loaded".into()));
            (0, 0)
        }
    };
    let reachable = match registry {
        None => {
            add("registry", Status::Note, "none set: every image will be built locally (set --registry or PEERMATRIX_REGISTRY)".into());
            None
        }
        Some(reg) => {
            let (ok, code) = registry_reachable(reg);
            add("registry", if ok { Status::Ok } else { Status::Fail }, format!("{reg} (HTTP {code})"));
            Some(ok)
        }
    };
    Report { schema: "peermatrix/doctor/v1", budget, docker, disk_free_gb: free, registry: registry.map(String::from), registry_reachable: reachable, implementations: impls, matrix_tests: tests, checks }
}

pub fn run_repo(r: &RepoArgs, registry: Option<&str>) -> Report {
    match Suite::load(r) {
        Ok(s) => run(Some(&s), None, registry),
        Err(e) => run(None, Some(format!("{e:#}")), registry),
    }
}

/// The last run in an output directory, from its results.json.
#[derive(Serialize, Clone, Debug, Default)]
pub struct LastRun {
    pub dir: String,
    pub started_unix: f64,
    pub wall_s: f64,
    pub workers: usize,
    pub counts: BTreeMap<String, usize>,
    /// Test names, in run order: enough to run the same selection again.
    pub tests: Vec<String>,
}

impl LastRun {
    pub fn total(&self) -> usize {
        self.counts.values().sum()
    }
    /// Seconds one test keeps one worker busy, measured: wall time x workers / tests.
    pub fn secs_per_test(&self) -> Option<f64> {
        (self.total() > 0 && self.wall_s > 0.0).then(|| self.wall_s * self.workers.max(1) as f64 / self.total() as f64)
    }
}

pub fn last_run(dir: &str) -> Option<LastRun> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/results.json")).ok()?).ok()?;
    let counts = v.get("counts")?.as_object()?.iter().map(|(k, n)| (k.clone(), n.as_u64().unwrap_or(0) as usize)).collect();
    // results.json keeps each test's name at the top of its entry
    let tests = v.get("tests")?.as_array()?.iter().filter_map(|t| t.get("name").or_else(|| t.pointer("/planned/test/name")).and_then(|n| n.as_str()).map(String::from)).collect();
    Some(LastRun {
        dir: dir.to_string(),
        started_unix: v.get("started_unix").and_then(|x| x.as_f64()).unwrap_or(0.0),
        wall_s: v.get("wall_s").and_then(|x| x.as_f64()).unwrap_or(0.0),
        workers: v.get("workers").and_then(|x| x.as_u64()).unwrap_or(1) as usize,
        counts,
        tests,
    })
}
