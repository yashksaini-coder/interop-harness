//! peermatrix: a terminal UI and CLI for libp2p unified-testing's transport tests.
//! It reads a unified-testing checkout as is (images.yaml, Dockerfiles, the test contract)
//! and replaces the Bash + yq + compose loop with one Rust binary: images reused by
//! fingerprint (pulled from a registry if one is set), a TUI for picking and watching runs,
//! an HTML and JSON report per run, and a resource budget for small machines.
mod cli;
mod tui;

fn main() -> anyhow::Result<()> {
    cli::main()
}
