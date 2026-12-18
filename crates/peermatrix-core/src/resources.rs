//! Machine budget: how many tests to run at once, and keeping Docker's disk use bounded,
//! so a full run fits a medium instance (2-4 vCPU, 8-16 GB RAM, a modest disk).
use crate::runner::docker;
use anyhow::Result;
use serde::Serialize;

/// Rough peak memory of one test (dialer + listener [+ proxy]); node/browser pairs are the
/// heaviest. Measured peaks in the sandbox were well under this for native pairs.
pub const MB_PER_TEST: u64 = 700;
/// Kept free for Docker, Redis and the harness itself.
pub const RESERVED_MB: u64 = 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Budget {
    pub cpus: usize,
    pub mem_mb: u64,
    pub workers: usize,
    pub reason: String,
}

fn read_u64(path: &str) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Memory available to this process: the tighter of the cgroup limit (v1 or v2) and MemAvailable.
pub fn memory_mb() -> u64 {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok().and_then(|s| {
        s.lines().find(|l| l.starts_with("MemAvailable:")).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok())
    });
    let mut best = meminfo.map(|kb| kb / 1024).unwrap_or(4096);
    // cgroup of this process
    if let Ok(cg) = std::fs::read_to_string("/proc/self/cgroup") {
        for l in cg.lines() {
            let mut parts = l.splitn(3, ':');
            let (_, ctrl, path) = (parts.next(), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let lim = if ctrl == "memory" {
                read_u64(&format!("/sys/fs/cgroup/memory{path}/memory.limit_in_bytes"))
            } else if ctrl.is_empty() {
                std::fs::read_to_string(format!("/sys/fs/cgroup{path}/memory.max")).ok().and_then(|s| s.trim().parse().ok())
            } else {
                None
            };
            if let Some(b) = lim {
                if b < (1u64 << 60) {
                    best = best.min(b / (1024 * 1024));
                }
            }
        }
    }
    best
}

/// Workers = CPUs (Rust reads cgroup CPU quotas too), capped by memory.
pub fn budget(requested: usize) -> Budget {
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
    let mem_mb = memory_mb();
    if requested > 0 {
        return Budget { cpus, mem_mb, workers: requested, reason: "--workers".into() };
    }
    let by_mem = (mem_mb.saturating_sub(RESERVED_MB) / MB_PER_TEST).max(1) as usize;
    let workers = cpus.min(by_mem).max(1);
    let reason = if by_mem < cpus { format!("memory: {mem_mb} MB / {MB_PER_TEST} MB per test") } else { format!("{cpus} CPUs") };
    Budget { cpus, mem_mb, workers, reason }
}

pub fn docker_root() -> String {
    docker(&["info", "--format", "{{.DockerRootDir}}"]).ok().map(|(_, o, _)| o.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "/var/lib/docker".into())
}

/// Free bytes on the filesystem holding `path` (df, so no extra crates).
pub fn free_gb(path: &str) -> Option<f64> {
    let o = std::process::Command::new("df").args(["-B1", "--output=avail", path]).output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout);
    s.lines().nth(1)?.trim().parse::<f64>().ok().map(|b| b / 1e9)
}

#[derive(Debug, Default, Serialize)]
pub struct PruneReport {
    pub removed_images: Vec<String>,
    pub build_cache: String,
    pub free_gb_before: Option<f64>,
    pub free_gb_after: Option<f64>,
}

/// Remove what a later run can pull again: implementation images not in `keep`, stale
/// fingerprint tags, dangling layers and the build cache. Never touches unrelated images.
pub fn prune(image_template: &str, keep: &[String], current_fps: &std::collections::BTreeMap<String, String>, cache_dir: Option<&str>) -> Result<PruneReport> {
    let root = docker_root();
    let mut rep = PruneReport { free_gb_before: free_gb(&root), ..Default::default() };
    let prefix = image_template.split("{id}").next().unwrap_or("");
    let (_, out, _) = docker(&["images", "--format", "{{.Repository}}:{{.Tag}}"])?;
    let keep_names: Vec<String> = keep.iter().map(|id| image_template.replace("{id}", id)).collect();
    for name in out.lines() {
        let repo = name.rsplit_once(':').map(|(r, _)| r).unwrap_or(name);
        let drop = if repo.starts_with("idesk-cache/") {
            // cache tags from before the rename to peermatrix: nothing reads them any more
            true
        } else if let Some(rest) = repo.strip_prefix("peermatrix-cache/") {
            // peermatrix-cache/<id>:<fp>: drop when not current, or current but not kept
            let fp = name.rsplit(':').next().unwrap_or("");
            current_fps.get(rest).map(|f| f != fp || !keep.iter().any(|k| k == rest)).unwrap_or(rest != "redis-proxy")
        } else {
            !prefix.is_empty() && repo.starts_with(prefix) && !keep_names.iter().any(|k| k == repo)
        };
        if drop {
            let (c, _, _) = docker(&["rmi", name])?;
            if c == 0 {
                rep.removed_images.push(name.to_string());
            }
        }
    }
    let _ = docker(&["image", "prune", "-f"]);
    let (_, o, _) = docker(&["builder", "prune", "-af"])?;
    rep.build_cache = o.lines().last().unwrap_or("").to_string();
    if let Some(d) = cache_dir {
        let _ = std::fs::remove_dir_all(format!("{d}/src"));
    }
    rep.free_gb_after = free_gb(&root);
    Ok(rep)
}
