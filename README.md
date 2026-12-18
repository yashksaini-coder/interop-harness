# interop-harness

A remake of [libp2p/unified-testing](https://github.com/libp2p/unified-testing)'s transport
harness as one Rust binary, `peermatrix`, with a terminal UI built in.

- **Same inputs:** reads `images.yaml`, `images/<impl>/` and `lib/redis-proxy` from a unified-testing checkout.
- **Same contract:** env vars + Redis, the same `results.yaml`, the same run flags.
- **Faster:** 189 tests in 332 s vs 681 s for unified-testing, both on 2 vCPU / 8 GB.
- **Prebuilt images:** pulled by content fingerprint, built only when the registry lacks them.

Status: prototype, measured in a sandbox capped to a medium AWS instance. Not proposed upstream.

## Deliverable goals

| Goal | Status |
|---|---|
| Replace unified-testing's Bash runner (`run.sh`, `lib/*.sh`, yq, compose) with one binary | Done |
| Keep adding an implementation unchanged: a folder in `images/` plus an `images.yaml` entry | Done |
| Use prebuilt images: pull by fingerprint, build only on a miss | Done with a local registry; GHCR and ECR not tried |
| A TUI to pick implementations, run, and read failures and history | Done: 7 screens |
| Fit a medium instance (2 vCPU / 8 GB) | Done: 332 s vs 681 s, about 6 GB of disk when pulling |
| Same test list as unified-testing for the same flags | Done: identical on 12 filter sets |
| Run on AWS with nothing running between runs | Planned in `aws/`, paused |

## How it was built on top of unified-testing

1. **Planner layer (Dec 15):** lanes (`pr`, `change`, `full`), an exact `expectations.yaml`
   instead of the substring `failing` alias, and a result store, all over unified-testing.
2. **Images by fingerprint:** each image hashed from its source (commit, Dockerfile, patch)
   and pulled from a registry. A fresh machine with one changed image: 63 s vs 452 s.
3. **Legacy images:** old-contract images run through `lib/redis-proxy`, as `run.sh` does.
4. **Standalone remake:** peermatrix took over the matrix, image builds, the runner (two
   `docker run` containers per test, no compose) and the reports. unified-testing became
   an input only.
5. **TUI milestones (Dec 16-18):** rename to peermatrix and core/CLI split, `--json` events,
   Home/Implementations/Images, Matrix and live run, Failures, History with flaky detection,
   presets and help.
6. **Review and merge (Dec 18):** each milestone reviewed as its own PR (#1 to #8), fixes in #9.

## Install

```sh
cargo build --release
./target/release/peermatrix doctor --repo path/to/unified-testing
```

Needs `docker`. `git` and `patch` are needed only to build images from source.

## Use

```sh
cd unified-testing
peermatrix                                   # the TUI
peermatrix run --impl-select "~go" -y        # unified-testing's flags work as before
peermatrix run --preset latest-tcp --json    # a saved pick, events as JSON lines for CI
peermatrix history --flaky                   # flaky tests across every run
```

- **Screens:** `1` Home · `2` Implementations · `3` Images · `4` Matrix · `5` Live run · `6` Failures · `7` History.
- **Keys:** `?` lists them on any screen, `q` quits.
- **Exit codes:** 0 all passed, 1 a test failed, 2 the run could not start.

## Docs

- [The TUI](docs/tui.md): screens, keys, presets, a first session, the result store.
- [Command line](docs/cli.md): flags, `--json` events, history, verdicts, expectations, lanes, replay.
- [Images](docs/images.md): build order, registry, legacy and browser images.
- [Measurements](docs/measurements.md): every timing table and how it was taken.
- [Known gaps](docs/gaps.md): what is missing or untested.
- [AWS plan](aws/README.md): spot runner design and cost, not applied.
