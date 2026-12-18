//! What a run leaves behind: the result store, history across runs, and each run's files
//! (report.html, results.json, measurements.json, results.yaml, summary.md).
pub mod export;
pub mod history;
pub mod html;
pub mod measurements;
pub mod report;
pub mod store;
#[cfg(test)]
pub(crate) mod testdata;
