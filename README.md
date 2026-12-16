# interop-harness: a libp2p interop test harness with a TUI

interop-harness is a remake of [libp2p/unified-testing](https://github.com/libp2p/unified-testing)'s
transport harness: it builds or pulls the implementation images, generates the test matrix,
runs every dialer x listener pair, judges the results and reports them. It ships as one
Rust binary, `peermatrix` (the command name used throughout this README), with a terminal UI
built in. It replaces unified-testing's Bash scripts (`run.sh`,
`lib/*.sh`, yq, docker compose per test) and keeps everything a contributor touches:

> **Name:** the command was called `idesk` until Dec 16, 2026. It was renamed to `peermatrix`
> because Debian already ships an `idesk` package that installs a command of the same name.
> Old measurement folders under `measurements/` keep their `idesk-*` names.

| Kept as is | Replaced by peermatrix |
|---|---|
| `images.yaml` (implementations, aliases, `failing`) | Test matrix generation and filters (same `\|`, `~alias`, `!` rules) |
| `images/<impl>/` Dockerfiles and patches | Image build (git fetch + `docker build`, same build args and patches) |
| The test contract (env vars + Redis, latency YAML) | Runner: two `docker run` containers per test, shared network and Redis |
| `lib/redis-proxy` for legacy images | Results: same `results.yaml` layout, plus `results.json` and `summary.md` |
| unified-testing's run flags | Prebuilt images: pull by content fingerprint, build only on a miss |
| | A terminal UI to pick implementations and watch a run |

**Adding an implementation is unchanged:** add its folder under `images/` and its entry
in `images.yaml`, exactly as unified-testing's README describes. peermatrix reads only
`images.yaml`, `images/` and `lib/redis-proxy` from a unified-testing checkout.

