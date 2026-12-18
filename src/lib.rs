//! peermatrix's library: everything that is not a front end. The TUI and the CLI in the
//! `peermatrix` binary both drive it, so a run picked in either one behaves the same.
//!
//! - [`selection`]: images.yaml, unified-testing's filters, expectations, presets, plans.
//! - [`images`]: image fingerprints, the native builder, what is on this machine.
//! - [`run`]: the pipeline, the test runner and judge, events, the resource budget, doctor.
//! - [`results`]: the result store, history, and each run's reports.
pub mod images;
pub mod results;
pub mod run;
pub mod selection;

/// Write a file so a crash or a full disk never leaves it half written: write a temp file
/// next to it, flush it to disk, then rename it over the original.
pub fn write_atomic(path: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let target = std::path::Path::new(path);
    let dir = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
    let res = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, target)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}
