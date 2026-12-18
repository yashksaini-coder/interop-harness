//! peermatrix's library: everything that is not a front end. The images.yaml model, filters,
//! planner, image fingerprints, native builder, test runner and judge, result store,
//! resource budget and the results.yaml report. The TUI and the CLI in the `peermatrix`
//! binary both drive this library, so a run picked in either one behaves the same.
pub mod build;
pub mod doctor;
pub mod events;
pub mod expectations;
pub mod filter;
pub mod fingerprint;
pub mod history;
pub mod inventory;
pub mod model;
pub mod planner;
pub mod presets;
pub mod replay;
pub mod report;
pub mod resources;
pub mod runner;
pub mod store;
pub mod suite;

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