Prototype, not proposed upstream. Measured in a sandbox capped to a medium AWS instance
(2 vCPU, 8 GB); see [Measured at medium size](#measured-at-medium-size-dec-15-2026).

## Install

```sh
cargo build --release      # one binary, about 2 MB
./target/release/peermatrix doctor --repo path/to/unified-testing
```

Runtime needs `docker`, `git` and `patch`. No yq, no Bash version, no docker compose.
`peermatrix doctor` checks them, the CPU and memory budget, free disk and the registry.
`peermatrix doctor --json` prints the same report as JSON (schema `peermatrix/doctor/v1`). It
exits 1 when a check fails (no Docker, no images.yaml, free disk unknown, registry unreachable);
less than 10 GB free is a warning, and
a missing `git` or `patch` is only a warning, since prebuilt images don't need them.

## The TUI

```sh
cd unified-testing
peermatrix tui --registry ghcr.io/<owner>
PEERMATRIX_REGISTRY=ghcr.io/<owner> peermatrix     # same: no subcommand opens the TUI
```

Number keys switch screens, `Esc` goes back, `?` lists every key, `q` quits. The footer
shows the keys for the screen you are on.

| Key | Screen | What it shows and does |
|---|---|---|
| `1` | Home | This machine (CPUs, memory, workers, Docker, free disk), how many images are here, the last run, and the doctor checks. `Enter` picks implementations, `R` runs the last run's tests again, `d` checks the machine again. |
| `2` | Implementations | Four lists: implementations (grouped by family), transports, secure channels, muxers. `Space` ticks (on a family row: every version), `a` all, `n` none, `l` latest of each family, `h` only images already here, `f` known-failing tests on or off, `i` get the missing images, `Enter` runs. The header shows the test count, a time estimate (from your last run, or the sandbox figure of 5.3 s per test per worker) and how many images must be fetched first. The bottom line is the same selection as a `peermatrix run` command line for CI. |
| `3` | Images | Every image: here, out of date or not here, its fingerprint, size, and whether the registry has it. `Space` selects, `s` selects what the current pick needs, `m` all that are missing, `p` gets the selection (local, then registry, then build), `b` builds from source, `x` removes from this machine, `c` looks up the registry, `r` rescans. A bar shows each pull or build as it happens. |
| `4` | Matrix | A dialer × listener grid for one transport (`t` / `T` switch transports), rows and columns numbered in `images.yaml` order. Each cell is the newest verdict of that pair's tests from the result store: `✓` pass, `~` flaky, `✗` fail, `-` expected to fail, `·` not run yet, `k` only known-failing tests (skipped), blank when the pair shares no test on that transport. Dimmed cells ran on images that have changed since. The side pane lists the cell's tests with verdict, time and the last 5 runs. `Space` marks cells, `Enter` runs the marked cells (or the one under the cursor), `r` the row, `c` the column, `a` switches between the pick from screen 2 and every implementation, `f` known-failing tests on or off. |
| `5` | Live run | Progress with time left (from the pace so far, or from your last run before every worker has finished a test), verdict counts, CPU and memory gauges, what each worker is running and for how long, the queue, and every test as its verdict lands. `x` jumps to the next failure, `Enter` opens that test on the Failures screen, `f` reruns the failed tests once the run is over, `q` stops the run (tests already started finish first). |
| `6` | Failures | The tests of the current run, or of the last saved run (`results.json` in `--out`) when nothing has run yet, worst first. `v` switches between the tests that need a look (fail, timeout, infra, flaky), every test that did not pass, and every test. For the selected test: the pair, transport, verdict and failed phase, both image ids, whether a rule expects it to fail, and a repro command. Each attempt's outcome, phase, exit codes, listen and total time and the Redis key it used (`Tab` steps through attempts); the dialer and listener logs side by side (`PgUp` `PgDn` `J` `K` scroll, `g` / `G` top and end). `r` reruns the test, `R` every failed test in the list, `c` copies the repro command, `m` (pressed twice) adds a known-fail rule for the test to the expectations file, and on a test it marked, takes the rule out again. |
| `7` | History | Every test in the result store with its status across past runs: `flaky` (mixed results on the same images, with the share of runs that failed or passed only on a retry), `broke` and `fixed` (the result flipped, with the image change that came with it, e.g. "since 12-16 18:32, the faulty-go image changed (dialer)"), `failing`, `passing` or `expected` (known-fail). Each row has a trail of the last 12 results (`✓` pass, `~` passed on a retry, `✗` fail, `t` timeout, `!` infra, `-` expected or unsupported). For the selected test: every run, newest first, with verdict, phase, attempts, time and both image fingerprints, and `← image changed` where one changed. `v` switches between the tests that need a look (flaky, broke, failing), only flaky, only changed (broke, fixed) and every test. `r` reruns the selected test, `R` every test shown, so `v` to flaky then `R` reruns the flaky tests. |

### Result store

Every run, from the TUI or `peermatrix run`, appends one line per test to the result store:
`$PEERMATRIX_STORE`, else `$XDG_STATE_HOME/peermatrix/results.jsonl`, else
`~/.local/state/peermatrix/results.jsonl` (`--store FILE` picks another, `--no-store` saves
nothing). Each line has the test, its verdict and failed phase, every attempt's outcome and
time, and both image fingerprints, so the matrix can tell a result taken on today's images from
one taken on older ones. Nothing is overwritten; lines written by milestones 1-3 still read.
Only `peermatrix plan --store` uses it to skip tests; `run` never skips because of it.

Only one long job (a run, a pull, a build or a removal) runs at a time. Screen snapshots are
tested in `crates/peermatrix/src/tui/snapshots/` (`UPDATE_SNAPSHOTS=1 cargo test` rewrites them).
Screens from a real terminal are in `measurements/m3-screens/pty/` (home, pick, images on an
empty machine), `measurements/m4/pty/` (matrix and live run at 2 vCPU / 8 GB) and
`measurements/m5/pty/` (Failures screen with injected failures) and `measurements/m6/pty/`
(History screen over 7 runs with an image change, then a rerun of the flaky tests).

## Command line

The flags are unified-testing's, so existing CI lines keep working:

```sh
# List what would run (instant; unified-testing takes 10-20 s per listing)
peermatrix run --impl-select "~go" --transport-ignore "ws|wss" --test-ignore "~failing" --list-tests

# Run it: pull prebuilt images, build only what the registry lacks
peermatrix run --impl-select "~go" --test-ignore "~failing" --registry ghcr.io/<owner> -y

# Exact ids instead of substring filters
peermatrix run --ids go-v0.52,rust-v0.56,js-v3.x --transport-select tcp -y

# Images only: fill the registry (CI on merge), or check what is missing
peermatrix images --impl-select "~all" --registry ghcr.io/<owner> --push
peermatrix images --ids js-v3.x --registry ghcr.io/<owner> --images pull --dry-run

# Free disk: drop images and build cache that the current images.yaml no longer needs
peermatrix prune
```

`--images auto` (default) uses a local image, else pulls `<registry>/peermatrix/<id>:<fingerprint>`,
else builds. `--images pull` never builds (missing images become infra failures),
`--images build` never pulls. The fingerprint is a hash of the image's source (commit,
Dockerfile, patch, local folder), so a registry image is reused until its source changes.

