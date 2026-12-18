//! peermatrix: a terminal UI and CLI for libp2p unified-testing's transport tests.
//! It reads a unified-testing checkout as is (images.yaml, Dockerfiles, the test contract)
//! and replaces the Bash + yq + compose loop with one Rust binary: prebuilt images by
//! default, a TUI for picking and watching runs, and a resource budget for small machines.
mod cli;
mod tui;

fn main() -> anyhow::Result<()> {
    cli::main()
}
