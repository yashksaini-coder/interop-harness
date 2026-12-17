//! peermatrix core: everything that is not a front end. The images.yaml model, filters,
//! planner, image fingerprints, native builder, test runner and judge, result store,
//! resource budget and the results.yaml report. The TUI and the CLI in the `peermatrix`
//! binary both drive this crate, so a run picked in either one behaves the same.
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