### Output for CI: `--json`

The CLI and the TUI read the same stream of events from the core. With `--json`, `peermatrix run`
prints each event as one JSON line on stdout and nothing else, so CI can follow a run with `jq`:

```sh
peermatrix run --ids go-v0.52,rust-v0.56 --transport-select tcp --json > events.ndjson
jq -r 'select(.event=="test_finished") | "\(.test.verdict) \(.test.name)"' events.ndjson
jq 'select(.event=="run_finished") | .counts' events.ndjson

# The selection as one JSON document (tests, images needed, ignored count)
peermatrix run --impl-select "~go" --test-ignore "~failing" --list-tests --json
```

| Event | When | Main fields |
|---|---|---|
| `session_started` | first | `schema` (`peermatrix/events/v1`), `tests`, `images`, `workers`, `cpus`, `mem_mb` |
| `image_started` | each image | `id`, `fingerprint` (work on it begins: local lookup, pull or build) |
| `image_ready` | each image | `image.id`, `image.outcome` (local-hit, registry-hit, built, failed), `image.seconds` |
| `images_done` | after the images | `wall_s`, `counts` |
| `test_started` | each test | `index`, `name`, `running` |
| `test_finished` | each test | `done`, `total`, `test.verdict`, `test.failed_phase`, `test.attempts`, `test.total_ms` |
| `resources` | every `--sample-every` s (default 2) | `cpu_pct`, `mem_used_mb`, `mem_total_mb`, `running`, `done` |
| `log` | warnings such as disk pruning | `level`, `message` |
| `run_finished` | last | `wall_s`, `counts`, `failed_by_phase`, `cancelled`, `exit_code` |
| `failed` | last, if the run could not finish | `message` |

