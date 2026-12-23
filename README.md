# peermatrix

A terminal UI for [libp2p/unified-testing](https://github.com/libp2p/unified-testing), written
in Rust. unified-testing checks that libp2p implementations (go, rust, js, nim and others)
can talk to each other: every dialer x listener pair, over each transport, encryption and
muxer they share, each side in its own Docker container. peermatrix lets you point at a
unified-testing checkout, pick the implementations you care about, and watch those tests
run, without learning the Bash scripts, yq filters and compose files first.

![Picking six implementations and running 110 interop tests in peermatrix](docs/demo.gif)

*A real run: 110 tests across Go, Rust, JS, Chromium and Firefox in 1 min 19 s. The middle plays at 8x. The two
failures are real: that Firefox image can't dial Go over WebTransport.*

- **Nothing to migrate:** it reads `images.yaml`, `images/<impl>/` and `lib/redis-proxy` from
  the checkout as they are. Adding an implementation works the same as upstream.
- **Same results:** same test contract, same `results.yaml`, same test list for the same
  flags (checked on 12 filter sets).
- **Light on your machine:** 189 tests took 392 s on 2 vCPU / 8 GB, against 681 s for
  unified-testing's `run.sh` on the same machine. Images are kept by content fingerprint,
  so an image is built once and only rebuilt when its source changes.
- **Results that stay:** every run writes an HTML report and JSON measurements, keeps a
  copy per run, and every test result goes into a store that shows flaky, broken and fixed
  tests across runs.

Status: prototype. Not part of libp2p, and not proposed upstream.

## Quick start

Needs Linux (or WSL2) and Docker, plus `git` and `patch` to build images from source.

```sh
# a static binary for x86_64 or aarch64 Linux
curl -sSfL "https://github.com/yashksaini-coder/peermatrix/releases/latest/download/peermatrix-$(uname -m)-unknown-linux-musl.tar.gz" | tar xz
sudo install peermatrix-*/peermatrix /usr/local/bin/

git clone https://github.com/libp2p/unified-testing
cd unified-testing
peermatrix doctor   # checks docker, disk, CPU and memory
peermatrix          # opens the TUI
```

Or build it with Rust 1.89+: `cargo install --locked peermatrix`.
Each release lists a `.sha256` file next to its archive.

Images: with no registry set, peermatrix builds each image you pick from source the first
time (a few minutes per image; every image in `images.yaml` would need 50-70 GB of disk), then
reuses it. With a registry (`--registry` or `PEERMATRIX_REGISTRY`) it pulls what is there and
`--push` shares what it built. Start with a pick of two or three implementations.

In the TUI, `2` picks implementations, `i` gets their images, `Enter` runs, `6` shows what
failed, `7` shows history and `o` opens the last run's report in the browser. `?` lists the keys on any screen and `:` finds any action by
name.

## The screens

| Key | Screen | What it is for |
|---|---|---|
| `1` | Home | This machine, images already here, the last run, doctor checks |
| `2` | Implementations | Pick implementations and transports; shows test count and time |
| `3` | Images | What is local, pullable or needs a build; pull or build them |
| `4` | Matrix | Dialer x listener grid of the last results |
| `5` | Live run | Progress, workers, CPU and memory, each test as it lands |
| `6` | Failures | Where each failure happened, logs side by side, a repro command |
| `7` | History | Flaky, broken and fixed tests across every run |

## Without the TUI

```sh
peermatrix run --impl-select "~go" -y       # unified-testing's flags work as before
peermatrix run --preset latest-tcp --json   # a saved pick, events as JSON lines
peermatrix images --dry-run                 # what would be pulled or built
peermatrix history --flaky                  # flaky tests across every run
peermatrix report --open                    # the last run's report.html in the browser
```

## What a run leaves

| File in `runs/latest/` | For |
|---|---|
| `report.html` | people: one offline page, failures first, then the grid, timings and machine load |
| `results.json` | scripts: every test and attempt |
| `measurements.json` | comparing runs: p50/p90 timings, tests per minute, CPU and memory samples |
| `results.yaml`, `summary.md` | unified-testing's format, and a CI job summary |

Each run is also copied to `runs/archive/<run id>/` (newest 30 kept); `peermatrix report --list`
shows them.

Exit codes: 0 all passed, 1 a test failed, 2 the run could not start.

## Docs

- [Command line](docs/cli.md): flags, `--json` events, reports, history, verdicts, expectations, plans.

## Code layout

```
src/
  main.rs, cli.rs    the binary: subcommands and text output
  tui/               the terminal UI: one file per screen, keymap, palette, tests
  selection/         images.yaml model, filters, planner, presets, expectations, replay
  images/            fingerprints, local/registry lookup, pull and build
  run/               the pipeline both front ends call (suite), doctor, the runner
                     (Docker + Redis), events, machine load
  results/           result store, history, results.json/yaml, measurements.json, report.html
```

## How it relates to unified-testing

unified-testing stays the source of truth: its `images.yaml`, Dockerfiles and test contract.
peermatrix replaces only the runner around them (`run.sh`, `lib/*.sh`, yq, compose) with one
binary, a TUI and a result store.