Full per-attempt detail and log paths stay in `results.json`. The exit code is 1 when any test
failed, timed out or hit an infrastructure error, 0 otherwise (known failures and flaky passes
don't fail the run). `peermatrix images --json` prints the `image_started`, `image_ready` and `images_done` events.

### History from the command line

`peermatrix history` prints the same statuses as screen 7, from the result store:

```sh
peermatrix history              # tests that need a look: flaky, broke, failing
peermatrix history --flaky      # only flaky tests, highest flake rate first
peermatrix history --all        # every test in the store
peermatrix history --store results.jsonl --json   # schema peermatrix/history/v1
```

```
7 runs in m6store.jsonl
flaky     67%      ++x+x+x   7 runs  faulty-go x faulty-go (quic-v1)
flaky     33%      ~++~+~+   7 runs  faulty-go x go-v0.52 (quic-v1)
broke              ++++xxx   7 runs  faulty-go x go-v0.52 (tcp, noise, yamux)  pass -> fail when the faulty-go image changed (dialer)
failing            xxxxxxx   7 runs  go-v0.52 x faulty-go (tcp, tls, yamux)
```

The trail runs oldest to newest (`+` pass, `~` passed on a retry, `x` fail, timeout or infra,
`-` neither). A test is flaky when, on the images of its newest run, it both passed and failed
or passed only on a retry; the rate is the share of those runs that failed or needed a retry.
A test broke (or was fixed) when its newest flip between failing and passing came with the
fingerprints shown; `same images` means the flip happened with no image change. The JSON lists
each test with `status`, `flake_rate` (`[bad, counted]`), `flip` (with old and new dialer and
listener fingerprints) and `verdicts` newest first, so CI can fail on new flakes with `jq`.

## Fitting a medium instance

- **Workers:** `--workers 0` (default) uses one worker per CPU, capped at
  (memory - 1 GB) / 700 MB, reading the machine's or container's cgroup limits. A
  2 vCPU / 8 GB machine gets 2 workers.
- **Disk:** before fetching images peermatrix prunes unused images and build cache if free
  disk is under `--min-free-gb` (default 8); `--prune-after` cleans up after a run.
  Pulling avoids the 50-70 GB a full local build of every image needs.
- **Per test:** two containers and no compose project, network or Redis per test.

## Measured at medium size (Dec 15, 2026)

Sandbox with Docker capped by cgroup to 2 vCPU and 8 GB, same 189 tests (go-v0.50,
go-v0.51, go-v0.52, rust-v0.56, js-v2.x, js-v3.x, known-failing skipped), 2 workers for both:

| Run | Wall time | CPU time | Peak memory | Docker disk | Result |
|---|---|---|---|---|---|
| unified-testing `run.sh`, images present | 681 s | 1345 s | 3.0 GB | 13.3 GB | 189/189 |
| peermatrix, images present | 392 s | 763 s | 3.5 GB | 13.3 GB | 189/189 |
| peermatrix, empty machine, pulls images first | 412 s (31 s pulling) | 778 s | 8 GB* | 5.8 GB | 189/189 |
| peermatrix building all 6 images (no unified scripts) | 896 s | 1470 s | 5.6 GB | 11.8 GB | 6 built |
| peermatrix after milestone 4 (Dec 16), images present | 332 s | 605 s | 8 GB* | 5.8 GB | 189/189 |

\* Page cache from unpacking images; no OOM kills, process memory stayed near 0.1 GB.
The registry was on the same host, so pulls had no network cost; the js images are about
4.5 GB each unpacked, the go and rust ones under 160 MB. Test lists match unified-testing
exactly on 12 filter combinations (`measurements/remake/parity.txt`).

Not covered at medium size: browser images, legacy images, Python and other images whose
build needs the Debian archive (unreachable from the sandbox), and a pull from a remote
registry such as GHCR or ECR.

## Older workflow (milestones 1-3): lanes and plans

The planner from milestone 1 still works with the standalone runner:

```sh
peermatrix import-expectations --out expectations.yaml
peermatrix plan --lane pr --base origin/master --expectations expectations.yaml --out plan.json
peermatrix images --plan plan.json --registry localhost:5000
peermatrix run --plan plan.json --out runs/latest --store results-store.jsonl
```

## Lanes

| Lane | Tests | When |
| --- | --- | --- |
| `pr` | changed impls x (changed + anchors), both directions | every PR |
| `change` | changed impls x every impl | on merge, or label on a PR |
| `full` | everything, minus `skip` rules | weekly, or when the runner changes |

Anchors default to the newest non-legacy version of each family (for example
`go-v0.52`, `rust-v0.56`, `js-v3.x`). Override with `--anchors`.

What counts as "changed": an implementation whose `images.yaml` entry or whose build
inputs (local image folder, browser build context, patch file) differ between `--base`
and `--head`. This is a content fingerprint, so editing a shared file such as
`images.yaml` comments no longer rebuilds every image. Use `--changed id1,id2` to say it
yourself.

With `--store`, a test is skipped when the same two image IDs already passed on the same
transport, secure channel and muxer within `--max-age-hours` (default 168).

## Verdicts

| Verdict | Meaning |
| --- | --- |
| pass | worked first time |
| flaky | failed, then passed on retry |
| fail | failed on every attempt; `failed_phase` says where |
| timeout | dialer did not finish in time on every attempt |
| known-fail | an `expectations.yaml` rule says it fails, and it did |
| xpass | an `expectations.yaml` rule says it fails, but it passed (remove the rule) |
| unsupported | an image exited 127, or logged that it does not support the combination |
| infra | Docker or Redis broke, not the implementation |

Failed phases: `listen` (listener never published its address), `dial+handshake`
(dialer got the address but did not report a result), `ping`, `report` (dialer exited 0
but printed no latency).

Phase timing comes from watching Redis (`MONITOR`) for the listener's `RPUSH` and the
dialer's `BLPOP`, so no image needs changing.

## Expectations file

```yaml
rules:
- impl: go-v0.38            # skip every test with this impl
  expect: skip
- dialer: js-v1.x           # exact pair and transport
  listener: rust-v0.56
  transport: webrtc-direct
  expect: known-fail        # still runs; becomes xpass if it starts working
  reason: link to the upstream issue
- impl: go-v0.52
  transport: quic-v1
  expect: flaky             # a pass on retry is fine
```

Rules match exact ids, unlike the `failing` alias in `images.yaml`, which matches
substrings and can hide more tests than intended.

The TUI reads `./expectations.yaml` (or `--expectations FILE`) when it starts and plans every
run with it, so known-fail rules show as `known-fail` and skip rules drop the test. `m` on the
Failures screen appends a rule like this one, keeping the file's comments and other rules:

```yaml
- dialer: faulty-go
  listener: faulty-go
  transport: ws
  secure: tls
  muxer: yamux
  expect: known-fail
  reason: 'marked in peermatrix on 2026-12-16: fail in dial+handshake'
```

Pressing `m` again on that test removes exactly that block; a rule written by hand is never
removed from the TUI. The repro command shown for a test reruns just that test, once, from a
shell:

```sh
peermatrix run --repo unified-testing --ids go-v0.52,faulty-go \
  --test-select 'go-v0.52 x faulty-go (tcp, tls, yamux)' --retries 0 --out runs/repro
```

`--ids` is part of it because `--test-select` matches substrings: without it,
`js-v3.x x go-v0.52 (webtransport)` would also pick the chromium and firefox js-v3.x tests.

## Replay: how much would peermatrix have saved in the past?

```sh
peermatrix replay --since 2026-01-01 --out replay.csv
```

For every first-parent commit that touched `transport/images.yaml` or `transport/images/`,
it compares unified-testing's PR selection (substring match, rebuild every image in
the selected tests) with peermatrix's `pr` lane.

## Measured in the sandbox (Dec 15, 2026)

Host: 4 vCPU, 15.7 GiB, Docker 29. Same 6 implementations both ways (go-v0.50,
go-v0.51, go-v0.52, rust-v0.56, js-v2.x, js-v3.x = 189 tests), 4 workers, images
already built. Raw files are in `measurements/`.

| Run | Tests | Wall time | CPU core-seconds | Peak memory |
| --- | ---: | ---: | ---: | ---: |
| unified-testing, all 189 | 189 | 367 s | 1225 | 4.2 GB |
| peermatrix full lane | 189 | 218 s | 722 | 4.6 GB |
| unified-testing, PR for js-v3.x | 42 | 172 s | 554 | 4.2 GB |
| peermatrix change lane, js-v3.x | 42 | 120 s | 410 | 4.7 GB |
| peermatrix pr lane, js-v3.x | 20 | 58 s | 196 | 4.3 GB |
| peermatrix full lane again with `--store` | 0 | under 1 s | - | - |

Replay over the 58 commits since Jan 1, 2026 that touched transport images: unified's
PR selection added up to 7,969 tests and 518 image rebuilds; peermatrix's `pr` lane to 6,452
tests and 131 image builds. Per commit (median): 45 to 30 tests, 7 to 1 image.

Judge check: with a fault-injection wrapper around go-v0.52 (`sandbox/fault.sh`), the
judge reported `listen` timeouts, `dial+handshake` failures, an `unsupported` exit 127,
a `known-fail` from a rule, and `flaky` for a random failure that passed on retry
(`measurements/idesk-fault*`).

## Building images (milestone 2)

`peermatrix images --plan plan.json --registry <host:port>` (alias `peermatrix build`) (or `--ids a,b,c`) gets each image
the plan needs, in this order:

1. **local**: `peermatrix-cache/<id>:<fingerprint>` is already on this machine;
2. **registry**: pull `<registry>/peermatrix/<id>:<fingerprint>`;
3. **build**: fetch the source (git fetch of the pinned commit, cached under
   `~/.cache/peermatrix/src`), apply the patch, and `docker build` with the same build args
   unified-testing uses; with `--push`, push it to the registry. (In milestone 2 this
   step called unified-testing's `lib/build-single-image.sh`; the remake does it itself.)

Each image is also tagged with the name unified-testing expects
(`transport-implementations-<id>`), so `peermatrix run` and unified's `run.sh` both find it.
The fingerprint covers the `images.yaml` entry and the image's build inputs; browser
images fold in their base image's fingerprint, and bases are built first. `--dry-run`
lists what would be built; images are pushed only with `--push`. A report goes to
`<out>/build-report.json`, build logs to `<out>/logs/`.

In the sandbox the registry is a plain `registry:2` container on `localhost:5000`. On
AWS the same commands would point at ECR (not tried: no AWS was used).

### Measured in the sandbox (Dec 15, 2026)

Same host and the same 6 implementations as above. "Fresh" means `docker system prune
-af` first: no images and no Docker build cache, like a new spot instance. The registry
runs on the same host, so pull times here are best case; pulls from ECR will be slower.
Raw files are in `measurements/m2/`.

| Case | Images built | Wall time | Disk on the machine |
| --- | --- | ---: | --- |
| Build all 6 from nothing (peermatrix, includes push) | 6 | 471 s | 6.2 GB images + 11.2 GB build cache |
| Same, unified-testing forced rebuild | 6 | 452 s | 6.2 GB images + 11.2 GB build cache |
| Fresh machine, nothing changed (peermatrix) | 0, 6 pulled | 28 s | 6.2 GB images, no build cache |
| Fresh machine, js-v3.x changed (peermatrix) | 1, 5 pulled | 63 s | 6.2 GB images + 1.8 GB build cache |
| Warm machine, js-v3.x changed (peermatrix) | 1, 5 reused | 48 s | as before |
| Warm machine, js-v3.x changed (unified forced rebuild) | 6, cache hits | 49 s | 6.2 GB images + 12.0 GB build cache |
| `images.yaml` comment-only change (peermatrix) | 0 | plan: 0 tests | - |

The registry held all 6 images (plus two js-v3.x variants) in 1.8 GB, against 6.2 GB
unpacked. The 42 tests of the js-v3.x change lane all passed on the pulled images (97 s).

What this means: on a machine that keeps its Docker build cache, unified-testing's forced
rebuild is already about as fast, because Docker's layer cache does the same job. The
saving is on fresh machines, which is what scale-to-zero spot runners are: a js-v3.x
change costs 63 s of image work instead of 452 s, and the machine needs about 8 GB of
disk instead of about 18 GB. `sandbox/ut-force-build.sh` is the wrapper used to time
unified's rebuild without running tests.

## Legacy images (milestone 3)

Older images (rust-v0.53 to v0.55, go-v0.38 to v0.48, jvm, c, zig and others marked
`legacy: true` in `images.yaml`) speak the old contract: lowercase env (`is_dialer`,
`ip`, `redis_addr`, `transport`, `security`, `muxer`) and a fixed Redis key
`listenerAddr`. `peermatrix run` handles them the way unified's `run.sh` does: when either
side is legacy it starts one small `libp2p-redis-proxy` container for that test, which
renames the key to the test's own key, and points the legacy side at it. Nothing in
the images changes.

`peermatrix build` builds the proxy image too when a plan has a legacy image. Its fingerprint
is the content of `lib/redis-proxy`, so it is pulled from the registry like any other
image (1.3 MB).

Upstream's `failing` alias lists every legacy image, so today neither unified's PR and
daily runs nor peermatrix's default expectations run them. To run them anyway, pass an empty
expectations file (`rules: []`, see `measurements/m3/no-expect.yaml`).

### Measured in the sandbox (Dec 15, 2026)

4 vCPU, 4 workers, all images already local. Files in `measurements/m3/`.

| What | unified `run.sh` | peermatrix |
| --- | --- | --- |
| go-v0.45 against go-v0.50..v0.52, rust-v0.56, js-v2.x, js-v3.x (85 tests) | 82 pass, 3 fail, 321 s, 409 CPU core-s | same 82 pass, 3 fail, 70 s, 150 core-s |
| rust-v0.55 against the same peers (82 tests) | 82 pass, 324 s, 414 core-s | 82 pass, 60 s, 172 core-s |
| go-v0.45 and rust-v0.55 against each other (31 tests) | not run | 31 pass, 13 s |

The 3 failures are the same in both runners: go-v0.50, v0.51 and v0.52 dialers cannot
connect to a go-v0.45 WebTransport listener (the other direction passes). Builds:
go-v0.45 34 s, rust-v0.55 285 s, proxy 33 s. peermatrix's peak memory was higher
(2.8 GB against 1.7 to 2.0 GB) because it keeps more containers running at once.

## Browser images

Not measured. All three js-v3.x browser builds (chromium, firefox, webkit) stopped at
`playwright-core install --with-deps`: Ubuntu packages installed, but the Playwright
browser download servers (`cdn.playwright.dev` and its Microsoft mirror) do not resolve
from this sandbox. Error lines are in `measurements/m3/build-logs/`. peermatrix builds and
runs browser images with the same Dockerfiles and the same `docker run` path as other
images, so they should work on a machine with normal internet, but that is not checked.
`chromium-rust-*` images were not tried; they are in the `failing` alias too.

## AWS (milestone 4: planned, not applied)

`aws/` holds a Terraform setup and a runner script for running peermatrix on AWS with nothing
running between runs: a spot runner (c6a.2xlarge, Ubuntu 24.04) starts from a launch
template, plans, builds/pulls images by fingerprint from ECR, runs, uploads results to S3
and terminates itself. Daily change-lane and weekly full-lane schedules exist but are off
by default; PR runs stay on GitHub-hosted runners with images in GHCR. Estimated ~$7–10 a
month, a first trial about $1–2. See [aws/README.md](aws/README.md) for the layout, cost,
the exact IAM access needed, the trial steps and the browser plan.

Checked in the sandbox: HCL syntax and references, the rendered runner script (`bash -n`),
the IAM policy JSON. Not run: `terraform validate/plan` (no Terraform binary allowed here,
no AWS credentials used), and nothing on AWS.

## Not done yet

- The Failures screen was checked with injected failures (`measurements/m5/`); the matrix's
  failure cells and `f` (rerun failed) only with fixture data.
- `c` copies with the OSC 52 escape sequence. Terminals that don't support it (or tmux without
  `set-clipboard on`) copy nothing; the command is always shown on screen to select by hand.
- A listener that exits at once with code 127 (transport not supported) while the dialer
  waits for its address is reported as a `timeout` in listen after the full timeout, not as
  `unsupported`: the timeout is checked before the listener's exit code. unified-testing has
  the same gap.
- A rerun from the TUI (`r`, `R`, `f`) writes its `results.json` into the same `--out` folder,
  so the next start shows only the rerun as the last run. Every result is still in the
  result store.
- Flake rates only count runs on the images of a test's newest run, so after an image change
  a flaky test needs at least two runs on the new images before it shows as flaky again.
- The result store only grows; nothing trims old lines yet. At about 440 bytes per test result (measured),
  a daily 800-test run adds about 0.35 MB a day.
- The CPU and memory gauges read the whole machine, not a cgroup, so inside a capped
  container they show the host's figures.

- Browser images (chromium/firefox/webkit) could not be built or run in the sandbox
  (Playwright's download servers are not reachable from it).
- Legacy images other than go-v0.45 and rust-v0.55 were not tried.
- `peermatrix build` has not been run against ECR, or with browser or `github`-snapshot
  images that need submodules.
- The AWS setup in `aws/` has not been applied or run (needs Yash's go-ahead and his
  account); `terraform plan` has not been run on it.

## Sandbox-only files

`sandbox/` holds helpers that are **not** part of the tool: a Docker build shim that adds
this sandbox's proxy certificate, the resource sampler used for the numbers above, and
the fault-injection image. Images that install Debian packages (for example python-v0.x)
could not be built in this sandbox because the Debian archive is not reachable from it.
